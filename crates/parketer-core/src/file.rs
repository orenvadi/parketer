//! Opening a Parquet file from its footer.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use arrow::datatypes::SchemaRef;
use parquet::arrow::arrow_reader::{ArrowReaderMetadata, ArrowReaderOptions};
use parquet::basic::Compression;
use parquet::file::metadata::{PageIndexPolicy, ParquetMetaData};

use crate::error::{ErrorKind, ParketerError};
use crate::types::TypeNode;

const MAGIC: &[u8; 4] = b"PAR1";
const MAGIC_ENCRYPTED: &[u8; 4] = b"PARE";

/// One row group with its position in the file's row numbering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowGroupInfo {
    pub index: usize,
    /// Number of rows in all previous row groups.
    pub first_row: u64,
    pub num_rows: u64,
    pub compressed_bytes: u64,
    pub uncompressed_bytes: u64,
}

impl RowGroupInfo {
    pub fn end_row(&self) -> u64 {
        self.first_row + self.num_rows
    }
}

/// Whether column chunks carry a page-index structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexPresence {
    None,
    /// Only some column chunks have it.
    Partial,
    All,
}

impl IndexPresence {
    fn from_counts(present: usize, total: usize) -> Self {
        match present {
            0 => Self::None,
            n if n == total => Self::All,
            _ => Self::Partial,
        }
    }
}

/// Page index: column index (page min/max) and offset index (page locations,
/// lets reads skip whole pages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageIndexInfo {
    pub column_index: IndexPresence,
    pub offset_index: IndexPresence,
}

/// Everything known about a file after reading its footer.
#[derive(Clone, Debug)]
pub struct FileInfo {
    pub path: PathBuf,
    pub file_bytes: u64,
    pub num_rows: u64,
    pub row_groups: Vec<RowGroupInfo>,
    /// Distinct codecs used by the column chunks, e.g. `["ZSTD"]`.
    pub compression: Vec<&'static str>,
    pub page_index: PageIndexInfo,
    pub created_by: Option<String>,
    pub format_version: i32,
    /// Number of leaf (physical) columns.
    pub leaf_columns: usize,
    /// Top-level columns as a tree.
    pub schema: Vec<TypeNode>,
}

/// An open Parquet file. Reading pages goes through [`ParquetFile::read_page`].
///
/// `Send + Sync`: reads from several threads are serialised internally,
/// because they share one OS file handle (and its seek position).
pub struct ParquetFile {
    pub(crate) file: File,
    pub(crate) read_lock: std::sync::Mutex<()>,
    pub(crate) metadata: ArrowReaderMetadata,
    info: FileInfo,
}

impl ParquetFile {
    /// Opens the file reading only its footer and the offset index (if any).
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ParketerError> {
        let path = path.as_ref();
        Self::open_inner(path).map_err(|e| e.with_path(path))
    }

    fn open_inner(path: &Path) -> Result<Self, ParketerError> {
        let stat = std::fs::metadata(path).map_err(|e| ParketerError::from_io(&e))?;
        if stat.is_dir() {
            return Err(ParketerError::new(
                ErrorKind::IsDirectory,
                "path is a directory",
            ));
        }
        let mut file = File::open(path).map_err(|e| ParketerError::from_io(&e))?;
        let file_bytes = stat.len();
        check_magic(&mut file, file_bytes)?;

        // Column index (page min/max) is not needed for paging; the offset
        // index is what lets a read skip pages, so load only that one.
        let options = ArrowReaderOptions::new()
            .with_column_index_policy(PageIndexPolicy::Skip)
            .with_offset_index_policy(PageIndexPolicy::Optional);
        let metadata =
            ArrowReaderMetadata::load(&file, options).map_err(ParketerError::from_parquet)?;
        let info = describe(path, file_bytes, metadata.metadata(), metadata.schema());
        Ok(Self {
            file,
            read_lock: std::sync::Mutex::new(()),
            metadata,
            info,
        })
    }

    pub fn info(&self) -> &FileInfo {
        &self.info
    }

    pub fn num_rows(&self) -> u64 {
        self.info.num_rows
    }

    pub fn schema(&self) -> &SchemaRef {
        self.metadata.schema()
    }

