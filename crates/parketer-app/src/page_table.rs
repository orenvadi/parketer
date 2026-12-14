//! Table delegate showing one page of a Parquet file.

use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _,
    menu::PopupMenu,
    table::{Column, TableDelegate, TableState},
    v_flex,
};
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use parketer_core::{FormatOptions, Page, TypeCategory, TypeNode};

use crate::actions::{CopyRowJson, CopyValue};
use crate::i18n::{self, T};

/// Cells longer than this are cut for display; copy and the card use the full value.
const DISPLAY_CHARS: usize = 400;

pub struct ColumnMeta {
    pub name: SharedString,
    pub type_name: SharedString,
    pub category: TypeCategory,
}

/// Display text of every cell of a page, prepared off the UI thread.
pub struct PageCells {
    pub page: Arc<Page>,
    /// `[row][col]`, `None` = NULL.
    pub cells: Vec<Vec<Option<SharedString>>>,
}

impl PageCells {
    pub fn prepare(page: Page) -> Self {
        let page = Arc::new(page);
        Self {
            cells: Self::texts(&page),
            page,
        }
    }

    /// Re-formats the cells in the current language (sizes of binary
    /// values are written in words).
    pub fn relabel(&mut self) {
        self.cells = Self::texts(&self.page);
    }

    fn texts(page: &Page) -> Vec<Vec<Option<SharedString>>> {
        let opts = FormatOptions {
            lang: i18n::lang(),
            ..FormatOptions::default()
        };
        (0..page.num_rows())
            .map(|row| {
                (0..page.num_columns())
                    .map(|col| page.cell(row, col, &opts).map(|v| display_text(&v)))
                    .collect()
            })
            .collect()
    }
}

/// One line, at most [`DISPLAY_CHARS`] characters, with "…" when cut.
fn display_text(value: &str) -> SharedString {
    let mut out = String::with_capacity(value.len().min(DISPLAY_CHARS * 4));
    for (i, c) in value.chars().enumerate() {
        if i == DISPLAY_CHARS {
            out.push('…');
            break;
        }
        out.push(if c.is_control() { ' ' } else { c });
    }
    out.into()
}

pub struct PageTable {
    pub columns: Vec<ColumnMeta>,
    pub data: Option<PageCells>,
    /// Width of the "№" column, enough for the largest row number.
    row_number_width: f32,
}

/// Width of the "№" column for files of `rows` rows (digits grouped by 3).
fn row_number_width(rows: u64) -> f32 {
    let digits = rows.max(1).to_string().len();
    let chars = digits + (digits - 1) / 3;
    (chars as f32 * 9.5 + 36.0).max(64.0)
}

impl PageTable {
    pub fn new(schema: &[TypeNode], rows: u64) -> Self {
        let columns = schema
            .iter()
            .map(|node| ColumnMeta {
                name: node.name.clone().into(),
                type_name: node.type_name.clone().into(),
                category: node.category,
            })
            .collect();
        Self {
            columns,
            data: None,
            row_number_width: row_number_width(rows),
        }
    }

    /// Row number in the file (0-based) of a table row.
    pub(crate) fn row_number(&self, row: usize) -> u64 {
        self.data.as_ref().map_or(row as u64, |d| {
            if row < d.page.num_rows() {
                d.page.row_number(row)
            } else {
                d.page.offset + row as u64
            }
        })
    }

    /// Full value of a table cell (table column 0 is the row number).
    pub fn full_value(&self, row: usize, col: usize) -> Option<String> {
        let data = self.data.as_ref()?;
        if row >= data.page.num_rows() {
            return None;
        }
        if col == 0 {
            return Some((data.page.row_number(row) + 1).to_string());
        }
        let opts = FormatOptions {
            lang: i18n::lang(),
            ..FormatOptions::default()
        };
        data.page.cell(row, col - 1, &opts)
    }

