//! "One file per window": where newly chosen files open.

use std::path::PathBuf;

/// Where the files chosen in a window should open.
#[derive(Debug, PartialEq, Eq)]
pub struct OpenPlan {
    /// File to open in this window, replacing what it shows.
    pub here: Option<PathBuf>,
    /// Files that each get a new window.
    pub new_windows: Vec<PathBuf>,
}

/// A window that shows nothing (empty screen) or only an error takes the
/// first file; everything else goes to new windows.
pub fn plan_open(paths: Vec<PathBuf>, window_is_free: bool) -> OpenPlan {
    let mut paths = paths.into_iter();
    let here = if window_is_free { paths.next() } else { None };
    OpenPlan {
        here,
        new_windows: paths.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn free_window_takes_first_file() {
        let plan = plan_open(vec![p("a"), p("b"), p("c")], true);
        assert_eq!(plan.here, Some(p("a")));
        assert_eq!(plan.new_windows, vec![p("b"), p("c")]);
    }

    #[test]
    fn busy_window_opens_new_windows() {
        let plan = plan_open(vec![p("a"), p("b")], false);
        assert_eq!(plan.here, None);
        assert_eq!(plan.new_windows, vec![p("a"), p("b")]);
    }

    #[test]
    fn nothing_chosen() {
        let plan = plan_open(vec![], true);
        assert_eq!(plan.here, None);
        assert!(plan.new_windows.is_empty());
    }
}
