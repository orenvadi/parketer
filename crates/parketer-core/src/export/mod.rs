//! Export of the whole file to CSV, JSON or Excel, in the background.
//!
//! - The whole file is exported; filters are not applied.
//! - The file is cut into slices of [`UNIT_ROWS`] rows, decoded (and, for
//!   CSV and JSON, formatted) by several threads; one thread writes them in
//!   file order. At most one slice per worker plus [`WINDOW_EXTRA`] are in
//!   flight, so memory does not grow with the size of the file.
//! - Output goes to a hidden temporary file next to the target
//!   (`.name.csv.parketer-part`), renamed over the target at the end. On
//!   cancel or error the temporary file is deleted and the target is not
//!   touched.
//!
//! Formats: see [`text`] (CSV, JSON) and [`xlsx`] (Excel).

mod text;
mod xlsx;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use arrow::array::RecordBatch;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReaderBuilder, RowSelection, RowSelector};

use crate::Lang;
use crate::error::{ErrorKind, ParketerError};
use crate::file::ParquetFile;
use crate::page::undictionary;

/// Rows decoded per batch; cancelling waits for at most one batch.
const BATCH_ROWS: usize = 4096;
/// Rows of a slice: the unit of work of one worker.
const UNIT_ROWS: usize = 16_384;
/// Slices beyond one per worker that may be done and wait for the writer.
const WINDOW_EXTRA: usize = 2;
/// Upper bound on decoding threads.
const MAX_WORKERS: usize = 8;
/// Output buffer of the CSV and JSON writers.
const WRITE_BUFFER: usize = 1 << 20;

/// Data rows per Excel sheet by default (Excel's own limit is 1 048 575).
pub const XLSX_ROWS_PER_SHEET: u32 = 1_000_000;
/// Above this many rows the dialog warns that Excel may not open the file.
pub const XLSX_WARN_ROWS: u64 = 5_000_000;

/// Output format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    #[default]
    Csv,
    Xlsx,
    Json,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [ExportFormat::Csv, ExportFormat::Xlsx, ExportFormat::Json];

    /// File extension without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Xlsx => "xlsx",
            ExportFormat::Json => "json",
        }
    }

    /// Name for the UI: "CSV", "Excel", "JSON".
    pub fn name(self) -> &'static str {
        match self {
            ExportFormat::Csv => "CSV",
            ExportFormat::Xlsx => "Excel",
            ExportFormat::Json => "JSON",
        }
    }

    /// The format a path's extension names, if any.
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|f| f.extension() == ext)
    }
}

/// Source folder, same name, the format's extension.
pub fn default_target(source: &Path, format: ExportFormat) -> PathBuf {
    source.with_extension(format.extension())
}

/// Number of Excel sheets `rows` data rows take (at least one).
pub fn xlsx_sheet_count(rows: u64, rows_per_sheet: u32) -> u64 {
    rows.div_ceil(u64::from(rows_per_sheet.max(1))).max(1)
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// Excel only: data rows per sheet, at most 1 048 575.
    pub rows_per_sheet: u32,
    /// Decoding threads, 0 = automatic.
    pub workers: usize,
    /// Tests: CSV and JSON writes fail with "disk full" after this many bytes.
    #[doc(hidden)]
    pub fail_after_bytes: Option<u64>,
}

impl ExportOptions {
    pub fn new(format: ExportFormat) -> Self {
        Self {
            format,
            rows_per_sheet: XLSX_ROWS_PER_SHEET,
            workers: 0,
            fail_after_bytes: None,
        }
    }
}

/// Why an export failed, in terms a user can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportErrorKind {
    /// No space left on the disk (or the quota is used up).
    DiskFull,
    /// No permission to write into the folder.
    PermissionDenied,
    /// The folder does not exist.
    NoFolder,
    /// The disk is mounted read-only.
    ReadOnly,
    /// The file system does not allow a file this large (e.g. FAT32).
    TooLarge,
    /// Reading the source file failed.
    Read(ErrorKind),
    /// Any other write error.
    Write,
}

#[derive(Clone, Debug)]
pub struct ExportError {
    pub kind: ExportErrorKind,
    /// Technical details, for logs and a "details" section.
    pub details: String,
}

impl ExportError {
    fn new(kind: ExportErrorKind, details: impl Into<String>) -> Self {
        Self {
            kind,
            details: details.into(),
        }
    }

