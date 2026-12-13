//! The export dialog and the export status bar under the table.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    progress::Progress,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parketer_core::export::{
    XLSX_ROWS_PER_SHEET, XLSX_WARN_ROWS, default_target, xlsx_sheet_count,
};
use parketer_core::{Export, ExportFormat, ExportProgress, Lang};

use crate::i18n::{self, T, t};
use crate::view::ParketerWindow;

/// How often a running export reports progress.
pub const POLL_EVERY: Duration = Duration::from_millis(200);
/// The time left is shown once the export has run this long.
const ETA_AFTER: Duration = Duration::from_secs(2);
/// Packing an .xlsx takes about this share of the time spent writing rows.
const XLSX_PACKING_SHARE: f64 = 0.75;

/// What the export dialog has chosen so far.
pub struct ExportDialog {
    pub format: ExportFormat,
    pub target: PathBuf,
    rows: u64,
}

impl ExportDialog {
    pub fn new(source: &Path, rows: u64, format: ExportFormat) -> Self {
        Self {
            format,
            target: default_target(source, format),
            rows,
        }
    }

    /// Picks a format; the file name keeps its folder and stem.
    pub fn set_format(&mut self, format: ExportFormat) {
        self.format = format;
        self.target = self.target.with_extension(format.extension());
    }

    /// A path from the save dialog. A known extension picks the format;
    /// without one, the current format's extension is added.
    pub fn set_target(&mut self, path: PathBuf) {
        match ExportFormat::from_path(&path) {
            Some(format) => {
                self.format = format;
                self.target = path;
            }
            None => {
                let mut name = path.into_os_string();
                name.push(".");
                name.push(self.format.extension());
                self.target = PathBuf::from(name);
            }
        }
    }

    /// The warning about a big Excel file, when there is one.
    pub fn warning(&self, lang: Lang) -> Option<String> {
        (self.format == ExportFormat::Xlsx && self.rows > XLSX_WARN_ROWS).then(|| {
            let sheets = xlsx_sheet_count(self.rows, XLSX_ROWS_PER_SHEET);
            i18n::sheets_warning(self.rows, sheets, lang)
        })
    }
}

fn description(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Csv => t(T::CsvDescription),
        ExportFormat::Xlsx => t(T::XlsxDescription),
        ExportFormat::Json => t(T::JsonDescription),
    }
}

/// Opens the export dialog for `source`.
pub fn open_dialog(
    source: &Path,
    rows: u64,
    format: ExportFormat,
    window: &mut Window,
    cx: &mut Context<ParketerWindow>,
) {
    let state = cx.new(|_| ExportDialog::new(source, rows, format));
    let parent = cx.entity().downgrade();
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .title(t(T::ExportTitle))
            .w(px(580.))
            .child(render_body(&state, &parent, cx))
    });
}

