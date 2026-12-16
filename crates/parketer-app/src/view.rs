//! The window: empty screen, loading, error screen and the file viewer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    select::Select,
    spinner::Spinner,
    table::{DataTable, TableEvent, TableState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parketer_core::{
    Condition, ErrorKind, Export, ExportFormat, ExportOptions, ExportOutcome, Filter, FilterScan,
    Lang, MAX_PAGE_ROWS, ParketerError, ParquetFile, ScanProgress, TypeNode,
};

use crate::actions::*;
use crate::app::{self, AppState};
use crate::export::{self, ExportStatus, Running};
use crate::file_info;
use crate::filters::{self, FilterEditor};
use crate::i18n::{self, T, t};
use crate::menu;
use crate::page_table::{PageCells, PageTable};
use crate::paging::Pager;
use crate::settings::SettingsState;
use crate::titlebar;
use crate::update;
use crate::windows::plan_open;

/// Spinners appear only when something takes longer than this.
const SLOW: Duration = Duration::from_millis(300);
/// How often the open file is checked for changes on disk.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// The value card shows at most this many characters.
const CARD_CHARS: usize = 100_000;
/// How often a running filter reports progress.
const POLL_EVERY: Duration = Duration::from_millis(80);

enum Screen {
    Empty,
    Loading {
        path: PathBuf,
        slow: bool,
    },
    Error {
        path: PathBuf,
        error: ParketerError,
        details_open: bool,
    },
    Viewer(Box<Viewer>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiskChange {
    Modified,
    Deleted,
}

struct Viewer {
    file: Arc<ParquetFile>,
    path: PathBuf,
    name: SharedString,
    schema: Vec<TypeNode>,
    schema_open: bool,
    expanded: HashSet<String>,
    pager: Pager,
    table: Entity<TableState<PageTable>>,
    page_input: Entity<InputState>,
    /// Number of the newest page request; older answers are dropped.
    request: u64,
    loading: bool,
    loading_slow: bool,
    page_error: Option<String>,
    stamp: Option<Stamp>,
    change: Option<DiskChange>,
    /// Applied filters (joined with AND).
    filters: Vec<Condition>,
    /// The "column · condition · value" row, while open.
    editor: Option<FilterEditor>,
    /// The scan behind `filters`; `None` without filters.
    scan: Option<ActiveScan>,
    /// What was on screen before the scan that is starting; restored if
    /// it is cancelled before its first page.
    saved: Option<Saved>,
    _poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

struct ActiveScan {
    scan: FilterScan,
    progress: ScanProgress,
    /// Its first page is in the table.
    shown: bool,
}

struct Saved {
    filters: Vec<Condition>,
    scan: Option<ActiveScan>,
    pager: Pager,
}

pub struct ParketerWindow {
    focus: FocusHandle,
    screen: Screen,
    /// Bumped on every open, so that a slow earlier open cannot win.
    open_generation: u64,
    /// The window title, also shown in our own title bar under CSD.
    title: SharedString,
    /// The export of this window (one at a time), or its result.
    export: Option<ExportStatus>,
    _export_poll: Option<Task<()>>,
    /// The language the window's prepared texts (table cells) are in.
    lang: Lang,
    _watch: Task<()>,
    _appearance: Subscription,
    _settings: Subscription,
}

type Opened = Result<(Arc<ParquetFile>, PageCells), ParketerError>;

impl ParketerWindow {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        app::sync_theme(window, cx);
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            app::sync_theme(window, cx);
        });
        // Language or theme chosen in any window applies to all of them.
        let settings = cx.observe_global_in::<SettingsState>(window, |this, window, cx| {
            this.settings_changed(window, cx);
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);

        // Closing by the compositor (or Alt+F4) asks first during an export.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.may_close(window, cx))
                .unwrap_or(true)
        });

        let watch = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH_EVERY).await;
                if this.update(cx, |this, cx| this.check_disk(cx)).is_err() {
                    break;
                }
            }
        });

        let mut this = Self {
            focus,
            screen: Screen::Empty,
            open_generation: 0,
            title: t(T::AppName).into(),
            export: None,
            _export_poll: None,
            lang: i18n::lang(),
            _watch: watch,
            _appearance: appearance,
            _settings: settings,
        };
        if let Some(path) = path {
            this.open_path(path, window, cx);
        }
        // Dialogs need the window's Root, which exists after this returns.
        cx.defer_in(window, |_, window, cx| menu::open_debug_window(window, cx));
        this
    }

    /// Re-applies the theme, and the language where texts were prepared in
    /// the old one; everything else is formatted at render time.
    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        app::sync_theme(window, cx);
        let lang = i18n::lang();
        if self.lang != lang {
            self.lang = lang;
            if let Screen::Viewer(v) = &mut self.screen {
                v.table.update(cx, |table, cx| {
                    if let Some(data) = &mut table.delegate_mut().data {
                        data.relabel();
                    }
                    table.refresh(cx);
                    cx.notify();
                });
                if let Some(editor) = &mut v.editor {
                    editor.relabel(window, cx);
                }
            }
        }
        cx.notify();
    }

    /// Empty and error screens can be replaced by a newly opened file.
    fn is_free(&self) -> bool {
        matches!(self.screen, Screen::Empty | Screen::Error { .. })
    }

    // ----- opening -------------------------------------------------------

    fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let plan = plan_open(paths, self.is_free());
        for path in plan.new_windows {
            app::open_window(Some(path), cx);
        }
        if let Some(path) = plan.here {
            self.open_path(path, window, cx);
        }
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = absolute(path);
        self.open_generation += 1;
        let generation = self.open_generation;
        self.title = format!("{} — {}", file_name(&path), t(T::AppName)).into();
        window.set_window_title(&self.title);
        self.screen = Screen::Loading {
            path: path.clone(),
            slow: false,
        };
        cx.notify();

        let task_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            let file = ParquetFile::open(&task_path)?;
            let page = file.read_page_number(0, MAX_PAGE_ROWS)?;
            Ok::<_, ParketerError>((Arc::new(file), PageCells::prepare(page)))
        });

        // Show "Opening…" only if it takes a while.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            this.update(cx, |this, cx| {
                if this.open_generation == generation
                    && let Screen::Loading { slow, .. } = &mut this.screen
                {
                    *slow = true;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let result: Opened = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.open_generation == generation {
                    this.finish_open(path, result, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn finish_open(
        &mut self,
        path: PathBuf,
        result: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok((file, cells)) => {
                AppState::touch_recent(&path, file.info().file_bytes, cx);
                let viewer = self.build_viewer(path, file, cells, window, cx);
                self.screen = Screen::Viewer(Box::new(viewer));
                #[cfg(debug_assertions)]
                {
                    self.debug_filters(window, cx);
                    self.debug_export(window, cx);
                }
            }
            Err(error) => {
                if error.kind == ErrorKind::NotFound {
                    AppState::remove_recent(&path, cx);
                }
                self.screen = Screen::Error {
                    path,
                    error,
                    details_open: false,
                };
            }
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn build_viewer(
        &mut self,
        path: PathBuf,
        file: Arc<ParquetFile>,
        cells: PageCells,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Viewer {
        let info = file.info();

        let mut delegate = PageTable::new(&info.schema, info.num_rows);
        delegate.data = Some(cells);
        let table = cx.new(|cx| {
            TableState::new(delegate, window, cx)
                .cell_selectable(true)
                .row_header(false)
                .col_movable(false)
                .sortable(false)
        });
        let page_input = cx.new(|cx| InputState::new(window, cx).default_value("1"));

        let subscriptions = vec![
            cx.subscribe_in(&table, window, |this, _, event: &TableEvent, window, cx| {
                if let TableEvent::DoubleClickedCell(row, col) = event {
                    this.open_card(*row, *col, window, cx);
                }
            }),
            cx.subscribe_in(
                &page_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.goto_from_input(window, cx);
                    }
                },
            ),
        ];

        Viewer {
            pager: Pager::new(info.num_rows, MAX_PAGE_ROWS),
            name: file_name(&path).into(),
            schema: info.schema.clone(),
            schema_open: true,
            expanded: HashSet::new(),
            table,
            page_input,
            request: 0,
            loading: false,
            loading_slow: false,
            page_error: None,
            stamp: Stamp::of(&path),
            change: None,
            filters: Vec::new(),
            editor: None,
            scan: None,
            saved: None,
            _poll: None,
            file,
            path,
            _subscriptions: subscriptions,
        }
    }

    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t(T::OpenDialogPrompt).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match receiver.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(e)) => {
                    eprintln!("parketer: file dialog failed: {e}");
                    return;
                }
                _ => return,
            };
            this.update_in(cx, |this, window, cx| this.open_paths(paths, window, cx))
                .ok();
        })
        .detach();
    }

    // ----- pages ---------------------------------------------------------

    fn go_to_page(&mut self, page: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.load_page(page, false, window, cx);
    }

    /// Loads page `page` of the file, or of the filter result when filters
    /// are applied; `force` reloads even the page already shown.
    fn load_page(&mut self, page: u64, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(viewer) = &mut self.screen else {
            return;
        };
        let page = viewer.pager.clamp(page);
        viewer.page_input.update(cx, |input, cx| {
            input.set_value((page + 1).to_string(), window, cx)
        });
        if !force && page == viewer.pager.current && !viewer.loading && viewer.page_error.is_none()
        {
            return;
        }
        viewer.request += 1;
        let request = viewer.request;
        viewer.loading = true;
        viewer.loading_slow = false;
        cx.notify();

        let file = viewer.file.clone();
        let scan = viewer.scan.as_ref().map(|s| s.scan.clone());
        let task = cx.background_executor().spawn(async move {
            match scan {
                Some(scan) => scan.read_page(page, MAX_PAGE_ROWS).and_then(|p| {
                    p.ok_or_else(|| {
                        ParketerError::new(ErrorKind::Io, "rows are still being counted")
                    })
                }),
                None => file.read_page_number(page, MAX_PAGE_ROWS),
            }
            .map(PageCells::prepare)
        });

        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            this.update(cx, |this, cx| {
                if let Screen::Viewer(v) = &mut this.screen
                    && v.request == request
                    && v.loading
                {
                    v.loading_slow = true;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                let Screen::Viewer(v) = &mut this.screen else {
                    return;
                };
                if v.request != request {
                    return;
                }
                v.loading = false;
                v.loading_slow = false;
                match result {
                    Ok(cells) => {
                        v.page_error = None;
                        v.pager.current = page;
                        v.table.update(cx, |table, cx| {
                            table.delegate_mut().data = Some(cells);
                            table.clear_selection(cx);
                            table.refresh(cx);
                            table.scroll_to_row(0, cx);
                        });
                    }
                    Err(e) => {
                        v.page_error = Some(format!("{}: {}", e.message(i18n::lang()), e.details));
                        let current = v.pager.current;
                        v.page_input.update(cx, |input, cx| {
                            input.set_value((current + 1).to_string(), window, cx)
                        });
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn goto_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(viewer) = &self.screen else {
            return;
        };
        let text = viewer.page_input.read(cx).value();
        let target = viewer
            .pager
            .parse_input(&text)
            .unwrap_or(viewer.pager.current);
        self.go_to_page(target, window, cx);
    }

    fn step_page(
        &mut self,
        f: impl Fn(&Pager) -> u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Screen::Viewer(v) = &self.screen {
            let target = f(&v.pager);
            self.go_to_page(target, window, cx);
        }
    }

    // ----- filters -------------------------------------------------------

    fn open_filter_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        if let Some(editor) = &v.editor {
            let value = editor.value.clone();
            value.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let schema = v.file.schema().clone();
        if schema.fields().is_empty() {
            return;
        }
        let mut editor = FilterEditor::new(schema, window, cx);
        editor.validate(cx);
        editor.value.update(cx, |input, cx| input.focus(window, cx));
        if let Screen::Viewer(v) = &mut self.screen {
            v.editor = Some(editor);
        }
        cx.notify();
    }

    fn close_filter_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Viewer(v) = &mut self.screen
            && v.editor.take().is_some()
        {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn filter_column_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Viewer(v) = &mut self.screen
            && let Some(editor) = &mut v.editor
        {
            editor.column_changed(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn filter_editor_changed(&mut self, cx: &mut Context<Self>) {
        if let Screen::Viewer(v) = &mut self.screen
            && let Some(editor) = &mut v.editor
        {
            editor.validate(cx);
            cx.notify();
        }
    }

    pub(crate) fn apply_filter_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &mut self.screen else {
            return;
        };
        let Some(editor) = &mut v.editor else {
            return;
        };
        if !editor.validate(cx) {
            cx.notify();
            return;
        }
        let condition = editor.condition(cx);
        let mut list = v.filters.clone();
        if !list.contains(&condition) {
            list.push(condition);
        }
        v.editor = None;
        self.focus.focus(window, cx);
        self.run_filters(list, window, cx);
    }

    fn remove_filter(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        let mut list = v.filters.clone();
        if index < list.len() {
            list.remove(index);
            self.run_filters(list, window, cx);
        }
    }

    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_filters(Vec::new(), window, cx);
    }

    /// Shows the rows passing `list`: starts a scan (or, for an empty list,
    /// goes back to the whole file) and then shows the first page.
    fn run_filters(&mut self, list: Vec<Condition>, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &mut self.screen else {
            return;
        };
        let previous = std::mem::replace(&mut v.filters, list.clone());
        let old_scan = v.scan.take();
        // Keep what is on screen; a scan that never showed a page is dropped.
        if v.saved.is_none() {
            v.saved = Some(Saved {
                filters: previous,
                scan: old_scan,
                pager: v.pager,
            });
        }
        v._poll = None;
        v.page_error = None;

        if list.is_empty() {
            v.saved = None;
            v.pager = Pager::new(v.file.num_rows(), MAX_PAGE_ROWS);
            self.load_page(0, true, window, cx);
            cx.notify();
            return;
        }
        let filter = match Filter::new(v.file.schema(), list) {
            Ok(filter) => filter,
            Err(e) => {
                v.page_error = Some(e.message(i18n::lang()).to_string());
                self.cancel_scan(window, cx);
                return;
            }
        };
        v.scan = Some(ActiveScan {
            scan: FilterScan::start(v.file.clone(), filter),
            progress: ScanProgress::default(),
            shown: false,
        });
        self.start_poll(window, cx);
        cx.notify();
    }

    fn start_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let more = this
                    .update_in(cx, |this, window, cx| this.poll_scan(window, cx))
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        });
        if let Screen::Viewer(v) = &mut self.screen {
            v._poll = Some(task);
        }
    }

    /// Takes the scan's progress; shows the first page as soon as it is
    /// known. Returns whether to keep polling.
    fn poll_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Screen::Viewer(v) = &mut self.screen else {
            return false;
        };
        let Some(active) = &mut v.scan else {
            return false;
        };
        let p = active.scan.progress();
        let size = MAX_PAGE_ROWS as u64;
        if let Some(e) = &p.error {
            v.page_error = Some(format!(
                "{}: {}",
                t(T::FilterFailed),
                e.message(i18n::lang())
            ));
        }
        let first = !active.shown && (p.ready >= size || p.done);
        // Until its first page shows, the table and pager keep what was there.
        if active.shown || first {
            v.pager.total_rows = if p.done {
                p.found
            } else {
                p.ready / size * size
            };
            v.pager.counting = !p.done;
        }
        let more = !p.done;
        active.progress = p;
        if first {
            active.shown = true;
            v.saved = None;
            v.pager.current = 0;
            self.load_page(0, true, window, cx);
        }
        cx.notify();
        more
    }

    /// "Отменить" while a filter is being applied: back to what was shown.
    fn cancel_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &mut self.screen else {
            return;
        };
        let Some(saved) = v.saved.take() else {
            return;
        };
        if let Some(active) = v.scan.take() {
            active.scan.cancel();
        }
        v._poll = None;
        v.filters = saved.filters;
        v.pager = saved.pager;
        let counting = saved.scan.as_ref().is_some_and(|s| !s.progress.done);
        v.scan = saved.scan;
        if counting {
            self.start_poll(window, cx);
        }
        cx.notify();
    }

    /// Debug builds: `PARKETER_DEBUG_FILTER="id > 5; editor:name contains x"`
    /// applies conditions and fills the filter row, for checking the UI
    /// without typing.
    #[cfg(debug_assertions)]
    fn debug_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(spec) = std::env::var("PARKETER_DEBUG_FILTER") else {
            return;
        };
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        let schema = v.file.schema().clone();
        let parse = |text: &str| -> Option<Condition> {
            let mut parts = text.trim().splitn(3, ' ');
            let column = schema.index_of(parts.next()?).ok()?;
            let op = match parts.next()? {
                "=" => parketer_core::Op::Eq,
                "!=" => parketer_core::Op::Ne,
                ">" => parketer_core::Op::Gt,
                ">=" => parketer_core::Op::Ge,
                "<" => parketer_core::Op::Lt,
                "<=" => parketer_core::Op::Le,
                "contains" => parketer_core::Op::Contains,
                "null" => parketer_core::Op::IsNull,
                "notnull" => parketer_core::Op::NotNull,
                _ => return None,
            };
            Some(Condition::new(column, op, parts.next().unwrap_or_default()))
        };
        let mut list = Vec::new();
        let mut editor = None;
        for item in spec.split(';') {
            match item.trim().strip_prefix("editor:") {
                Some(rest) => editor = parse(rest),
                None => list.extend(parse(item)),
            }
        }
        if !list.is_empty() {
            self.run_filters(list, window, cx);
        }
        if let Some(c) = editor {
            self.open_filter_editor(window, cx);
            if let Screen::Viewer(v) = &mut self.screen
                && let Some(e) = &mut v.editor
            {
                e.column
                    .update(cx, |s, cx| s.set_selected_value(&c.column, window, cx));
                e.column_changed(window, cx);
                let op = parketer_core::Op::ALL
                    .iter()
                    .position(|o| *o == c.op)
                    .unwrap_or(0);
                e.op.update(cx, |s, cx| s.set_selected_value(&op, window, cx));
                e.value
                    .update(cx, |i, cx| i.set_value(c.value.clone(), window, cx));
                e.validate(cx);
            }
        }
    }

    // ----- export --------------------------------------------------------

    pub(crate) fn export_status(&self) -> Option<&ExportStatus> {
        self.export.as_ref()
    }

    fn export_running(&self) -> bool {
        matches!(self.export, Some(ExportStatus::Running(_)))
    }

    fn open_export_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_running() {
            return;
        }
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        let (path, rows) = (v.path.clone(), v.file.num_rows());
        export::open_dialog(&path, rows, ExportFormat::Csv, window, cx);
    }

    /// Debug builds: `PARKETER_DEBUG_EXPORT=dialog` (or `dialog:xlsx`) opens
    /// the dialog, `csv:/path/out.csv` starts an export at once.
    #[cfg(debug_assertions)]
    fn debug_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(spec) = std::env::var("PARKETER_DEBUG_EXPORT") else {
            return;
        };
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        let (kind, rest) = spec.split_once(':').unwrap_or((spec.as_str(), ""));
        let format_of = |name: &str| {
            ExportFormat::ALL
                .into_iter()
                .find(|f| f.extension() == name)
        };
        if kind == "dialog" {
            let format = format_of(rest).unwrap_or_default();
            let (path, rows) = (v.path.clone(), v.file.num_rows());
            export::open_dialog(&path, rows, format, window, cx);
        } else if let Some(format) = format_of(kind) {
            self.start_export(format, PathBuf::from(rest), window, cx);
        }
    }

    pub(crate) fn start_export(
        &mut self,
        format: ExportFormat,
        target: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_running() {
            return;
        }
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        let export = Export::start(v.file.clone(), target, ExportOptions::new(format));
        self.export = Some(ExportStatus::Running(Running::new(export)));
        self._export_poll = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(export::POLL_EVERY).await;
                let more = this
                    .update_in(cx, |this, _, cx| this.poll_export(cx))
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Takes the export's progress; returns whether to keep polling.
    fn poll_export(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(ExportStatus::Running(run)) = &mut self.export else {
            return false;
        };
        run.progress = run.export.progress();
        cx.notify();
        let Some(outcome) = run.progress.outcome.clone() else {
            return true;
        };
        self.export = match outcome {
            ExportOutcome::Saved => Some(ExportStatus::Saved(run.export.target().to_path_buf())),
            ExportOutcome::Cancelled => None,
            ExportOutcome::Failed(e) => {
                eprintln!("parketer: export failed: {e}");
                Some(ExportStatus::Failed(i18n::export_error(&e, i18n::lang())))
            }
        };
        false
    }

    pub(crate) fn cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Some(ExportStatus::Running(run)) = &self.export {
            run.export.cancel();
            cx.notify();
        }
    }

    pub(crate) fn dismiss_export(&mut self, cx: &mut Context<Self>) {
        if !self.export_running() {
            self.export = None;
            cx.notify();
        }
    }

    /// Whether the window may close now; during an export, asks instead.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.export_running() {
            return true;
        }
        self.confirm_close(window, cx);
        false
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(window, cx) {
            window.remove_window();
        }
    }

    /// «Экспорт ещё идёт. Остановить и закрыть?»
    fn confirm_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let theme = cx.theme();
            let this = this.clone();
            dialog.title(t(T::CloseDuringExport)).w(px(460.)).child(
                v_flex()
                    .gap_4()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(t(T::CloseDuringExportHint)),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("keep-exporting")
                                    .label(t(T::KeepExporting))
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("stop-and-close")
                                    .danger()
                                    .label(t(T::StopAndClose))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        this.update(cx, |this, cx| this.stop_and_close(window, cx))
                                            .ok();
                                    }),
                            ),
                    ),
            )
        });
    }

    /// Cancels the export and closes the window once its partial file is
    /// deleted (within one batch; an Excel file being packed finishes first).
    fn stop_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ExportStatus::Running(run)) = &self.export else {
            window.remove_window();
            return;
        };
        run.export.cancel();
        self._export_poll = None;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let ended = this
                    .read_with(cx, |this, _| match &this.export {
                        Some(ExportStatus::Running(run)) => run.export.progress().outcome.is_some(),
                        _ => true,
                    })
                    .unwrap_or(true);
                if ended {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            this.update_in(cx, |this, window, _| {
                this.export = None;
                window.remove_window();
            })
            .ok();
        })
        .detach();
    }

    // ----- disk changes --------------------------------------------------

    fn check_disk(&mut self, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &mut self.screen else {
            return;
        };
        let now = Stamp::of(&v.path);
        let change = match now {
            None => Some(DiskChange::Deleted),
            Some(s) if Some(s) != v.stamp => Some(DiskChange::Modified),
            _ => None,
        };
        if change.is_some() && change != v.change {
            v.change = change;
            cx.notify();
        }
    }

    // ----- copying and the value card -------------------------------------

    fn selected_cell(&self, cx: &App) -> Option<(usize, usize)> {
        let Screen::Viewer(v) = &self.screen else {
            return None;
        };
        let table = v.table.read(cx);
        table.right_clicked_cell().or_else(|| table.selected_cell())
    }

    fn copy_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, col)) = self.selected_cell(cx) else {
            return;
        };
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        // NULL copies as an empty string.
        let text = v
            .table
            .read(cx)
            .delegate()
            .full_value(row, col)
            .unwrap_or_default();
        copy_to_clipboard(text, window, cx);
    }

    fn copy_row_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        let table = v.table.read(cx);
        let row = table
            .right_clicked_cell()
            .or_else(|| table.selected_cell())
            .map(|(r, _)| r)
            .or_else(|| table.right_clicked_row())
            .or_else(|| table.selected_row());
        if let Some(json) = row.and_then(|r| table.delegate().row_json(r)) {
            copy_to_clipboard(json, window, cx);
        }
    }

    fn open_card(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Viewer(v) = &self.screen else {
            return;
        };
        let delegate = v.table.read(cx).delegate();
        let (title, type_name): (SharedString, SharedString) = if col == 0 {
            (t(T::RowNumber).into(), "".into())
        } else {
            let meta = &delegate.columns[col - 1];
            (meta.name.clone(), meta.type_name.clone())
        };
        let full = delegate.full_value(row, col);
        // The row's place in the file, also in filter mode.
        let row_number = delegate.row_number(row) + 1;
        let shown: Option<SharedString> = full.as_ref().map(|s| {
            if s.chars().count() > CARD_CHARS {
                s.chars().take(CARD_CHARS).collect::<String>().into()
            } else {
                s.clone().into()
            }
        });
        let truncated = full
            .as_ref()
            .is_some_and(|s| s.chars().count() > CARD_CHARS);
        let copy_text = full.unwrap_or_default();

        window.open_dialog(cx, move |dialog, _, cx| {
            let theme = cx.theme();
            let copy_text = copy_text.clone();
            dialog.title(title.clone()).w(px(680.)).child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{type_name} · {} {}",
                                t(T::RowNumber),
                                i18n::number(row_number, i18n::lang())
                            )),
                    )
                    .child(
                        div()
                            .id("card-value")
                            .max_h(px(420.))
                            .overflow_y_scroll()
                            .p_3()
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_sm()
                            .whitespace_normal()
                            .map(|d| match &shown {
                                Some(text) => d.child(text.clone()),
                                None => d
                                    .italic()
                                    .text_color(theme.muted_foreground)
                                    .child(t(T::Null)),
                            }),
                    )
                    .when(truncated, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(t(T::ValueTruncated)),
                        )
                    })
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("card-copy")
                                    .icon(IconName::Copy)
                                    .label(t(T::Copy))
                                    .primary()
                                    .on_click(move |_, window, cx| {
                                        copy_to_clipboard(copy_text.clone(), window, cx);
                                    }),
                            )
                            .child(
                                Button::new("card-close")
                                    .label(t(T::Close))
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            ),
                    ),
            )
        });
    }

    // ----- actions -------------------------------------------------------

    fn on_open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_open(window, cx);
    }

    fn on_toggle_schema(&mut self, _: &ToggleSchema, _: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Viewer(v) = &mut self.screen {
            v.schema_open = !v.schema_open;
            cx.notify();
        }
    }

    fn on_focus_page(&mut self, _: &FocusPageInput, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Viewer(v) = &self.screen {
            v.page_input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
    }

    fn on_prev(&mut self, _: &PrevPage, window: &mut Window, cx: &mut Context<Self>) {
        self.step_page(|p| p.current.saturating_sub(1), window, cx);
    }

    fn on_next(&mut self, _: &NextPage, window: &mut Window, cx: &mut Context<Self>) {
        self.step_page(|p| p.current + 1, window, cx);
    }

    fn on_first(&mut self, _: &FirstPage, window: &mut Window, cx: &mut Context<Self>) {
        self.step_page(|_| 0, window, cx);
    }

    fn on_last(&mut self, _: &LastPage, window: &mut Window, cx: &mut Context<Self>) {
        self.step_page(|p| p.last(), window, cx);
    }

    fn on_add_filter(&mut self, _: &AddFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.open_filter_editor(window, cx);
    }

    fn on_close(&mut self, _: &CloseWindow, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close(window, cx);
    }

    fn on_export(&mut self, _: &ExportFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_export_dialog(window, cx);
    }

    fn on_shortcuts(&mut self, _: &ShowShortcuts, window: &mut Window, cx: &mut Context<Self>) {
        if !window.has_active_dialog(cx) {
            menu::open_shortcuts(window, cx);
        }
    }

    fn on_file_info(&mut self, _: &ShowFileInfo, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Viewer(v) = &self.screen
            && !window.has_active_dialog(cx)
        {
            let file = v.file.clone();
            file_info::open(&file, window, cx);
        }
    }

    fn on_copy_value(&mut self, _: &CopyValue, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_value(window, cx);
    }

    fn on_copy_row(&mut self, _: &CopyRowJson, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_row_json(window, cx);
    }
}

