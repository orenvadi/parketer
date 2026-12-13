//! Turning cell values into text.
//!
//! - NULL is `None`; the UI decides how to show it ("пусто").
//! - Dates and times are ISO 8601; timestamps with a UTC zone end in `Z`.
//! - Decimals are exact (no float conversion).
//! - Struct, list and map are compact one-line JSON.
//! - Binary is "N байт" for display, or base64 for export ([`BinaryFormat`]).

use std::fmt::Write as _;

use arrow::array::{Array, AsArray, timezone::Tz};
use arrow::datatypes::*;
use arrow::util::display::{ArrayFormatter, FormatOptions as ArrowFormatOptions};
use base64::Engine as _;
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone as _, Utc};

use crate::Lang;

/// How binary values are rendered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BinaryFormat {
    /// "16 байт" / "16 bytes": for the table.
    #[default]
    ByteCount,
    /// Standard base64 with padding: for export.
    Base64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatOptions {
    pub lang: Lang,
    pub binary: BinaryFormat,
}

impl FormatOptions {
    /// Options for export: base64 binary.
    pub fn export() -> Self {
        Self {
            lang: Lang::En,
            binary: BinaryFormat::Base64,
        }
    }
}

/// Standard base64 of bytes, used by export.
pub fn base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// "N байт" with Russian plural forms, or "N bytes".
pub fn byte_count(n: usize, lang: Lang) -> String {
    match lang {
        Lang::En if n == 1 => "1 byte".into(),
        Lang::En => format!("{n} bytes"),
        Lang::Ru => {
            // 1 байт, 2–4 байта, 5–20 байт, 21 байт, 22 байта, 111 байт...
            let few = (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100));
            let word = if few { "байта" } else { "байт" };
            format!("{n} {word}")
        }
    }
}

/// Text of the cell at `row`, or `None` for NULL.
pub fn format_cell(array: &dyn Array, row: usize, options: &FormatOptions) -> Option<String> {
    if array.is_null(row) || matches!(array.data_type(), DataType::Null) {
        return None;
    }
    let mut out = String::new();
    write_value(array, row, options, false, &mut out);
    Some(out)
}

/// Appends the text of a non-null cell to `out` (what [`format_cell`] returns).
pub(crate) fn write_cell(array: &dyn Array, row: usize, options: &FormatOptions, out: &mut String) {
    write_value(array, row, options, false, out);
}

/// A whole row as a one-line JSON object `{"column": value, ...}`.
pub fn row_json(batch: &arrow::array::RecordBatch, row: usize, options: &FormatOptions) -> String {
    let mut out = String::from("{");
    for (ix, field) in batch.schema_ref().fields().iter().enumerate() {
        if ix > 0 {
            out.push(',');
        }
        write_text(field.name(), true, &mut out);
        out.push(':');
        write_json_item(batch.column(ix).as_ref(), row, options, &mut out);
    }
    out.push('}');
    out
}

