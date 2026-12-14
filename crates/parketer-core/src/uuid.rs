//! UUID columns: Parquet `FIXED_LEN_BYTE_ARRAY(16)` with the UUID logical
//! type. The reader marks their fields with the `arrow.uuid` extension; they
//! are shown, searched and exported as canonical text
//! `123e4567-e89b-12d3-a456-426614174000`.

use std::fmt::Write as _;

use arrow::array::{Array, AsArray, StringArray};
use arrow::datatypes::{DataType, Field};

/// Name of Arrow's canonical UUID extension type.
const EXTENSION_NAME: &str = "arrow.uuid";

/// Whether the field holds UUIDs.
pub fn is_uuid(field: &Field) -> bool {
    matches!(field.data_type(), DataType::FixedSizeBinary(16))
        && field.extension_type_name() == Some(EXTENSION_NAME)
}

/// Canonical lowercase text of 16 bytes.
pub fn to_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(36);
    for (ix, b) in bytes.iter().enumerate() {
        if matches!(ix, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// A fixed-size binary column of UUIDs as a text column (nulls kept).
pub(crate) fn to_text_array(array: &dyn Array) -> StringArray {
    let a = array.as_fixed_size_binary();
    (0..a.len())
        .map(|i| a.is_valid(i).then(|| to_text(a.value(i))))
        .collect()
}

/// Canonical form of typed text: any case, with or without dashes, braces
/// or a `urn:uuid:` prefix. `None` if it is not a UUID.
pub fn normalize(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t
        .strip_prefix("urn:uuid:")
        .or_else(|| t.strip_prefix("URN:UUID:"))
        .unwrap_or(t);
    let t = t
        .strip_prefix('{')
        .and_then(|t| t.strip_suffix('}'))
        .unwrap_or(t);
    let hex: String = t.chars().filter(|&c| c != '-').collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let dashes_ok = t.len() == 32
        || (t.len() == 36 && [8, 13, 18, 23].iter().all(|&i| t.as_bytes()[i] == b'-'));
    if !dashes_ok {
        return None;
    }
    let bytes: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex digits"))
        .collect();
    Some(to_text(&bytes))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use arrow::array::FixedSizeBinaryArray;
    use arrow::datatypes::Schema;
    use parquet::arrow::ArrowWriter;
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

    use super::*;

    const BYTES: [u8; 16] = [
        0x12, 0x3e, 0x45, 0x67, 0xe8, 0x9b, 0x12, 0xd3, 0xa4, 0x56, 0x42, 0x66, 0x14, 0x17, 0x40,
        0x00,
    ];
    const TEXT: &str = "123e4567-e89b-12d3-a456-426614174000";

    #[test]
    fn formats_canonical_text() {
        assert_eq!(to_text(&BYTES), TEXT);
    }

    #[test]
    fn normalizes_typed_text() {
        for t in [
            TEXT,
            " 123E4567-E89B-12D3-A456-426614174000 ",
            "123e4567e89b12d3a456426614174000",
            "{123e4567-e89b-12d3-a456-426614174000}",
            "urn:uuid:123e4567-e89b-12d3-a456-426614174000",
        ] {
            assert_eq!(normalize(t).as_deref(), Some(TEXT), "{t}");
        }
        for t in [
            "",
            "123e4567",
            "123e4567-e89b-12d3-a456-42661417400g",
            "1-23e4567e89b12d3a456426614174000",
        ] {
            assert_eq!(normalize(t), None, "{t}");
        }
    }

    #[test]
    fn parquet_uuid_columns_are_detected() {
        let field = Field::new("id", DataType::FixedSizeBinary(16), true).with_metadata([(
            "ARROW:extension:name".to_string(),
            EXTENSION_NAME.to_string(),
        )]);
        let schema = Arc::new(Schema::new(vec![
            field,
            Field::new("raw", DataType::FixedSizeBinary(16), true),
        ]));
        let col = Arc::new(
            FixedSizeBinaryArray::try_from_sparse_iter_with_size(
                [Some(BYTES), None].into_iter(),
                16,
            )
            .unwrap(),
        );
        let batch =
            arrow::array::RecordBatch::try_new(schema.clone(), vec![col.clone(), col]).unwrap();
        let file = tempfile::tempfile().unwrap();
        let mut w = ArrowWriter::try_new(file.try_clone().unwrap(), schema, None).unwrap();
        w.write(&batch).unwrap();
        w.close().unwrap();

        let reader = ParquetRecordBatchReaderBuilder::try_new(file).unwrap();
        let schema = reader.schema().clone();
        assert!(is_uuid(schema.field(0)));
        assert!(!is_uuid(schema.field(1)));
        let batch = reader.build().unwrap().next().unwrap().unwrap();
        let text = to_text_array(batch.column(0).as_ref());
        assert_eq!(text.value(0), TEXT);
        assert!(text.is_null(1));

        // Shown as text.
        let shown = crate::page::undictionary(batch.clone()).unwrap();
        assert_eq!(shown.schema().field(0).data_type(), &DataType::Utf8);
        assert_eq!(
            crate::format_cell(shown.column(0).as_ref(), 0, &Default::default()).as_deref(),
            Some(TEXT)
        );

        // Filtered as text: "=" takes any spelling of a UUID, "contains" a part.
        use crate::filter::{Condition, Filter, Op};
        let rows = |op, value: &str| {
            let filter = Filter::new(&schema, vec![Condition::new(0, op, value)]);
            filter.map(|f| f.evaluate(&batch).unwrap().iter().collect::<Vec<_>>())
        };
        assert_eq!(
            rows(Op::Eq, "123E4567E89B12D3A456426614174000"),
            Ok(vec![true, false])
        );
        assert_eq!(rows(Op::Contains, "A456"), Ok(vec![true, false]));
        assert!(rows(Op::Eq, "a456").is_err());
    }
}
