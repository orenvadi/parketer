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
    spinner::Spinner,
    table::{DataTable, TableEvent, TableState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parket_core::{ErrorKind, MAX_PAGE_ROWS, ParketError, ParquetFile, TypeNode};

use crate::actions::*;
use crate::app::{self, AppState};
use crate::i18n::{self, T, t};
use crate::page_table::{PageCells, PageTable};
use crate::paging::Pager;
use crate::titlebar;
use crate::windows::plan_open;

/// Spinners appear only when something takes longer than this.
const SLOW: Duration = Duration::from_millis(300);
/// How often the open file is checked for changes on disk.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// The value card shows at most this many characters.
const CARD_CHARS: usize = 100_000;

enum Screen {
    Empty,
    Loading {
        path: PathBuf,
        slow: bool,
    },
    Error {
        path: PathBuf,
        error: ParketError,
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
    subtitle: SharedString,
    schema: Vec<TypeNode>,
    summary: SharedString,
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
    _subscriptions: Vec<Subscription>,
}

pub struct ParketWindow {
    focus: FocusHandle,
    screen: Screen,
    /// Bumped on every open, so that a slow earlier open cannot win.
    open_generation: u64,
    /// The window title, also shown in our own title bar under CSD.
    title: SharedString,
    _watch: Task<()>,
    _appearance: Subscription,
}

type Opened = Result<(Arc<ParquetFile>, PageCells), ParketError>;

impl ParketWindow {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        app::sync_theme(window, cx);
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            app::sync_theme(window, cx);
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);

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
            _watch: watch,
            _appearance: appearance,
        };
        if let Some(path) = path {
            this.open_path(path, window, cx);
        }
        this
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
            Ok::<_, ParketError>((Arc::new(file), PageCells::prepare(page)))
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
        let lang = i18n::lang();
        let folder = path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let subtitle = format!("{folder} · {}", i18n::bytes(info.file_bytes, lang));
        let summary = format!(
            "{} {} · {} {}",
            info.schema.len(),
            t(T::Columns),
            t(T::Compression),
            if info.compression.is_empty() {
                "—".to_string()
            } else {
                info.compression.join(", ").to_lowercase()
            }
        );

        let mut delegate = PageTable::new(&info.schema);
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
            subtitle: subtitle.into(),
            schema: info.schema.clone(),
            summary: summary.into(),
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
                    eprintln!("parket: file dialog failed: {e}");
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
        let Screen::Viewer(viewer) = &mut self.screen else {
            return;
        };
        let page = viewer.pager.clamp(page);
        viewer.page_input.update(cx, |input, cx| {
            input.set_value((page + 1).to_string(), window, cx)
        });
        if page == viewer.pager.current && !viewer.loading && viewer.page_error.is_none() {
            return;
        }
        viewer.request += 1;
        let request = viewer.request;
        viewer.loading = true;
        viewer.loading_slow = false;
        cx.notify();

        let file = viewer.file.clone();
        let task = cx.background_executor().spawn(async move {
            file.read_page_number(page, MAX_PAGE_ROWS)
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
        let row_number = v.pager.rows().start + row as u64 + 1;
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

    fn on_close(&mut self, _: &CloseWindow, window: &mut Window, _: &mut Context<Self>) {
        window.remove_window();
    }

    fn on_copy_value(&mut self, _: &CopyValue, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_value(window, cx);
    }

    fn on_copy_row(&mut self, _: &CopyRowJson, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_row_json(window, cx);
    }
}

fn copy_to_clipboard(text: String, window: &mut Window, cx: &mut App) {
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

impl Render for ParketWindow {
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
            .id("parket-root")
            .track_focus(&self.focus)
            .key_context("ParketWindow")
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
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
    }
}

impl ParketWindow {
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
                            .child(v.subtitle.clone()),
                    ),
            )
            .child(div().flex_1())
            .child(
                Button::new("open")
                    .outline()
                    .label(t(T::OpenEllipsis))
                    .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
            )
            .child(
                Button::new("export")
                    .primary()
                    .label(t(T::ExportEllipsis))
                    .disabled(true)
                    .tooltip(t(T::ExportLater)),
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

        let content = if v.pager.total_rows == 0 {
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
                .when(v.loading_slow, |d| {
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
            .child(format!(
                "{} {}",
                t(T::Of),
                i18n::number(pager.page_count(), lang)
            ))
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
                        .child(content)
                        .children(error_line)
                        .child(footer),
                ),
        )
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
                                    .child(i18n::number(v.pager.total_rows, lang)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(t(T::RowsWord)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(v.summary.clone()),
                    ),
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
    cx: &mut Context<ParketWindow>,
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

fn render_loading(path: &Path, slow: bool, cx: &mut Context<ParketWindow>) -> impl IntoElement {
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
    error: &ParketError,
    details_open: bool,
    cx: &mut Context<ParketWindow>,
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
            "\n{}: {} байт",
            t(T::SizeLabel),
            i18n::number(size, lang)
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

    use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray};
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
        });
    }

    /// Opens the window the way the app does (inside the component Root,
    /// which notifications and dialogs need).
    fn open(
        cx: &mut TestAppContext,
        path: PathBuf,
    ) -> (Entity<ParketWindow>, &'static mut VisualTestContext) {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let view = cx.new(|cx| ParketWindow::new(Some(path), window, cx));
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

    fn pager(view: &Entity<ParketWindow>, cx: &mut VisualTestContext) -> Pager {
        view.read_with(cx, |this, _| match &this.screen {
            Screen::Viewer(v) => v.pager,
            _ => panic!("not in viewer"),
        })
    }

    #[gpui_kit::test]
    fn title_bar_only_with_client_decorations(cx: &mut TestAppContext) {
        setup(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(dir.path(), 10);
        let (view, cx) = open(cx, path);
        cx.run_until_parked();

        // Server-side decorations: the compositor draws the frame.
        assert!(cx.debug_bounds("parket-title").is_none());

        let handle = cx.window_handle();
        cx.simulate_window_decorations_change(
            handle,
            Decorations::Client {
                tiling: Tiling::default(),
            },
        );
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        let title = cx.debug_bounds("parket-title").expect("title bar drawn");
        let close = cx.debug_bounds("parket-close").expect("close button drawn");
        // Both sit in the bar at the top, below the shadow inset.
        assert!(title.bottom() < px(20.) + titlebar::HEIGHT);
        assert!(close.bottom() < px(20.) + titlebar::HEIGHT);
        assert!(cx.debug_bounds("parket-maximize").is_some());
        assert_eq!(
            view.read_with(cx, |this, _| this.title.clone()),
            "t.parquet — Parket"
        );

        // A click on close removes the window.
        let close = cx.debug_bounds("parket-close").unwrap().center();
        cx.simulate_click(close, Modifiers::none());
        cx.run_until_parked();
        assert!(!cx.windows().contains(&handle));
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