/// Writes one non-null value. In `json` mode text-like values are quoted.
fn write_value(array: &dyn Array, row: usize, opts: &FormatOptions, json: bool, out: &mut String) {
    use DataType::*;
    macro_rules! int {
        ($t:ty) => {{
            let _ = write!(out, "{}", array.as_primitive::<$t>().value(row));
        }};
    }
    match array.data_type() {
        Null => out.push_str("null"),
        Boolean => out.push_str(if array.as_boolean().value(row) {
            "true"
        } else {
            "false"
        }),
        Int8 => int!(Int8Type),
        Int16 => int!(Int16Type),
        Int32 => int!(Int32Type),
        Int64 => int!(Int64Type),
        UInt8 => int!(UInt8Type),
        UInt16 => int!(UInt16Type),
        UInt32 => int!(UInt32Type),
        UInt64 => int!(UInt64Type),
        Float16 => write_float(
            array.as_primitive::<Float16Type>().value(row).to_f64(),
            json,
            out,
        ),
        Float32 => write_float(
            array.as_primitive::<Float32Type>().value(row) as f64,
            json,
            out,
        ),
        Float64 => write_float(array.as_primitive::<Float64Type>().value(row), json, out),
        Decimal32(_, s) => {
            let v = array.as_primitive::<Decimal32Type>().value(row);
            out.push_str(&decimal(&v.to_string(), *s));
        }
        Decimal64(_, s) => {
            let v = array.as_primitive::<Decimal64Type>().value(row);
            out.push_str(&decimal(&v.to_string(), *s));
        }
        Decimal128(_, s) => {
            let v = array.as_primitive::<Decimal128Type>().value(row);
            out.push_str(&decimal(&v.to_string(), *s));
        }
        Decimal256(_, s) => {
            let v = array.as_primitive::<Decimal256Type>().value(row);
            out.push_str(&decimal(&v.to_string(), *s));
        }
        Utf8 => write_text(array.as_string::<i32>().value(row), json, out),
        LargeUtf8 => write_text(array.as_string::<i64>().value(row), json, out),
        Utf8View => write_text(array.as_string_view().value(row), json, out),
        Binary => write_binary(array.as_binary::<i32>().value(row), opts, json, out),
        LargeBinary => write_binary(array.as_binary::<i64>().value(row), opts, json, out),
        BinaryView => write_binary(array.as_binary_view().value(row), opts, json, out),
        FixedSizeBinary(_) => {
            write_binary(array.as_fixed_size_binary().value(row), opts, json, out)
        }
        Date32 => {
            let days = array.as_primitive::<Date32Type>().value(row);
            match NaiveDate::from_num_days_from_ce_opt(days.saturating_add(719_163)) {
                Some(d) => write_text(&d.format("%Y-%m-%d").to_string(), json, out),
                None => write_text(&days.to_string(), json, out),
            }
        }
        Date64 => {
            let ms = array.as_primitive::<Date64Type>().value(row);
            match DateTime::from_timestamp_millis(ms) {
                Some(d) => write_text(&d.format("%Y-%m-%d").to_string(), json, out),
                None => write_text(&ms.to_string(), json, out),
            }
        }
        Time32(unit) => {
            let v = match unit {
                TimeUnit::Second => array.as_primitive::<Time32SecondType>().value(row),
                _ => array.as_primitive::<Time32MillisecondType>().value(row),
            };
            write_text(&time_of_day(v as i64, *unit), json, out);
        }
        Time64(unit) => {
            let v = match unit {
                TimeUnit::Microsecond => array.as_primitive::<Time64MicrosecondType>().value(row),
                _ => array.as_primitive::<Time64NanosecondType>().value(row),
            };
            write_text(&time_of_day(v, *unit), json, out);
        }
        Timestamp(unit, tz) => {
            let v = match unit {
                TimeUnit::Second => array.as_primitive::<TimestampSecondType>().value(row),
                TimeUnit::Millisecond => {
                    array.as_primitive::<TimestampMillisecondType>().value(row)
                }
                TimeUnit::Microsecond => {
                    array.as_primitive::<TimestampMicrosecondType>().value(row)
                }
                TimeUnit::Nanosecond => array.as_primitive::<TimestampNanosecondType>().value(row),
            };
            write_text(&timestamp(v, *unit, tz.as_deref()), json, out);
        }
        List(_) => write_list(array.as_list::<i32>().value(row).as_ref(), opts, out),
        LargeList(_) => write_list(array.as_list::<i64>().value(row).as_ref(), opts, out),
        FixedSizeList(..) => write_list(array.as_fixed_size_list().value(row).as_ref(), opts, out),
        ListView(_) => write_list(array.as_list_view::<i32>().value(row).as_ref(), opts, out),
        LargeListView(_) => write_list(array.as_list_view::<i64>().value(row).as_ref(), opts, out),
        Struct(fields) => {
            let st = array.as_struct();
            out.push('{');
            for (ix, field) in fields.iter().enumerate() {
                if ix > 0 {
                    out.push(',');
                }
                write_text(field.name(), true, out);
                out.push(':');
                write_json_item(st.column(ix).as_ref(), row, opts, out);
            }
            out.push('}');
        }
        Map(..) => {
            let entries = array.as_map().value(row);
            let (keys, values) = (entries.column(0), entries.column(1));
            out.push('{');
            for ix in 0..entries.len() {
                if ix > 0 {
                    out.push(',');
                }
                // JSON keys must be strings.
                let key = format_cell(keys.as_ref(), ix, opts).unwrap_or_else(|| "null".into());
                write_text(&key, true, out);
                out.push(':');
                write_json_item(values.as_ref(), ix, opts, out);
            }
            out.push('}');
        }
        Dictionary(..) => {
            let dict = array.as_any_dictionary();
            let keys = dict.normalized_keys();
            write_value(dict.values().as_ref(), keys[row], opts, json, out);
        }
        _ => {
            // Durations, intervals, run-end encoded, ...: Arrow's own text.
            let text = ArrayFormatter::try_new(array, &ArrowFormatOptions::default())
                .map(|f| f.value(row).to_string())
                .unwrap_or_else(|e| format!("<{e}>"));
            write_text(&text, json, out);
        }
    }
}

