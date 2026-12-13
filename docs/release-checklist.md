# Release checklist

Checks by hand before a release. Test files: `just testdata` (in
`~/parketer-testdata`). Check the built installers, in the light and dark
themes, in English and Russian.

## Build
- [ ] `just check` passes; CI is green on `main`.
- [ ] The version is bumped in `Cargo.toml` and `assets/parketer.desktop`;
      `CHANGELOG.md` has the release.
- [ ] The tag's release workflow built all three installers and published the
      release with `parketer-<version>-linux-x86_64.AppImage`,
      `parketer-<version>-windows-x86_64.msi` and
      `parketer-<version>-macos-arm64.dmg`.
- [ ] The Linux job log says “Highest glibc symbol” is 2.35 or lower.
- [ ] `parketer --version` prints the version.

## Install
- [ ] Linux: the AppImage starts on Ubuntu 22.04 (or newer) and on Arch.
      `just install-desktop` adds Parketer to the menu with its icon and to
      “Open with” for `.parquet` without changing the default app;
      `just uninstall-desktop` removes it all.
- [ ] Windows: the MSI installs without administrator rights; the Start menu
      shortcut, the icon in the window and taskbar, and “Open with” work; a new
      version replaces the old one; uninstall leaves nothing behind.
- [ ] macOS: the DMG opens, the app runs from Applications (after removing the
      quarantine flag), opens `.parquet` from Finder, and the traffic lights
      do not cover the app's buttons.

## Opening files and windows
- [ ] Open by the “Open file” button, Ctrl+O, drag and drop, a path on the
      command line.
- [ ] A 10 GB file shows its first page in under 2 s.
- [ ] An empty window opens the file in place, a busy one in a new window.
- [ ] Recent files: five of them with name, folder, size and date; a deleted
      file shows an error screen and leaves the list.
- [ ] The window title is “name.parquet — Parketer”.
- [ ] Linux: under GNOME the window draws its own title bar, under niri/KDE the
      system one. Windows and macOS: the system title bar with its buttons.

## Viewing
- [ ] Pages of 1,000 rows; “Rows 1–1,000 of N”; buttons and the page field (a
      number out of range is clamped).
- [ ] Row numbers, types in the header, resizable columns, “…” on long text, the
      value card on double click.
- [ ] NULL is a grey “null”; struct/list/map are one-line JSON; binary shows
      “binary data, N bytes”.
- [ ] Ctrl+C and the context menu copy a value and a row (JSON).
- [ ] Schema: rows, columns, compression; types; nested types expand; Ctrl+B.

## Filters
- [ ] Ctrl+F / “+ Add filter”; Enter applies, Esc closes the row.
- [ ] Text, numbers (dot and comma), dates, true/false, empty / not empty.
- [ ] An invalid value is a red field with a hint, Apply is disabled.
- [ ] “Applying filter… N% scanned” with Cancel; “Found: N”; chips with ×;
      “Reset”; “Nothing found”.

## Export
- [ ] Ctrl+E; CSV, Excel, JSON; the default path next to the source; “Change…”.
- [ ] The progress bar, “Cancel”, “Done”, “Show in folder”.
- [ ] The Excel sheet-count warning for files over 5 million rows.
- [ ] Cancel and errors (no space, no permission) remove the partial file.
- [ ] Closing the window during an export asks first.

## Settings
- [ ] The gear in the toolbar and on the empty screen; language and theme
      change at once in every window and survive a restart.
- [ ] Ctrl+/ shows the shortcuts; About shows the version, the author, the
      GitHub link (it opens the browser) and the libraries.
- [ ] Esc closes menus and dialogs.
- [ ] Settings of 1.0 (`~/.config/parket/`) are picked up after the update.

## Errors
- [ ] Not Parquet, corrupt, no permission, encrypted: a clear message,
      “Open another file”, “Details”, “Copy details”.
- [ ] A file changed or deleted while open: the yellow bar and “Reopen”.

## Website
- [ ] <https://orenvadi.github.io/parketer/> shows the new version; the
      download buttons point at the new files.