    pub(crate) fn write(err: &io::Error) -> Self {
        let kind = match err.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => ExportErrorKind::DiskFull,
            io::ErrorKind::PermissionDenied => ExportErrorKind::PermissionDenied,
            io::ErrorKind::NotFound => ExportErrorKind::NoFolder,
            io::ErrorKind::ReadOnlyFilesystem => ExportErrorKind::ReadOnly,
            io::ErrorKind::FileTooLarge => ExportErrorKind::TooLarge,
            _ => ExportErrorKind::Write,
        };
        Self::new(kind, err.to_string())
    }

    pub(crate) fn read(err: ParketerError) -> Self {
        Self::new(ExportErrorKind::Read(err.kind), err.details)
    }

    /// Short message for the user.
    pub fn message(&self, lang: Lang) -> String {
        let text = match (self.kind, lang) {
            (ExportErrorKind::DiskFull, Lang::Ru) => "Не хватает места на диске",
            (ExportErrorKind::DiskFull, Lang::En) => "Not enough space on the disk",
            (ExportErrorKind::PermissionDenied, Lang::Ru) => "Нет прав на запись в эту папку",
            (ExportErrorKind::PermissionDenied, Lang::En) => {
                "No permission to write to this folder"
            }
            (ExportErrorKind::NoFolder, Lang::Ru) => "Папка для сохранения не найдена",
            (ExportErrorKind::NoFolder, Lang::En) => "The destination folder does not exist",
            (ExportErrorKind::ReadOnly, Lang::Ru) => "Диск доступен только для чтения",
            (ExportErrorKind::ReadOnly, Lang::En) => "The disk is read-only",
            (ExportErrorKind::TooLarge, Lang::Ru) => {
                "Файл слишком большой для файловой системы этого диска"
            }
            (ExportErrorKind::TooLarge, Lang::En) => {
                "The file is too large for this disk's file system"
            }
            (ExportErrorKind::Read(kind), _) => {
                return match lang {
                    Lang::Ru => {
                        format!("Не удалось прочитать исходный файл: {}", kind.message(lang))
                    }
                    Lang::En => format!("Could not read the source file: {}", kind.message(lang)),
                };
            }
            (ExportErrorKind::Write, Lang::Ru) => "Не удалось записать файл",
            (ExportErrorKind::Write, Lang::En) => "Could not write the file",
        };
        text.to_string()
    }
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.message(Lang::En), self.details)
    }
}

impl std::error::Error for ExportError {}

/// How an export ended.
#[derive(Clone, Debug)]
pub enum ExportOutcome {
    /// The file is complete at the target path.
    Saved,
    /// Stopped by the user; nothing was left on disk.
    Cancelled,
    /// Failed; nothing was left on disk.
    Failed(ExportError),
}

/// Where an export stands.
#[derive(Clone, Debug)]
pub struct ExportProgress {
    pub rows_done: u64,
    pub total_rows: u64,
    /// All rows are written; the file is being finished (Excel: packed).
    pub finishing: bool,
    /// `Some` once the export has ended.
    pub outcome: Option<ExportOutcome>,
}

impl ExportProgress {
    /// 0..=100.
    pub fn percent(&self) -> u32 {
        if self.total_rows == 0 {
            return if self.outcome.is_some() { 100 } else { 0 };
        }
        (self.rows_done.saturating_mul(100) / self.total_rows).min(100) as u32
    }
}

struct State {
    rows: AtomicU64,
    total: u64,
    cancel: AtomicBool,
    finishing: AtomicBool,
    outcome: Mutex<Option<ExportOutcome>>,
}

