//! The settings menu behind the gear button (language, theme, shortcuts,
//! about) and the two windows it opens: keyboard shortcuts and About.

use std::sync::{Arc, LazyLock};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _, button::Button, h_flex, kbd::Kbd,
    popover::Popover, switch::Switch, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parketer_core::Lang;

use crate::i18n::{T, t};
use crate::settings::{SettingsState, ThemeChoice};
use crate::update::{self, UpdateState};

/// The application icon, 128 px, for the About window.
const ICON_128: &[u8] = include_bytes!("../../../assets/icons/parketer-128.png");
/// The window icon (used by X11; Wayland takes it from the .desktop file).
const ICON_256: &[u8] = include_bytes!("../../../assets/icons/parketer-256.png");

static ABOUT_ICON: LazyLock<Arc<Image>> =
    LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Png, ICON_128.to_vec())));

/// The window icon as RGBA pixels.
pub fn window_icon() -> Option<Arc<image::RgbaImage>> {
    image::load_from_memory_with_format(ICON_256, image::ImageFormat::Png)
        .ok()
        .map(|icon| Arc::new(icon.to_rgba8()))
}

/// "v1.0.0".
pub fn version() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// Shortcut rows of the shortcuts window: what, and its keys (one or two
/// chips joined by "/").
pub const SHORTCUTS: &[(T, &[&str])] = &[
    (T::ScOpen, &["Ctrl+O"]),
    (T::ScExport, &["Ctrl+E"]),
    (T::ScAddFilter, &["Ctrl+F"]),
    (T::ScGoToPage, &["Ctrl+G"]),
    (T::ScPrevNext, &["Alt+←", "Alt+→"]),
    (T::ScFirstLast, &["Alt+Home", "Alt+End"]),
    (T::ScCopyCell, &["Ctrl+C"]),
    (T::ScToggleSchema, &["Ctrl+B"]),
    (T::ScFileInfo, &["Ctrl+I"]),
    (T::ScShortcuts, &["Ctrl+/"]),
    (T::ScCloseWindow, &["Ctrl+W"]),
    (T::ScCloseDialog, &["Esc"]),
];

/// Libraries shown in the About window, with their licenses.
const LIBRARIES: &[(&str, &str)] = &[
    ("GPUI Kit, GPUI Component", "Apache-2.0"),
    ("GPUI", "Apache-2.0"),
    ("Apache Arrow, Apache Parquet (arrow-rs)", "Apache-2.0"),
    ("rust_xlsxwriter", "MIT / Apache-2.0"),
    ("chrono, chrono-tz", "MIT / Apache-2.0"),
    ("serde, serde_json", "MIT / Apache-2.0"),
    ("image", "MIT / Apache-2.0"),
    ("ureq, rustls, sha2", "MIT / Apache-2.0"),
    ("ring", "Apache-2.0 / ISC"),
    ("zstd, snap, brotli", "BSD-3-Clause"),
    ("lz4_flex", "MIT"),
    ("Lucide (icons)", "ISC"),
];

/// `PARKETER_DEBUG_MENU=settings|shortcuts|about` opens that menu or window
/// at start (debug builds; for screenshots).
fn debug_menu() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("PARKETER_DEBUG_MENU").ok()
    } else {
        None
    }
}

/// Opens the window named by `PARKETER_DEBUG_MENU`, if any (debug builds).
pub fn open_debug_window(window: &mut Window, cx: &mut App) {
    match debug_menu().as_deref() {
        Some("shortcuts") => open_shortcuts(window, cx),
        Some("about") => open_about(window, cx),
        _ => {}
    }
}

/// The gear button and its menu.
pub fn settings_button(id: &'static str) -> impl IntoElement {
    div().debug_selector(move || id.into()).child(
        Popover::new(SharedString::from(format!("{id}-menu")))
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new(id)
                    .outline()
                    .icon(IconName::Settings)
                    .tooltip(t(T::Settings)),
            )
            .default_open(debug_menu().as_deref() == Some("settings"))
            .content(|_, _, cx| render_menu(cx)),
    )
}

