//! Parketer desktop application: a viewer for Parquet files of any size.

// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod app;
mod export;
mod file_info;
mod filters;
mod i18n;
mod menu;
mod page_table;
mod paging;
mod recent;
mod settings;
mod titlebar;
mod update;
mod view;
mod windows;

use std::path::PathBuf;

fn main() {
    // Answered without opening a window (also works without a display).
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("{} {}", parketer_core::APP_NAME, env!("CARGO_PKG_VERSION"));
                return;
            }
            "--help" | "-h" => {
                println!(
                    "{name} {version}: a viewer for Parquet files of any size\n\n\
                     Usage: parketer [FILE.parquet ...]\n\n\
                     Each file opens in its own window.\n\n\
                     Options:\n  -h, --help     Print this help\n  -V, --version  Print the version",
                    name = parketer_core::APP_NAME,
                    version = env!("CARGO_PKG_VERSION"),
                );
                return;
            }
            _ => {}
        }
    }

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
            update::UpdateState::init(cx);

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