fn render_body(
    state: &Entity<ExportDialog>,
    parent: &WeakEntity<ParketerWindow>,
    cx: &mut App,
) -> impl IntoElement {
    let theme = cx.theme().clone();
    let lang = i18n::lang();
    let s = state.read(cx);
    let (format, target) = (s.format, s.target.clone());
    let warning = s.warning(lang);
    let exists = target.exists();

    let cards = ExportFormat::ALL.map(|f| {
        let selected = f == format;
        let state = state.clone();
        div()
            .id(SharedString::from(format!(
                "export-format-{}",
                f.extension()
            )))
            .debug_selector(move || format!("export-format-{}", f.extension()))
            .flex()
            .gap_3()
            .items_start()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(if selected {
                theme.primary
            } else {
                theme.border
            })
            .when(selected, |d| d.bg(theme.primary.opacity(0.08)))
            .cursor_pointer()
            .hover(|d| d.border_color(theme.primary))
            .on_click(move |_, _, cx| {
                state.update(cx, |s, cx| {
                    s.set_format(f);
                    cx.notify();
                })
            })
            .child(
                Icon::new(if selected {
                    IconName::CircleCheck
                } else {
                    IconName::Circle
                })
                .size_4()
                .mt(px(2.))
                .text_color(if selected {
                    theme.primary
                } else {
                    theme.muted_foreground
                }),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} (.{})", f.name(), f.extension())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(description(f)),
                    ),
            )
    });

    let change_state = state.clone();
    let start_state = state.clone();
    let start_parent = parent.clone();
    v_flex()
        .gap_4()
        .child(
            h_flex()
                .gap_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(Icon::new(IconName::Info).size_4())
                .child(t(T::ExportWholeFile)),
        )
        .child(
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(t(T::Format)),
                )
                .children(cards),
        )
        .when_some(warning, |d, text| {
            d.child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .p_2()
                    .rounded(theme.radius)
                    .bg(theme.warning.opacity(0.15))
                    .text_sm()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size_4()
                            .mt(px(2.))
                            .text_color(theme.warning),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "export-warning".into())
                            .child(text),
                    ),
            )
        })
        .child(
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(t(T::SaveTo)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .py_1p5()
                                .rounded(theme.radius)
                                .bg(theme.muted)
                                .text_sm()
                                .truncate()
                                .debug_selector(|| "export-target".into())
                                .child(target.display().to_string()),
                        )
                        .child(
                            div().debug_selector(|| "export-change".into()).child(
                                Button::new("export-change")
                                    .outline()
                                    .label(t(T::ChangePath))
                                    .on_click(move |_, window, cx| {
                                        choose_target(change_state.clone(), window, cx)
                                    }),
                            ),
                        ),
                )
                .when(exists, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(theme.warning)
                            .child(t(T::FileExists)),
                    )
                }),
        )
        .child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("export-cancel")
                        .label(t(T::Cancel))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    div().debug_selector(|| "export-start".into()).child(
                        Button::new("export-start")
                            .primary()
                            .label(t(T::DoExport))
                            .on_click(move |_, window, cx| {
                                let (format, target) = {
                                    let s = start_state.read(cx);
                                    (s.format, s.target.clone())
                                };
                                window.close_dialog(cx);
                                start_parent
                                    .update(cx, |this, cx| {
                                        this.start_export(format, target, window, cx)
                                    })
                                    .ok();
                            }),
                    ),
                ),
        )
}

/// «Изменить…»: the system save dialog, which asks before replacing a file.
fn choose_target(state: Entity<ExportDialog>, window: &mut Window, cx: &mut App) {
    let current = state.read(cx).target.clone();
    let folder = current
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let name = current
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let receiver = cx.prompt_for_new_path(&folder, name.as_deref());
    window
        .spawn(cx, async move |cx| match receiver.await {
            Ok(Ok(Some(path))) => {
                state.update(cx, |s, cx| {
                    s.set_target(path);
                    cx.notify();
                });
            }
            Ok(Err(e)) => eprintln!("parketer: save dialog failed: {e}"),
            _ => {}
        })
        .detach();
}

/// The export of this window: running, or its result until dismissed.
pub enum ExportStatus {
    Running(Running),
    Saved(PathBuf),
    Failed(String),
}

pub struct Running {
    pub export: Export,
    pub progress: ExportProgress,
    pub started: Instant,
}

impl Running {
    pub fn new(export: Export) -> Self {
        let progress = export.progress();
        Self {
            export,
            progress,
            started: Instant::now(),
        }
    }

    /// "Экспорт в CSV · 37 % · 4 618 000 из 12 483 920 строк · осталось ~2 мин".
    pub fn text(&self, lang: Lang) -> String {
        let p = &self.progress;
        let format = self.export.format();
        let mut parts = vec![
            format!("{} {}", T::ExportTo.get(lang), format.name()),
            i18n::percent(p.percent(), lang),
        ];
        if p.finishing {
            parts.push(
                match format {
                    ExportFormat::Xlsx => T::Packing,
                    _ => T::Saving,
                }
                .get(lang)
                .into(),
            );
        } else {
            parts.push(i18n::rows_of(p.rows_done, p.total_rows, lang));
            if let Some(secs) = self.seconds_left() {
                parts.push(i18n::time_left(secs, lang));
            }
        }
        parts.join(" · ")
    }

