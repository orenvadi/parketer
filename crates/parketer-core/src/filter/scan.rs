//! Running a filter over the whole file in the background.
//!
//! Row groups are scanned in parallel, each worker with its own file handle
//! (reads through one handle are serialised). Only the filter's columns are
//! read, and row groups whose statistics rule out a match are skipped. For
//! every row group the scan keeps the number of matches and a bitmap of the
//! matching rows, so any page of the result is read directly.

use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use arrow::array::BooleanBufferBuilder;
use arrow::buffer::BooleanBuffer;
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReaderBuilder, RowSelection, RowSelector};

use super::Filter;
use super::eval;
use crate::error::ParketerError;
use crate::file::ParquetFile;
use crate::page::{MAX_PAGE_ROWS, Page};

/// Rows decoded per batch while scanning; cancelling waits for at most one.
const SCAN_BATCH_ROWS: usize = 8192;
/// Upper bound on scanning threads.
const MAX_WORKERS: usize = 8;

/// Where a scan stands.
#[derive(Clone, Debug, Default)]
pub struct ScanProgress {
    /// Rows looked at so far, skipped row groups included.
    pub scanned_rows: u64,
    pub total_rows: u64,
    /// Matches in all finished row groups.
    pub found: u64,
    /// Matches in the leading run of finished row groups: result rows
    /// `0..ready` can be read now.
    pub ready: u64,
    /// Row groups skipped thanks to statistics.
    pub skipped_groups: usize,
    pub done: bool,
    pub cancelled: bool,
    pub error: Option<ParketerError>,
}

impl ScanProgress {
    /// Share of the file looked at, 0..=100.
    pub fn percent(&self) -> u32 {
        if self.total_rows == 0 {
            return 100;
        }
        (self.scanned_rows.saturating_mul(100) / self.total_rows).min(100) as u32
    }

    /// The final number of matches, once the scan has finished cleanly.
    pub fn total(&self) -> Option<u64> {
        (self.done && !self.cancelled && self.error.is_none()).then_some(self.found)
    }
}

#[derive(Clone)]
struct GroupResult {
    matches: u64,
    /// Matching rows of the group; `None` when there are none.
    bits: Option<BooleanBuffer>,
}

#[derive(Default)]
struct Results {
    groups: Vec<Option<GroupResult>>,
    /// Groups `0..prefix` are finished.
    prefix: usize,
    prefix_matches: u64,
    found: u64,
    skipped: usize,
    error: Option<ParketerError>,
}

struct State {
    file: Arc<ParquetFile>,
    filter: Filter,
    results: Mutex<Results>,
    scanned: AtomicU64,
    cancel: AtomicBool,
    done: AtomicBool,
}

impl State {
    fn results(&self) -> MutexGuard<'_, Results> {
        self.results.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn finish_group(&self, index: usize, result: GroupResult, skipped: bool) {
        let mut r = self.results();
        r.found += result.matches;
        r.skipped += usize::from(skipped);
        r.groups[index] = Some(result);
        while r.prefix < r.groups.len() {
            let Some(m) = r.groups[r.prefix].as_ref().map(|g| g.matches) else {
                break;
            };
            r.prefix_matches += m;
            r.prefix += 1;
        }
    }

    fn fail(&self, error: ParketerError) {
        let mut r = self.results();
        if r.error.is_none() {
            r.error = Some(error);
        }
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Cancels the scan when the last handle goes away.
struct CancelOnDrop(Arc<State>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel.store(true, Ordering::Relaxed);
    }
}

/// A filter running over a file. Cheap to clone; the scan stops when the
/// last clone is dropped or on [`FilterScan::cancel`].
#[derive(Clone)]
pub struct FilterScan {
    state: Arc<State>,
    _guard: Arc<CancelOnDrop>,
}

impl FilterScan {
    /// Starts scanning on background threads and returns at once.
    pub fn start(file: Arc<ParquetFile>, filter: Filter) -> Self {
        Self::start_with_workers(file, filter, 0)
    }

    /// Like [`FilterScan::start`] with a set number of threads (0 = auto).
    pub fn start_with_workers(file: Arc<ParquetFile>, filter: Filter, workers: usize) -> Self {
        let groups = file.info().row_groups.len();
        let state = Arc::new(State {
            results: Mutex::new(Results {
                groups: vec![None; groups],
                ..Results::default()
            }),
            file,
            filter,
            scanned: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            done: AtomicBool::new(false),
        });
        let workers = if workers == 0 {
            std::thread::available_parallelism()
                .map_or(4, |n| n.get())
                .min(MAX_WORKERS)
        } else {
            workers
        }
        .clamp(1, groups.max(1));

        let run = state.clone();
        std::thread::Builder::new()
            .name("parketer-filter".into())
            .spawn(move || {
                run_scan(&run, workers);
                run.done.store(true, Ordering::Release);
            })
            .expect("spawn filter thread");
        Self {
            _guard: Arc::new(CancelOnDrop(state.clone())),
            state,
        }
    }

    pub fn filter(&self) -> &Filter {
        &self.state.filter
    }

    /// Asks the workers to stop; they do within one batch.
    pub fn cancel(&self) {
        self.state.cancel.store(true, Ordering::Relaxed);
    }

