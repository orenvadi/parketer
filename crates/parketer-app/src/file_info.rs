//! The "About file" window: what the Parquet footer says about the file.
//! Four tabs: summary, columns, row groups, key-value metadata.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parketer_core::{FileDetails, FileInfo, FormatOptions, IndexPresence, Lang, ParquetFile};

use crate::i18n::{self, T, t};

/// At most this many rows in the columns and row-group lists.
const MAX_LIST_ROWS: usize = 500;
/// Longer min/max and metadata values are cut in the list (copy gets all).
const MAX_VALUE_CHARS: usize = 80;

struct FileInfoState {
    tab: usize,
    info: FileInfo,
    details: Arc<FileDetails>,
}

/// Opens the window for `file`. Reads nothing from disk: all from the footer.
pub fn open(file: &ParquetFile, window: &mut Window, cx: &mut App) {
    let lang = i18n::lang();
    let details = file.details(&FormatOptions {
        lang,
        ..FormatOptions::default()
    });
    let state = cx.new(|_| FileInfoState {
        tab: 0,
        info: file.info().clone(),
        details: Arc::new(details),
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .title(t(T::FileInfo))
            .w(px(780.))
            .child(render_body(&state, cx))
    });
}

fn render_body(state: &Entity<FileInfoState>, cx: &mut App) -> impl IntoElement {
    let lang = i18n::lang();
    let s = state.read(cx);
    let tab = s.tab;
    let (info, details) = (s.info.clone(), s.details.clone());
    let kv_count = details.key_value.len();
    let tabs_state = state.clone();

    let content = match tab {
        1 => render_columns(&details, lang, cx).into_any_element(),
        2 => render_row_groups(&info, lang, cx).into_any_element(),
        3 => render_key_value(&details, cx).into_any_element(),
        _ => render_summary(&info, lang, cx).into_any_element(),
    };

    v_flex()
        .id("file-info")
        .debug_selector(|| "file-info".into())
        .gap_3()
        .child(
            TabBar::new("file-info-tabs")
                .segmented()
                .selected_index(tab)
                .on_click(move |ix: &usize, _, cx| {
                    tabs_state.update(cx, |s, cx| {
                        s.tab = *ix;
                        cx.notify();
                    });
                })
                .child(Tab::new().flex_1().label(t(T::InfoSummary)))
                .child(Tab::new().flex_1().label(format!(
                    "{} · {}",
                    t(T::InfoColumns),
                    details.columns.len()
                )))
                .child(Tab::new().flex_1().label(format!(
                    "{} · {}",
                    t(T::InfoRowGroups),
                    info.row_groups.len()
                )))
                .child(
                    Tab::new()
                        .flex_1()
                        .label(format!("{} · {kv_count}", t(T::InfoKeyValue))),
                ),
        )
        .child(
            div()
                .id("file-info-content")
                .h(px(420.))
                .overflow_y_scroll()
                .child(content),
        )
        .child(
            h_flex().justify_end().child(
                Button::new("file-info-close")
                    .label(t(T::Close))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            ),
        )
}

