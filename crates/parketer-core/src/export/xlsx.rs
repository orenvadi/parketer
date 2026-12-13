//! Excel (.xlsx) through rust_xlsxwriter in constant-memory mode: rows go
//! to temporary files (in the target folder) and are packed at the end.
//!
//! - Sheets «Данные 1», «Данные 2», … with at most `rows_per_sheet` data
//!   rows each; every sheet starts with the bold, frozen header.
//! - NULL is an empty cell; booleans are Excel booleans.
//! - Integers are numbers while |v| ≤ 2^53, text beyond (Excel would round
//!   them). Decimals are numbers with up to 15 significant digits (shown
//!   with all their fraction digits), text with more. Floats are numbers; NaN and ±inf are text.
//! - Dates, times and timestamps are real Excel dates with a format;
//!   timestamps show the wall time of their column's zone (Excel has no
//!   zones) to the millisecond. Outside Excel's years 1900–9999: ISO text.
//! - Text is cut to Excel's 32 767 characters. Binary is base64, nested
//!   values are JSON text.

use std::path::Path;
use std::sync::atomic::Ordering;

use arrow::array::{Array, AsArray, RecordBatch};
use arrow::datatypes::*;
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone as _};
use rust_xlsxwriter::{ColNum, Format, Workbook, XlsxError};

use super::text::{float_at, push_float};
use super::{ExportError, ExportOptions, State, pipeline};
use crate::format::{FormatOptions, is_utc, split, write_cell};

/// Excel's limit on the characters of a cell.
const MAX_CELL_CHARS: usize = 32_767;
/// Rows per sheet Excel allows, header excluded.
const MAX_SHEET_ROWS: u32 = 1_048_575;
/// 2^53: integers up to this are exact in Excel's doubles.
const MAX_EXACT_INT: u64 = 1 << 53;
/// Deflate level of the .xlsx container (1 = fastest, 9 = smallest).
const ZIP_LEVEL: u8 = 3;
/// Excel keeps 15 significant digits.
const MAX_DIGITS: usize = 15;

pub(super) fn write(
    file: &crate::ParquetFile,
    temp: &Path,
    options: &ExportOptions,
    state: &State,
) -> Result<(), ExportError> {
    let folder = temp.parent().unwrap_or(Path::new("."));
    let mut book = Workbook::new();
    // Sheet data waits in the target folder, not in a RAM-backed /tmp.
    book.set_tempdir(folder).map_err(error)?;
    // Packing is single-threaded: level 3 instead of the default 6 halves
    // its time for ~15 % more size. ZIP64, because a sheet with long texts
    // can exceed 4 GB unpacked.
    book.set_zip_compression_level(ZIP_LEVEL);
    book.use_zip_large_file(true);
    let mut sheets = Sheets::new(file.schema(), options.rows_per_sheet);
    sheets.add(&mut book)?;

    pipeline(
        file,
        options.workers,
        &state.cancel,
        &Ok,
        &mut |batch: RecordBatch, rows| {
            sheets.write_batch(&mut book, &batch)?;
            state.rows.fetch_add(rows as u64, Ordering::Relaxed);
            Ok(())
        },
    )?;
    if state.cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    state.finishing.store(true, Ordering::Relaxed);
    book.save(temp).map_err(error)
}

fn error(err: XlsxError) -> ExportError {
    match err {
        XlsxError::IoError(e) | XlsxError::TempFileError(_, e) => ExportError::write(&e),
        other => ExportError::new(super::ExportErrorKind::Write, other.to_string()),
    }
}

/// How a column is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Bool,
    Int,
    Float,
    Decimal,
    Date,
    /// Timestamp; `true` when the unit is finer than a second.
    DateTime(bool),
    Time,
    Text,
}

fn kind(data_type: &DataType) -> Kind {
    use DataType::*;
    match data_type {
        Boolean => Kind::Bool,
        Int8 | Int16 | Int32 | Int64 | UInt8 | UInt16 | UInt32 | UInt64 => Kind::Int,
        Float16 | Float32 | Float64 => Kind::Float,
        Decimal32(..) | Decimal64(..) | Decimal128(..) | Decimal256(..) => Kind::Decimal,
        Date32 | Date64 => Kind::Date,
        Timestamp(unit, _) => Kind::DateTime(*unit != TimeUnit::Second),
        Time32(_) | Time64(_) => Kind::Time,
        _ => Kind::Text,
    }
}

fn column_width(kind: Kind, name: &str) -> f64 {
    let by_kind: f64 = match kind {
        Kind::Bool => 8.0,
        Kind::Int | Kind::Float | Kind::Decimal => 16.0,
        Kind::Date => 12.0,
        Kind::DateTime(false) => 20.0,
        Kind::DateTime(true) => 24.0,
        Kind::Time => 10.0,
        Kind::Text => 30.0,
    };
    by_kind.max(name.chars().count() as f64 + 3.0).min(60.0)
}