pub(crate) fn copy_to_clipboard(text: String, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    window.push_notification(t(T::Copied), cx);
}

/// Absolute, normalised path, so that the folder and recent files are
/// right for relative command-line arguments.
fn absolute(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path)
        .or_else(|_| std::path::absolute(&path))
        .unwrap_or(path)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

// ----- rendering -------------------------------------------------------------

impl Render for ParketerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (background, foreground) = (cx.theme().background, cx.theme().foreground);
        let body = match &self.screen {
            Screen::Empty => self.render_empty(cx).into_any_element(),
            Screen::Loading { path, slow } => render_loading(path, *slow, cx).into_any_element(),
            Screen::Error {
                path,
                error,
                details_open,
            } => render_error(path, error, *details_open, cx).into_any_element(),
            Screen::Viewer(_) => self.render_viewer(window, cx).into_any_element(),
        };

        div()
            .id("parketer-root")
            .track_focus(&self.focus)
            .key_context("ParketerWindow")
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .on_action(cx.listener(Self::on_open))
            .on_action(cx.listener(Self::on_toggle_schema))
            .on_action(cx.listener(Self::on_focus_page))
            .on_action(cx.listener(Self::on_prev))
            .on_action(cx.listener(Self::on_next))
            .on_action(cx.listener(Self::on_first))
            .on_action(cx.listener(Self::on_last))
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::on_add_filter))
            .on_action(cx.listener(Self::on_export))
            .on_action(cx.listener(Self::on_shortcuts))
            .on_action(cx.listener(Self::on_file_info))
            .on_action(cx.listener(Self::on_copy_value))
            .on_action(cx.listener(Self::on_copy_row))
            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                style
                    .bg(cx.theme().drop_target)
                    .border_2()
                    .border_color(cx.theme().primary)
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.open_paths(paths.paths().to_vec(), window, cx);
            }))
            .when(titlebar::is_client_decorated(window), |this| {
                this.child(titlebar::render(self.title.clone(), window, cx))
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    // The viewer has the gear in its toolbar; empty and error
                    // screens keep it in the corner.
                    .when(self.is_free(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_3()
                                .right_4()
                                .flex()
                                .gap_2()
                                .children(update::button("update", cx))
                                .child(menu::settings_button("settings")),
                        )
                    }),
            )
    }
}

