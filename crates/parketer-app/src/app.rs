//! Application-wide state: recent files, theme accent, opening windows.

use std::path::{Path, PathBuf};

use gpui_kit::TaskExt as _;
use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::{
    App, AppContext as _, BorrowAppContext as _, Bounds, Global, TitlebarOptions, Window,
    WindowBounds, WindowOptions, px, rgb, size,
};

use crate::menu;
use crate::recent::{self, RecentFiles};
use crate::settings::{SettingsState, ThemeChoice};
use crate::titlebar;
use crate::view::ParketerWindow;

pub struct AppState {
    pub recent: RecentFiles,
    recent_path: Option<PathBuf>,
}

impl Global for AppState {}

impl AppState {
    pub fn init(cx: &mut App) {
        recent::migrate_old_config();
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
                "parketer: cannot save recent files to {}: {e}",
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
            // Linux draws its own bar where the compositor asks for it
            // (titlebar.rs); Windows and macOS keep the system's title bar
            // with its own buttons.
            titlebar: Some(TitlebarOptions {
                title: Some(parketer_core::APP_NAME.into()),
                appears_transparent: cfg!(target_os = "linux"),
                ..TitleBar::title_bar_options()
            }),
            app_owns_titlebar_drag: cfg!(target_os = "linux"),
            window_decorations: Some(titlebar::requested()),
            // Wayland takes the icon from parketer.desktop by this id; X11 from `icon`.
            app_id: Some("parketer".into()),
            icon: menu::window_icon(),
            window_min_size: Some(size(px(640.), px(420.))),
            ..TitleBar::window_options()
        },
        cx,
        move |window, cx| cx.new(|cx| ParketerWindow::new(path, window, cx)),
    )
    .detach_and_log_err(cx);
}

/// Applies the theme chosen in the settings (light, dark, or the system's
/// preference) and the blue accent of the design.
pub fn sync_theme(window: &mut Window, cx: &mut App) {
    match SettingsState::get(cx).theme {
        ThemeChoice::Light => {
            Theme::change(gpui_kit::component::ThemeMode::Light, Some(window), cx)
        }
        ThemeChoice::Dark => Theme::change(gpui_kit::component::ThemeMode::Dark, Some(window), cx),
        ThemeChoice::System => Theme::sync_system_appearance(Some(window), cx),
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