struct Sheets {
    names: Vec<String>,
    kinds: Vec<Kind>,
    rows_per_sheet: u32,
    /// Sheets so far; the last one is being written.
    count: usize,
    /// Next row on that sheet (0 is the header).
    row: u32,
    header: Format,
    date: Format,
    datetime: Format,
    datetime_ms: Format,
    time: Format,
    /// Decimal columns: a format showing all their fraction digits.
    decimals: Vec<Option<Format>>,
    options: FormatOptions,
    cell: String,
}

impl Sheets {
    fn new(schema: &SchemaRef, rows_per_sheet: u32) -> Self {
        Self {
            names: schema.fields().iter().map(|f| f.name().clone()).collect(),
            kinds: schema
                .fields()
                .iter()
                .map(|f| kind(f.data_type()))
                .collect(),
            rows_per_sheet: rows_per_sheet.clamp(1, MAX_SHEET_ROWS),
            count: 0,
            row: 0,
            header: Format::new().set_bold(),
            date: Format::new().set_num_format("yyyy-mm-dd"),
            datetime: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss"),
            datetime_ms: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss.000"),
            time: Format::new().set_num_format("hh:mm:ss"),
            decimals: schema
                .fields()
                .iter()
                .map(|f| match f.data_type() {
                    DataType::Decimal32(_, s)
                    | DataType::Decimal64(_, s)
                    | DataType::Decimal128(_, s)
                    | DataType::Decimal256(_, s)
                        if *s > 0 =>
                    {
                        let zeros = "0".repeat((*s as usize).min(30));
                        Some(Format::new().set_num_format(format!("0.{zeros}")))
                    }
                    _ => None,
                })
                .collect(),
            options: FormatOptions::export(),
            cell: String::new(),
        }
    }

    /// Adds the next sheet «Данные N» with its header.
    fn add(&mut self, book: &mut Workbook) -> Result<(), ExportError> {
        let number = self.count + 1;
        let sheet = book.add_worksheet_with_constant_memory().map_err(error)?;
        sheet.set_name(format!("Данные {number}")).map_err(error)?;
        for (ix, (name, kind)) in self.names.iter().zip(&self.kinds).enumerate() {
            let col = ix as ColNum;
            sheet
                .set_column_width(col, column_width(*kind, name))
                .map_err(error)?;
            sheet
                .write_string_with_format(0, col, truncate(name), &self.header)
                .map_err(error)?;
        }
        sheet.set_freeze_panes(1, 0).map_err(error)?;
        self.count = number;
        self.row = 1;
        Ok(())
    }

    fn write_batch(&mut self, book: &mut Workbook, batch: &RecordBatch) -> Result<(), ExportError> {
        for row in 0..batch.num_rows() {
            if self.row > self.rows_per_sheet {
                self.add(book)?;
            }
            let sheet = book.worksheet_from_index(self.count - 1).map_err(error)?;
            for (ix, column) in batch.columns().iter().enumerate() {
                let column = column.as_ref();
                if column.is_null(row) || matches!(column.data_type(), DataType::Null) {
                    continue;
                }
                self.write_cell(sheet, ix as ColNum, column, row)?;
            }
            self.row += 1;
        }
        Ok(())
    }

    fn write_cell(
        &mut self,
        sheet: &mut rust_xlsxwriter::Worksheet,
        col: ColNum,
        column: &dyn Array,
        row: usize,
    ) -> Result<(), ExportError> {
        let r = self.row;
        let kind = self.kinds[col as usize];
        let written = match kind {
            Kind::Bool => Some(sheet.write_boolean(r, col, column.as_boolean().value(row))),
            Kind::Int => int_value(column, row).map(|v| sheet.write_number(r, col, v)),
            Kind::Float => {
                let value = float_at(column, row).expect("float column");
                value
                    .is_finite()
                    .then(|| sheet.write_number(r, col, value.to_f64()))
            }
            Kind::Decimal => {
                self.cell.clear();
                write_cell(column, row, &self.options, &mut self.cell);
                decimal_value(&self.cell).map(|v| match &self.decimals[col as usize] {
                    Some(format) => sheet.write_number_with_format(r, col, v, format),
                    None => sheet.write_number(r, col, v),
                })
            }
            Kind::Date => date_value(column, row)
                .map(|d| sheet.write_datetime_with_format(r, col, d, &self.date)),
            Kind::DateTime(ms) => {
                let format = if ms {
                    &self.datetime_ms
                } else {
                    &self.datetime
                };
                datetime_value(column, row)
                    .map(|d| sheet.write_datetime_with_format(r, col, d, format))
            }
            Kind::Time => time_value(column, row)
                .map(|t| sheet.write_datetime_with_format(r, col, t, &self.time)),
            Kind::Text => None,
        };
        match written {
            Some(result) => result.map(|_| ()).map_err(error),
            None => {
                // Text: strings, values Excel cannot hold as numbers or dates.
                self.cell.clear();
                match float_at(column, row) {
                    Some(value) => push_float(value, &mut self.cell),
                    None => write_cell(column, row, &self.options, &mut self.cell),
                }
                sheet
                    .write_string(r, col, truncate(&self.cell))
                    .map(|_| ())
                    .map_err(error)
            }
        }
    }
}

