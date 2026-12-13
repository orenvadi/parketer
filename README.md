<div align="center">

<img src="assets/icons/parketer-256.png" width="112" alt="Parketer icon">

# Parketer

**Open a 10 GB Parquet file in 29 ms.**

A native desktop viewer for Parquet files of any size. Browse, filter and export
tens of millions of rows while using less memory than a browser tab.

[**Download**](https://github.com/orenvadi/parketer/releases/latest) ·
[Website](https://orenvadi.github.io/parketer/) ·
[Русская версия](README.ru.md)

![Parketer showing a 10 GB file with 69.6 million rows](docs/images/10gb-file-overview.png)

</div>

## Why Parketer

Most tools either load the whole file into memory or ask you to write SQL first.
Parketer reads only what is on the screen. The file's footer and page index say
exactly where each row lives, so a 10 GB file opens as fast as a 10 MB one.

| | |
| --- | --- |
| **29 ms** | to open a 10 GiB file and show the first 1,000 rows |
| **17 ms** | to jump to any page among 69.6 million rows |
| **34 MiB** | peak memory while browsing, whatever the file size |
| **~12 MB** | installer. No JVM, no Electron, no Python. |

## Features

- **Instant on any size.** Pages of 1,000 rows, a sticky header with column
  types, a row number on every row and a jump to any page.
- **Filters over the whole file, no SQL.** `=`, `≠`, `contains`, `>`, `≥`, `<`,
  `≤`, empty and not empty, combined with AND. The first matches show up at once
  while the scan goes on in the background; row groups that cannot match are
  skipped by their statistics.
- **Export to CSV, Excel and JSON.** The whole file, in the background, with
  progress, a time estimate and cancel. Memory stays under 400 MiB even for
  70 million rows.
- **Reads real-world files.** Every compression codec (Snappy, Zstd, Gzip,
  Brotli, LZ4), nested structs, lists and maps, decimals, timestamps with time
  zones, and files without a page index.
- **Truly native.** Written in Rust and drawn on the GPU with
  [GPUI](https://www.gpui.rs/). Smooth scrolling, no runtime to install, works
  fully offline: no telemetry, no update checks, no network at all.
- **Made to feel at home.** Light and dark themes, English and Russian,
  keyboard shortcuts, recent files, drag and drop, clear error screens, and
  “Open with” for `.parquet` on every platform.

<div align="center">
<img src="docs/images/first-page.png" width="720" alt="Parketer start window">
</div>

## Download

| Platform | File | Notes |
| --- | --- | --- |
| **macOS** | `parketer-<version>-macos-arm64.dmg` | Apple Silicon, macOS 11 or newer |
| **Windows** | `parketer-<version>-windows-x86_64.msi` | Windows 10/11 x64, installs for the current user without admin rights |
| **Linux** | `parketer-<version>-linux-x86_64.AppImage` | x86_64 with glibc 2.35+ (Ubuntu 22.04, Debian 12, Fedora 36 and newer) |

Get them from the [latest release](https://github.com/orenvadi/parketer/releases/latest).

> [!NOTE]
> The builds are not code-signed yet.
> **macOS** may say the app is damaged: after moving it to Applications, run
> `xattr -dr com.apple.quarantine /Applications/Parketer.app` once.
> **Windows** SmartScreen may warn you: choose *More info → Run anyway*.

<details>
<summary>Linux: make the AppImage executable and add it to the menu</summary>

```sh
chmod +x parketer-*-linux-x86_64.AppImage
./parketer-*-linux-x86_64.AppImage data.parquet
```

To get a menu entry and “Open with” for `.parquet`, clone the repository and
run `just install-desktop path/to/the.AppImage` (everything goes to your home
folder; `just uninstall-desktop` removes it).

The AppImage uses the system's graphics libraries: a Vulkan driver,
`libxkbcommon`, and Wayland or X11. Any current desktop has them.
</details>

## Performance

Release build, NVMe SSD, warm OS cache. A page is 1,000 rows × 15 columns, every
cell formatted as text, as the interface does it. Random page: mean and maximum
over 10 random pages.

| File | Rows | Open | Open + first page | Random page | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 GiB | 7.0 M | 1 ms | 20 ms | 19 / 26 ms | 29 MiB |
| 5 GiB | 34.8 M | 3 ms | 16 ms | 18 / 22 ms | 30 MiB |
| 10 GiB | 69.6 M | 8 ms | 29 ms | 17 / 25 ms | 34 MiB |

**Filters** on the 10 GiB file (69.6 M rows):

| Filter | Matches | First page | Whole file | Peak memory |
| --- | ---: | ---: | ---: | ---: |
| `int32_col > 1000000000` | 16.7 M | 36 ms | 537 ms | 57 MiB |
| `category = розница AND double_col > 0` | 5.2 M | 60 ms | 986 ms | 63 MiB |
| `name contains INDEX` | 2.6 M | 71 ms | 1.2 s | 46 MiB |
| `long_text contains …` (long multilingual text) | 34.8 M | 232 ms | 6.8 s | 139 MiB |
| `id > 69000000` (263 of 266 row groups skipped) | | | 31 ms | |

**Export** of the whole file:

| File | Format | Time | Output | Peak memory |
| --- | --- | ---: | ---: | ---: |
| 10 GiB, 69.6 M rows | CSV | 81 s | 44 GiB | 328 MiB |
| 10 GiB, 69.6 M rows | JSON | 98 s | 56 GiB | 343 MiB |
| 1 GiB, 7.0 M rows | Excel | 87 s | 1.7 GiB, 7 sheets | 398 MiB |

The test files come from `tools/gen-testdata`: 15 columns of every common type,
Zstd compression, row groups of 256K rows. See
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#benchmarks) for how to reproduce them.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+O | Open a file |
| Ctrl+F | Add a filter |
| Ctrl+E | Export |
| Ctrl+B | Show or hide the schema |
| Ctrl+G | Go to page |
| Alt+← / Alt+→ | Previous / next page |
| Alt+Home / Alt+End | First / last page |
| Ctrl+C | Copy the cell value |
| Ctrl+/ | All shortcuts |
| Ctrl+W | Close the window |

## Building from source

```sh
git clone https://github.com/orenvadi/parketer
cd parketer
cargo run --release -p parketer-app -- data.parquet
```

You need Rust 1.85 or newer; on Linux also the Vulkan, xkbcommon, Wayland and
fontconfig development packages. Everything else (project layout, test data,
the inspection CLI, packaging and releases) is in
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Contributing

Bug reports and pull requests are welcome. Before sending a change, run
`just check` (build, tests, clippy and rustfmt).

## License

Parketer is made by **Nursultan Baktybekov** ([@orenvadi](https://github.com/orenvadi))
and is available under either of

- [MIT license](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

at your option.
