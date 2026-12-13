//! CSV and JSON text.
//!
//! CSV (RFC 4180 with `;`): UTF-8 with BOM, CRLF, a header line. A field is
//! quoted when it holds `;`, `"`, CR or LF; quotes inside are doubled. NULL
//! is an empty field. Numbers use a dot, dates and times are ISO 8601,
//! booleans `true`/`false`, binary base64, struct/list/map a JSON string.
//!
//! JSON: an array of objects, one object per line, UTF-8 without BOM.
//! NULL is `null`; integers (int64 included) and decimals are exact
//! numbers; floats are numbers, but NaN and ±Infinity (which JSON cannot
//! express) become `null`; booleans are `true`/`false`; dates and times are
//! ISO strings; binary is a base64 string; struct/list/map are a string
//! holding their JSON.

use arrow::array::{Array, AsArray, RecordBatch};
use arrow::datatypes::{DataType, Float16Type, Float32Type, Float64Type, SchemaRef};

use crate::format::{FormatOptions, write_cell};

pub const JSON_END: &[u8] = b"\n]\n";

/// UTF-8 BOM and the header line.
pub fn csv_header(schema: &SchemaRef) -> Vec<u8> {
    let mut out = String::from("\u{feff}");
    for (ix, field) in schema.fields().iter().enumerate() {
        if ix > 0 {
            out.push(';');
        }
        push_csv_field(field.name(), &mut out);
    }
    out.push_str("\r\n");
    out.into_bytes()
}

pub fn json_start() -> Vec<u8> {
    b"[".to_vec()
}

/// How a column is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Integers, decimals, booleans: the text is already a JSON literal.
    Literal,
    Float16,
    Float32,
    Float64,
    /// Strings: read directly, no copy.
    Utf8,
    /// Everything else: its text (dates, binary as base64, nested as JSON).
    Text,
}

fn kind(data_type: &DataType) -> Kind {
    use DataType::*;
    match data_type {
        Boolean | Int8 | Int16 | Int32 | Int64 | UInt8 | UInt16 | UInt32 | UInt64 => Kind::Literal,
        Decimal32(..) | Decimal64(..) | Decimal128(..) | Decimal256(..) => Kind::Literal,
        Float16 => Kind::Float16,
        Float32 => Kind::Float32,
        Float64 => Kind::Float64,
        Utf8 | LargeUtf8 | Utf8View => Kind::Utf8,
        _ => Kind::Text,
    }
}

pub struct Formatter {
    json: bool,
    kinds: Vec<Kind>,
    /// JSON: `"name":` for every column, the first preceded by `{`.
    keys: Vec<String>,
    options: FormatOptions,
}

impl Formatter {
    pub fn new(schema: &SchemaRef, json: bool) -> Self {
        let kinds = schema
            .fields()
            .iter()
            .map(|f| kind(f.data_type()))
            .collect();
        let keys = schema
            .fields()
            .iter()
            .enumerate()
            .map(|(ix, f)| {
                let mut key = String::from(if ix == 0 { "{" } else { "," });
                push_json_string(f.name(), &mut key);
                key.push(':');
                key
            })
            .collect();
        Self {
            json,
            kinds,
            keys,
            options: FormatOptions::export(),
        }
    }

    /// The rows of `batch`: CSV lines, or JSON objects each preceded by ",\n".
    pub fn chunk(&self, batch: &RecordBatch) -> Vec<u8> {
        let mut out = String::with_capacity(batch.get_array_memory_size().clamp(1 << 12, 1 << 24));
        let mut cell = String::new();
        let columns = batch.columns();
        for row in 0..batch.num_rows() {
            if self.json {
                out.push_str(",\n");
                if columns.is_empty() {
                    out.push('{');
                }
            }
            for (ix, column) in columns.iter().enumerate() {
                let column = column.as_ref();
                if self.json {
                    out.push_str(&self.keys[ix]);
                    self.json_value(column, self.kinds[ix], row, &mut cell, &mut out);
                } else {
                    if ix > 0 {
                        out.push(';');
                    }
                    self.csv_value(column, self.kinds[ix], row, &mut cell, &mut out);
                }
            }
            out.push_str(if self.json { "}" } else { "\r\n" });
        }
        // Growth by doubling can leave half the buffer unused while the
        // chunk waits for the writer.
        out.shrink_to_fit();
        out.into_bytes()
    }

    fn csv_value(
        &self,
        column: &dyn Array,
        kind: Kind,
        row: usize,
        cell: &mut String,
        out: &mut String,
    ) {
        if column.is_null(row) || matches!(column.data_type(), DataType::Null) {
            return;
        }
        match kind {
            Kind::Literal => write_cell(column, row, &self.options, out),
            Kind::Float16 | Kind::Float32 | Kind::Float64 => {
                push_float(float_value(column, row), out);
            }
            Kind::Utf8 => push_csv_field(utf8_value(column, row), out),
            Kind::Text => {
                cell.clear();
                write_cell(column, row, &self.options, cell);
                push_csv_field(cell, out);
            }
        }
    }