fn write_json_item(array: &dyn Array, row: usize, opts: &FormatOptions, out: &mut String) {
    if array.is_null(row) || matches!(array.data_type(), DataType::Null) {
        out.push_str("null");
    } else {
        write_value(array, row, opts, true, out);
    }
}

fn write_list(values: &dyn Array, opts: &FormatOptions, out: &mut String) {
    out.push('[');
    for ix in 0..values.len() {
        if ix > 0 {
            out.push(',');
        }
        write_json_item(values, ix, opts, out);
    }
    out.push(']');
}

fn write_text(text: &str, json: bool, out: &mut String) {
    if json {
        out.push_str(&serde_json::to_string(text).expect("string serialises"));
    } else {
        out.push_str(text);
    }
}

fn write_binary(bytes: &[u8], opts: &FormatOptions, json: bool, out: &mut String) {
    let text = match opts.binary {
        BinaryFormat::ByteCount => byte_count(bytes.len(), opts.lang),
        BinaryFormat::Base64 => base64(bytes),
    };
    write_text(&text, json, out);
}

/// Shortest text that reads back as the same number. NaN and infinities
/// are quoted in JSON, which has no literal for them.
fn write_float(v: f64, json: bool, out: &mut String) {
    let text = if v.is_nan() {
        "NaN".to_string()
    } else if v.is_infinite() {
        if v > 0.0 { "inf" } else { "-inf" }.to_string()
    } else {
        let abs = v.abs();
        if abs != 0.0 && !(1e-6..1e16).contains(&abs) {
            format!("{v:e}")
        } else {
            format!("{v}")
        }
    };
    let quoted = json && !v.is_finite();
    write_text(&text, quoted, out);
}

/// Places the decimal point into the unscaled integer `digits` (with sign).
pub fn decimal(digits: &str, scale: i8) -> String {
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", digits),
    };
    if scale <= 0 {
        if digits == "0" {
            return "0".into();
        }
        return format!(
            "{sign}{digits}{}",
            "0".repeat(scale.unsigned_abs() as usize)
        );
    }
    let scale = scale as usize;
    let padded = if digits.len() <= scale {
        format!("{}{digits}", "0".repeat(scale - digits.len() + 1))
    } else {
        digits.to_string()
    };
    let (int, frac) = padded.split_at(padded.len() - scale);
    format!("{sign}{int}.{frac}")
}

pub(crate) fn split(value: i64, unit: TimeUnit) -> (i64, u32, usize) {
    let (per_sec, digits) = match unit {
        TimeUnit::Second => (1, 0),
        TimeUnit::Millisecond => (1_000, 3),
        TimeUnit::Microsecond => (1_000_000, 6),
        TimeUnit::Nanosecond => (1_000_000_000, 9),
    };
    let secs = value.div_euclid(per_sec);
    let nanos = (value.rem_euclid(per_sec) * (1_000_000_000 / per_sec)) as u32;
    (secs, nanos, digits)
}

fn fraction(nanos: u32, digits: usize) -> String {
    if digits == 0 {
        String::new()
    } else {
        let full = format!("{nanos:09}");
        format!(".{}", &full[..digits])
    }
}

fn time_of_day(value: i64, unit: TimeUnit) -> String {
    let (secs, nanos, digits) = split(value, unit);
    match NaiveTime::from_num_seconds_from_midnight_opt(secs as u32, 0) {
        Some(t) if (0..86_400).contains(&secs) => {
            format!("{}{}", t.format("%H:%M:%S"), fraction(nanos, digits))
        }
        _ => value.to_string(),
    }
}