    pub fn parquet_metadata(&self) -> &ParquetMetaData {
        self.metadata.metadata()
    }
}

/// Checks the 4-byte magic at both ends before handing the file to the
/// Parquet reader, which gives clearer errors for the common cases.
fn check_magic(file: &mut File, len: u64) -> Result<(), ParketerError> {
    let io = |e: std::io::Error| ParketerError::from_io(&e);
    let mut head = [0u8; 4];
    let head_len = read_up_to(file, &mut head).map_err(io)?;
    if head_len < 4 {
        return Err(ParketerError::new(
            ErrorKind::NotParquet,
            format!("file is only {len} bytes long"),
        ));
    }
    if &head == MAGIC_ENCRYPTED {
        return Err(ParketerError::new(
            ErrorKind::Encrypted,
            "header magic PARE: encrypted footer",
        ));
    }
    if &head != MAGIC {
        return Err(ParketerError::new(
            ErrorKind::NotParquet,
            format!("header magic is {head:02x?}, expected \"PAR1\""),
        ));
    }
    // Header (4) + footer length (4) + magic (4) is the minimum.
    if len < 12 {
        return Err(ParketerError::new(
            ErrorKind::Corrupted,
            format!("file is only {len} bytes long, no footer"),
        ));
    }
    let mut tail = [0u8; 4];
    file.seek(SeekFrom::End(-4)).map_err(io)?;
    file.read_exact(&mut tail).map_err(io)?;
    if &tail == MAGIC_ENCRYPTED {
        return Err(ParketerError::new(
            ErrorKind::Encrypted,
            "footer magic PARE: encrypted footer",
        ));
    }
    if &tail != MAGIC {
        return Err(ParketerError::new(
            ErrorKind::Corrupted,
            format!("footer magic is {tail:02x?}, expected \"PAR1\": file is truncated or damaged"),
        ));
    }
    file.seek(SeekFrom::Start(0)).map_err(io)?;
    Ok(())
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

pub(crate) fn codec_name(compression: Compression) -> &'static str {
    match compression {
        Compression::UNCOMPRESSED => "UNCOMPRESSED",
        Compression::SNAPPY => "SNAPPY",
        Compression::GZIP(_) => "GZIP",
        Compression::LZO => "LZO",
        Compression::BROTLI(_) => "BROTLI",
        Compression::LZ4 => "LZ4",
        Compression::ZSTD(_) => "ZSTD",
        Compression::LZ4_RAW => "LZ4_RAW",
    }
}