fn render_summary(info: &FileInfo, lang: Lang, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let uncompressed: u64 = info.row_groups.iter().map(|g| g.uncompressed_bytes).sum();
    let compressed: u64 = info.row_groups.iter().map(|g| g.compressed_bytes).sum();
    let codecs = if info.compression.is_empty() {
        "—".to_string()
    } else {
        info.compression.join(", ")
    };
    let page_index = match (info.page_index.offset_index, info.page_index.column_index) {
        (IndexPresence::None, IndexPresence::None) => t(T::IndexNone),
        (IndexPresence::All, IndexPresence::All) => t(T::IndexFull),
        _ => t(T::IndexPartial),
    };
    let columns = if info.leaf_columns == info.schema.len() {
        i18n::number(info.schema.len() as u64, lang)
    } else {
        format!(
            "{} · {} {}",
            i18n::number(info.schema.len() as u64, lang),
            i18n::number(info.leaf_columns as u64, lang),
            t(T::InfoPhysical)
        )
    };
    let rows: Vec<(&str, String)> = vec![
        (t(T::InfoRows), i18n::number(info.num_rows, lang)),
        (
            t(T::InfoRowGroups),
            i18n::number(info.row_groups.len() as u64, lang),
        ),
        (t(T::InfoColumns), columns),
        (t(T::InfoFileSize), i18n::bytes(info.file_bytes, lang)),
        (
            t(T::InfoData),
            format!(
                "{} · {} {}",
                i18n::bytes(compressed, lang),
                i18n::bytes(uncompressed, lang),
                t(T::InfoUncompressed)
            ),
        ),
        (t(T::InfoCompression), codecs),
        (
            t(T::InfoCreatedBy),
            info.created_by.clone().unwrap_or_else(|| "—".into()),
        ),
        (t(T::InfoFormatVersion), info.format_version.to_string()),
        (t(T::InfoPageIndex), page_index.to_string()),
        (t(T::InfoPath), info.path.display().to_string()),
    ];
    v_flex().children(rows.into_iter().enumerate().map(|(ix, (label, value))| {
        h_flex()
            .gap_4()
            .py(px(7.))
            .items_start()
            .when(ix > 0, |d| d.border_t_1().border_color(theme.border))
            .child(
                div()
                    .w(px(200.))
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(div().min_w_0().flex_1().text_sm().child(value))
    }))
}

/// One table cell of fixed width (or the rest of the row when `None`).
fn cell(text: impl Into<SharedString>, width: Option<f32>) -> Div {
    let d = div().truncate().pr_3().text_sm().child(text.into());
    match width {
        Some(w) => d.w(px(w)).flex_shrink_0(),
        None => d.min_w_0().flex_1(),
    }
}

fn header(cells: Vec<(T, Option<f32>)>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .py(px(6.))
        .border_b_1()
        .border_color(theme.border)
        .text_color(theme.muted_foreground)
        .font_weight(FontWeight::SEMIBOLD)
        .children(cells.into_iter().map(|(text, w)| cell(t(text), w)))
}

fn more_note(total: usize, cx: &App) -> Option<impl IntoElement> {
    (total > MAX_LIST_ROWS).then(|| {
        div()
            .py_2()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(i18n::shown_of(MAX_LIST_ROWS, total, i18n::lang()))
    })
}

fn short(text: &str) -> String {
    if text.chars().count() <= MAX_VALUE_CHARS {
        text.to_string()
    } else {
        let mut s: String = text.chars().take(MAX_VALUE_CHARS).collect();
        s.push('…');
        s
    }
}

fn render_columns(details: &FileDetails, lang: Lang, cx: &App) -> impl IntoElement {
    let theme = cx.theme().clone();
    const W: [Option<f32>; 6] = [
        Some(200.),
        Some(110.),
        Some(90.),
        Some(90.),
        Some(115.),
        None,
    ];
    let head = header(
        vec![
            (T::InfoColumn, W[0]),
            (T::InfoType, W[1]),
            (T::InfoSize, W[2]),
            (T::InfoNulls, W[3]),
            (T::InfoMin, W[4]),
            (T::InfoMax, W[5]),
        ],
        cx,
    );
    let rows = details
        .columns
        .iter()
        .take(MAX_LIST_ROWS)
        .enumerate()
        .map(|(ix, c)| {
            let tip = format!(
                "{}\n\n{}: {}\n{}: {}\n{}: {} · {} {}{}{}",
                c.path,
                t(T::InfoCompression),
                if c.compression.is_empty() {
                    "—".to_string()
                } else {
                    c.compression.join(", ")
                },
                t(T::InfoEncodings),
                c.encodings.join(", "),
                t(T::InfoSize),
                i18n::bytes(c.compressed_bytes, lang),
                i18n::bytes(c.uncompressed_bytes, lang),
                t(T::InfoUncompressed),
                c.min
                    .as_ref()
                    .map(|v| format!("\n{}: {}", t(T::InfoMin), short(v)))
                    .unwrap_or_default(),
                c.max
                    .as_ref()
                    .map(|v| format!("\n{}: {}", t(T::InfoMax), short(v)))
                    .unwrap_or_default(),
            );
            let dash = || "—".to_string();
            h_flex()
                .id(("file-info-column", ix))
                .py(px(5.))
                .when(ix > 0, |d| d.border_t_1().border_color(theme.border))
                .child(cell(c.path.clone(), W[0]).font_weight(FontWeight::MEDIUM))
                .child(cell(c.physical_type.clone(), W[1]).text_color(theme.muted_foreground))
                .child(cell(i18n::bytes(c.compressed_bytes, lang), W[2]))
                .child(cell(
                    c.null_count
                        .map(|n| i18n::number(n, lang))
                        .unwrap_or_else(dash),
                    W[3],
                ))
                .child(cell(c.min.as_deref().map(short).unwrap_or_else(dash), W[4]))
                .child(cell(c.max.as_deref().map(short).unwrap_or_else(dash), W[5]))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        });
    v_flex()
        .child(head)
        .children(rows)
        .children(more_note(details.columns.len(), cx))
}

fn render_row_groups(info: &FileInfo, lang: Lang, cx: &App) -> impl IntoElement {
    let theme = cx.theme().clone();
    const W: [Option<f32>; 5] = [Some(60.), Some(150.), Some(130.), Some(150.), None];
    let head = header(
        vec![
            (T::InfoGroupNumber, W[0]),
            (T::InfoFirstRow, W[1]),
            (T::InfoRows, W[2]),
            (T::InfoSize, W[3]),
            (T::InfoUncompressedSize, W[4]),
        ],
        cx,
    );
    let rows = info
        .row_groups
        .iter()
        .take(MAX_LIST_ROWS)
        .enumerate()
        .map(|(ix, g)| {
            h_flex()
                .py(px(5.))
                .when(ix > 0, |d| d.border_t_1().border_color(theme.border))
                .child(cell((g.index + 1).to_string(), W[0]).text_color(theme.muted_foreground))
                .child(cell(i18n::number(g.first_row + 1, lang), W[1]))
                .child(cell(i18n::number(g.num_rows, lang), W[2]))
                .child(cell(i18n::bytes(g.compressed_bytes, lang), W[3]))
                .child(cell(i18n::bytes(g.uncompressed_bytes, lang), W[4]))
        });
    v_flex()
        .child(head)
        .children(rows)
        .children(more_note(info.row_groups.len(), cx))
}

fn render_key_value(details: &FileDetails, cx: &App) -> impl IntoElement {
    let theme = cx.theme().clone();
    if details.key_value.is_empty() {
        return div()
            .py_4()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(t(T::InfoNoKeyValue))
            .into_any_element();
    }
    v_flex()
        .children(
            details
                .key_value
                .iter()
                .enumerate()
                .map(|(ix, (key, value))| {
                    let full = value.clone();
                    h_flex()
                        .gap_3()
                        .py(px(6.))
                        .items_start()
                        .when(ix > 0, |d| d.border_t_1().border_color(theme.border))
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(key.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(match value {
                                            Some(v) if !v.is_empty() => short(v),
                                            _ => "—".to_string(),
                                        }),
                                ),
                        )
                        .when_some(full.filter(|v| !v.is_empty()), |row, text| {
                            row.child(
                                Button::new(("file-info-copy", ix))
                                    .ghost()
                                    .small()
                                    .icon(IconName::Copy)
                                    .tooltip(t(T::CopyValue))
                                    .on_click(move |_, window, cx| {
                                        crate::view::copy_to_clipboard(text.clone(), window, cx)
                                    }),
                            )
                        })
                }),
        )
        .into_any_element()
}
