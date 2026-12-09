//! Application-wide state: recent files, theme accent, opening windows.

use std::path::{Path, PathBuf};

use gpui_kit::TaskExt as _;
use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::{
    App, AppContext as _, BorrowAppContext as _, Bounds, Global, TitlebarOptions, Window,
    WindowBounds, WindowOptions, px, rgb, size,
};

use crate::recent::{self, RecentFiles};
use crate::titlebar;
use crate::view::ParketWindow;

pub struct AppState {
    pub recent: RecentFiles,
    recent_path: Option<PathBuf>,
}

impl Global for AppState {}

impl AppState {
    pub fn init(cx: &mut App) {
        let recent_path = recent::default_path();
        let recent = recent_path
            .as_deref()
            .map(RecentFiles::load)
            .unwrap_or_default();
        cx.set_global(AppState {
            recent,
            recent_path,
        });
    }

    /// In-memory list that is never written to disk (tests).
    #[cfg(test)]
    pub fn init_in_memory(cx: &mut App) {
        cx.set_global(AppState {
            recent: RecentFiles::default(),
            recent_path: None,
        });
    }

    fn save(&self) {
        if let Some(path) = &self.recent_path
            && let Err(e) = self.recent.save(path)
        {
            eprintln!(
                "parket: cannot save recent files to {}: {e}",
                path.display()
            );
        }
    }

    pub fn touch_recent(path: &Path, size: u64, cx: &mut App) {
        let now = chrono::Utc::now().timestamp();
        cx.update_global::<AppState, _>(|state, _| {
            state.recent.touch(path, size, now);
            state.save();
        });
        cx.refresh_windows();
    }

    pub fn remove_recent(path: &Path, cx: &mut App) {
        cx.update_global::<AppState, _>(|state, _| {
            if state.recent.remove(path) {
                state.save();
            }
        });
        cx.refresh_windows();
    }
}

/// Opens a new window, empty or opening `path`.
pub fn open_window(path: Option<PathBuf>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
    gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(parket_core::APP_NAME.into()),
                ..TitleBar::title_bar_options()
            }),
            window_decorations: Some(titlebar::requested()),
            app_id: Some("parket".into()),
            window_min_size: Some(size(px(640.), px(420.))),
            ..TitleBar::window_options()
        },
        cx,
        move |window, cx| cx.new(|cx| ParketWindow::new(path, window, cx)),
    )
    .detach_and_log_err(cx);
}

/// Follows the system light/dark preference (or `PARKET_THEME=light|dark`)
/// and applies the blue accent of the design.
pub fn sync_theme(window: &mut Window, cx: &mut App) {
    match std::env::var("PARKET_THEME").ok().as_deref() {
        Some("light") => Theme::change(gpui_kit::component::ThemeMode::Light, Some(window), cx),
        Some("dark") => Theme::change(gpui_kit::component::ThemeMode::Dark, Some(window), cx),
        _ => Theme::sync_system_appearance(Some(window), cx),
    }
    Theme::update(cx, |theme| {
        let dark = theme.mode.is_dark();
        let (base, hover, active) = if dark {
            (rgb(0x3b82f6), rgb(0x60a5fa), rgb(0x2563eb))
        } else {
            (rgb(0x2563eb), rgb(0x1d4ed8), rgb(0x1e40af))
        };
        let c = &mut theme.colors;
        c.primary = base.into();
        c.primary_hover = hover.into();
        c.primary_active = active.into();
        c.primary_foreground = rgb(0xffffff).into();
        c.button_primary = base.into();
        c.button_primary_hover = hover.into();
        c.button_primary_active = active.into();
        c.button_primary_foreground = rgb(0xffffff).into();
        c.ring = base.into();
        c.link = base.into();
        c.link_hover = hover.into();
        // Rounded corners while floating; gpui-kit squares them when
        // maximized or tiled and under server-side decorations.
        theme.window_radius = titlebar::WINDOW_RADIUS;
    });
}