impl ParketerWindow {
    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = i18n::lang();
        let today = chrono::Local::now().date_naive();
        let recent = cx.global::<AppState>().recent.entries.clone();

        let drop_zone = v_flex()
            .w(px(640.))
            .items_center()
            .gap_4()
            .px_10()
            .py(px(56.))
            .border_2()
            .border_dashed()
            .border_color(theme.border)
            .rounded(px(16.))
            .bg(theme.secondary.opacity(0.5))
            .child(
                Icon::new(IconName::FileDown)
                    .size(px(48.))
                    .text_color(theme.primary),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(T::DropTitle)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(t(T::DropHint)),
            )
            .child(
                Button::new("open-file")
                    .primary()
                    .large()
                    .mt_2()
                    .label(t(T::OpenFile))
                    .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t(T::OrCtrlO)),
            );

        let recent_list = (!recent.is_empty()).then(|| {
            v_flex()
                .w(px(640.))
                .gap_1()
                .child(
                    div()
                        .ml_3()
                        .mb_2()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(t(T::RecentFiles)),
                )
                .children(recent.into_iter().enumerate().map(|(ix, entry)| {
                    let folder = entry
                        .path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let when = chrono::DateTime::from_timestamp(entry.opened_at, 0)
                        .map(|d| d.with_timezone(&chrono::Local).date_naive())
                        .map(|d| i18n::day(d, today, lang))
                        .unwrap_or_default();
                    let path = entry.path.clone();
                    h_flex()
                        .id(("recent", ix))
                        .justify_between()
                        .px_3()
                        .py(px(10.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.secondary_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_path(path.clone(), window, cx);
                        }))
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(file_name(&entry.path)),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(folder),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .pl_4()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{} · {when}", i18n::bytes(entry.size, lang))),
                        )
                }))
        });

        v_flex()
            .id("empty-screen")
            .size_full()
            .overflow_y_scroll()
            .items_center()
            .justify_center()
            .gap_10()
            .p_10()
            .child(drop_zone)
            .children(recent_list)
    }

    fn render_viewer(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Screen::Viewer(v) = &self.screen else {
            unreachable!()
        };
        let theme = cx.theme().clone();
        let lang = i18n::lang();
        let running = self.export_running();
        let export_bar = self.render_export_bar(cx);

        let toolbar = h_flex()
            .h(px(52.))
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("toggle-schema")
                    .outline()
                    .icon(if v.schema_open {
                        IconName::PanelLeftClose
                    } else {
                        IconName::PanelLeftOpen
                    })
                    .tooltip(t(T::ToggleSchema))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_toggle_schema(&ToggleSchema, window, cx)
                    })),
            )
            .child(
                v_flex()
                    .ml_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(v.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} · {}",
                                v.path
                                    .parent()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_default(),
                                i18n::bytes(v.file.info().file_bytes, lang)
                            )),
                    ),
            )
            .child(div().flex_1())
            .child(
                Button::new("file-info")
                    .outline()
                    .icon(IconName::Info)
                    .tooltip(t(T::FileInfoTip))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_file_info(&ShowFileInfo, window, cx)
                    })),
            )
            .child(
                Button::new("open")
                    .outline()
                    .label(t(T::OpenEllipsis))
                    .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
            )
            .children(update::button("update", cx))
            .child(menu::settings_button("settings"))
            .child(
                Button::new("export")
                    .primary()
                    .label(t(T::ExportEllipsis))
                    .disabled(running)
                    .tooltip(if running {
                        t(T::ExportRunning)
                    } else {
                        t(T::ExportTip)
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_export_dialog(window, cx)),
                    ),
            );

        let banner = v.change.map(|change| {
            h_flex()
                .flex_shrink_0()
                .gap_3()
                .px_4()
                .py_2()
                .bg(theme.warning.opacity(0.18))
                .border_b_1()
                .border_color(theme.warning.opacity(0.5))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size_4()
                        .text_color(theme.warning),
                )
                .child(div().flex_1().text_sm().child(match change {
                    DiskChange::Modified => t(T::FileChanged),
                    DiskChange::Deleted => t(T::FileDeleted),
                }))
                .child(
                    Button::new("reopen")
                        .small()
                        .outline()
                        .icon(IconName::RefreshCw)
                        .label(t(T::Reopen))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Screen::Viewer(v) = &this.screen {
                                let path = v.path.clone();
                                this.open_path(path, window, cx);
                            }
                        })),
                )
        });

        let schema_panel = if v.schema_open {
            Some(self.render_schema(v, &theme, cx))
        } else {
            None
        };

        let filter_bar = self.render_filter_bar(v, &theme, cx);
        let applying = v
            .scan
            .as_ref()
            .filter(|s| !s.shown)
            .map(|s| s.progress.percent());
        let nothing_found = !v.filters.is_empty()
            && v.scan.as_ref().is_some_and(|s| s.shown && s.progress.done)
            && v.pager.total_rows == 0;

        let content = if nothing_found {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(theme.muted_foreground)
                .child(
                    Icon::new(IconName::FunnelX)
                        .size(px(40.))
                        .text_color(theme.muted_foreground),
                )
                .child(div().text_lg().child(t(T::NothingFound)))
                .child(
                    Button::new("reset-filters-empty")
                        .outline()
                        .label(t(T::ResetFilters))
                        .on_click(cx.listener(|this, _, w, cx| this.reset_filters(w, cx))),
                )
                .into_any_element()
        } else if v.pager.total_rows == 0 && v.filters.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(
                    Icon::new(IconName::Inbox)
                        .size(px(40.))
                        .text_color(theme.muted_foreground),
                )
                .child(div().mt_2().text_lg().child(t(T::NoRows)))
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    DataTable::new(&v.table)
                        .stripe(true)
                        .bordered(false)
                        .header_row_height(px(46.)),
                )
                .when_some(applying, |d, percent| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.background.opacity(0.7))
                            .child(
                                h_flex()
                                    .gap_3()
                                    .px_4()
                                    .py_3()
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(theme.popover)
                                    .child(Spinner::new())
                                    .child(
                                        div().text_sm().child(i18n::applying_filter(percent, lang)),
                                    )
                                    .child(
                                        Button::new("cancel-scan")
                                            .small()
                                            .outline()
                                            .label(t(T::CancelScan))
                                            .on_click(cx.listener(|this, _, w, cx| {
                                                this.cancel_scan(w, cx)
                                            })),
                                    ),
                            ),
                    )
                })
                .when(v.loading_slow && applying.is_none(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.background.opacity(0.6))
                            .child(
                                h_flex()
                                    .gap_3()
                                    .px_4()
                                    .py_3()
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(theme.popover)
                                    .child(Spinner::new())
                                    .child(div().text_sm().child(t(T::LoadingPage))),
                            ),
                    )
                })
                .into_any_element()
        };

        let error_line = v.page_error.clone().map(|e| {
            div()
                .flex_shrink_0()
                .px_4()
                .py_1()
                .text_sm()
                .text_color(theme.danger)
                .child(format!("{}: {e}", t(T::PageReadError)))
        });

        let pager = &v.pager;
        let footer = h_flex()
            .h(px(48.))
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(pager.status_text(lang))
            .child(div().flex_1())
            .child(
                Button::new("first")
                    .outline()
                    .small()
                    .icon(IconName::ChevronsLeft)
                    .tooltip(t(T::FirstPage))
                    .disabled(pager.is_first())
                    .on_click(cx.listener(|this, _, w, cx| this.on_first(&FirstPage, w, cx))),
            )
            .child(
                Button::new("prev")
                    .outline()
                    .small()
                    .icon(IconName::ChevronLeft)
                    .tooltip(t(T::PrevPage))
                    .disabled(pager.is_first())
                    .on_click(cx.listener(|this, _, w, cx| this.on_prev(&PrevPage, w, cx))),
            )
            .child(t(T::Page))
            .child(div().w(px(84.)).child(Input::new(&v.page_input).small()))
            .child(format!("{} {}", t(T::Of), pager.page_count_text(lang)))
            .child(
                Button::new("next")
                    .outline()
                    .small()
                    .icon(IconName::ChevronRight)
                    .tooltip(t(T::NextPage))
                    .disabled(pager.is_last())
                    .on_click(cx.listener(|this, _, w, cx| this.on_next(&NextPage, w, cx))),
            )
            .child(
                Button::new("last")
                    .outline()
                    .small()
                    .icon(IconName::ChevronsRight)
                    .tooltip(t(T::LastPage))
                    .disabled(pager.is_last())
                    .on_click(cx.listener(|this, _, w, cx| this.on_last(&LastPage, w, cx))),
            );

        v_flex().size_full().child(toolbar).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .children(schema_panel)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .children(banner)
                        .child(filter_bar)
                        .child(content)
                        .children(error_line)
                        .children(export_bar)
                        .child(footer),
                ),
        )
    }

    fn render_filter_bar(
        &self,
        v: &Viewer,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = i18n::lang();
        let schema = v.file.schema();
        let chips = v.filters.iter().enumerate().map(|(i, c)| {
            h_flex()
                .id(("filter-chip", i))
                .flex_shrink_0()
                .gap_1()
                .pl_3()
                .pr_1()
                .h(px(28.))
                .rounded_full()
                .border_1()
                .border_color(theme.primary.opacity(0.35))
                .bg(theme.primary.opacity(0.1))
                .text_sm()
                .child(
                    div()
                        .max_w(px(360.))
                        .truncate()
                        .child(filters::chip_text(schema, c, lang)),
                )
                .child(
                    Button::new(("remove-filter", i))
                        .ghost()
                        .xsmall()
                        .rounded_full()
                        .icon(IconName::X)
                        .tooltip(t(T::RemoveFilter))
                        .on_click(cx.listener(move |this, _, w, cx| this.remove_filter(i, w, cx))),
                )
        });

        let found = (!v.filters.is_empty()).then(|| {
            let text = match &v.scan {
                Some(s) if s.progress.done => i18n::number(s.progress.found, lang),
                Some(s) => format!(
                    "{} {}",
                    t(T::Counting),
                    i18n::percent(s.progress.percent(), lang)
                ),
                None => String::new(),
            };
            h_flex()
                .flex_shrink_0()
                .gap_2()
                .text_sm()
                .child(div().text_color(theme.muted_foreground).child(t(T::Found)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(text))
                .child(
                    Button::new("reset-filters")
                        .ghost()
                        .small()
                        .label(t(T::Reset))
                        .on_click(cx.listener(|this, _, w, cx| this.reset_filters(w, cx))),
                )
        });

        let bar = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .children(chips)
            .child(
                Button::new("add-filter")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .label(t(T::AddFilter))
                    .tooltip(t(T::AddFilterTip))
                    .on_click(cx.listener(|this, _, w, cx| this.open_filter_editor(w, cx))),
            )
            .child(div().flex_1())
            .children(found);

        let editor = v.editor.as_ref().map(|e| {
            let ready = {
                let c = e.condition(cx);
                e.error.is_none()
                    && (!c.op.needs_value()
                        || e.uses_flag(cx)
                        || parketer_core::filter::check(schema, &c).is_ok())
            };
            let needs_value = e.selected_op(cx).needs_value();
            let uses_flag = e.uses_flag(cx);
            let error = e.error;
            h_flex()
                .key_context("FilterEditor")
                .on_action(cx.listener(|this, _: &CancelFilterEditor, w, cx| {
                    this.close_filter_editor(w, cx)
                }))
                .flex_shrink_0()
                .flex_wrap()
                .gap_2()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.secondary.opacity(0.5))
                .child(
                    div().w(px(220.)).child(
                        Select::new(&e.column)
                            .small()
                            .menu_width(px(280.))
                            .search_placeholder(t(T::SearchColumn)),
                    ),
                )
                .child(div().w(px(140.)).child(Select::new(&e.op).small()))
                .when(needs_value && uses_flag, |row| {
                    row.child(div().w(px(110.)).child(Select::new(&e.flag).small()))
                })
                .when(needs_value && !uses_flag, |row| {
                    row.child(
                        div()
                            .w(px(260.))
                            .rounded(theme.radius)
                            .when(error.is_some(), |d| d.border_1().border_color(theme.danger))
                            .child(Input::new(&e.value).small()),
                    )
                })
                .child(
                    Button::new("apply-filter")
                        .primary()
                        .small()
                        .label(t(T::Apply))
                        .disabled(!ready)
                        .on_click(cx.listener(|this, _, w, cx| this.apply_filter_editor(w, cx))),
                )
                .child(
                    Button::new("cancel-filter")
                        .ghost()
                        .small()
                        .label(t(T::Cancel))
                        .on_click(cx.listener(|this, _, w, cx| this.close_filter_editor(w, cx))),
                )
                .when_some(error, |row, error| {
                    row.child(div().text_sm().text_color(theme.danger).child(error))
                })
        });

        v_flex()
            .flex_shrink_0()
            .child(bar)
            .children(editor)
            .into_any_element()
    }

    fn render_schema(
        &self,
        v: &Viewer,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = i18n::lang();
        let mut rows = Vec::new();
        for (ix, node) in v.schema.iter().enumerate() {
            schema_rows(node, ix.to_string(), 0, &v.expanded, theme, cx, &mut rows);
        }
        v_flex()
            .id("schema")
            .w(px(260.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                v_flex()
                    .gap(px(6.))
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(t(T::Schema)),
                    )
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::number(v.file.num_rows(), lang)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(i18n::rows_word(v.file.num_rows(), lang)),
                            ),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        i18n::file_summary(
                            v.file.info().schema.len(),
                            &v.file.info().compression,
                            lang,
                        ),
                    )),
            )
            .child(v_flex().p_2().children(rows))
            .into_any_element()
    }
}

