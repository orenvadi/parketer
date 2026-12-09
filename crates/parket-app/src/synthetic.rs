//! Deterministic synthetic table data for the stage 0 UI check.
//!
//! Cells are computed on demand from (row, column), so only the rows the
//! table actually renders (virtual scrolling) cost anything.

use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::{App, Context, IntoElement, SharedString, Window, px};

#[derive(Clone, Copy)]
enum Kind {
    Int,
    Float,
    Text,
    Date,
    Bool,
}

const KINDS: [Kind; 5] = [Kind::Int, Kind::Float, Kind::Text, Kind::Date, Kind::Bool];

const WORDS: [&str; 8] = [
    "Алматы",
    "Бишкек",
    "Parquet",
    "Ёлка и щётка",
    "Zürich",
    "東京",
    "очень длинная строка, которую придётся обрезать в узкой колонке",
    "",
];

pub struct SyntheticTable {
    rows: usize,
    columns: Vec<(Column, Kind)>,
}

impl SyntheticTable {
    pub fn new(rows: usize, cols: usize) -> Self {
        let columns = (0..cols)
            .map(|ix| {
                if ix == 0 {
                    return (
                        Column::new("row", "#").width(px(70.)).text_right(),
                        Kind::Int,
                    );
                }
                let kind = KINDS[(ix - 1) % KINDS.len()];
                let (name, width) = match kind {
                    Kind::Int => ("int", 110.),
                    Kind::Float => ("double", 120.),
                    Kind::Text => ("строка", 200.),
                    Kind::Date => ("date", 120.),
                    Kind::Bool => ("bool", 80.),
                };
                let column = Column::new(format!("c{ix}"), format!("{name}_{ix}")).width(px(width));
                let column = match kind {
                    Kind::Int | Kind::Float => column.text_right(),
                    _ => column,
                };
                (column, kind)
            })
            .collect();
        Self { rows, columns }
    }

    pub fn cell(&self, row: usize, col: usize) -> String {
        if col == 0 {
            return (row + 1).to_string();
        }
        let seed = mix(row as u64, col as u64);
        if seed.is_multiple_of(17) {
            return "NULL".into();
        }
        match self.columns[col].1 {
            Kind::Int => ((seed % 2_000_000) as i64 - 1_000_000).to_string(),
            Kind::Float => format!("{:.4}", (seed % 10_000_000) as f64 / 1_000.0 - 5_000.0),
            Kind::Text => WORDS[(seed % WORDS.len() as u64) as usize].to_string(),
            Kind::Date => {
                let day = seed % 28 + 1;
                let month = (seed / 28) % 12 + 1;
                let year = 2000 + (seed / 336) % 27;
                format!("{year:04}-{month:02}-{day:02}")
            }
            Kind::Bool => seed.is_multiple_of(2).to_string(),
        }
    }
}

/// SplitMix64-style hash: cheap, deterministic pseudo-random cell values.
fn mix(row: u64, col: u64) -> u64 {
    let mut z = row
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(col.wrapping_mul(0xBF58_476D_1CE4_E5B9));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl TableDelegate for SyntheticTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].0.clone()
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        self.cell(row_ix, col_ix)
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        Some(self.cell(row_ix, col_ix).into())
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.cell(row_ix, col_ix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_and_determinism() {
        let table = SyntheticTable::new(1_000, 50);
        assert_eq!(table.columns.len(), 50);
        assert_eq!(table.cell(0, 0), "1");
        assert_eq!(table.cell(999, 0), "1000");
        assert_eq!(table.cell(123, 7), table.cell(123, 7));
    }
}