/// The integer as an f64 when Excel keeps it exactly.
fn int_value(column: &dyn Array, row: usize) -> Option<f64> {
    macro_rules! signed {
        ($t:ty) => {{
            let v = column.as_primitive::<$t>().value(row) as i64;
            (v.unsigned_abs() <= MAX_EXACT_INT).then_some(v as f64)
        }};
    }
    macro_rules! unsigned {
        ($t:ty) => {{
            let v = column.as_primitive::<$t>().value(row) as u64;
            (v <= MAX_EXACT_INT).then_some(v as f64)
        }};
    }
    match column.data_type() {
        DataType::Int8 => signed!(Int8Type),
        DataType::Int16 => signed!(Int16Type),
        DataType::Int32 => signed!(Int32Type),
        DataType::Int64 => signed!(Int64Type),
        DataType::UInt8 => unsigned!(UInt8Type),
        DataType::UInt16 => unsigned!(UInt16Type),
        DataType::UInt32 => unsigned!(UInt32Type),
        DataType::UInt64 => unsigned!(UInt64Type),
        _ => None,
    }
}

/// The decimal text as a number when it has at most 15 significant digits.
fn decimal_value(text: &str) -> Option<f64> {
    let digits = text.trim_start_matches('-').replace('.', "");
    let significant = digits.trim_start_matches('0').trim_end_matches('0').len();
    if significant > MAX_DIGITS {
        return None;
    }
    text.parse().ok()
}

fn in_excel_range(date: NaiveDate) -> bool {
    use chrono::Datelike as _;
    (1900..=9999).contains(&date.year())
}

fn date_value(column: &dyn Array, row: usize) -> Option<NaiveDate> {
    let date = match column.data_type() {
        DataType::Date32 => {
            let days = column.as_primitive::<Date32Type>().value(row);
            NaiveDate::from_num_days_from_ce_opt(days.checked_add(719_163)?)?
        }
        DataType::Date64 => {
            let ms = column.as_primitive::<Date64Type>().value(row);
            DateTime::from_timestamp_millis(ms)?.date_naive()
        }
        _ => return None,
    };
    in_excel_range(date).then_some(date)
}

/// Wall time in the column's zone, to the millisecond.
fn datetime_value(column: &dyn Array, row: usize) -> Option<NaiveDateTime> {
    let DataType::Timestamp(unit, tz) = column.data_type() else {
        return None;
    };
    let value = match unit {
        TimeUnit::Second => column.as_primitive::<TimestampSecondType>().value(row),
        TimeUnit::Millisecond => column.as_primitive::<TimestampMillisecondType>().value(row),
        TimeUnit::Microsecond => column.as_primitive::<TimestampMicrosecondType>().value(row),
        TimeUnit::Nanosecond => column.as_primitive::<TimestampNanosecondType>().value(row),
    };
    let (secs, nanos, _) = split(value, *unit);
    let millis = nanos / 1_000_000 * 1_000_000;
    let utc = DateTime::from_timestamp(secs, millis)?;
    let wall = match tz.as_deref() {
        None => utc.naive_utc(),
        Some(z) if is_utc(z) => utc.naive_utc(),
        Some(z) => match z.parse::<arrow::array::timezone::Tz>() {
            Ok(zone) => zone.from_utc_datetime(&utc.naive_utc()).naive_local(),
            Err(_) => utc.naive_utc(),
        },
    };
    in_excel_range(wall.date()).then_some(wall)
}

fn time_value(column: &dyn Array, row: usize) -> Option<NaiveTime> {
    let (value, unit) = match column.data_type() {
        DataType::Time32(TimeUnit::Second) => (
            column.as_primitive::<Time32SecondType>().value(row) as i64,
            TimeUnit::Second,
        ),
        DataType::Time32(_) => (
            column.as_primitive::<Time32MillisecondType>().value(row) as i64,
            TimeUnit::Millisecond,
        ),
        DataType::Time64(TimeUnit::Microsecond) => (
            column.as_primitive::<Time64MicrosecondType>().value(row),
            TimeUnit::Microsecond,
        ),
        DataType::Time64(_) => (
            column.as_primitive::<Time64NanosecondType>().value(row),
            TimeUnit::Nanosecond,
        ),
        _ => return None,
    };
    let (secs, nanos, _) = split(value, unit);
    if !(0..86_400).contains(&secs) {
        return None;
    }
    NaiveTime::from_num_seconds_from_midnight_opt(secs as u32, nanos / 1_000_000 * 1_000_000)
}

/// At most 32 767 characters (UTF-16 units, as Excel counts them).
fn truncate(text: &str) -> &str {
    if text.len() <= MAX_CELL_CHARS {
        return text;
    }
    let mut units = 0;
    for (ix, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > MAX_CELL_CHARS {
            return &text[..ix];
        }
    }
    text
}

#[cfg(test)]
pub(super) fn truncate_for_test(text: &str) -> &str {
    truncate(text)
}