/// Rows of the schema tree for `node` and, if expanded, its children.
fn schema_rows(
    node: &TypeNode,
    key: String,
    depth: usize,
    expanded: &HashSet<String>,
    theme: &gpui_kit::component::Theme,
    cx: &mut Context<ParketerWindow>,
    out: &mut Vec<AnyElement>,
) {
    let lang = i18n::lang();
    let has_children = !node.children.is_empty();
    let open = expanded.contains(&key);
    let toggle_key = key.clone();
    let mut tooltip = node.type_name.clone();
    if let Some(pq) = &node.parquet_type {
        tooltip.push_str("\n\n");
        tooltip.push_str(pq);
    }
    out.push(
        h_flex()
            .id(SharedString::from(format!("col-{key}")))
            .items_start()
            .gap_1()
            .pl(px(8. + depth as f32 * 14.))
            .pr_2()
            .py_2()
            .rounded(px(6.))
            .hover(|s| s.bg(theme.sidebar_accent))
            .when(has_children, |row| {
                row.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Screen::Viewer(v) = &mut this.screen {
                            if !v.expanded.remove(&toggle_key) {
                                v.expanded.insert(toggle_key.clone());
                            }
                            cx.notify();
                        }
                    }))
            })
            .child(
                div()
                    .w_4()
                    .flex_shrink_0()
                    .pt(px(2.))
                    .when(has_children, |d| {
                        d.child(
                            Icon::new(if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size_3()
                            .text_color(theme.muted_foreground),
                        )
                    }),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .font_family(theme.mono_font_family.clone())
                            .child(node.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {}", node.label(lang), node.type_name)),
                    ),
            )
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            })
            .into_any_element(),
    );
    if has_children && open {
        for (ix, child) in node.children.iter().enumerate() {
            schema_rows(
                child,
                format!("{key}/{ix}"),
                depth + 1,
                expanded,
                theme,
                cx,
                out,
            );
        }
    }
}