    /// Estimated from the speed so far; for Excel, packing is added.
    fn seconds_left(&self) -> Option<f64> {
        let elapsed = self.started.elapsed();
        let p = &self.progress;
        if elapsed < ETA_AFTER || p.rows_done == 0 {
            return None;
        }
        let per_row = elapsed.as_secs_f64() / p.rows_done as f64;
        let mut left = p.total_rows.saturating_sub(p.rows_done) as f64 * per_row;
        if self.export.format() == ExportFormat::Xlsx {
            left += p.total_rows as f64 * per_row * XLSX_PACKING_SHARE;
        }
        Some(left)
    }
}

impl ParketerWindow {
    pub(crate) fn render_export_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let lang = i18n::lang();
        let status = self.export_status()?;
        let bar = h_flex()
            .id("export-bar")
            .flex_shrink_0()
            .gap_3()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .text_sm();
        let close = Button::new("export-dismiss")
            .ghost()
            .small()
            .icon(IconName::Close)
            .tooltip(t(T::Dismiss))
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_export(cx)));
        let element = match status {
            ExportStatus::Running(run) => bar
                .bg(theme.secondary)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .debug_selector(|| "export-progress".into())
                        .child(run.text(lang)),
                )
                .child(
                    Progress::new("export-progress-bar")
                        .w(px(140.))
                        .flex_shrink_0()
                        .loading(run.progress.finishing)
                        .value(run.progress.percent() as f32),
                )
                .child(
                    Button::new("export-cancel-run")
                        .small()
                        .outline()
                        .label(t(T::CancelExport))
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_export(cx))),
                ),
            ExportStatus::Saved(path) => {
                let reveal = path.clone();
                bar.bg(theme.success.opacity(0.12))
                    .child(
                        Icon::new(IconName::CircleCheck)
                            .size_4()
                            .text_color(theme.success),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .debug_selector(|| "export-done".into())
                            .child(format!(
                                "{} · {} {}",
                                t(T::Done),
                                t(T::SavedTo),
                                file_name(path)
                            )),
                    )
                    .child(
                        Button::new("export-reveal")
                            .small()
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label(t(T::ShowInFolder))
                            .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                    )
                    .child(close)
            }
            ExportStatus::Failed(message) => bar
                .bg(theme.danger.opacity(0.12))
                .child(
                    Icon::new(IconName::CircleX)
                        .size_4()
                        .text_color(theme.danger),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .debug_selector(|| "export-failed".into())
                        .child(message.clone()),
                )
                .child(close),
        };
        Some(element.into_any_element())
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` exports a `test` macro; keep the built-in one for `#[test]`.
    #[allow(unused_imports)]
    use core::prelude::v1::test;

    #[test]
    fn dialog_paths_follow_the_format() {
        let mut d = ExportDialog::new(Path::new("/data/sales.parquet"), 10, ExportFormat::Csv);
        assert_eq!(d.target, PathBuf::from("/data/sales.csv"));
        d.set_format(ExportFormat::Xlsx);
        assert_eq!(d.target, PathBuf::from("/data/sales.xlsx"));
        assert_eq!(d.warning(Lang::Ru), None);

        // From the save dialog: a known extension picks the format...
        d.set_target(PathBuf::from("/tmp/out.json"));
        assert_eq!(
            (d.format, d.target.clone()),
            (ExportFormat::Json, PathBuf::from("/tmp/out.json"))
        );
        // ...and a name without one gets the current format's.
        d.set_target(PathBuf::from("/tmp/отчёт"));
        assert_eq!(d.target, PathBuf::from("/tmp/отчёт.json"));
        d.set_format(ExportFormat::Csv);
        assert_eq!(d.target, PathBuf::from("/tmp/отчёт.csv"));
    }

    #[test]
    fn big_excel_warns() {
        let mut d = ExportDialog::new(
            Path::new("/data/big.parquet"),
            12_483_920,
            ExportFormat::Csv,
        );
        assert_eq!(d.warning(Lang::Ru), None);
        d.set_format(ExportFormat::Xlsx);
        assert_eq!(
            d.warning(Lang::Ru).unwrap(),
            "12\u{a0}483\u{a0}920 строк займут 13 листов. Excel может не открыть такой большой файл"
        );
        let d = ExportDialog {
            format: ExportFormat::Xlsx,
            target: PathBuf::new(),
            rows: XLSX_WARN_ROWS,
        };
        assert_eq!(d.warning(Lang::Ru), None);
    }
}