    fn json_value(
        &self,
        column: &dyn Array,
        kind: Kind,
        row: usize,
        cell: &mut String,
        out: &mut String,
    ) {
        if column.is_null(row) || matches!(column.data_type(), DataType::Null) {
            out.push_str("null");
            return;
        }
        match kind {
            Kind::Literal => write_cell(column, row, &self.options, out),
            Kind::Float16 | Kind::Float32 | Kind::Float64 => {
                let value = float_value(column, row);
                if value.is_finite() {
                    push_float(value, out);
                } else {
                    out.push_str("null");
                }
            }
            Kind::Utf8 => push_json_string(utf8_value(column, row), out),
            Kind::Text => {
                cell.clear();
                write_cell(column, row, &self.options, cell);
                push_json_string(cell, out);
            }
        }
    }
}

/// A float with its own precision: `0.1f32` is written as `0.1`.
#[derive(Clone, Copy)]
pub(crate) enum Float {
    F32(f32),
    F64(f64),
}

impl Float {
    pub(crate) fn is_finite(self) -> bool {
        match self {
            Float::F32(v) => v.is_finite(),
            Float::F64(v) => v.is_finite(),
        }
    }

    /// As f64, keeping the shortest decimal form of an f32.
    pub(crate) fn to_f64(self) -> f64 {
        match self {
            Float::F32(v) => v.to_string().parse().unwrap_or(v as f64),
            Float::F64(v) => v,
        }
    }
}

pub(crate) fn float_at(column: &dyn Array, row: usize) -> Option<Float> {
    match column.data_type() {
        DataType::Float16 => Some(Float::F32(
            column.as_primitive::<Float16Type>().value(row).to_f32(),
        )),
        DataType::Float32 => Some(Float::F32(column.as_primitive::<Float32Type>().value(row))),
        DataType::Float64 => Some(Float::F64(column.as_primitive::<Float64Type>().value(row))),
        _ => None,
    }
}

fn float_value(column: &dyn Array, row: usize) -> Float {
    float_at(column, row).expect("float column")
}

/// Shortest text that reads back as the same number; scientific notation
/// outside 1e-6..1e16. NaN and infinities as "NaN", "inf", "-inf".
pub(crate) fn push_float(value: Float, out: &mut String) {
    use std::fmt::Write as _;
    if !value.is_finite() {
        let v = value.to_f64();
        out.push_str(if v.is_nan() {
            "NaN"
        } else if v > 0.0 {
            "inf"
        } else {
            "-inf"
        });
        return;
    }
    let abs = value.to_f64().abs();
    let scientific = abs != 0.0 && !(1e-6..1e16).contains(&abs);
    let _ = match (value, scientific) {
        (Float::F32(v), false) => write!(out, "{v}"),
        (Float::F32(v), true) => write!(out, "{v:e}"),
        (Float::F64(v), false) => write!(out, "{v}"),
        (Float::F64(v), true) => write!(out, "{v:e}"),
    };
}

fn utf8_value(column: &dyn Array, row: usize) -> &str {
    match column.data_type() {
        DataType::Utf8 => column.as_string::<i32>().value(row),
        DataType::LargeUtf8 => column.as_string::<i64>().value(row),
        _ => column.as_string_view().value(row),
    }
}

/// Appends a CSV field, quoted when it holds `;`, `"`, CR or LF.
pub fn push_csv_field(text: &str, out: &mut String) {
    if !text
        .bytes()
        .any(|b| matches!(b, b';' | b'"' | b'\r' | b'\n'))
    {
        out.push_str(text);
        return;
    }
    out.push('"');
    for part in text.split_inclusive('"') {
        out.push_str(part);
        if part.ends_with('"') {
            out.push('"');
        }
    }
    out.push('"');
}

/// Appends `text` as a JSON string literal (non-ASCII kept as UTF-8).
pub fn push_json_string(text: &str, out: &mut String) {
    use std::fmt::Write as _;
    out.push('"');
    let mut start = 0;
    for (ix, byte) in text.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x08 => "\\b",
            0x0c => "\\f",
            0x00..=0x1f => "",
            _ => continue,
        };
        out.push_str(&text[start..ix]);
        if escape.is_empty() {
            let _ = write!(out, "\\u{byte:04x}");
        } else {
            out.push_str(escape);
        }
        start = ix + 1;
    }
    out.push_str(&text[start..]);
    out.push('"');
}
