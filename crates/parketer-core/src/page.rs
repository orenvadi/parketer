//! Reading one page (at most [`MAX_PAGE_ROWS`] rows) of a file.

use std::sync::Arc;

use arrow::array::{Array, ArrayRef, RecordBatch};
use arrow::compute::{cast, concat_batches};
use arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use parquet::arrow::arrow_reader::{ParquetRecordBatchReaderBuilder, RowSelection, RowSelector};

use crate::error::ParketerError;
use crate::file::ParquetFile;
use crate::format::{FormatOptions, format_cell, row_json};
use crate::uuid;

/// Largest page the UI shows at once.
pub const MAX_PAGE_ROWS: usize = 1000;

/// Rows of the file: a slice `offset .. offset + num_rows()`, or (for a
/// filter result) the rows listed in `row_numbers`.
#[derive(Clone, Debug)]
pub struct Page {
    /// Row number (0-based, in the whole file) of the first row; for a filter
    /// result, the position of the first row within the result.
    pub offset: u64,
    pub batch: RecordBatch,
    /// Row numbers in the file (0-based) when the rows are not contiguous.
    pub row_numbers: Option<Arc<[u64]>>,
}

impl Page {
    /// Row number in the file (0-based) of row `row` of the page.
    pub fn row_number(&self, row: usize) -> u64 {
        match &self.row_numbers {
            Some(numbers) => numbers[row],
            None => self.offset + row as u64,
        }
    }

    pub(crate) fn empty(offset: u64, schema: &SchemaRef) -> Self {
        Self {
            offset,
            batch: RecordBatch::new_empty(display_schema(schema)),
            row_numbers: None,
        }
    }

    pub fn num_rows(&self) -> usize {
        self.batch.num_rows()
    }

    pub fn num_columns(&self) -> usize {
        self.batch.num_columns()
    }

    /// Display text of a cell; `None` is NULL (the UI shows it as "пусто").
    pub fn cell(&self, row: usize, col: usize, options: &FormatOptions) -> Option<String> {
        format_cell(self.batch.column(col).as_ref(), row, options)
    }

    /// The whole row as a one-line JSON object `{"column": value, ...}`.
    pub fn row_json(&self, row: usize, options: &FormatOptions) -> String {
        row_json(&self.batch, row, options)
    }
}

impl ParquetFile {
    /// Number of pages of `page_size` rows; at least 1 (an empty file has one empty page).
    pub fn page_count(&self, page_size: usize) -> u64 {
        let size = page_size.clamp(1, MAX_PAGE_ROWS) as u64;
        self.num_rows().div_ceil(size).max(1)
    }

    /// Reads page number `page` (0-based) of `page_size` rows.
    pub fn read_page_number(&self, page: u64, page_size: usize) -> Result<Page, ParketerError> {
        let size = page_size.clamp(1, MAX_PAGE_ROWS);
        self.read_page(page.saturating_mul(size as u64), size)
    }

    /// Reads rows `offset .. offset + limit` (limit is capped at
    /// [`MAX_PAGE_ROWS`] and at the end of the file).
    ///
    /// Only the row groups that hold these rows are read, and within them a
    /// [`RowSelection`] skips other rows; with an offset index whole pages
    /// are skipped without being read or decoded.
    pub fn read_page(&self, offset: u64, limit: usize) -> Result<Page, ParketerError> {
        let end = offset
            .saturating_add(limit.min(MAX_PAGE_ROWS) as u64)
            .min(self.num_rows());
        if offset >= end {
            return Ok(Page::empty(offset, self.schema()));
        }

        let groups = &self.info().row_groups;
        // First group whose end is past `offset`, then all groups up to `end`.
        let first = groups.partition_point(|g| g.end_row() <= offset);
        let last = groups.partition_point(|g| g.first_row < end);
        let selected: Vec<usize> = (first..last).collect();
        let base = groups[first].first_row;
        let total: u64 = groups[first..last].iter().map(|g| g.num_rows).sum();

        let skip_before = (offset - base) as usize;
        let take = (end - offset) as usize;
        let skip_after = total as usize - skip_before - take;
        let mut selectors = Vec::with_capacity(3);
        if skip_before > 0 {
            selectors.push(RowSelector::skip(skip_before));
        }
        selectors.push(RowSelector::select(take));
        if skip_after > 0 {
            selectors.push(RowSelector::skip(skip_after));
        }

        let batch = self.read_rows(selected, RowSelection::from(selectors), take)?;
        Ok(Page {
            offset,
            batch,
            row_numbers: None,
        })
    }

