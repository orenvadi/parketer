//! Parketer core: everything that does not depend on the UI.
//!
//! - [`ParquetFile::open`] reads only the footer (and the offset index, if
//!   present) and describes the file: [`FileInfo`], schema tree, row groups;
//!   [`ParquetFile::details`] adds per-column chunks and key-value metadata.
//! - [`ParquetFile::read_page`] reads one page of at most [`MAX_PAGE_ROWS`]
//!   rows, touching only the row groups and pages that hold them.
//! - [`filter`] runs AND-ed conditions over the file in the background
//!   ([`FilterScan`]) and serves pages of the result.
//! - [`export`] writes the whole file to CSV, JSON or Excel in the background.
//! - [`format`] turns cells into display text (and base64 for export);
//!   UUID columns become canonical text ([`uuid`]).
//! - [`ParketerError`] classifies failures with RU/EN messages.

pub mod details;
pub mod error;
pub mod export;
pub mod file;
pub mod filter;
pub mod format;
pub mod page;
pub mod types;
pub mod uuid;

pub use details::{ColumnDetails, FileDetails};
pub use error::{ErrorKind, ParketerError};
pub use export::{
    Export, ExportError, ExportErrorKind, ExportFormat, ExportOptions, ExportOutcome,
    ExportProgress,
};
pub use file::{FileInfo, IndexPresence, PageIndexInfo, ParquetFile, RowGroupInfo};
pub use filter::{Condition, ConditionError, Filter, FilterScan, Op, ScanProgress, ValueError};
pub use format::{BinaryFormat, FormatOptions, format_cell, row_json};
pub use page::{MAX_PAGE_ROWS, Page};
pub use types::{TypeCategory, TypeNode};

/// Arrow schema of a file, as returned by [`ParquetFile::schema`].
pub use arrow::datatypes::SchemaRef;

/// Name of the application, shared by the UI and tools.
pub const APP_NAME: &str = "Parketer";
/// Who wrote the application, as shown in About.
pub const AUTHOR: &str = "Nursultan Baktybekov (@orenvadi)";
/// The project's home page.
pub const HOMEPAGE: &str = "https://github.com/orenvadi/parketer";

/// Interface language for human-readable texts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lang {
    #[default]
    Ru,
    En,
}

impl Lang {
    /// Picks the text for this language.
    pub fn pick<'a>(self, ru: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Ru => ru,
            Lang::En => en,
        }
    }
}

/// Formats a byte count with binary units (KiB, MiB, GiB), one decimal.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
pub(crate) mod testutil;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0 GiB");
    }
}
