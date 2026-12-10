//! Parket desktop application: a viewer for Parquet files of any size.

mod actions;
mod app;
mod export;
mod filters;
mod i18n;
mod menu;
mod page_table;
mod paging;
mod recent;
mod settings;
mod titlebar;
mod view;
mod windows;

use std::path::PathBuf;

fn main() {
    // Every non-flag argument is a file to open, each in its own window.
    let paths: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().to_string_lossy().starts_with('-'))
        .collect();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            actions::bind_keys(cx);
            settings::SettingsState::init(cx);
            app::AppState::init(cx);

            if paths.is_empty() {
                app::open_window(None, cx);
            } else {
                for path in &paths {
                    app::open_window(Some(path.clone()), cx);
                }
            }
            cx.activate(true);
        });
}