    /// Reads the `selection` of rows (relative to the listed row groups),
    /// all columns, dictionaries decoded.
    pub(crate) fn read_rows(
        &self,
        row_groups: Vec<usize>,
        selection: RowSelection,
        rows: usize,
    ) -> Result<RecordBatch, ParketerError> {
        let path = &self.info().path;
        if row_groups.is_empty() || rows == 0 {
            return Ok(RecordBatch::new_empty(display_schema(self.schema())));
        }
        // Cloned handles share the seek position: one read at a time.
        let _guard = self
            .read_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let file = self
            .file
            .try_clone()
            .map_err(|e| ParketerError::from_io(&e).with_path(path))?;
        let reader =
            ParquetRecordBatchReaderBuilder::new_with_metadata(file, self.metadata.clone())
                .with_row_groups(row_groups)
                .with_row_selection(selection)
                .with_batch_size(rows)
                .build()
                .map_err(|e| ParketerError::from_parquet(e).with_path(path))?;

        let mut batches = Vec::new();
        for batch in reader {
            batches.push(batch.map_err(|e| ParketerError::from_arrow(e).with_path(path))?);
        }
        let batch = match batches.len() {
            1 => batches.pop().expect("one batch"),
            _ => concat_batches(self.schema(), &batches)
                .map_err(|e| ParketerError::from_arrow(e).with_path(path))?,
        };
        undictionary(batch).map_err(|e| ParketerError::from_arrow(e).with_path(path))
    }
}

/// Schema with top-level dictionary columns replaced by their value type
/// and UUID columns by text.
fn display_schema(schema: &SchemaRef) -> SchemaRef {
    if !schema
        .fields()
        .iter()
        .any(|f| matches!(f.data_type(), DataType::Dictionary(..)) || uuid::is_uuid(f))
    {
        return schema.clone();
    }
    let fields: Vec<Field> = schema
        .fields()
        .iter()
        .map(|f| match f.data_type() {
            DataType::Dictionary(_, value) => f.as_ref().clone().with_data_type(*value.clone()),
            _ if uuid::is_uuid(f) => Field::new(f.name(), DataType::Utf8, f.is_nullable()),
            _ => f.as_ref().clone(),
        })
        .collect();
    Arc::new(Schema::new_with_metadata(fields, schema.metadata().clone()))
}