fn render_loading(path: &Path, slow: bool, cx: &mut Context<ParketerWindow>) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .when(slow, |d| {
            d.child(Spinner::new().large())
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(t(T::Opening)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(file_name(path)),
                )
        })
}

fn render_error(
    path: &Path,
    error: &ParketerError,
    details_open: bool,
    cx: &mut Context<ParketerWindow>,
) -> impl IntoElement {
    let theme = cx.theme();
    let lang = i18n::lang();
    let size = std::fs::metadata(path).ok().map(|m| m.len());
    let mut details = format!(
        "{:?}: {}\n{}: {}",
        error.kind,
        error.details,
        t(T::PathLabel),
        path.display()
    );
    if let Some(size) = size {
        details.push_str(&format!(
            "\n{}: {}",
            t(T::SizeLabel),
            i18n::byte_count(size, lang)
        ));
    }
    let copy_details = details.clone();

    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_10()
        .child(
            v_flex()
                .w(px(560.))
                .items_center()
                .gap_4()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(48.))
                        .text_color(theme.warning),
                )
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(T::ErrorTitle)),
                )
                .child(
                    div()
                        .text_center()
                        .text_color(theme.muted_foreground)
                        .child(i18n::error_sentence(error.kind, &file_name(path), lang)),
                )
                .child(
                    h_flex()
                        .mt_2()
                        .gap_2()
                        .child(
                            Button::new("open-another")
                                .primary()
                                .large()
                                .label(t(T::OpenAnother))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.prompt_open(window, cx)),
                                ),
                        )
                        .child(
                            Button::new("details")
                                .outline()
                                .large()
                                .label(if details_open {
                                    t(T::HideDetails)
                                } else {
                                    t(T::Details)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Screen::Error { details_open, .. } = &mut this.screen {
                                        *details_open = !*details_open;
                                        cx.notify();
                                    }
                                })),
                        ),
                )
                .when(details_open, |d| {
                    d.child(
                        v_flex()
                            .w_full()
                            .mt_2()
                            .gap_3()
                            .p_3()
                            .rounded(px(8.))
                            .bg(theme.muted)
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .whitespace_normal()
                                    .child(details),
                            )
                            .child(
                                Button::new("copy-details")
                                    .small()
                                    .outline()
                                    .icon(IconName::Copy)
                                    .label(t(T::CopyDetails))
                                    .on_click(move |_, window, cx| {
                                        copy_to_clipboard(copy_details.clone(), window, cx);
                                    }),
                            ),
                    )
                }),
        )
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::sync::Arc as StdArc;

    use arrow::array::{ArrayRef, BooleanArray, Int64Array, RecordBatch, StringArray};
    use gpui_kit::{TestAppContext, VisualTestContext};
    use parquet::arrow::ArrowWriter;

    use super::*;
    // `gpui_kit::*` exports a `test` macro; keep the built-in one for `#[test]`.
    #[allow(unused_imports)]
    use core::prelude::v1::test;

    fn write_file(dir: &Path, rows: i64) -> PathBuf {
        let path = dir.join("t.parquet");
        let ids: Vec<i64> = (0..rows).collect();
        let names: StringArray = ids
            .iter()
            .map(|i| (i % 5 != 0).then(|| format!("имя {i}")))
            .collect();
        let batch = RecordBatch::try_from_iter([
            ("id", StdArc::new(Int64Array::from(ids)) as ArrayRef),
            ("name", StdArc::new(names) as ArrayRef),
        ])
        .unwrap();
        let mut writer =
            ArrowWriter::try_new(File::create(&path).unwrap(), batch.schema(), None).unwrap();
        writer.write(&batch).unwrap();
        writer.close().unwrap();
        path
    }

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::actions::bind_keys(cx);
            AppState::init_in_memory(cx);
            SettingsState::init_in_memory(Default::default(), cx);
        });
    }

    /// Opens the window the way the app does (inside the component Root,
    /// which notifications and dialogs need).
    fn open(
        cx: &mut TestAppContext,
        path: PathBuf,
    ) -> (Entity<ParketerWindow>, &'static mut VisualTestContext) {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let view = cx.new(|cx| ParketerWindow::new(Some(path), window, cx));
                *out.borrow_mut() = Some(view.clone());
                view
            })
            .detach();
        });
        cx.run_until_parked();
        let window = *cx.windows().last().expect("a window");
        let view = slot.borrow_mut().take().expect("view built");
        (view, VisualTestContext::from_window(window, cx).into_mut())
    }

    fn pager(view: &Entity<ParketerWindow>, cx: &mut VisualTestContext) -> Pager {
        view.read_with(cx, |this, _| match &this.screen {
            Screen::Viewer(v) => v.pager,
            _ => panic!("not in viewer"),
        })
    }

    #[gpui_kit::test]
    fn settings_menu_switches_language_and_theme(cx: &mut TestAppContext) {
        use crate::settings::{Settings, ThemeChoice};
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config").join("settings.json");
        cx.update(|cx| SettingsState::init_at(file.clone(), cx));
        let path = write_file(dir.path(), 10);
        let (first, _) = open(cx, path.clone());
        let (second, cx) = open(cx, path);
        cx.run_until_parked();
        let langs = |cx: &mut VisualTestContext| {
            (
                first.read_with(cx, |this, _| this.lang),
                second.read_with(cx, |this, _| this.lang),
            )
        };
        assert_eq!(langs(cx), (Lang::Ru, Lang::Ru));

        // The gear opens the menu; "English" switches every window at once.
        click(cx, "settings");
        assert!(cx.debug_bounds("settings-lang-1").is_some(), "menu open");
        click(cx, "settings-lang-1");
        assert_eq!(i18n::lang(), Lang::En);
        assert_eq!(langs(cx), (Lang::En, Lang::En));
        assert_eq!(t(T::Null), "null");
        assert_eq!(
            Settings::load(&file),
            Settings {
                lang: Lang::En,
                ..Settings::default()
            }
        );

        // Theme: dark, then light, in all windows (the theme is global).
        click(cx, "settings-theme-2");
        assert!(cx.update(|_, cx| cx.theme().mode.is_dark()));
        click(cx, "settings-theme-1");
        assert!(!cx.update(|_, cx| cx.theme().mode.is_dark()));
        assert_eq!(Settings::load(&file).theme, ThemeChoice::Light);

        // Esc closes the menu.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-lang-1").is_none(), "menu closed");

        // Back to Russian from code, as another window would do it.
        cx.update(|_, cx| SettingsState::set_lang(Lang::Ru, cx));
        cx.run_until_parked();
        assert_eq!(langs(cx), (Lang::Ru, Lang::Ru));
        assert_eq!(t(T::Null), "пусто");
    }

    #[gpui_kit::test]
    fn update_button_and_menu(cx: &mut TestAppContext) {
        use crate::update::{Method, Phase, UpdateState};
        setup(cx);
        let release = crate::update::tests::release();
        cx.update(|cx| UpdateState::init_with(Phase::Idle, Method::Manual, cx));
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 10);
        let (_view, cx) = open(cx, path);
        cx.run_until_parked();
        assert!(cx.debug_bounds("update").is_none(), "nothing to update");

        // A newer release: the button appears next to the gear.
        cx.update(|_, cx| {
            UpdateState::init_with(Phase::Available(release), Method::Manual, cx);
            cx.refresh_windows();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("update").is_some(), "update offered");

        // The menu switch turns the automatic check off.
        click(cx, "settings");
        assert!(cx.debug_bounds("settings-check-updates").is_some());
        assert!(cx.update(|_, cx| SettingsState::get(cx).check_updates));
        click(cx, "settings-auto-updates-switch");
        assert!(!cx.update(|_, cx| SettingsState::get(cx).check_updates));
    }

    #[gpui_kit::test]
    fn shortcuts_and_about_windows(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 10);
        let (_view, cx) = open(cx, path);
        cx.run_until_parked();

        // Ctrl+/ opens the shortcuts window, Esc closes it.
        cx.simulate_keystrokes("ctrl-/");
        cx.run_until_parked();
        assert!(cx.debug_bounds("shortcuts").is_some(), "shortcuts shown");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("shortcuts").is_none(), "shortcuts closed");

        // From the menu: shortcuts, then About; the menu closes behind them.
        click(cx, "settings");
        click(cx, "settings-shortcuts");
        assert!(cx.debug_bounds("shortcuts").is_some());
        assert!(cx.debug_bounds("settings-lang-1").is_none());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        click(cx, "settings");
        click(cx, "settings-about");
        assert!(cx.debug_bounds("about").is_some(), "about shown");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("about").is_none(), "about closed");
    }

    /// Every key of the shortcuts window, pressed as a key (not dispatched).
    #[gpui_kit::test]
    fn every_shortcut_works(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 2_500);
        let (view, cx) = open(cx, path);
        cx.run_until_parked();
        let keys = |cx: &mut VisualTestContext, keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
        };
        let page = |cx: &mut VisualTestContext| pager(&view, cx).current;

        keys(cx, "alt-right");
        assert_eq!(page(cx), 1);
        keys(cx, "alt-end");
        assert_eq!(page(cx), 2);
        keys(cx, "alt-left");
        assert_eq!(page(cx), 1);
        keys(cx, "alt-home");
        assert_eq!(page(cx), 0);

        keys(cx, "ctrl-b");
        assert!(!viewer(&view, cx, |v, _| v.schema_open));
        keys(cx, "ctrl-b");
        assert!(viewer(&view, cx, |v, _| v.schema_open));

        keys(cx, "ctrl-g");
        let input = viewer(&view, cx, |v, _| v.page_input.clone());
        assert!(cx.update(|window, cx| input.read(cx).focus_handle(cx).is_focused(window)));
        keys(cx, "backspace 3 enter");
        assert_eq!(page(cx), 2);

        // Ctrl+F opens the filter row, Esc closes it.
        keys(cx, "ctrl-f");
        assert!(viewer(&view, cx, |v, _| v.editor.is_some()));
        keys(cx, "escape");
        assert!(viewer(&view, cx, |v, _| v.editor.is_none()));

        // Ctrl+E opens the export dialog, Esc closes it.
        keys(cx, "ctrl-e");
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        keys(cx, "escape");
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));

        // Ctrl+I opens the file window, Esc closes it.
        keys(cx, "ctrl-i");
        assert!(cx.debug_bounds("file-info").is_some(), "file info shown");
        keys(cx, "escape");
        assert!(cx.debug_bounds("file-info").is_none(), "file info closed");

        // Ctrl+C in the table copies the selected cell.
        let table = viewer(&view, cx, |v, _| v.table.clone());
        cx.update(|window, cx| {
            table.update(cx, |t, cx| t.set_selected_cell(1, 2, cx));
            table.read(cx).focus_handle(cx).focus(window, cx);
        });
        keys(cx, "ctrl-c");
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("имя 2001")
        );

        // Ctrl+O asks for a file.
        keys(cx, "ctrl-o");
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();

        // Ctrl+W closes the window.
        let handle = cx.window_handle();
        keys(cx, "ctrl-w");
        assert!(!cx.windows().contains(&handle));
    }

    #[gpui_kit::test]
    fn title_bar_only_with_client_decorations(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 10);
        let (view, cx) = open(cx, path);
        cx.run_until_parked();

        // Server-side decorations: the compositor draws the frame.
        assert!(cx.debug_bounds("parketer-title").is_none());

        let handle = cx.window_handle();
        cx.simulate_window_decorations_change(
            handle,
            Decorations::Client {
                tiling: Tiling::default(),
            },
        );
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        let title = cx.debug_bounds("parketer-title").expect("title bar drawn");
        let close = cx
            .debug_bounds("parketer-close")
            .expect("close button drawn");
        // Both sit in the bar at the top, below the shadow inset.
        assert!(title.bottom() < px(20.) + titlebar::HEIGHT);
        assert!(close.bottom() < px(20.) + titlebar::HEIGHT);
        assert!(cx.debug_bounds("parketer-maximize").is_some());
        assert_eq!(
            view.read_with(cx, |this, _| this.title.clone()),
            "t.parquet — Parketer"
        );

        // A click on close removes the window.
        let close = cx.debug_bounds("parketer-close").unwrap().center();
        cx.simulate_click(close, Modifiers::none());
        cx.run_until_parked();
        assert!(!cx.windows().contains(&handle));
    }

    /// Lets a running filter scan (real threads) finish and its result show.
    fn settle(view: &Entity<ParketerWindow>, cx: &mut VisualTestContext) {
        for _ in 0..500 {
            cx.executor().advance_clock(POLL_EVERY);
            cx.run_until_parked();
            let done = view.read_with(cx, |this, _| match &this.screen {
                Screen::Viewer(v) => v.scan.as_ref().is_none_or(|s| s.progress.done),
                _ => true,
            });
            if done {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("filter did not finish");
    }

    fn viewer<R>(
        view: &Entity<ParketerWindow>,
        cx: &mut VisualTestContext,
        f: impl FnOnce(&Viewer, &App) -> R,
    ) -> R {
        view.read_with(cx, |this, cx| match &this.screen {
            Screen::Viewer(v) => f(v, cx),
            _ => panic!("not in viewer"),
        })
    }

    #[gpui_kit::test]
    fn filters_from_the_filter_row(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 2_500);
        let (view, cx) = open(cx, path);
        cx.run_until_parked();

        // Ctrl+F opens the row: column "id", condition "=".
        cx.dispatch_action(AddFilter);
        cx.run_until_parked();
        let value = viewer(&view, cx, |v, _| v.editor.as_ref().unwrap().value.clone());

        // A bad value marks the field and keeps "Apply" off.
        cx.update(|window, cx| value.update(cx, |i, cx| i.focus(window, cx)));
        cx.simulate_input("12a");
        cx.run_until_parked();
        assert!(viewer(&view, cx, |v, _| v
            .editor
            .as_ref()
            .unwrap()
            .error
            .is_some()));
        cx.update(|window, cx| view.update(cx, |this, cx| this.apply_filter_editor(window, cx)));
        assert!(viewer(&view, cx, |v, _| v.filters.is_empty()));

        // id = 2007, applied with Enter in the value field.
        cx.update(|window, cx| value.update(cx, |i, cx| i.focus(window, cx)));
        cx.simulate_keystrokes("backspace backspace backspace");
        cx.simulate_input("2007");
        cx.run_until_parked();
        assert!(viewer(&view, cx, |v, _| v
            .editor
            .as_ref()
            .unwrap()
            .error
            .is_none()));
        cx.simulate_keystrokes("enter");
        settle(&view, cx);
        viewer(&view, cx, |v, cx| {
            assert!(v.editor.is_none());
            assert_eq!(v.filters.len(), 1);
            assert_eq!((v.pager.total_rows, v.pager.counting), (1, false));
            let page = &v.table.read(cx).delegate().data.as_ref().unwrap().page;
            assert_eq!(page.num_rows(), 1);
            // The row number is the row's place in the file.
            assert_eq!(page.row_number(0), 2007);
        });

        // Two conditions: id >= 1000 and name is empty (every 5th row).
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let list = vec![
                    Condition::new(0, parketer_core::Op::Ge, "1000"),
                    Condition::new(1, parketer_core::Op::IsNull, ""),
                ];
                this.run_filters(list, window, cx)
            })
        });
        settle(&view, cx);
        assert_eq!(viewer(&view, cx, |v, _| v.pager.total_rows), 300);
        assert_eq!(viewer(&view, cx, |v, _| v.pager.page_count()), 1);

        // Nothing found, then back to the whole file.
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.run_filters(
                    vec![Condition::new(0, parketer_core::Op::Lt, "0")],
                    window,
                    cx,
                )
            })
        });
        settle(&view, cx);
        assert_eq!(viewer(&view, cx, |v, _| v.pager.total_rows), 0);
        cx.update(|window, cx| view.update(cx, |this, cx| this.remove_filter(0, window, cx)));
        cx.run_until_parked();
        viewer(&view, cx, |v, cx| {
            assert!(v.filters.is_empty() && v.scan.is_none());
            assert_eq!(v.pager.total_rows, 2_500);
            let page = &v.table.read(cx).delegate().data.as_ref().unwrap().page;
            assert_eq!(page.row_number(0), 0);
        });

        // Escape closes the row without applying.
        cx.dispatch_action(AddFilter);
        cx.run_until_parked();
        assert!(viewer(&view, cx, |v, _| v.editor.is_some()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(viewer(&view, cx, |v, _| v.editor.is_none() && v.filters.is_empty()));
    }

    /// Lets a running export (real threads) end.
    fn settle_export(view: &Entity<ParketerWindow>, cx: &mut VisualTestContext) {
        for _ in 0..2000 {
            cx.executor().advance_clock(export::POLL_EVERY);
            cx.run_until_parked();
            if !view.read_with(cx, |this, _| this.export_running()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("export did not finish");
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} not drawn"))
            .center();
        cx.simulate_click(point, Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn export_from_the_dialog(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 2_500);
        let (view, cx) = open(cx, path);
        cx.run_until_parked();

        // Ctrl+E opens the dialog; JSON, then «Изменить…» with a name
        // without extension: the format's is added.
        cx.dispatch_action(ExportFile);
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        assert!(cx.debug_bounds("export-warning").is_none());
        click(cx, "export-format-json");
        click(cx, "export-change");
        assert!(cx.did_prompt_for_new_path());
        let folder = dir.path().to_path_buf();
        cx.simulate_new_path_selection(move |_| Some(folder.join("выгрузка")));
        cx.run_until_parked();
        click(cx, "export-start");
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
        assert!(view.read_with(cx, |this, _| this.export.is_some()));

        settle_export(&view, cx);
        let target = dir.path().join("выгрузка.json");
        view.read_with(cx, |this, _| match &this.export {
            Some(ExportStatus::Saved(path)) => assert_eq!(path, &target),
            _ => panic!("not saved"),
        });
        assert!(cx.debug_bounds("export-done").is_some());
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(rows.len(), 2_500);
        assert_eq!(rows[7]["name"], "имя 7");

        // × hides the result.
        view.update(cx, |this, cx| this.dismiss_export(cx));
        assert!(view.read_with(cx, |this, _| this.export.is_none()));

        // A failure shows a readable message and leaves no file behind.
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let target = PathBuf::from("/nonexistent-parketer-dir/out.csv");
                this.start_export(ExportFormat::Csv, target, window, cx)
            })
        });
        settle_export(&view, cx);
        view.read_with(cx, |this, _| match &this.export {
            Some(ExportStatus::Failed(message)) => assert_eq!(
                message,
                "Не удалось экспортировать: папка для сохранения не найдена"
            ),
            _ => panic!("should fail"),
        });
    }

    #[gpui_kit::test]
    fn closing_during_export_asks(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 3_000_000);
        let (view, cx) = open(cx, path);
        cx.run_until_parked();
        let handle = cx.window_handle();

        let target = dir.path().join("big.csv");
        let start = target.clone();
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.start_export(ExportFormat::Xlsx, start, window, cx)
            })
        });
        cx.run_until_parked();
        assert!(view.read_with(cx, |this, _| this.export_running()));

        // Ctrl+W asks instead of closing.
        cx.dispatch_action(CloseWindow);
        cx.run_until_parked();
        assert!(cx.windows().contains(&handle));
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));

        // «Остановить и закрыть»: the export stops, its file is removed,
        // then the window closes.
        cx.update(|window, cx| view.update(cx, |this, cx| this.stop_and_close(window, cx)));
        for _ in 0..2000 {
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            if !cx.windows().contains(&handle) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!cx.windows().contains(&handle));
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("t.parquet")]);
    }

    #[gpui_kit::test]
    fn boolean_filter_uses_true_false(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.parquet");
        let flags = BooleanArray::from(vec![Some(true), Some(false), None, Some(true)]);
        let batch = RecordBatch::try_from_iter([("paid", StdArc::new(flags) as ArrayRef)]).unwrap();
        let mut writer =
            ArrowWriter::try_new(File::create(&path).unwrap(), batch.schema(), None).unwrap();
        writer.write(&batch).unwrap();
        writer.close().unwrap();
        let (view, cx) = open(cx, path);
        cx.run_until_parked();

        cx.dispatch_action(AddFilter);
        cx.run_until_parked();
        let (uses_flag, value) = viewer(&view, cx, |v, cx| {
            let e = v.editor.as_ref().unwrap();
            (e.uses_flag(cx), e.condition(cx).value)
        });
        assert!(uses_flag);
        assert_eq!(value, "true");
        cx.update(|window, cx| view.update(cx, |this, cx| this.apply_filter_editor(window, cx)));
        settle(&view, cx);
        viewer(&view, cx, |v, _| {
            assert_eq!(v.pager.total_rows, 2);
            let chip = filters::chip_text(v.file.schema(), &v.filters[0], parketer_core::Lang::Ru);
            assert_eq!(chip, "paid = true");
        });

        // "да" typed elsewhere is still understood, shown as true.
        let c = Condition::new(0, parketer_core::Op::Eq, "да");
        cx.update(|window, cx| view.update(cx, |this, cx| this.run_filters(vec![c], window, cx)));
        settle(&view, cx);
        viewer(&view, cx, |v, _| {
            assert_eq!(v.pager.total_rows, 2);
            let chip = filters::chip_text(v.file.schema(), &v.filters[0], parketer_core::Lang::Ru);
            assert_eq!(chip, "paid = true");
        });
    }

    #[gpui_kit::test]
    fn opens_pages_and_copies(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 2_500);
        let (view, cx) = open(cx, path.clone());
        cx.run_until_parked();

        let p = pager(&view, cx);
        assert_eq!(p.total_rows, 2_500);
        assert_eq!(p.page_count(), 3);
        assert_eq!(p.current, 0);
        cx.update(|_, cx| {
            let recent = &cx.global::<AppState>().recent.entries;
            assert_eq!(recent.len(), 1);
            assert_eq!(recent[0].path, absolute(path.clone()));
        });

        cx.dispatch_action(NextPage);
        cx.run_until_parked();
        assert_eq!(pager(&view, cx).current, 1);
        cx.dispatch_action(LastPage);
        cx.run_until_parked();
        assert_eq!(pager(&view, cx).current, 2);
        cx.dispatch_action(NextPage); // already on the last page
        cx.run_until_parked();
        assert_eq!(pager(&view, cx).current, 2);
        cx.dispatch_action(FirstPage);
        cx.run_until_parked();
        assert_eq!(pager(&view, cx).current, 0);

        // Typed page numbers are clamped.
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                if let Screen::Viewer(v) = &this.screen {
                    v.page_input
                        .update(cx, |input, cx| input.set_value("999", window, cx));
                }
                this.goto_from_input(window, cx);
            })
        });
        cx.run_until_parked();
        assert_eq!(pager(&view, cx).current, 2);

        // Copy a value and a row; NULL copies as an empty string.
        let table = view.read_with(cx, |this, _| match &this.screen {
            Screen::Viewer(v) => v.table.clone(),
            _ => unreachable!(),
        });
        cx.update(|window, cx| {
            table.update(cx, |t, cx| t.set_selected_cell(1, 2, cx));
            view.update(cx, |this, cx| this.copy_value(window, cx));
        });
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("имя 2001")
        );
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.copy_row_json(window, cx));
        });
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some(r#"{"id":2001,"name":"имя 2001"}"#)
        );
        cx.update(|window, cx| {
            table.update(cx, |t, cx| t.set_selected_cell(0, 2, cx));
            view.update(cx, |this, cx| this.copy_value(window, cx));
        });
        // (The test clipboard reports an empty string as no text.)
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|c| c.text())
                .unwrap_or_default(),
            ""
        );

        // The value card opens without panicking.
        cx.update(|window, cx| view.update(cx, |this, cx| this.open_card(1, 2, window, cx)));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn errors_and_window_rule(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.parquet");
        std::fs::write(&bad, "id,name\n1,x\n").unwrap();
        let (view, cx) = open(cx, bad.clone());
        cx.run_until_parked();
        view.read_with(cx, |this, _| match &this.screen {
            Screen::Error { error, .. } => assert_eq!(error.kind, ErrorKind::NotParquet),
            _ => panic!("expected the error screen"),
        });
        // An error screen is replaced by the next file.
        assert!(view.read_with(cx, |this, _| this.is_free()));
        let good = write_file(dir.path(), 10);
        cx.update(|window, cx| view.update(cx, |this, cx| this.open_paths(vec![good], window, cx)));
        cx.run_until_parked();
        assert_eq!(pager(&view, cx).total_rows, 10);
        assert!(!view.read_with(cx, |this, _| this.is_free()));

        // A missing file is removed from the recent list.
        let missing = dir.path().join("gone.parquet");
        cx.update(|_, cx| AppState::touch_recent(&missing, 1, cx));
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.open_path(missing.clone(), window, cx))
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let recent = &cx.global::<AppState>().recent.entries;
            assert!(recent.iter().all(|e| e.path != missing));
        });
    }

    #[gpui_kit::test]
    fn empty_file_shows_no_rows(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 0);
        let (view, cx) = open(cx, path);
        cx.run_until_parked();
        let p = pager(&view, cx);
        assert_eq!((p.total_rows, p.page_count()), (0, 1));
        cx.dispatch_action(NextPage);
        cx.run_until_parked();
        assert_eq!(pager(&view, cx).current, 0);
    }
}
