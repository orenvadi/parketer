//! Actions and their key bindings.

use gpui_kit::{App, KeyBinding, actions};

actions!(
    parketer,
    [
        Open,
        ToggleSchema,
        FocusPageInput,
        PrevPage,
        NextPage,
        FirstPage,
        LastPage,
        CloseWindow,
        CopyValue,
        CopyRowJson,
        AddFilter,
        CancelFilterEditor,
        ExportFile,
        ShowShortcuts,
        ShowFileInfo,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-o", Open, None),
        KeyBinding::new("ctrl-b", ToggleSchema, None),
        KeyBinding::new("ctrl-g", FocusPageInput, None),
        KeyBinding::new("alt-left", PrevPage, None),
        KeyBinding::new("alt-right", NextPage, None),
        KeyBinding::new("alt-home", FirstPage, None),
        KeyBinding::new("alt-end", LastPage, None),
        KeyBinding::new("ctrl-w", CloseWindow, None),
        KeyBinding::new("ctrl-f", AddFilter, None),
        KeyBinding::new("ctrl-e", ExportFile, None),
        KeyBinding::new("ctrl-/", ShowShortcuts, None),
        KeyBinding::new("ctrl-i", ShowFileInfo, None),
        KeyBinding::new("escape", CancelFilterEditor, Some("FilterEditor")),
        // Only inside the table, so that Ctrl+C in text fields keeps copying text.
        KeyBinding::new("ctrl-c", CopyValue, Some("DataTable")),
    ]);
}