fn render_menu(cx: &mut Context<gpui_kit::component::popover::PopoverState>) -> AnyElement {
    let theme = cx.theme().clone();
    let settings = SettingsState::get(cx);
    let label = |text: &'static str| {
        div()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(text)
    };

    let languages = segmented(
        "settings-lang",
        &[(Lang::Ru, "Русский"), (Lang::En, "English")],
        settings.lang,
        SettingsState::set_lang,
        cx,
    );
    let theme_items = [
        (ThemeChoice::System, t(T::ThemeSystem)),
        (ThemeChoice::Light, t(T::ThemeLight)),
        (ThemeChoice::Dark, t(T::ThemeDark)),
    ];
    let themes = segmented(
        "settings-theme",
        &theme_items,
        settings.theme,
        SettingsState::set_theme,
        cx,
    );

    v_flex()
        .w(px(276.))
        .gap_2()
        .child(label(t(T::Language)))
        .child(languages)
        .child(div().h_1())
        .child(label(t(T::Theme)))
        .child(themes)
        .child(div().my_1().h(px(1.)).bg(theme.border))
        .child(menu_row(
            "settings-check-updates",
            t(T::CheckUpdates),
            update::menu_hint(&UpdateState::phase(cx), settings.lang).into(),
            |_, _, cx| update::menu_click(cx),
            cx,
        ))
        .child(
            h_flex()
                .id("settings-auto-updates")
                .justify_between()
                .gap_4()
                .px_2()
                .h(px(32.))
                .text_sm()
                .child(t(T::AutoUpdates))
                .child(
                    div()
                        .debug_selector(|| "settings-auto-updates-switch".into())
                        .child(
                            Switch::new("settings-auto-updates-switch")
                                .small()
                                .checked(settings.check_updates)
                                .on_click(|on, _, cx| SettingsState::set_check_updates(*on, cx)),
                        ),
                ),
        )
        .child(div().my_1().h(px(1.)).bg(theme.border))
        .child(menu_row(
            "settings-shortcuts",
            t(T::Shortcuts),
            "Ctrl+/".into(),
            cx.listener(|state, _, window, cx| {
                state.dismiss(window, cx);
                open_shortcuts(window, cx);
            }),
            cx,
        ))
        .child(menu_row(
            "settings-about",
            t(T::About),
            version().into(),
            cx.listener(|state, _, window, cx| {
                state.dismiss(window, cx);
                open_about(window, cx);
            }),
            cx,
        ))
        .into_any_element()
}

