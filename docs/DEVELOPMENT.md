# Parketer developer guide

How the project is laid out, how to build and check it, how the core works, and
how releases are made. For what the app does, see the [README](../README.md).

## Contents

- [Requirements](#requirements)
- [Project layout](#project-layout)
- [Running the app](#running-the-app)
- [Checks](#checks)
- [Test data](#test-data)
- [The core and the inspection CLI](#the-core-and-the-inspection-cli)
- [Filters](#filters)
- [Export](#export)
- [Benchmarks](#benchmarks)
- [Icon](#icon)
- [Packaging](#packaging)
- [CI and releases](#ci-and-releases)
- [Debugging switches](#debugging-switches)

## Requirements

- Rust 1.85+ (edition 2024). CI and releases use 1.100.1.
- [`just`](https://github.com/casey/just) is optional: every recipe is a plain
  `cargo` command.
- Linux: Wayland or X11 and the libraries GPUI builds against. On Arch:
  `sudo pacman -S --needed vulkan-icd-loader libxkbcommon wayland fontconfig`
  plus the Vulkan driver of your GPU (`vulkan-intel`, `vulkan-radeon` or
  `nvidia-utils`). On Ubuntu/Debian: `libxkbcommon-dev libxkbcommon-x11-dev
  libxcb1-dev libx11-xcb-dev libwayland-dev libfontconfig-dev libfreetype-dev
  libvulkan-dev libssl-dev libzstd-dev`.
- macOS: Xcode (GPUI compiles Metal shaders). Windows: the MSVC toolchain.

The first build takes 5–6 minutes (GPUI and its dependencies); later builds are
incremental.

## Project layout

| Path | What it is |
| --- | --- |
| `crates/parketer-core` | The library without UI: opening by the footer, schema, page reading, value formatting, filters, export, errors |
| `crates/parketer-app` | The desktop app, binary `parketer` (gpui-kit 0.13 on GPUI `gpui-pre` 0.3.16); UI texts in English and Russian in `src/i18n.rs` |
| `tools/gen-testdata` | Generator of test Parquet files (arrow / parquet 60.2) |
| `tools/parketer-inspect` | CLI to check the core by hand: file info, schema, pages, filter and export benchmarks |
| `tools/gen-icon` | Draws the icon (SVG) and renders the PNGs in `assets/icons/` |
| `assets/` | Icons (SVG, PNG 16–512, `parketer.ico`), `parketer.desktop`, the Parquet MIME type |
| `tools/package` | Installers: AppImage (`appimage.sh`, `Dockerfile`), MSI (`msi.sh`, `windows/parketer.wxs`), DMG (`dmg.sh`, `macos/Info.plist`), Linux desktop integration (`install-desktop.sh`) |
| `site/` | The website, published to GitHub Pages |
| `.github/workflows` | CI, release builds and the website deploy |
| `docs/` | This guide, the release checklist and the screenshots |

## Running the app

```sh
just run                                   # or:
cargo run --release -p parketer-app -- a.parquet b.parquet
```

Each file opens in its own window; an empty window (or one showing an error)
opens the file in place. Use the release build: debug GPUI scrolls slowly.

The release binary `target/release/parketer` is about 64 MiB (no debug info,
stripped). The `dist` profile used for installers adds fat LTO:
`cargo build --profile dist -p parketer-app` → `target/dist/parketer`, about
51 MiB on Linux, and takes about twice as long.

Settings and recent files live in `~/.config/parketer/` (`$XDG_CONFIG_HOME`
respected), `%APPDATA%\parketer\` on Windows: `settings.json`
(`{"language": "ru", "theme": "system"}`) and `recent.json` (up to five files).
On first start the folder of 1.0, `parket/`, is moved to `parketer/`.

Window frame: on Linux, when the compositor draws decorations (niri, KDE) the
app asks for server-side ones; otherwise (GNOME, weston) it draws its own title
bar with minimize, maximize and close, drag, double-click to maximize, the
window menu, resize edges, shadow and rounded corners. Windows and macOS use the
system title bar.

## Checks

```sh
just check
```

Runs `cargo build`, `cargo test`, `cargo clippy -- -D warnings` and
`cargo fmt --check` over the whole workspace. CI runs the same on every push.

## Test data

The generator writes files to `~/parketer-testdata` (outside git):

```sh
just testdata                          # the 1 GB main file and all small variants
just testdata --size 5GB --only main   # only a 5 GB main file
cargo run --release -p gen-testdata -- --help
```

| File | Contents |
| --- | --- |
| `main_<size>.parquet` | `--size` (default 1GB), row groups of 256K rows, page index (column and offset index) |
| `no_page_index.parquet` | `--aux-size` (64MB), statistics per column chunk only, no page index |
| `single_row_group.parquet` | `--aux-size`, everything in one row group |
| `empty.parquet` | the full schema, 0 rows |
| `corrupt_footer.parquet` | a valid file with a truncated footer |
| `not_parquet.parquet` | CSV text with a `.parquet` extension |
| `MANIFEST.txt` | rows, row groups, bytes and time of every run (appended) |

Sizes such as `1GB`, `500MB`, `64MiB` or `1.5G` are binary units
(1GB = 1024³ bytes) and approximate. Other options: `--null-ratio` (default
0.1), `--row-group-rows`, `--compression none|snappy|zstd` (default zstd),
`--seed`.

Columns: `id` int64, `int32_col`, `double_col` (with NaN, ±inf, −0.0),
`decimal_12_2`, `decimal_38_10`, `ts_ms_utc` timestamp(ms, UTC), `date_col`
date32 (1900–2100), `bool_col`, `category` (few values), `name` (Cyrillic, CJK,
emoji), `long_text` (now and then 100–300 KB strings), `payload` binary,
`address` struct, `items` list<struct<sku, qty, price decimal(12,2)>>, `tags`
map<string, string>. The data is deterministic for a given `--seed`.

## The core and the inspection CLI

```sh
just inspect info FILE                         # summary, row groups, schema
just inspect info FILE --row-groups --lang en  # every row group, in English
just inspect page FILE 3000                    # page 3000 (1,000 rows each)
just inspect page FILE 0 --rows 3 --vertical --width 200
just inspect bench FILE                        # timings and peak memory
just inspect filter FILE -w "category = розница" -w "double_col > 0"
just inspect export FILE csv -o /tmp/out.csv   # csv, xlsx or json
```

Filter conditions are `column operator value`, with the operators
`= != > >= < <= contains null notnull`.

The main API of `parketer-core`:

- `ParquetFile::open(path)` reads only the footer and the offset index.
  `info()` returns the row count, row groups with cumulative offsets,
  compression, whether a page index is present, and the schema tree
  (`TypeNode`: a friendly type name in English or Russian, the logical type such
  as `decimal(12,2)`, and the physical type).
- `read_page(offset, limit)` and `read_page_number(n, size)` read at most 1,000
  rows: only the row groups needed, and inside them a `RowSelection`; with an
  offset index, pages that are not needed are neither read nor decompressed.
- `Page::cell(row, col, &FormatOptions)` gives the text of a cell (`None` is
  NULL). `FormatOptions::export()` writes binary values as base64.
- Errors are `ParketerError`: a `kind` (not found, no permission, a folder, not
  Parquet, corrupt, encrypted, unsupported, I/O), `message(Lang)` and technical
  `details`.

## Filters

“+ Add filter” (Ctrl+F) opens a row “column · operator · value · Apply ·
Cancel”. An invalid value is marked red with a hint and Apply is disabled.
Applied filters become chips; conditions are combined with AND. The scan runs
in the background: until 1,000 rows are found the table shows “Applying
filter… N% scanned” with Cancel; the first page of results appears as soon as
1,000 rows are found while the total keeps counting.

| Column type | Operators |
| --- | --- |
| Text | =, ≠, contains, empty, not empty |
| Integer, floating point, decimal, date, time, timestamp | =, ≠, >, ≥, <, ≤, empty, not empty |
| Boolean | = (true / false), empty, not empty |
| Struct, list, map, binary | empty, not empty |

Comparison rules:

- NULL (“empty”) passes no comparison except “empty”; `≠ 5` does not find it
  either.
- Text: `=` and `≠` are exact and case-sensitive (`=` with an empty value finds
  empty strings). `contains` ignores case for every language (Cyrillic, “Ё/ё”,
  “ß”).
- Numbers: a dot or a comma as the decimal separator; spaces between digit
  groups are allowed (`1 000,5`). Integers and decimals compare exactly: on an
  integer column `> 2,5` means `≥ 3`, and `= 2,5` finds nothing.
- Floating point: `0` equals `-0`. NaN is a value, not empty: `≠ x` (any number)
  and `= NaN` find it; `>`, `<`, `≥`, `≤` never do and do not accept NaN.
  `inf` and `-inf` work.
- Dates and times: `YYYY-MM-DD`, `YYYY-MM-DD HH:MM`, `YYYY-MM-DD HH:MM:SS`, with
  fractions `HH:MM:SS.mmm` (`T` instead of the space is fine); for time columns
  `HH:MM[:SS]`. A value means the whole period it names: `= 2024-03-01` is any
  moment of that day, `> 2024-03-01` starts the next day, `= 2024-03-01 10:15`
  is that minute. Times are read in the column's time zone; a timestamp without
  a zone is taken as written.
- `true` / `false` are accepted in every UI language.

How it works (`parketer_core::filter`): conditions compile to Arrow
comparisons; the file is scanned by row group on up to 8 threads (each with its
own file handle), reading only the columns in the conditions. Row groups whose
footer statistics (min/max, null count) rule out a match are skipped unread.
Every row group keeps its match count and a row bitmap, so any page of results
is read directly. Cancel takes effect within one batch (8,192 rows).

## Export

“Export…” (Ctrl+E) offers CSV, Excel or JSON and a destination (by default next
to the source, same name, new extension; “Change…” opens the system save
dialog). **The whole file is exported; filters are not applied.** The export
runs in the background with progress, rows done, time left and Cancel; one
export per window. Closing the window during an export asks first.

The output is written to a temporary `.name.csv.parketer-part` next to the
target and renamed over it at the end. On cancel or error the temporary file is
removed and an existing file of the same name stays untouched.

| Format | Rules |
| --- | --- |
| CSV | RFC 4180 with `;` as the separator, UTF-8 with BOM, CRLF line ends, a header row. A field is quoted when it holds `;`, `"`, CR or LF; inner quotes are doubled. NULL is an empty field. Numbers with a dot, dates and times in ISO 8601 (`2024-01-01T06:00:00.123+06:00`, UTC as `Z`), booleans `true`/`false`, binary as base64, struct/list/map as a JSON string. |
| JSON | An array of objects, one object per line, UTF-8 without BOM. NULL is `null`; integers (int64 included) and decimals are exact numbers; floats are numbers, but **NaN and ±Infinity become `null`**; dates and times are ISO strings; binary is a base64 string; struct/list/map are strings with their JSON. |
| Excel | `.xlsx` with sheets “Данные 1”, “Данные 2”, … (Russian for “Data”, whatever the UI language) of 1,000,000 rows each and a bold frozen header. NULL is an empty cell. Integers are numbers up to 2^53 in magnitude, text beyond; decimals are numbers (formatted with all their digits) up to 15 significant digits, text beyond; NaN and ±inf are text. Dates, times and timestamps are real Excel dates, to the millisecond; a timestamp with a zone is shown in that zone; years outside 1900–9999 are ISO text. Text over 32,767 characters is cut. Over 5,000,000 rows the dialog warns that Excel may not open the result. |

How it works (`parketer_core::export`): the file is cut into chunks of 16,384
rows (inside a row group through `RowSelection`, so with an offset index no
extra pages are read). Up to 8 threads read and format chunks and one thread
writes them in order; at most two chunks per thread run ahead of the writer, so
memory does not grow with the file. Excel goes through `rust_xlsxwriter` in
constant-memory mode: sheet rows are kept in temporary files in the destination
folder (not in `/tmp`, often a RAM disk) and zipped into the `.xlsx` at the end
(compression level 3, ZIP64). Cancel takes effect within one batch (4,096
rows); an `.xlsx` already being zipped is finished, then removed.

## Benchmarks

All numbers: release build, NVMe SSD, warm OS cache (not dropped), 20 CPU
threads. Best of two runs. Targets: first page ≤ 2 s, any other page ≤ 1 s,
peak memory ≤ 500 MB.

### Reading

`just inspect bench FILE`. A page is 1,000 rows × 15 columns, every cell
formatted as text. Random page: mean / max of 10 random pages.

| File | Size | Row groups | Open | Open + first page | Random page | Last page | Peak RSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| main_1GB | 1.0 GiB | 27 | 1 ms | 20 ms | 19 / 26 ms | 3 ms | 29 MiB |
| main_5GB | 5.0 GiB | 133 | 3 ms | 16 ms | 18 / 22 ms | 5 ms | 30 MiB |
| main_10GB | 10 GiB | 266 | 8 ms | 29 ms | 17 / 25 ms | 3 ms | 34 MiB |
| no_page_index | 1.0 GiB | 99 | 1 ms | 14 ms | 10 / 12 ms | 8 ms | 26 MiB |
| single_row_group | 1.0 GiB | 1 | 1 ms | 18 ms | 6 / 7 ms | 4 ms | 28 MiB |

### Filters

`just inspect filter FILE -w "…"`. “First page” is the time to the first 1,000
matching rows, “full scan” to the final count. Scanning uses up to 8 threads.

| File | Filter | Matches | First page | Full scan | Peak RSS |
| --- | --- | ---: | ---: | ---: | ---: |
| main_1GB | `long_text contains щётка` | 3,477,940 | 257 ms | 832 ms | 120 MiB |
| main_1GB | `long_text contains zzzz` | 0 | 620 ms | 620 ms | 106 MiB |
| main_1GB | `name contains INDEX` | 261,131 | 66 ms | 116 ms | 35 MiB |
| main_1GB | `int32_col > 1000000000` | 1,675,143 | 28 ms | 63 ms | 45 MiB |
| main_1GB | `category = розница AND double_col > 0` | 521,431 | 42 ms | 47 ms | 45 MiB |
| main_5GB | `long_text contains щётка` | 17,393,959 | 231 ms | 3.1 s | 130 MiB |
| main_5GB | `long_text contains zzzz` | 0 | 3.2 s | 3.2 s | 116 MiB |
| main_5GB | `name contains INDEX` | 1,305,877 | 79 ms | 571 ms | 37 MiB |
| main_5GB | `int32_col > 1000000000` | 8,376,973 | 23 ms | 271 ms | 47 MiB |
| main_5GB | `category = розница AND double_col > 0` | 2,611,048 | 65 ms | 510 ms | 61 MiB |
| main_10GB | `long_text contains щётка` | 34,758,657 | 232 ms | 6.8 s | 139 MiB |
| main_10GB | `long_text contains zzzz` | 0 | 6.5 s | 6.5 s | 114 MiB |
| main_10GB | `name contains INDEX` | 2,611,356 | 71 ms | 1.2 s | 46 MiB |
| main_10GB | `int32_col > 1000000000` | 16,741,512 | 36 ms | 537 ms | 57 MiB |
| main_10GB | `category = розница AND double_col > 0` | 5,217,458 | 60 ms | 986 ms | 63 MiB |

`long_text` holds long multilingual text, the heaviest case for `contains`;
`zzzz` never matches, so its first page (“Nothing found”) comes only after the
full scan. Statistics skipping: `id > 69000000` on main_10GB skips 263 of 266
row groups, 31 ms in total.

### Export

`just inspect export FILE csv|json|xlsx -o OUT`. Time from start to the
finished file, including `fsync` (CSV/JSON) and zipping (Excel). Reading and
formatting use up to 8 threads.

| File | Rows | Format | Time | Of which zipping | Output | Peak RSS |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| main_1GB | 6,963,200 | CSV | 8.7 s | | 4.4 GiB | 288 MiB |
| main_1GB | 6,963,200 | JSON | 9.6 s | | 5.6 GiB | 296 MiB |
| main_1GB | 6,963,200 | Excel | 87 s | 39 s | 1.7 GiB (7 sheets) | 398 MiB |
| main_5GB | 34,848,768 | CSV | 43 s | | 22.0 GiB | 320 MiB |
| main_5GB | 34,848,768 | JSON | 46 s | | 27.8 GiB | 329 MiB |
| main_10GB | 69,648,384 | CSV | 81 s | | 44.0 GiB | 328 MiB |
| main_10GB | 69,648,384 | JSON | 98 s | | 55.7 GiB | 343 MiB |

Memory does not depend on the file size. Excel is the slowest: one thread
writes the cells and one thread zips the `.xlsx` at the end.

## Icon

A herringbone parquet in warm wood tones with dark seams, in a rounded square,
with a white table card in the lower right corner. `tools/gen-icon` generates
the SVG in code and rasterizes it with resvg:

```sh
cargo run -p gen-icon   # assets/icons/parketer.svg, parketer-small.svg, parketer-{16..512}.png
```

16 and 32 px come from a simplified variant (`parketer-small.svg`) so they stay
readable. `parketer.ico` is built from the PNGs
(`magick assets/icons/parketer-{16,32,48,64,128,256}.png assets/icons/parketer.ico`)
and embedded in `parketer.exe` by `crates/parketer-app/build.rs`. On Wayland the
window icon comes from `parketer.desktop` (app id `parketer`), on X11 from
`WindowOptions.icon`.

## Packaging

Every script builds with the `dist` profile and writes to `dist/`.

| Script | Runs on | Output |
| --- | --- | --- |
| `just appimage` | Linux, in an Ubuntu 22.04 container (docker) | `parketer-<version>-linux-x86_64.AppImage`, glibc ≤ 2.35 |
| `just appimage --native` | Linux, this machine | the same, needing this machine's glibc |
| `tools/package/msi.sh` | Windows (Git Bash) with `dotnet tool install --global wix --version 6.0.2` | `parketer-<version>-windows-x86_64.msi` |
| `tools/package/dmg.sh` | macOS on Apple Silicon | `parketer-<version>-macos-arm64.dmg` |

- **AppImage**: the AppDir (`target/appimage/Parketer.AppDir`) holds the
  binary, the desktop file, hicolor icons and the MIME type; appimagetool 1.9.1
  and the type-2 runtime are downloaded once to `~/.cache/parketer-tools` and
  checked by SHA-256; the squashfs uses zstd. `--appdir-only` stops at the
  AppDir. `just install-desktop` / `just uninstall-desktop` add or remove the
  menu entry, icons and “Open with” for the current user.
- **MSI** (WiX v6): per-user, no administrator rights, installs to
  `%LOCALAPPDATA%\Programs\Parketer` with a Start menu shortcut and “Open with”
  for `.parquet`. The `UpgradeCode` in `windows/parketer.wxs` must never change.
- **DMG**: `Parketer.app` with `Info.plist` (document type `.parquet`), an
  `.icns` built from the PNGs, an ad hoc signature, and a link to Applications.

None of the installers is code-signed or notarized yet.

## CI and releases

- `.github/workflows/ci.yml` runs fmt, clippy and the tests on Linux for every
  push and pull request.
- `.github/workflows/release.yml` builds the three installers on a `v*` tag and
  attaches them to a **draft** GitHub Release. A push that changes the
  packaging (`tools/package/**` or the workflow) builds them too, as workflow
  artifacts only.
- `.github/workflows/pages.yml` publishes `site/` to GitHub Pages when it
  changes on `main`.

To release: bump `version` in the root `Cargo.toml` (and
`X-AppImage-Version` in `assets/parketer.desktop`), update `CHANGELOG.md`, go
through [the release checklist](release-checklist.md), then
`git tag vX.Y.Z && git push origin vX.Y.Z`. Check the draft release and publish
it.

## Debugging switches

Environment variables read at start-up (not saved):

| Variable | Effect |
| --- | --- |
| `PARKETER_LANG=en\|ru` | UI language for this run |
| `PARKETER_THEME=system\|light\|dark` | theme for this run |
| `PARKETER_CSD=1` | draw the app's own title bar on Linux |
| `PARKETER_DEBUG_FILTER="id > 5; editor:name contains x"` | apply conditions right after opening; `editor:` fills the filter row (debug builds) |
| `PARKETER_DEBUG_EXPORT=dialog[:xlsx]` or `csv:/path/out.csv` | open the export dialog, or start an export at once |
| `PARKETER_DEBUG_MENU=settings\|shortcuts\|about` | open that menu or window, handy for screenshots |
