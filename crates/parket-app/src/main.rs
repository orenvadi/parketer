//! Parket desktop application.
//!
//! Stage 0: a window with a gpui-kit table over synthetic data, used to
//! check that GPUI builds and runs under Wayland and renders crisply on
//! fractional-scale HiDPI screens. Real Parquet reading comes later.

mod synthetic;

use gpui_kit::component::{
    ActiveTheme as _, Theme, ThemeMode,
    table::{DataTable, TableState},
    v_flex,
};
use gpui_kit::*;

use synthetic::SyntheticTable;

const ROWS: usize = 1_000;
const COLS: usize = 50;

struct ParketWindow {
    table: Entity<TableState<SyntheticTable>>,
    _appearance: Option<Subscription>,
    /// Last (scale, appearance, dark) logged, to report changes once.
    logged: Option<(f32, WindowAppearance, bool)>,
}

impl ParketWindow {
    fn new(theme_override: Option<ThemeMode>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| {
            TableState::new(SyntheticTable::new(ROWS, COLS), window, cx).cell_selectable(true)
        });

        // Follow the system light/dark preference unless PARKET_THEME overrides it.
        let appearance = match theme_override {
            Some(mode) => {
                Theme::change(mode, Some(window), cx);
                None
            }
            None => {
                Theme::sync_system_appearance(Some(window), cx);
                Some(cx.observe_window_appearance(window, |_, window, cx| {
                    Theme::sync_system_appearance(Some(window), cx);
                }))
            }
        };

        Self {
            table,
            _appearance: appearance,
            logged: None,
        }
    }
}

impl Render for ParketWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Log scale / theme whenever they change, to diagnose HiDPI and theme issues.
        let state = (
            window.scale_factor(),
            window.appearance(),
            cx.theme().is_dark(),
        );
        if self.logged != Some(state) {
            eprintln!(
                "parket: scale factor {:.2}, system appearance {:?}, dark theme {}",
                state.0, state.1, state.2
            );
            self.logged = Some(state);
        }

        let theme = cx.theme();
        let status = format!(
            "{ROWS} строк × {COLS} колонок · синтетические данные · масштаб {:.2} · тема {}",
            window.scale_factor(),
            if theme.is_dark() {
                "тёмная"
            } else {
                "светлая"
            },
        );

        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.table).stripe(true)),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(status),
            )
    }
}

fn theme_override() -> Option<ThemeMode> {
    match std::env::var("PARKET_THEME")
        .ok()?
        .to_ascii_lowercase()
        .as_str()
    {
        "light" => Some(ThemeMode::Light),
        "dark" => Some(ThemeMode::Dark),
        _ => None,
    }
}

fn main() {
    let theme_override = theme_override();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some(parket_core::APP_NAME.into()),
                        ..Default::default()
                    }),
                    app_id: Some("parket".into()),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| ParketWindow::new(theme_override, window, cx)),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
