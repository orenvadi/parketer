//! Small Parquet files for unit tests.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Decimal128Array, Int64Array, StringArray, TimestampMillisecondArray};
use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::{EnabledStatistics, WriterProperties};

pub const COLUMNS: usize = 4;

pub struct Options {
    pub page_index: bool,
    pub rows_per_group: usize,
    pub rows_per_page: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            page_index: true,
            rows_per_group: 250,
            rows_per_page: 50,
        }
    }
}

/// Rows `0..rows`: `id` = row number, `name` = "row {id}" (NULL every 7th),
/// `amount` decimal(12,2) = id * 1.01, `ts` = epoch + id seconds (UTC).
pub fn batch(start: i64, rows: usize) -> RecordBatch {
    let ids: Vec<i64> = (start..start + rows as i64).collect();
    let names: StringArray = ids
        .iter()
        .map(|id| (id % 7 != 0).then(|| format!("row {id}")))
        .collect();
    let amounts = Decimal128Array::from_iter_values(ids.iter().map(|id| *id as i128 * 101))
        .with_precision_and_scale(12, 2)
        .unwrap();
    let ts = TimestampMillisecondArray::from_iter_values(ids.iter().map(|id| id * 1000))
        .with_timezone("UTC");
    RecordBatch::try_from_iter_with_nullable([
        ("id", Arc::new(Int64Array::from(ids)) as ArrayRef, false),
        ("name", Arc::new(names) as ArrayRef, true),
        ("amount", Arc::new(amounts) as ArrayRef, true),
        ("ts", Arc::new(ts) as ArrayRef, true),
    ])
    .unwrap()
}

pub fn write_file(dir: &Path, name: &str, rows: usize, options: Options) -> PathBuf {
    let path = dir.join(name);
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_max_row_group_row_count(Some(options.rows_per_group))
        .set_data_page_row_count_limit(options.rows_per_page)
        .set_write_batch_size(options.rows_per_page)
        .set_statistics_enabled(if options.page_index {
            EnabledStatistics::Page
        } else {
            EnabledStatistics::Chunk
        })
        .set_offset_index_disabled(!options.page_index)
        .build();
    let schema = batch(0, 0).schema();
    let mut writer =
        ArrowWriter::try_new(File::create(&path).unwrap(), schema, Some(props)).unwrap();
    let mut written = 0;
    while written < rows {
        let n = (rows - written).min(97);
        writer.write(&batch(written as i64, n)).unwrap();
        written += n;
    }
    writer.close().unwrap();
    path
}
