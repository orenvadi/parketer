//! Recently opened files, kept in `~/.config/parketer/recent.json`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const MAX_RECENT: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub size: u64,
    /// Unix seconds of the last opening.
    pub opened_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFiles {
    pub entries: Vec<RecentEntry>,
}

impl RecentFiles {
    /// Moves (or inserts) `path` to the top, keeping at most [`MAX_RECENT`].
    pub fn touch(&mut self, path: &Path, size: u64, now: i64) {
        self.entries.retain(|e| e.path != path);
        self.entries.insert(
            0,
            RecentEntry {
                path: path.to_owned(),
                size,
                opened_at: now,
            },
        );
        self.entries.truncate(MAX_RECENT);
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.path != path);
        self.entries.len() != before
    }

    /// Reads the list; a missing or unreadable file is an empty list.
    pub fn load(file: &Path) -> Self {
        let Ok(text) = fs::read_to_string(file) else {
            return Self::default();
        };
        let mut list: Self = serde_json::from_str(&text).unwrap_or_default();
        list.entries.truncate(MAX_RECENT);
        list
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        // Write then rename, so that a crash never leaves half a file.
        let tmp = file.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, file)
    }
}

/// `$XDG_CONFIG_HOME/parketer/recent.json`, or `~/.config/parketer/recent.json`.
pub fn default_path() -> Option<PathBuf> {
    config_file("recent.json")
}

/// `$XDG_CONFIG_HOME/parketer/<name>`, or `~/.config/parketer/<name>`;
/// on Windows `%APPDATA%\parketer\<name>`.
pub fn config_file(name: &str) -> Option<PathBuf> {
    Some(config_base()?.join("parketer").join(name))
}

/// The folder that holds the app's config folder.
fn config_base() -> Option<PathBuf> {
    let var = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty());
    var("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| {
        if cfg!(windows) {
            var("APPDATA").map(PathBuf::from)
        } else {
            var("HOME").map(|h| PathBuf::from(h).join(".config"))
        }
    })
}

/// Moves the settings of 1.0, when the app was called Parket, from
/// `parket/` to `parketer/`. Does nothing once `parketer/` exists.
pub fn migrate_old_config() {
    if let Some(base) = config_base() {
        migrate_config_dir(&base);
    }
}

fn migrate_config_dir(base: &std::path::Path) {
    let old = base.join("parket");
    let new = base.join("parketer");
    if old.is_dir() && !new.exists() {
        let _ = fs::rename(&old, &new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_the_old_config_folder_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("parket")).unwrap();
        fs::write(dir.path().join("parket").join("settings.json"), "{}").unwrap();
        migrate_config_dir(dir.path());
        assert!(!dir.path().join("parket").exists());
        assert!(dir.path().join("parketer").join("settings.json").is_file());

        fs::create_dir(dir.path().join("parket")).unwrap();
        migrate_config_dir(dir.path());
        assert!(
            dir.path().join("parket").exists(),
            "an existing parketer/ wins"
        );
    }

    fn p(name: &str) -> PathBuf {
        PathBuf::from(format!("/data/{name}.parquet"))
    }

    #[test]
    fn keeps_five_most_recent_without_duplicates() {
        let mut list = RecentFiles::default();
        for i in 0..7 {
            list.touch(&p(&i.to_string()), i, i as i64);
        }
        assert_eq!(list.entries.len(), MAX_RECENT);
        assert_eq!(list.entries[0].path, p("6"));
        assert_eq!(list.entries[4].path, p("2"));

        // Re-opening moves to the top and updates size and time.
        list.touch(&p("4"), 99, 100);
        assert_eq!(list.entries.len(), MAX_RECENT);
        assert_eq!(list.entries[0].path, p("4"));
        assert_eq!(list.entries[0].size, 99);
        assert_eq!(list.entries.iter().filter(|e| e.path == p("4")).count(), 1);
    }

    #[test]
    fn removes_missing_files() {
        let mut list = RecentFiles::default();
        list.touch(&p("a"), 1, 1);
        list.touch(&p("b"), 1, 2);
        assert!(list.remove(&p("a")));
        assert!(!list.remove(&p("a")));
        assert_eq!(list.entries.len(), 1);
    }

    #[test]
    fn saves_and_loads() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("parketer").join("recent.json");
        assert_eq!(RecentFiles::load(&file), RecentFiles::default());

        let mut list = RecentFiles::default();
        list.touch(&p("Отчёт"), 3_435_973_837, 1_765_300_000);
        list.save(&file).unwrap();
        assert_eq!(RecentFiles::load(&file), list);

        fs::write(&file, "{ not json").unwrap();
        assert_eq!(RecentFiles::load(&file), RecentFiles::default());
    }
}
