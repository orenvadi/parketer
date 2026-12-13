//! Draws the Parketer icon and renders it to PNG.
//!
//! The icon is a rounded square of herringbone parquet in warm wood tones
//! with dark seams, and a white table card with a green header and a grey
//! grid in the bottom-right corner. Small sizes (16 and 32 px) use a
//! simplified drawing: fewer, wider planks and a 2×3 grid with thicker
//! lines, so that the picture stays readable.
//!
//! Usage: `cargo run -p gen-icon [-- OUT_DIR]` (default `assets/icons`).
//! Writes `parketer.svg`, `parketer-small.svg` and `parketer-<size>.png`.

use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use resvg::{tiny_skia, usvg};

const SIZES: [u32; 7] = [16, 32, 48, 64, 128, 256, 512];
/// Sizes drawn from the simplified picture.
const SMALL_UP_TO: u32 = 32;

/// Wood tones of the planks, repeated along each column.
const WOOD: [&str; 4] = ["#A86E3C", "#D9A56C", "#B47A45", "#C8925A"];
const SEAM: &str = "#7A4A22";
const BASE: &str = "#B47A45";
const GREEN: &str = "#1F7A4D";
const GRID: &str = "#D4D4D8";

/// Drawing parameters of one variant (all in a 512×512 box).
struct Style {
    /// Width of a herringbone column; planks are half as tall.
    column: i32,
    seam: f32,
    /// Card: x, y, width, height, corner radius.
    card: (i32, i32, i32, i32, i32),
    header: i32,
    /// Number of grid columns and body rows.
    cols: i32,
    rows: i32,
    line: f32,
    shadow: i32,
}

const FULL: Style = Style {
    column: 64,
    seam: 3.0,
    card: (208, 176, 248, 252, 24),
    header: 60,
    cols: 3,
    rows: 4,
    line: 6.0,
    shadow: 12,
};

const SMALL: Style = Style {
    column: 128,
    seam: 12.0,
    card: (192, 176, 288, 288, 40),
    header: 80,
    cols: 2,
    rows: 2,
    line: 24.0,
    shadow: 0,
};

/// Herringbone: columns of slanted planks, leaning up and down in turn.
fn planks(svg: &mut String, s: &Style) {
    let w = s.column;
    let h = w / 2;
    let _ = write!(
        svg,
        r#"<g stroke="{SEAM}" stroke-width="{}" stroke-linejoin="round">"#,
        s.seam
    );
    let columns = 512 / w + 2;
    let planks = (512 + 2 * w) / h + 2;
    for c in 0..columns {
        let x0 = -w / 2 + c * w;
        let x1 = x0 + w;
        for k in 0..planks {
            // Even columns rise to the right, odd ones fall.
            let (a, b) = if c % 2 == 0 {
                let y = -h + k * h;
                ((x0, y), (x1, y - w))
            } else {
                let y = -3 * h + k * h;
                ((x0, y), (x1, y + w))
            };
            let fill = WOOD[((k + c) % 4) as usize];
            let _ = write!(
                svg,
                r#"<polygon points="{},{} {},{} {},{} {},{}" fill="{fill}"/>"#,
                a.0,
                a.1,
                b.0,
                b.1,
                b.0,
                b.1 + h,
                a.0,
                a.1 + h
            );
        }
    }
    svg.push_str("</g>");
}

/// The white table card with a green header and a grey grid.
fn card(svg: &mut String, s: &Style) {
    let (x, y, w, h, r) = s.card;
    if s.shadow > 0 {
        let d = s.shadow * 2 / 3;
        let _ = write!(
            svg,
            r##"<rect x="{}" y="{}" width="{w}" height="{h}" rx="{r}" fill="#000" opacity=".18"/>"##,
            x + d,
            y + s.shadow
        );
    }
    let _ = write!(
        svg,
        r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="#FFFFFF"/>"##
    );
    // Header: rounded top corners, straight bottom.
    let _ = write!(
        svg,
        r#"<path d="M{x} {}a{r} {r} 0 0 1 {r}-{r}h{}a{r} {r} 0 0 1 {r} {r}v{}H{x}z" fill="{GREEN}"/>"#,
        y + r,
        w - 2 * r,
        s.header - r
    );
    let body_top = y + s.header;
    let body = h - s.header;
    let mut d = String::new();
    for i in 1..s.cols {
        let cx = x + w * i / s.cols;
        let _ = write!(d, "M{cx} {body_top}v{body}");
    }
    for j in 1..s.rows {
        let cy = body_top + body * j / s.rows;
        let _ = write!(d, "M{x} {cy}h{w}");
    }
    let _ = write!(
        svg,
        r#"<path d="{d}" stroke="{GRID}" stroke-width="{}"/>"#,
        s.line
    );
    // Column separators in the header, as light lines.
    if s.shadow > 0 {
        let mut d = String::new();
        for i in 1..s.cols {
            let cx = x + w * i / s.cols;
            let _ = write!(d, "M{cx} {y}v{}", s.header);
        }
        let _ = write!(
            svg,
            r##"<path d="{d}" stroke="#FFFFFF" stroke-opacity=".5" stroke-width="{}"/>"##,
            s.line
        );
    }
}

fn icon(s: &Style) -> String {
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">"#,
    );
    svg.push_str(
        r#"<defs><clipPath id="tile"><rect width="512" height="512" rx="112"/></clipPath></defs>"#,
    );
    svg.push_str(r#"<g clip-path="url(#tile)">"#);
    let _ = write!(svg, r#"<rect width="512" height="512" fill="{BASE}"/>"#);
    planks(&mut svg, s);
    card(&mut svg, s);
    svg.push_str("</g></svg>\n");
    svg
}

fn render(svg: &str, size: u32) -> Result<tiny_skia::Pixmap> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default())?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size).context("pixmap")?;
    let scale = size as f32 / 512.0;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

fn main() -> Result<()> {
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets/icons"));
    std::fs::create_dir_all(&out)?;
    let full = icon(&FULL);
    let small = icon(&SMALL);
    std::fs::write(out.join("parketer.svg"), &full)?;
    std::fs::write(out.join("parketer-small.svg"), &small)?;
    for size in SIZES {
        let svg = if size <= SMALL_UP_TO { &small } else { &full };
        let path = out.join(format!("parketer-{size}.png"));
        render(svg, size)?
            .save_png(&path)
            .with_context(|| format!("writing {}", path.display()))?;
        println!("{}", path.display());
    }
    Ok(())
}
