//! Footer details for the "About file" window: per-column chunks summed over
//! row groups (sizes, codecs, encodings, nulls, min/max) and the key-value
//! metadata. Built from the footer already in memory: no extra reads.

use arrow::array::{Array, ArrayRef};
use arrow::compute::{SortOptions, sort_to_indices};
use arrow::datatypes::DataType;
use parquet::arrow::arrow_reader::statistics::StatisticsConverter;

use crate::file::{ParquetFile, codec_name};
use crate::format::{FormatOptions, format_cell};

/// One leaf (physical) column, summed over all row groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnDetails {
    /// Dotted path, e.g. `items.list.element.sku`.
    pub path: String,
    /// Parquet physical type: `INT64`, `BYTE_ARRAY`, ...
    pub physical_type: String,
    /// Distinct codecs of its chunks, e.g. `["ZSTD"]`.
    pub compression: Vec<&'static str>,
    /// Distinct encodings of its chunks, e.g. `["PLAIN", "RLE_DICTIONARY"]`.
    pub encodings: Vec<String>,
    pub compressed_bytes: u64,
    pub uncompressed_bytes: u64,
    /// `None` when some row group has no null count.
    pub null_count: Option<u64>,
    /// Smallest and largest value from the statistics, as display text.
    /// Only for flat, non-binary columns whose every row group has them.
    pub min: Option<String>,
    pub max: Option<String>,
}

/// What [`ParquetFile::details`] returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDetails {
    pub columns: Vec<ColumnDetails>,
    /// Key-value metadata in file order; a key may have no value.
    pub key_value: Vec<(String, Option<String>)>,
}

impl ParquetFile {
    /// Column chunks and key-value metadata from the footer.
    pub fn details(&self, options: &FormatOptions) -> FileDetails {
        let meta = self.parquet_metadata();
        let file_meta = meta.file_metadata();
        let descr = file_meta.schema_descr();
        let groups = meta.row_groups();
        let arrow_schema = self.schema();

        let columns = (0..descr.num_columns())
            .map(|i| {
                let col = descr.column(i);
                let mut c = ColumnDetails {
                    path: col.path().string(),
                    physical_type: col.physical_type().to_string(),
                    compression: Vec::new(),
                    encodings: Vec::new(),
                    compressed_bytes: 0,
                    uncompressed_bytes: 0,
                    null_count: Some(0),
                    min: None,
                    max: None,
                };
                for rg in groups {
                    let chunk = rg.column(i);
                    let codec = codec_name(chunk.compression());
                    if !c.compression.contains(&codec) {
                        c.compression.push(codec);
                    }
                    for e in chunk.encodings() {
                        let e = e.to_string();
                        if !c.encodings.contains(&e) {
                            c.encodings.push(e);
                        }
                    }
                    c.compressed_bytes += chunk.compressed_size().max(0) as u64;
                    c.uncompressed_bytes += chunk.uncompressed_size().max(0) as u64;
                    let nulls = chunk.statistics().and_then(|s| s.null_count_opt());
                    c.null_count = c.null_count.zip(nulls).map(|(a, b)| a + b);
                }
                if groups.is_empty() {
                    c.null_count = None;
                }
                // Flat top-level column: the converter maps it to its Arrow type.
                if col.path().parts().len() == 1 {
                    let name = &col.path().parts()[0];
                    if let Ok(conv) = StatisticsConverter::try_new(name, arrow_schema, descr) {
                        let mins = conv.row_group_mins(groups.iter()).ok();
                        let maxes = conv.row_group_maxes(groups.iter()).ok();
                        c.min = mins.and_then(|a| extreme(&a, false, options));
                        c.max = maxes.and_then(|a| extreme(&a, true, options));
                    }
                }
                c
            })
            .collect();

        let key_value = file_meta
            .key_value_metadata()
            .map(|kv| {
                kv.iter()
                    .map(|e| (e.key.clone(), e.value.clone()))
                    .collect()
            })
            .unwrap_or_default();

        FileDetails { columns, key_value }
    }
}

/// The smallest (or largest) of the per-row-group values, as text. `None`
/// when any row group lacks it (the result would be a guess) or the type has
/// no useful order to show (binary).
fn extreme(values: &ArrayRef, largest: bool, options: &FormatOptions) -> Option<String> {
    if values.is_empty() || values.null_count() > 0 {
        return None;
    }
    if matches!(
        values.data_type(),
        DataType::Binary
            | DataType::LargeBinary
            | DataType::BinaryView
            | DataType::FixedSizeBinary(_)
            | DataType::Null
    ) {
        return None;
    }
    let order = SortOptions {
        descending: largest,
        nulls_first: false,
    };
    let index = sort_to_indices(values, Some(order), Some(1)).ok()?;
    format_cell(values.as_ref(), index.value(0) as usize, options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Options, write_file};

    #[test]
    fn columns_and_key_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), "a.parquet", 1000, Options::default());
        let file = ParquetFile::open(&path).unwrap();
        let d = file.details(&FormatOptions::default());

        let paths: Vec<_> = d.columns.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["id", "name", "amount", "ts"]);

        let id = &d.columns[0];
        assert_eq!(id.physical_type, "INT64");
        assert_eq!(id.compression, ["ZSTD"]);
        assert!(!id.encodings.is_empty());
        assert!(id.compressed_bytes > 0 && id.uncompressed_bytes > 0);
        assert_eq!(id.null_count, Some(0));
        assert_eq!(id.min.as_deref(), Some("0"));
        assert_eq!(id.max.as_deref(), Some("999"));

        // Every 7th name is NULL: 0, 7, ..., 994 → 143 rows.
        let name = &d.columns[1];
        assert_eq!(name.null_count, Some(143));
        assert_eq!(name.min.as_deref(), Some("row 1"));
        assert_eq!(name.max.as_deref(), Some("row 999"));

        assert_eq!(d.columns[2].min.as_deref(), Some("0.00"));
        assert_eq!(d.columns[2].max.as_deref(), Some("1008.99"));
        assert!(d.columns[3].min.is_some());

        // ArrowWriter stores the Arrow schema in the key-value metadata.
        assert!(
            d.key_value
                .iter()
                .any(|(k, v)| k == "ARROW:schema" && v.is_some())
        );
    }

    #[test]
    fn empty_file_has_no_stats() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), "e.parquet", 0, Options::default());
        let file = ParquetFile::open(&path).unwrap();
        let d = file.details(&FormatOptions::default());
        assert_eq!(d.columns.len(), 4);
        assert!(
            d.columns
                .iter()
                .all(|c| c.min.is_none() && c.null_count.is_none())
        );
    }
}