fn describe(path: &Path, file_bytes: u64, meta: &ParquetMetaData, schema: &SchemaRef) -> FileInfo {
    let mut row_groups = Vec::with_capacity(meta.num_row_groups());
    let mut first_row = 0u64;
    let mut compression = Vec::new();
    let (mut chunks, mut with_column_index, mut with_offset_index) = (0, 0, 0);

    for (index, rg) in meta.row_groups().iter().enumerate() {
        let num_rows = rg.num_rows().max(0) as u64;
        row_groups.push(RowGroupInfo {
            index,
            first_row,
            num_rows,
            compressed_bytes: rg.compressed_size().max(0) as u64,
            uncompressed_bytes: rg.total_byte_size().max(0) as u64,
        });
        first_row += num_rows;
        for chunk in rg.columns() {
            chunks += 1;
            with_column_index += usize::from(chunk.column_index_offset().is_some());
            with_offset_index += usize::from(chunk.offset_index_offset().is_some());
            let name = codec_name(chunk.compression());
            if !compression.contains(&name) {
                compression.push(name);
            }
        }
    }

    let file_meta = meta.file_metadata();
    FileInfo {
        path: path.to_owned(),
        file_bytes,
        // Trust the row groups: the footer's total is occasionally wrong.
        num_rows: first_row,
        row_groups,
        compression,
        page_index: PageIndexInfo {
            column_index: IndexPresence::from_counts(with_column_index, chunks),
            offset_index: IndexPresence::from_counts(with_offset_index, chunks),
        },
        created_by: file_meta.created_by().map(str::to_owned),
        format_version: file_meta.version(),
        leaf_columns: file_meta.schema_descr().num_columns(),
        schema: TypeNode::from_schema(schema.fields(), file_meta.schema()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::testutil::{self, Options};

    fn open_err(path: &Path) -> ParketerError {
        match ParquetFile::open(path) {
            Ok(_) => panic!("{} opened unexpectedly", path.display()),
            Err(e) => e,
        }
    }

    #[test]
    fn describes_file_from_footer() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "a.parquet", 1_100, Options::default());
        let file = ParquetFile::open(&path).unwrap();
        let info = file.info();
        assert_eq!(info.num_rows, 1_100);
        assert_eq!(info.row_groups.len(), 5);
        assert_eq!(info.row_groups[0].first_row, 0);
        assert_eq!(info.row_groups[1].first_row, 250);
        assert_eq!(info.row_groups[4].first_row, 1_000);
        assert_eq!(info.row_groups[4].num_rows, 100);
        assert_eq!(info.compression, vec!["ZSTD"]);
        assert_eq!(info.page_index.offset_index, IndexPresence::All);
        assert_eq!(info.page_index.column_index, IndexPresence::All);
        assert_eq!(info.schema.len(), testutil::COLUMNS);
        assert_eq!(info.schema[0].name, "id");
        assert!(
            info.schema[0]
                .parquet_type
                .as_deref()
                .unwrap()
                .contains("INT64")
        );
        assert!(info.created_by.is_some());
    }

    #[test]
    fn detects_missing_page_index() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options {
            page_index: false,
            ..Options::default()
        };
        let path = testutil::write_file(dir.path(), "b.parquet", 600, options);
        let info = ParquetFile::open(&path).unwrap().info().clone();
        assert_eq!(info.page_index.offset_index, IndexPresence::None);
        assert_eq!(info.page_index.column_index, IndexPresence::None);
    }

    #[test]
    fn error_not_found() {
        let e = open_err(Path::new("/definitely/not/here.parquet"));
        assert_eq!(e.kind, ErrorKind::NotFound);
        assert_eq!(
            e.path.as_deref(),
            Some(Path::new("/definitely/not/here.parquet"))
        );
    }

    #[test]
    fn error_directory() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(open_err(dir.path()).kind, ErrorKind::IsDirectory);
    }

    #[test]
    fn error_permission_denied() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "locked.parquet", 10, Options::default());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // Root ignores file permissions; nothing to check then.
        if File::open(&path).is_ok() {
            return;
        }
        assert_eq!(open_err(&path).kind, ErrorKind::PermissionDenied);
    }

    #[test]
    fn error_not_parquet() {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("x.parquet");
        fs::write(&csv, "id,name\n1,Иван\n2,Пётр\n").unwrap();
        assert_eq!(open_err(&csv).kind, ErrorKind::NotParquet);
        let empty = dir.path().join("empty.parquet");
        fs::write(&empty, "").unwrap();
        assert_eq!(open_err(&empty).kind, ErrorKind::NotParquet);
    }

    #[test]
    fn error_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "t.parquet", 500, Options::default());
        let len = fs::metadata(&path).unwrap().len();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(len - 100)
            .unwrap();
        assert_eq!(open_err(&path).kind, ErrorKind::Corrupted);

        // Only the header magic is left.
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(6)
            .unwrap();
        assert_eq!(open_err(&path).kind, ErrorKind::Corrupted);
    }

    #[test]
    fn error_damaged_footer() {
        let dir = tempfile::tempdir().unwrap();
        let path = testutil::write_file(dir.path(), "d.parquet", 500, Options::default());
        let mut bytes = fs::read(&path).unwrap();
        let n = bytes.len();
        // Keep the magic, garble the metadata just before the length field.
        for b in &mut bytes[n - 200..n - 8] {
            *b = 0xFF;
        }
        fs::write(&path, &bytes).unwrap();
        assert_eq!(open_err(&path).kind, ErrorKind::Corrupted);
    }

    #[test]
    fn error_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("enc.parquet");
        let mut bytes = b"PARE".to_vec();
        bytes.extend_from_slice(&[0u8; 64]);
        bytes.extend_from_slice(b"PARE");
        fs::write(&path, &bytes).unwrap();
        assert_eq!(open_err(&path).kind, ErrorKind::Encrypted);
    }
}