/// Decodes top-level dictionary columns and turns UUID columns into text,
/// so that formatting and export read values directly.
pub(crate) fn undictionary(batch: RecordBatch) -> Result<RecordBatch, arrow::error::ArrowError> {
    let schema = display_schema(batch.schema_ref());
    if Arc::ptr_eq(&schema, batch.schema_ref()) {
        return Ok(batch);
    }
    let columns = batch
        .columns()
        .iter()
        .zip(batch.schema_ref().fields())
        .zip(schema.fields())
        .map(|((col, from), field)| -> Result<ArrayRef, _> {
            if col.data_type() == field.data_type() {
                Ok(col.clone())
            } else if uuid::is_uuid(from) {
                Ok(Arc::new(uuid::to_text_array(col.as_ref())))
            } else {
                cast(col.as_ref(), field.data_type())
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    RecordBatch::try_new(schema, columns)
}

#[cfg(test)]
mod tests {
    use arrow::array::{AsArray, DictionaryArray};
    use arrow::datatypes::{Int32Type, Int64Type};

    use super::*;
    use crate::testutil::{self, Options};

    fn ids(page: &Page) -> Vec<i64> {
        page.batch
            .column(0)
            .as_primitive::<Int64Type>()
            .values()
            .to_vec()
    }

    fn check_boundaries(options: Options) {
        let dir = tempfile::tempdir().unwrap();
        // 2_150 rows, row groups of 250 rows, pages of 50 rows.
        let path = testutil::write_file(dir.path(), "p.parquet", 2_150, options);
        let file = ParquetFile::open(&path).unwrap();
        assert_eq!(file.page_count(1000), 3);

        // First page: spans row groups 0..4.
        let page = file.read_page_number(0, 1000).unwrap();
        assert_eq!(page.offset, 0);
        assert_eq!(ids(&page), (0..1000).collect::<Vec<_>>());

        // Middle page.
        let page = file.read_page_number(1, 1000).unwrap();
        assert_eq!(ids(&page), (1000..2000).collect::<Vec<_>>());

        // Last, partial page.
        let page = file.read_page_number(2, 1000).unwrap();
        assert_eq!(page.offset, 2000);
        assert_eq!(ids(&page), (2000..2150).collect::<Vec<_>>());

        // Across one row-group boundary (rows 240..260), inside pages.
        let page = file.read_page(240, 20).unwrap();
        assert_eq!(ids(&page), (240..260).collect::<Vec<_>>());

        // Exactly one row group, aligned on both ends.
        let page = file.read_page(500, 250).unwrap();
        assert_eq!(ids(&page), (500..750).collect::<Vec<_>>());

        // Last row only; past the end is empty.
        assert_eq!(ids(&file.read_page(2149, 1000).unwrap()), vec![2149]);
        let page = file.read_page(2150, 1000).unwrap();
        assert_eq!(page.num_rows(), 0);
        assert_eq!(page.num_columns(), testutil::COLUMNS);
        assert_eq!(file.read_page_number(99, 1000).unwrap().num_rows(), 0);

        // The limit is capped at MAX_PAGE_ROWS.
        assert_eq!(file.read_page(0, 5000).unwrap().num_rows(), MAX_PAGE_ROWS);

        // Values of other columns follow the rows.
        let opts = FormatOptions::default();
        let page = file.read_page(1007, 3).unwrap();
        assert_eq!(page.cell(0, 1, &opts).as_deref(), Some("row 1007"));
        assert_eq!(page.cell(1, 1, &opts), None); // 1008 % 7 == 0 -> NULL
        assert_eq!(page.cell(0, 2, &opts).as_deref(), Some("1017.07"));
        assert_eq!(
            page.cell(0, 3, &opts).as_deref(),
            Some("1970-01-01T00:16:47.000Z")
        );
    }

    #[test]
    fn page_boundaries_with_page_index() {
        check_boundaries(Options::default());
    }

    #[test]
    fn page_boundaries_without_page_index() {
        check_boundaries(Options {
            page_index: false,
            ..Options::default()
        });
    }

    #[test]
    fn page_boundaries_single_row_group() {
        check_boundaries(Options {
            rows_per_group: 1_000_000,
            ..Options::default()
        });
    }

    #[test]
    fn row_as_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "j.parquet", 10, Options::default());
        let file = ParquetFile::open(&path).unwrap();
        let page = file.read_page(0, 10).unwrap();
        let opts = FormatOptions::default();
        assert_eq!(
            page.row_json(0, &opts),
            r#"{"id":0,"name":null,"amount":0.00,"ts":"1970-01-01T00:00:00.000Z"}"#
        );
        assert_eq!(
            page.row_json(3, &opts),
            r#"{"id":3,"name":"row 3","amount":3.03,"ts":"1970-01-01T00:00:03.000Z"}"#
        );
    }

    #[test]
    fn concurrent_reads_are_safe() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "c.parquet", 3_000, Options::default());
        let file = std::sync::Arc::new(ParquetFile::open(&path).unwrap());
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let file = file.clone();
                std::thread::spawn(move || {
                    for i in 0..20u64 {
                        let offset = (t * 37 + i * 101) % 2_900;
                        let page = file.read_page(offset, 50).unwrap();
                        assert_eq!(ids(&page)[0], offset as i64);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn small_file_is_one_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "s.parquet", 37, Options::default());
        let file = ParquetFile::open(&path).unwrap();
        assert_eq!(file.page_count(1000), 1);
        assert_eq!(
            ids(&file.read_page_number(0, 1000).unwrap()),
            (0..37).collect::<Vec<_>>()
        );
    }

    #[test]
    fn empty_file_has_one_empty_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "e.parquet", 0, Options::default());
        let file = ParquetFile::open(&path).unwrap();
        assert_eq!(file.num_rows(), 0);
        assert_eq!(file.page_count(1000), 1);
        let page = file.read_page_number(0, 1000).unwrap();
        assert_eq!(page.num_rows(), 0);
        assert_eq!(page.num_columns(), testutil::COLUMNS);
    }

    #[test]
    fn dictionaries_are_decoded() {
        let dict: DictionaryArray<Int32Type> = vec!["a", "b", "a"].into_iter().collect();
        let batch = RecordBatch::try_from_iter([("d", Arc::new(dict) as ArrayRef)]).unwrap();
        let plain = undictionary(batch).unwrap();
        assert_eq!(plain.schema().field(0).data_type(), &DataType::Utf8);
        assert_eq!(plain.column(0).as_string::<i32>().value(2), "a");
    }
}
