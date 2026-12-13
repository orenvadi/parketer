//! The window's own title bar, drawn only when the compositor leaves the
//! decorations to the application (client-side decorations, e.g. GNOME).
//!
//! Where the compositor draws the frame itself (niri, KDE) nothing is drawn.
//! `PARKETER_CSD=1` asks for client-side decorations to try the bar anywhere.

use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, TitleBar, h_flex};
use gpui_kit::*;

use crate::actions::CloseWindow;

/// Height of the bar, close to libadwaita's header bar.
pub const HEIGHT: Pixels = px(38.);
/// Width of one window button slot.
const SLOT: Pixels = px(34.);
/// Diameter of the round window button.
const BUTTON: Pixels = px(24.);
/// Corner radius of a floating window, as in Adwaita.
pub const WINDOW_RADIUS: Pixels = px(12.);

/// True when `PARKETER_CSD` asks for client-side decorations.
pub fn forced() -> bool {
    std::env::var("PARKETER_CSD").is_ok_and(|v| matches!(v.as_str(), "1" | "true" | "yes"))
}

/// The decorations to request when opening a window: server-side unless
/// forced. gpui falls back to client-side when the compositor has no
/// server-side decorations (GNOME/Mutter, weston).
pub fn requested() -> WindowDecorations {
    if forced() {
        WindowDecorations::Client
    } else {
        WindowDecorations::Server
    }
}

/// True when this window draws its own frame.
pub fn is_client_decorated(window: &Window) -> bool {
    matches!(window.window_decorations(), Decorations::Client { .. })
}

#[derive(Clone, Copy)]
enum Control {
    Minimize,
    Maximize,
    Close,
}

/// The title bar with a centred title and minimize / maximize / close on the
/// right. Dragging moves the window, a double click maximizes or restores it,
/// a right click opens the window menu (all from [`TitleBar`]).
pub fn render(title: SharedString, window: &Window, cx: &App) -> impl IntoElement {
    let supported = window.window_controls();
    let mut controls = Vec::new();
    if supported.minimize {
        controls.push(Control::Minimize);
    }
    if supported.maximize {
        controls.push(Control::Maximize);
    }
    controls.push(Control::Close);
    // Both sides as wide as the buttons, so the title stays centred.
    let side = SLOT * controls.len() as f32 + px(6.);
    let maximized = window.is_maximized();
    let muted = cx.theme().muted_foreground;

    TitleBar::new()
        .window_controls(false)
        .h(HEIGHT)
        .pl(px(0.))
        .bg(cx.theme().title_bar)
        .child(div().w(side).flex_shrink_0())
        .child(
            div()
                .id("parketer-title")
                .debug_selector(|| "parketer-title".into())
                .flex_1()
                .min_w_0()
                .text_center()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .truncate()
                .child(title),
        )
        .child(
            h_flex()
                .id("parketer-window-controls")
                .w(side)
                .flex_shrink_0()
                .justify_end()
                .pr(px(6.))
                .children(
                    controls
                        .into_iter()
                        .map(|control| render_control(control, maximized, muted, cx)),
                ),
        )
}

fn render_control(control: Control, maximized: bool, fg: Hsla, cx: &App) -> impl IntoElement {
    let (id, icon) = match control {
        Control::Minimize => ("parketer-minimize", IconName::WindowMinimize),
        Control::Maximize if maximized => ("parketer-maximize", IconName::WindowRestore),
        Control::Maximize => ("parketer-maximize", IconName::WindowMaximize),
        Control::Close => ("parketer-close", IconName::WindowClose),
    };
    let hover = cx.theme().secondary_hover;
    let active = cx.theme().secondary_active;
    let foreground = cx.theme().foreground;

    div()
        .w(SLOT)
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id(id)
                .debug_selector(move || id.into())
                .size(BUTTON)
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_color(fg)
                .hover(move |s| s.bg(hover).text_color(foreground))
                .active(move |s| s.bg(active).text_color(foreground))
                // Keep the press from turning into a window move.
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    match control {
                        Control::Minimize => window.minimize_window(),
                        Control::Maximize => window.zoom_window(),
                        // Through the action, which asks first while an export runs.
                        Control::Close => window.dispatch_action(Box::new(CloseWindow), cx),
                    }
                })
                .child(Icon::new(icon).xsmall()),
        )
}