/// An export running in the background. Dropping it cancels the export.
pub struct Export {
    state: Arc<State>,
    target: PathBuf,
    format: ExportFormat,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Export {
    /// Starts exporting the whole `file` to `target` and returns at once.
    pub fn start(file: Arc<ParquetFile>, target: PathBuf, options: ExportOptions) -> Self {
        let state = Arc::new(State {
            rows: AtomicU64::new(0),
            total: file.num_rows(),
            cancel: AtomicBool::new(false),
            finishing: AtomicBool::new(false),
            outcome: Mutex::new(None),
        });
        let run = state.clone();
        let path = target.clone();
        let format = options.format;
        let thread = std::thread::Builder::new()
            .name("parketer-export".into())
            .spawn(move || {
                let outcome = match run_export(&file, &path, &options, &run) {
                    Ok(true) => ExportOutcome::Saved,
                    Ok(false) => ExportOutcome::Cancelled,
                    Err(e) => ExportOutcome::Failed(e),
                };
                *run.outcome.lock().unwrap_or_else(|p| p.into_inner()) = Some(outcome);
            })
            .expect("spawn export thread");
        Self {
            state,
            target,
            format,
            thread: Mutex::new(Some(thread)),
        }
    }

    pub fn target(&self) -> &Path {
        &self.target
    }

    pub fn format(&self) -> ExportFormat {
        self.format
    }

    /// Asks the export to stop; it does within one batch (an Excel file
    /// that is already being packed is finished first, then deleted).
    pub fn cancel(&self) {
        self.state.cancel.store(true, Ordering::Relaxed);
    }

    pub fn progress(&self) -> ExportProgress {
        ExportProgress {
            rows_done: self.state.rows.load(Ordering::Relaxed),
            total_rows: self.state.total,
            finishing: self.state.finishing.load(Ordering::Relaxed),
            outcome: self
                .state
                .outcome
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        }
    }

    /// Blocks until the export has ended (cleanup included).
    pub fn wait(&self) -> ExportOutcome {
        let thread = self.thread.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
        self.progress().outcome.unwrap_or(ExportOutcome::Cancelled)
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// `.name.ext.parketer-part` next to the target.
fn temp_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".into());
    target.with_file_name(format!(".{name}.parketer-part"))
}

/// Writes the temporary file and renames it over the target. `Ok(true)`
/// when the target is complete, `Ok(false)` when cancelled first.
fn run_export(
    file: &ParquetFile,
    target: &Path,
    options: &ExportOptions,
    state: &State,
) -> Result<bool, ExportError> {
    let temp = temp_path(target);
    let result = match options.format {
        ExportFormat::Csv | ExportFormat::Json => write_text(file, &temp, options, state),
        ExportFormat::Xlsx => xlsx::write(file, &temp, options, state),
    };
    // A cancel after the rename is too late: the file is complete.
    let result = result.and_then(|()| {
        if state.cancel.load(Ordering::Relaxed) {
            Ok(false)
        } else {
            std::fs::rename(&temp, target)
                .map(|()| true)
                .map_err(|e| ExportError::write(&e))
        }
    });
    if !matches!(result, Ok(true)) {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// CSV or JSON: workers format batches into bytes, this thread writes them.
fn write_text(
    file: &ParquetFile,
    temp: &Path,
    options: &ExportOptions,
    state: &State,
) -> Result<(), ExportError> {
    let out = File::create(temp).map_err(|e| ExportError::write(&e))?;
    let mut out = BufWriter::with_capacity(
        WRITE_BUFFER,
        FailAfter {
            inner: out,
            left: options.fail_after_bytes,
        },
    );
    let schema = file.schema();
    let json = options.format == ExportFormat::Json;
    let header = if json {
        text::json_start()
    } else {
        text::csv_header(schema)
    };
    out.write_all(&header).map_err(|e| ExportError::write(&e))?;

    let format = text::Formatter::new(schema, json);
    let mut first = true;
    pipeline(
        file,
        options.workers,
        &state.cancel,
        &|batch| Ok(format.chunk(&batch)),
        &mut |chunk: Vec<u8>, rows| {
            // JSON rows start with ",\n"; the very first one has no comma.
            let bytes = if json && first && !chunk.is_empty() {
                first = false;
                &chunk[1..]
            } else {
                &chunk[..]
            };
            out.write_all(bytes).map_err(|e| ExportError::write(&e))?;
            state.rows.fetch_add(rows as u64, Ordering::Relaxed);
            Ok(())
        },
    )?;
    if state.cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    if json {
        out.write_all(text::JSON_END)
            .map_err(|e| ExportError::write(&e))?;
    }
    state.finishing.store(true, Ordering::Relaxed);
    let out = out
        .into_inner()
        .map_err(|e| ExportError::write(e.error()))?;
    out.inner.sync_all().map_err(|e| ExportError::write(&e))
}

/// A writer that fails with "disk full" after a set number of bytes (tests).
struct FailAfter<W> {
    inner: W,
    left: Option<u64>,
}

impl<W: Write> Write for FailAfter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(left) = &mut self.left {
            if *left < buf.len() as u64 {
                return Err(io::Error::new(
                    io::ErrorKind::StorageFull,
                    "test: disk full",
                ));
            }
            *left -= buf.len() as u64;
        }
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// A slice of one row group, decoded and formatted by one worker.
#[derive(Clone, Copy, Debug)]
struct Unit {
    group: usize,
    /// First row of the slice within the group.
    skip: usize,
    rows: usize,
    group_rows: usize,
}

/// Row groups cut into slices of at most [`UNIT_ROWS`] rows.
fn units(file: &ParquetFile) -> Vec<Unit> {
    let mut units = Vec::new();
    for (group, info) in file.info().row_groups.iter().enumerate() {
        let group_rows = info.num_rows as usize;
        let mut skip = 0;
        while skip < group_rows {
            let rows = UNIT_ROWS.min(group_rows - skip);
            units.push(Unit {
                group,
                skip,
                rows,
                group_rows,
            });
            skip += rows;
        }
    }
    units
}

type Chunk<T> = Result<Vec<(T, usize)>, ExportError>;

/// Finished units waiting for the writer, by unit index.
struct Slots<T> {
    ready: BTreeMap<usize, Chunk<T>>,
    /// Units `0..written` are written.
    written: usize,
}

/// Decodes the file in slices on `workers` threads, turns each batch into a
/// `T` with `make` (on the worker) and hands them to `consume` (on this
/// thread) in file order, with the batch's row count. At most `workers +
/// WINDOW_EXTRA` slices are in flight, so memory stays flat. Stops early
/// when `cancel` is set or either side fails.
fn pipeline<T: Send>(
    file: &ParquetFile,
    workers: usize,
    cancel: &AtomicBool,
    make: &(dyn Fn(RecordBatch) -> Result<T, ExportError> + Sync),
    consume: &mut dyn FnMut(T, usize) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let units = units(file);
    if units.is_empty() {
        return Ok(());
    }
    let workers = if workers == 0 {
        std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .min(MAX_WORKERS)
    } else {
        workers
    }
    .clamp(1, units.len());
    let window = workers + WINDOW_EXTRA;

    let slots = Mutex::new(Slots {
        ready: BTreeMap::new(),
        written: 0,
    });
    let changed = Condvar::new();
    let lock = || slots.lock().unwrap_or_else(|p| p.into_inner());
    let next = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let stop = || cancel.load(Ordering::Relaxed) || abort.load(Ordering::Relaxed);
    // Waits are short so that a cancel (which does not notify) is seen.
    let wait = |guard| {
        changed
            .wait_timeout(guard, Duration::from_millis(50))
            .unwrap_or_else(|p| p.into_inner())
            .0
    };

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= units.len() {
                        break;
                    }
                    {
                        let mut guard = lock();
                        while index >= guard.written + window && !stop() {
                            guard = wait(guard);
                        }
                    }
                    if stop() {
                        break;
                    }
                    let chunk = read_unit(file, units[index], &stop, make);
                    lock().ready.insert(index, chunk);
                    changed.notify_all();
                }
            });
        }