    pub fn row_json(&self, row: usize) -> Option<String> {
        let data = self.data.as_ref()?;
        (row < data.page.num_rows()).then(|| data.page.row_json(row, &FormatOptions::default()))
    }
}

fn is_numeric(category: TypeCategory) -> bool {
    matches!(
        category,
        TypeCategory::Integer | TypeCategory::Float | TypeCategory::Decimal
    )
}

fn width(category: TypeCategory) -> f32 {
    match category {
        TypeCategory::Boolean => 90.,
        TypeCategory::Integer => 130.,
        TypeCategory::Float => 170.,
        TypeCategory::Decimal => 170.,
        TypeCategory::Date | TypeCategory::Time => 120.,
        TypeCategory::Timestamp => 220.,
        TypeCategory::Text | TypeCategory::Binary => 200.,
        // 36 characters: the whole UUID fits.
        TypeCategory::Uuid => 300.,
        TypeCategory::List | TypeCategory::Struct | TypeCategory::Map => 260.,
        _ => 150.,
    }
}

impl TableDelegate for PageTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.as_ref().map_or(0, |d| d.cells.len())
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        if col_ix == 0 {
            return Column::new("__row", t_row_number())
                .width(px(self.row_number_width))
                .text_right()
                .fixed_left()
                .resizable(false);
        }
        let meta = &self.columns[col_ix - 1];
        let column = Column::new(format!("c{col_ix}"), meta.name.clone())
            .width(px(width(meta.category)))
            .min_width(px(60.));
        if is_numeric(meta.category) {
            column.text_right()
        } else {
            column
        }
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if col_ix == 0 {
            return v_flex()
                .w_full()
                .items_end()
                .text_color(cx.theme().muted_foreground)
                .child(t_row_number());
        }
        let meta = &self.columns[col_ix - 1];
        v_flex()
            .w_full()
            .overflow_hidden()
            .child(
                div()
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground)
                    .child(meta.name.clone()),
            )
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(meta.type_name.clone()),
            )
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        if col_ix == 0 {
            let n = self.row_number(row_ix) + 1;
            return div()
                .w_full()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(i18n::number(n, i18n::lang()));
        }
        let value = self
            .data
            .as_ref()
            .and_then(|d| d.cells.get(row_ix))
            .and_then(|r| r.get(col_ix - 1))
            .cloned()
            .flatten();
        match value {
            Some(text) => {
                let nested = matches!(
                    self.columns[col_ix - 1].category,
                    TypeCategory::List | TypeCategory::Struct | TypeCategory::Map
                );
                div()
                    .w_full()
                    .truncate()
                    .when_mono(nested, theme.mono_font_family.clone())
                    .child(text)
            }
            None => div()
                .w_full()
                .truncate()
                .italic()
                .text_color(theme.muted_foreground.opacity(0.75))
                .child(i18n::t(T::Null)),
        }
    }

    fn context_menu(
        &mut self,
        _row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        menu.menu(i18n::t(T::CopyValue), Box::new(CopyValue))
            .menu(i18n::t(T::CopyRowJson), Box::new(CopyRowJson))
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        Some(
            self.full_value(row_ix, col_ix)
                .map_or_else(|| i18n::t(T::Null).into(), |v| display_text(&v)),
        )
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.full_value(row_ix, col_ix).unwrap_or_default()
    }
}

fn t_row_number() -> SharedString {
    i18n::t(T::RowNumber).into()
}

trait MonoExt: Sized {
    fn when_mono(self, mono: bool, family: SharedString) -> Self;
}

impl MonoExt for gpui_kit::Div {
    fn when_mono(self, mono: bool, family: SharedString) -> Self {
        if mono {
            self.font_family(family).text_sm()
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_text_is_one_short_line() {
        assert_eq!(display_text("a\nb\tc").as_ref(), "a b c");
        let long = "я".repeat(1000);
        let shown = display_text(&long);
        assert_eq!(shown.chars().count(), DISPLAY_CHARS + 1);
        assert!(shown.ends_with('…'));
    }
}