/// A row of mutually exclusive choices on a grey track.
fn segmented<V: Copy + PartialEq + 'static>(
    id: &'static str,
    items: &[(V, &'static str)],
    selected: V,
    pick: impl Fn(V, &mut App) + Clone + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    // Light: a white thumb on a grey track, as in the design. Dark: the
    // same idea in translucent white, so the choice stands out.
    let (thumb, track) = if dark {
        (
            theme.foreground.opacity(0.16),
            theme.foreground.opacity(0.06),
        )
    } else {
        (theme.background, theme.muted)
    };
    h_flex()
        .id(id)
        .p(px(3.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(track)
        .children(items.iter().enumerate().map(|(ix, &(value, text))| {
            let on = value == selected;
            let pick = pick.clone();
            let item_id = format!("{id}-{ix}");
            div()
                .id(SharedString::from(item_id.clone()))
                .debug_selector(move || item_id.clone())
                .flex_1()
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .text_sm()
                .cursor_pointer()
                .when(on, |d| {
                    d.bg(thumb)
                        .shadow_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                })
                .when(!on, |d| {
                    let fg = theme.foreground;
                    d.text_color(theme.muted_foreground)
                        .hover(move |s| s.text_color(fg))
                })
                .on_click(move |_, _, cx| pick(value, cx))
                .child(text)
        }))
}

fn menu_row(
    id: &'static str,
    text: &'static str,
    hint: SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .justify_between()
        .gap_4()
        .px_2()
        .h(px(32.))
        .rounded(px(6.))
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(theme.secondary_hover))
        .on_click(on_click)
        .child(text)
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(hint),
        )
}

/// One key combination as a chip.
fn chip(keys: &'static str) -> Kbd {
    Kbd::label(keys)
}

/// The keyboard shortcuts window.
pub fn open_shortcuts(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        let theme = cx.theme();
        let rows = SHORTCUTS.iter().enumerate().map(|(ix, (what, keys))| {
            h_flex()
                .justify_between()
                .gap_4()
                .py(px(7.))
                .when(ix > 0, |d| d.border_t_1().border_color(theme.border))
                .child(div().text_sm().child(t(*what)))
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .children(keys.iter().enumerate().flat_map(|(i, k)| {
                            let sep = (i > 0).then(|| div().child("/").into_any_element());
                            sep.into_iter().chain([chip(k).into_any_element()])
                        })),
                )
        });
        dialog.title(t(T::Shortcuts)).w(px(440.)).child(
            v_flex()
                .id("shortcuts")
                .debug_selector(|| "shortcuts".into())
                .gap_4()
                .child(v_flex().children(rows))
                .child(
                    h_flex().justify_end().child(
                        Button::new("shortcuts-close")
                            .label(t(T::Close))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                ),
        )
    });
}

/// The About window: name, version, what it does and the libraries used.
pub fn open_about(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        let theme = cx.theme();
        let libraries = LIBRARIES.iter().map(|(name, license)| {
            h_flex()
                .justify_between()
                .gap_4()
                .py(px(3.))
                .text_xs()
                .child(div().min_w_0().truncate().child(*name))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground)
                        .child(*license),
                )
        });
        dialog.w(px(460.)).child(
            v_flex()
                .id("about")
                .debug_selector(|| "about".into())
                .gap_4()
                .child(
                    h_flex()
                        .gap_4()
                        .child(img(ABOUT_ICON.clone()).size(px(72.)).flex_shrink_0())
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(t(T::AppName)),
                                )
                                .child(div().text_sm().text_color(theme.muted_foreground).child(
                                    format!("{} {}", t(T::Version), env!("CARGO_PKG_VERSION")),
                                )),
                        ),
                )
                .child(div().text_sm().child(t(T::AboutDescription)))
                .child(
                    v_flex()
                        .gap_1()
                        .text_sm()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().text_color(theme.muted_foreground).child(t(T::Author)))
                                .child(parketer_core::AUTHOR),
                        )
                        .child(
                            div()
                                .id("about-homepage")
                                .debug_selector(|| "about-homepage".into())
                                .text_color(theme.link)
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child(parketer_core::HOMEPAGE.trim_start_matches("https://"))
                                .on_click(|_, _, cx| cx.open_url(parketer_core::HOMEPAGE)),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child(t(T::BuiltWith)),
                        )
                        .child(
                            v_flex()
                                .p_3()
                                .rounded(px(8.))
                                .bg(theme.muted)
                                .children(libraries),
                        ),
                )
                .child(
                    h_flex().justify_end().child(
                        Button::new("about-close")
                            .label(t(T::Close))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                ),
        )
    });
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn icons_decode() {
        let icon = window_icon().expect("window icon");
        assert_eq!(icon.dimensions(), (256, 256));
        let about = image::load_from_memory(ICON_128).unwrap();
        assert_eq!((about.width(), about.height()), (128, 128));
    }

    #[test]
    fn shortcut_texts_in_both_languages() {
        for (what, keys) in SHORTCUTS {
            assert!(!what.get(Lang::Ru).is_empty());
            assert!(!what.get(Lang::En).is_empty());
            assert!(!keys.is_empty());
        }
    }
}