/// ISO 8601. No zone: local wall time without suffix. UTC: `Z`. Other
/// zones: the wall time there with its offset, e.g. `+06:00`.
fn timestamp(value: i64, unit: TimeUnit, tz: Option<&str>) -> String {
    let (secs, nanos, digits) = split(value, unit);
    let Some(utc) = DateTime::<Utc>::from_timestamp(secs, nanos) else {
        return value.to_string();
    };
    let frac = fraction(nanos, digits);
    match tz {
        None => format!("{}{frac}", utc.format("%Y-%m-%dT%H:%M:%S")),
        Some(z) if is_utc(z) => format!("{}{frac}Z", utc.format("%Y-%m-%dT%H:%M:%S")),
        Some(z) => match z.parse::<Tz>() {
            Ok(zone) => {
                let local = zone.from_utc_datetime(&utc.naive_utc());
                format!(
                    "{}{frac}{}",
                    local.format("%Y-%m-%dT%H:%M:%S"),
                    local.format("%:z")
                )
            }
            Err(_) => format!("{}{frac}Z", utc.format("%Y-%m-%dT%H:%M:%S")),
        },
    }
}

pub(crate) fn is_utc(tz: &str) -> bool {
    matches!(
        tz.to_ascii_uppercase().as_str(),
        "UTC" | "Z" | "+00:00" | "+0000" | "+00" | "ETC/UTC" | "GMT" | "ETC/GMT"
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use arrow::array::*;
    use arrow::buffer::{NullBuffer, OffsetBuffer};
    use arrow::datatypes::i256;

    use super::*;

    fn show(array: &dyn Array, row: usize) -> Option<String> {
        format_cell(array, row, &FormatOptions::default())
    }

    #[test]
    fn nulls_are_none() {
        let a = Int32Array::from(vec![Some(1), None]);
        assert_eq!(show(&a, 0).as_deref(), Some("1"));
        assert_eq!(show(&a, 1), None);
        assert_eq!(show(&NullArray::new(1), 0), None);
    }

    #[test]
    fn integers_and_bool() {
        assert_eq!(
            show(&Int64Array::from(vec![i64::MIN]), 0).unwrap(),
            "-9223372036854775808"
        );
        assert_eq!(
            show(&UInt64Array::from(vec![u64::MAX]), 0).unwrap(),
            "18446744073709551615"
        );
        assert_eq!(show(&Int8Array::from(vec![-5]), 0).unwrap(), "-5");
        let b = BooleanArray::from(vec![true, false]);
        assert_eq!(show(&b, 0).unwrap(), "true");
        assert_eq!(show(&b, 1).unwrap(), "false");
    }

    #[test]
    fn floats() {
        let a = Float64Array::from(vec![
            1.5,
            -0.0,
            0.1,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e20,
            1.25e-9,
            123456.789,
        ]);
        let all: Vec<String> = (0..a.len()).map(|i| show(&a, i).unwrap()).collect();
        assert_eq!(
            all,
            [
                "1.5",
                "-0",
                "0.1",
                "NaN",
                "inf",
                "-inf",
                "1e20",
                "1.25e-9",
                "123456.789"
            ]
        );
        assert_eq!(
            show(&Float32Array::from(vec![0.1f32]), 0).unwrap(),
            "0.10000000149011612"
        );
    }

    #[test]
    fn decimals_are_exact() {
        let a = Decimal128Array::from(vec![123456, -5, 0, 100])
            .with_precision_and_scale(12, 2)
            .unwrap();
        let all: Vec<String> = (0..a.len()).map(|i| show(&a, i).unwrap()).collect();
        assert_eq!(all, ["1234.56", "-0.05", "0.00", "1.00"]);

        let big = Decimal128Array::from(vec![
            99_999_999_999_999_999_999_999_999_999_999_999_999i128,
            -1,
        ])
        .with_precision_and_scale(38, 10)
        .unwrap();
        assert_eq!(
            show(&big, 0).unwrap(),
            "9999999999999999999999999999.9999999999"
        );
        assert_eq!(show(&big, 1).unwrap(), "-0.0000000001");

        let d256 = Decimal256Array::from(vec![i256::from_i128(-123_450)])
            .with_precision_and_scale(50, 3)
            .unwrap();
        assert_eq!(show(&d256, 0).unwrap(), "-123.450");
        assert_eq!(decimal("42", -2), "4200");
        assert_eq!(decimal("0", 0), "0");
    }

    #[test]
    fn dates_and_times() {
        let d = Date32Array::from(vec![0, 19_723, -25_567]);
        assert_eq!(show(&d, 0).unwrap(), "1970-01-01");
        assert_eq!(show(&d, 1).unwrap(), "2024-01-01");
        assert_eq!(show(&d, 2).unwrap(), "1900-01-01");
        let d64 = Date64Array::from(vec![86_400_000]);
        assert_eq!(show(&d64, 0).unwrap(), "1970-01-02");

        let t = Time64MicrosecondArray::from(vec![3_723_000_042]);
        assert_eq!(show(&t, 0).unwrap(), "01:02:03.000042");
        let t = Time32SecondArray::from(vec![86_399]);
        assert_eq!(show(&t, 0).unwrap(), "23:59:59");
    }

    #[test]
    fn timestamps() {
        let ms = 1_704_067_200_123; // 2024-01-01T00:00:00.123Z
        let utc = TimestampMillisecondArray::from(vec![ms]).with_timezone("UTC");
        assert_eq!(show(&utc, 0).unwrap(), "2024-01-01T00:00:00.123Z");
        let naive = TimestampMillisecondArray::from(vec![ms]);
        assert_eq!(show(&naive, 0).unwrap(), "2024-01-01T00:00:00.123");
        let bishkek = TimestampMillisecondArray::from(vec![ms]).with_timezone("Asia/Bishkek");
        assert_eq!(show(&bishkek, 0).unwrap(), "2024-01-01T06:00:00.123+06:00");
        let offset = TimestampSecondArray::from(vec![0]).with_timezone("+03:00");
        assert_eq!(show(&offset, 0).unwrap(), "1970-01-01T03:00:00+03:00");
        let ns = TimestampNanosecondArray::from(vec![-1]).with_timezone("UTC");
        assert_eq!(show(&ns, 0).unwrap(), "1969-12-31T23:59:59.999999999Z");
        let us = TimestampMicrosecondArray::from(vec![1]).with_timezone("Etc/UTC");
        assert_eq!(show(&us, 0).unwrap(), "1970-01-01T00:00:00.000001Z");
    }

    #[test]
    fn strings() {
        let s = StringArray::from(vec!["Привет, мир", "", "a\"b"]);
        assert_eq!(show(&s, 0).unwrap(), "Привет, мир");
        assert_eq!(show(&s, 1).unwrap(), "");
        assert_eq!(show(&s, 2).unwrap(), "a\"b");
        let v = StringViewArray::from(vec!["view"]);
        assert_eq!(show(&v, 0).unwrap(), "view");
        let l = LargeStringArray::from(vec!["large"]);
        assert_eq!(show(&l, 0).unwrap(), "large");
    }

    #[test]
    fn binary() {
        let b = BinaryArray::from(vec![&b"\x00\x01\x02"[..], b"", b"x"]);
        assert_eq!(show(&b, 0).unwrap(), "3 байта");
        assert_eq!(show(&b, 1).unwrap(), "0 байт");
        assert_eq!(show(&b, 2).unwrap(), "1 байт");
        let en = FormatOptions {
            lang: Lang::En,
            ..FormatOptions::default()
        };
        assert_eq!(format_cell(&b, 0, &en).unwrap(), "3 bytes");
        assert_eq!(format_cell(&b, 2, &en).unwrap(), "1 byte");
        assert_eq!(
            format_cell(&b, 0, &FormatOptions::export()).unwrap(),
            "AAEC"
        );
        assert_eq!(base64(b"hello"), "aGVsbG8=");
        assert_eq!(byte_count(11, Lang::Ru), "11 байт");
        assert_eq!(byte_count(21, Lang::Ru), "21 байт");
        assert_eq!(byte_count(22, Lang::Ru), "22 байта");
        assert_eq!(byte_count(15, Lang::Ru), "15 байт");
        let fixed =
            FixedSizeBinaryArray::try_from_iter(vec![vec![1u8, 2, 3, 4]].into_iter()).unwrap();
        assert_eq!(show(&fixed, 0).unwrap(), "4 байта");
    }

    #[test]
    fn struct_as_json() {
        let fields = Fields::from(vec![
            Field::new("city", DataType::Utf8, true),
            Field::new("zip", DataType::Int32, true),
            Field::new("price", DataType::Decimal128(12, 2), true),
            Field::new("raw", DataType::Binary, true),
        ]);
        let st = StructArray::new(
            fields,
            vec![
                Arc::new(StringArray::from(vec![Some("Бишкек \"центр\""), None])),
                Arc::new(Int32Array::from(vec![Some(720000), Some(1)])),
                Arc::new(
                    Decimal128Array::from(vec![Some(1999), None])
                        .with_precision_and_scale(12, 2)
                        .unwrap(),
                ),
                Arc::new(BinaryArray::from(vec![Some(&b"ab"[..]), None])),
            ],
            Some(NullBuffer::from(vec![true, false])),
        );
        assert_eq!(
            show(&st, 0).unwrap(),
            r#"{"city":"Бишкек \"центр\"","zip":720000,"price":19.99,"raw":"2 байта"}"#
        );
        assert_eq!(show(&st, 1), None);
        assert_eq!(
            format_cell(&st, 0, &FormatOptions::export()).unwrap(),
            r#"{"city":"Бишкек \"центр\"","zip":720000,"price":19.99,"raw":"YWI="}"#
        );
    }

    #[test]
    fn list_of_struct_as_json() {
        let fields = Fields::from(vec![
            Field::new("sku", DataType::Utf8, false),
            Field::new("qty", DataType::Int32, true),
        ]);
        let values = StructArray::new(
            fields.clone(),
            vec![
                Arc::new(StringArray::from(vec!["A", "B", "C"])),
                Arc::new(Int32Array::from(vec![Some(1), None, Some(3)])),
            ],
            None,
        );
        let list = ListArray::new(
            Arc::new(Field::new("item", DataType::Struct(fields), true)),
            OffsetBuffer::from_lengths([2, 0, 1]),
            Arc::new(values),
            Some(NullBuffer::from(vec![true, true, false])),
        );
        assert_eq!(
            show(&list, 0).unwrap(),
            r#"[{"sku":"A","qty":1},{"sku":"B","qty":null}]"#
        );
        assert_eq!(show(&list, 1).unwrap(), "[]");
        assert_eq!(show(&list, 2), None);

        let floats = ListArray::from_iter_primitive::<Float64Type, _, _>(vec![Some(vec![
            Some(1.0),
            None,
            Some(f64::NAN),
        ])]);
        assert_eq!(show(&floats, 0).unwrap(), r#"[1,null,"NaN"]"#);

        let dates = ListArray::new(
            Arc::new(Field::new("item", DataType::Date32, true)),
            OffsetBuffer::from_lengths([1]),
            Arc::new(Date32Array::from(vec![19_723])),
            None,
        );
        assert_eq!(show(&dates, 0).unwrap(), r#"["2024-01-01"]"#);
    }

    #[test]
    fn map_as_json() {
        let mut builder = MapBuilder::new(None, StringBuilder::new(), Int64Builder::new());
        builder.keys().append_value("цвет");
        builder.values().append_value(1);
        builder.keys().append_value("size");
        builder.values().append_null();
        builder.append(true).unwrap();
        builder.append(true).unwrap();
        builder.append(false).unwrap();
        let map = builder.finish();
        assert_eq!(show(&map, 0).unwrap(), r#"{"цвет":1,"size":null}"#);
        assert_eq!(show(&map, 1).unwrap(), "{}");
        assert_eq!(show(&map, 2), None);

        let mut builder = MapBuilder::new(None, Int32Builder::new(), StringBuilder::new());
        builder.keys().append_value(7);
        builder.values().append_value("x");
        builder.append(true).unwrap();
        assert_eq!(show(&builder.finish(), 0).unwrap(), r#"{"7":"x"}"#);
    }

    #[test]
    fn dictionary_and_fallback() {
        let dict: DictionaryArray<Int32Type> =
            vec![Some("a"), None, Some("b")].into_iter().collect();
        assert_eq!(show(&dict, 0).unwrap(), "a");
        assert_eq!(show(&dict, 1), None);
        assert_eq!(show(&dict, 2).unwrap(), "b");
        let dur = DurationSecondArray::from(vec![90]);
        assert!(!show(&dur, 0).unwrap().is_empty());
    }
}