        let result = (|| {
            for index in 0..units.len() {
                let chunk = {
                    let mut guard = lock();
                    loop {
                        if stop() {
                            return Ok(());
                        }
                        if let Some(chunk) = guard.ready.remove(&index) {
                            break chunk;
                        }
                        guard = wait(guard);
                    }
                };
                for (value, rows) in chunk? {
                    consume(value, rows)?;
                }
                lock().written = index + 1;
                changed.notify_all();
            }
            Ok(())
        })();
        if result.is_err() {
            abort.store(true, Ordering::Relaxed);
            changed.notify_all();
        }
        result
    })
}

fn read_unit<T>(
    file: &ParquetFile,
    unit: Unit,
    stop: &dyn Fn() -> bool,
    make: &(dyn Fn(RecordBatch) -> Result<T, ExportError> + Sync),
) -> Chunk<T> {
    let path = &file.info().path;
    let read_err = |e: ParketerError| ExportError::read(e.with_path(path));
    let handle = File::open(path).map_err(|e| read_err(ParketerError::from_io(&e)))?;
    let mut selectors = Vec::with_capacity(3);
    if unit.skip > 0 {
        selectors.push(RowSelector::skip(unit.skip));
    }
    selectors.push(RowSelector::select(unit.rows));
    let after = unit.group_rows - unit.skip - unit.rows;
    if after > 0 {
        selectors.push(RowSelector::skip(after));
    }
    let reader = ParquetRecordBatchReaderBuilder::new_with_metadata(handle, file.metadata.clone())
        .with_row_groups(vec![unit.group])
        .with_row_selection(RowSelection::from(selectors))
        .with_batch_size(BATCH_ROWS)
        .build()
        .map_err(|e| read_err(ParketerError::from_parquet(e)))?;
    let mut out = Vec::new();
    for batch in reader {
        if stop() {
            break;
        }
        let batch = batch.map_err(|e| read_err(ParketerError::from_arrow(e)))?;
        let batch = undictionary(batch).map_err(|e| read_err(ParketerError::from_arrow(e)))?;
        let rows = batch.num_rows();
        out.push((make(batch)?, rows));
    }
    Ok(out)
}