    pub fn progress(&self) -> ScanProgress {
        let done = self.state.done.load(Ordering::Acquire);
        let r = self.state.results();
        ScanProgress {
            scanned_rows: self.state.scanned.load(Ordering::Relaxed),
            total_rows: self.state.file.num_rows(),
            found: r.found,
            ready: r.prefix_matches,
            skipped_groups: r.skipped,
            done,
            cancelled: self.state.cancelled() && r.error.is_none(),
            error: r.error.clone(),
        }
    }

    /// Page `page` (0-based) of `page_size` result rows. `None` while those
    /// rows are not known yet (a partial last page waits for the end of the
    /// scan).
    pub fn read_page(&self, page: u64, page_size: usize) -> Result<Option<Page>, ParketerError> {
        let size = page_size.clamp(1, MAX_PAGE_ROWS) as u64;
        let start = page.saturating_mul(size);
        let done = self.state.done.load(Ordering::Acquire);

        // Pick the matches start..end from the finished groups.
        let mut parts = Vec::new();
        let end;
        {
            let r = self.state.results();
            let wanted = start.saturating_add(size);
            if wanted > r.prefix_matches && !(done || r.prefix == r.groups.len()) {
                return Ok(None);
            }
            end = wanted.min(r.prefix_matches);
            let mut seen = 0u64;
            for (g, result) in r.groups[..r.prefix].iter().enumerate() {
                let result = result.as_ref().expect("prefix is finished");
                let (lo, hi) = (seen, seen + result.matches);
                seen = hi;
                if hi <= start || result.matches == 0 {
                    continue;
                }
                if lo >= end {
                    break;
                }
                let skip = start.saturating_sub(lo);
                let take = end.min(hi) - lo - skip;
                let bits = result.bits.clone().expect("matches have bits");
                parts.push((g, bits, skip as usize, take as usize));
            }
        }
        let file = &self.state.file;
        if start >= end {
            return Ok(Some(Page::empty(start, file.schema())));
        }

        let groups = &file.info().row_groups;
        let mut selectors = Vec::new();
        let mut numbers = Vec::with_capacity((end - start) as usize);
        let mut row_groups = Vec::with_capacity(parts.len());
        for (g, bits, skip, take) in parts {
            row_groups.push(g);
            let first_row = groups[g].first_row;
            let mut at = 0usize;
            for i in bits.set_indices().skip(skip).take(take) {
                if i > at {
                    selectors.push(RowSelector::skip(i - at));
                }
                selectors.push(RowSelector::select(1));
                numbers.push(first_row + i as u64);
                at = i + 1;
            }
            let len = groups[g].num_rows as usize;
            if len > at {
                selectors.push(RowSelector::skip(len - at));
            }
        }
        let batch = file.read_rows(row_groups, RowSelection::from(selectors), numbers.len())?;
        Ok(Some(Page {
            offset: start,
            batch,
            row_numbers: Some(numbers.into()),
        }))
    }
}

fn run_scan(state: &Arc<State>, workers: usize) {
    let file = &state.file;
    let meta = file.parquet_metadata();
    let may = eval::row_groups_may_match(state.filter.compiled(), meta, file.schema());
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                if let Err(e) = worker(state, &may, &next) {
                    state.fail(e.with_path(&file.info().path));
                }
            });
        }
    });
}

fn worker(state: &State, may: &[bool], next: &AtomicUsize) -> Result<(), ParketerError> {
    let file = &state.file;
    let info = file.info();
    let handle = File::open(&info.path).map_err(|e| ParketerError::from_io(&e))?;
    let meta = file.metadata.clone();
    let schema_descr = meta.metadata().file_metadata().schema_descr_ptr();
    let mask = ProjectionMask::roots(&schema_descr, state.filter.columns());
    loop {
        let g = next.fetch_add(1, Ordering::Relaxed);
        if g >= may.len() || state.cancelled() {
            return Ok(());
        }
        let rows = info.row_groups[g].num_rows;
        if !may[g] {
            state.scanned.fetch_add(rows, Ordering::Relaxed);
            state.finish_group(
                g,
                GroupResult {
                    matches: 0,
                    bits: None,
                },
                true,
            );
            continue;
        }
        let file = handle.try_clone().map_err(|e| ParketerError::from_io(&e))?;
        let reader = ParquetRecordBatchReaderBuilder::new_with_metadata(file, meta.clone())
            .with_row_groups(vec![g])
            .with_projection(mask.clone())
            .with_batch_size(SCAN_BATCH_ROWS)
            .build()
            .map_err(ParketerError::from_parquet)?;
        let mut bits = BooleanBufferBuilder::new(rows as usize);
        for batch in reader {
            if state.cancelled() {
                return Ok(());
            }
            let batch = batch.map_err(ParketerError::from_arrow)?;
            bits.append_buffer(&state.filter.evaluate(&batch)?);
            state
                .scanned
                .fetch_add(batch.num_rows() as u64, Ordering::Relaxed);
        }
        let bits = bits.finish();
        let matches = bits.count_set_bits() as u64;
        state.finish_group(
            g,
            GroupResult {
                matches,
                bits: (matches > 0).then_some(bits),
            },
            false,
        );
    }
}
