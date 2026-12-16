# Changelog

## Unreleased

- Updates: a few seconds after start, and once a day, Parketer asks GitHub
  for the latest release. When there is a newer one, an “Update to X” button
  appears next to the gear: it downloads the file for this system, checks
  its SHA-256, installs it and offers a restart (the AppImage replaces
  itself, the .msi installs after the restart, `Parketer.app` is replaced
  from the .dmg). Builds that were not installed from a release file only
  open the download page. The settings menu has “Check for updates” and a
  switch for the automatic check.
- The release workflow stops when the tag does not match the version in
  `Cargo.toml`.

- “About the file” window (the ⓘ button next to “Open…”, or Ctrl+I) shows
  what the Parquet footer says, in four tabs: a summary (rows, row groups,
  sizes, compression, created by, format version, page index), every
  column with its type, size, null count and min/max from the statistics,
  the row groups, and the key-value metadata with a copy button for each
  value. Nothing extra is read from disk.

## 1.2.0: UUID as text

- UUID columns (`FIXED_LEN_BYTE_ARRAY(16)` with the UUID logical type) are
  shown as `123e4567-e89b-12d3-a456-426614174000` instead of “16 bytes”: in
  the table, when copying, and in CSV, JSON and Excel export. Filters work on
  them as on text; “=” accepts a UUID in any case, with or without dashes.

## 1.1.0: Windows, macOS and a new name

The app is now called **Parketer**, and it runs on Windows and macOS too.

### Platforms
- Windows x64: an `.msi` that installs for the current user without
  administrator rights, with a Start menu shortcut and “Open with” for
  `.parquet`. The app has its icon and no console window.
- macOS on Apple Silicon: a `.dmg` with `Parketer.app`, registered for
  `.parquet` files.
- Windows and macOS use the system title bar and window buttons.
- Release files are named `parketer-<version>-<os>-<arch>`.

### Renamed to Parketer
- The app, binary (`parketer`), desktop file, icons and installers.
- Settings move from `~/.config/parket/` to `~/.config/parketer/` on first
  start (`%APPDATA%\parketer\` on Windows).
- `just install-desktop` removes what 1.0 installed under the old name.
- Environment variables are now `PARKETER_*`.

### Other
- About shows the author and a link to the project on GitHub.
- Licensed under MIT OR Apache-2.0.
- A website at <https://orenvadi.github.io/parketer/>, a new README in English
  and Russian, and a developer guide in `docs/DEVELOPMENT.md`.
- CI on every push; installers for all three platforms are built on a tag.

## 1.0.0: first release (Linux x86_64)

Parket, a native viewer and converter for Parquet files of any size.

### Opening files and windows
- Open with a button, Ctrl+O, drag and drop or from the command line
  (`parket a.parquet b.parquet`); one file per window.
- Only the footer is read: files of tens of gigabytes open in a fraction of a
  second and are never loaded into memory whole.
- An empty window with a drop zone and the five most recent files.
- Clear error screens (not Parquet, corrupt, no permission, encrypted,
  unsupported compression) with “Details” and “Copy details”.
- A yellow bar when the file changes or is deleted on disk, with “Reopen”.

### Viewing
- A table of 1,000 rows per page, a sticky header with types, a row number,
  resizable columns, and a card with the full value on double click.
- Page navigation: buttons, a page number field, Alt+←/→, Alt+Home/End, Ctrl+G.
- A schema panel: rows, columns, compression, friendly and technical types,
  expandable nested types; Ctrl+B.
- Copy a value (Ctrl+C) or a row as JSON.

### Filters
- Conditions on columns without SQL, combined with AND: =, ≠, contains, >, ≥,
  <, ≤, empty, not empty; true / false for booleans in any language.
- A parallel background scan with progress and cancel; the first page of
  results appears as soon as 1,000 rows are found.

### Export
- The whole file to CSV (`;`, UTF-8 with BOM, CRLF), Excel (1,000,000 rows per
  sheet) and JSON, streamed in the background with progress, time left and
  cancel.
- A partly written file is removed on cancel or error; closing the window
  during an export asks first.

### Settings and look
- A gear menu: language (Russian / English), theme (system / light / dark),
  keyboard shortcuts (Ctrl+/) and About; applied at once in every window and
  saved in `~/.config/parket/settings.json`.
- The app's own title bar where the compositor draws no frame (GNOME).
- An icon: herringbone parquet with a table card.

### Packaging
- An x86_64 AppImage (`just appimage`) and a per-user install
  (`just install-desktop`) with a menu entry, icons and “Open with” for
  `.parquet`.

### Known limitations
- Linux x86_64 only.
- Not code-signed.
- Export always covers the whole file, filters are not applied; no sorting.
