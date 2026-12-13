//! Page arithmetic for the bottom bar, independent of the UI.

use parketer_core::Lang;

use crate::i18n::{self, T};

/// Pages of `page_size` rows over `total_rows`. Page numbers here are
/// 0-based; the UI shows them 1-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pager {
    pub total_rows: u64,
    pub page_size: usize,
    pub current: u64,
    /// The total is still growing (a filter is counting matches).
    pub counting: bool,
}

impl Pager {
    pub fn new(total_rows: u64, page_size: usize) -> Self {
        Self {
            total_rows,
            page_size: page_size.max(1),
            current: 0,
            counting: false,
        }
    }

    /// At least 1, so an empty file still has "page 1 of 1".
    pub fn page_count(&self) -> u64 {
        self.total_rows.div_ceil(self.page_size as u64).max(1)
    }

    pub fn last(&self) -> u64 {
        self.page_count() - 1
    }

    pub fn clamp(&self, page: u64) -> u64 {
        page.min(self.last())
    }

    pub fn is_first(&self) -> bool {
        self.current == 0
    }

    pub fn is_last(&self) -> bool {
        self.current >= self.last()
    }

    /// Row range of the current page, 0-based, end exclusive.
    pub fn rows(&self) -> std::ops::Range<u64> {
        let start = self.current * self.page_size as u64;
        let end = (start + self.page_size as u64).min(self.total_rows);
        start.min(end)..end
    }

    /// Parses what the user typed into the page field (1-based), clamping
    /// it into range. `None` if it is not a number at all.
    pub fn parse_input(&self, text: &str) -> Option<u64> {
        let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        // Absurdly long numbers are just "very large".
        let n: u64 = digits.parse().unwrap_or(u64::MAX);
        Some(self.clamp(n.saturating_sub(1)))
    }

    /// Number of pages as shown: "12 484", or "12 484…" while counting.
    pub fn page_count_text(&self, lang: Lang) -> String {
        let n = i18n::number(self.page_count(), lang);
        if self.counting { format!("{n}…") } else { n }
    }

    /// "Строки 1–1 000 из 12 483 920" ("… из 5 000…" while counting).
    pub fn status_text(&self, lang: Lang) -> String {
        let rows = self.rows();
        let mut total = i18n::number(self.total_rows, lang);
        if self.counting {
            total.push('…');
        }
        if rows.is_empty() {
            return format!("{} 0 {} {total}", T::Rows.get(lang), T::Of.get(lang));
        }
        format!(
            "{} {}–{} {} {total}",
            T::Rows.get(lang),
            i18n::number(rows.start + 1, lang),
            i18n::number(rows.end, lang),
            T::Of.get(lang),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_pages() {
        assert_eq!(Pager::new(0, 1000).page_count(), 1);
        assert_eq!(Pager::new(1, 1000).page_count(), 1);
        assert_eq!(Pager::new(1000, 1000).page_count(), 1);
        assert_eq!(Pager::new(1001, 1000).page_count(), 2);
        assert_eq!(Pager::new(12_483_920, 1000).page_count(), 12_484);
    }

    #[test]
    fn row_ranges() {
        let mut p = Pager::new(2_150, 1000);
        assert_eq!(p.rows(), 0..1000);
        assert!(p.is_first() && !p.is_last());
        p.current = 2;
        assert_eq!(p.rows(), 2000..2150);
        assert!(p.is_last());
        assert_eq!(Pager::new(0, 1000).rows(), 0..0);
        assert_eq!(Pager::new(37, 1000).rows(), 0..37);
    }

    #[test]
    fn clamps_page_input() {
        let p = Pager::new(12_483_920, 1000);
        assert_eq!(p.parse_input("1"), Some(0));
        assert_eq!(p.parse_input(" 42 "), Some(41));
        assert_eq!(p.parse_input("12 484"), Some(12_483));
        assert_eq!(p.parse_input("999999"), Some(12_483));
        assert_eq!(p.parse_input("99999999999999999999999"), Some(12_483));
        assert_eq!(p.parse_input("0"), Some(0));
        assert_eq!(p.parse_input(""), None);
        assert_eq!(p.parse_input("-3"), None);
        assert_eq!(p.parse_input("abc"), None);
    }

    #[test]
    fn status_line() {
        let mut p = Pager::new(12_483_920, 1000);
        assert_eq!(
            p.status_text(Lang::Ru),
            "Строки 1–1\u{a0}000 из 12\u{a0}483\u{a0}920"
        );
        p.current = p.last();
        assert_eq!(
            p.status_text(Lang::En),
            "Rows 12,483,001–12,483,920 of 12,483,920"
        );
        assert_eq!(Pager::new(0, 1000).status_text(Lang::Ru), "Строки 0 из 0");
        let mut p = Pager::new(5_000, 1000);
        p.counting = true;
        assert_eq!(p.status_text(Lang::En), "Rows 1–1,000 of 5,000…");
        assert_eq!(p.page_count_text(Lang::En), "5…");
    }
}
