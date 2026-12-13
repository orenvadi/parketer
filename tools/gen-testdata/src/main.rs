//! Generates Parquet test files for Parketer.
//!
//! Files go to `~/parketer-testdata` by default (outside git). See `--help`.

mod data;
mod size;

use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use clap::{Parser, ValueEnum};
use parketer_core::format_bytes;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::{EnabledStatistics, WriterProperties};

use crate::data::Generator;
use crate::size::parse_size;

#[derive(Parser, Debug)]
#[command(about = "Generate Parquet test files for Parketer")]
struct Args {
    /// Output directory (created if missing). Default: ~/parketer-testdata
    #[arg(long)]
    out: Option<PathBuf>,

    /// Approximate target size of the main file: e.g. 1GB, 5GB, 10GB, 200MB (binary units: 1GB = 1024^3 bytes).
    #[arg(long, default_value = "1GB", value_parser = parse_size)]
    size: u64,

    /// Target size of the auxiliary data variants (no-page-index, single-row-group, corrupt).
    #[arg(long, default_value = "64MB", value_parser = parse_size)]
    aux_size: u64,

    /// Variants to generate (comma separated). Default: all.
    #[arg(long, value_enum, value_delimiter = ',')]
    only: Vec<Variant>,

    /// Share of NULL values in nullable columns, 0.0..=1.0.
    #[arg(long, default_value_t = 0.1)]
    null_ratio: f64,

    /// Rows per row group for the multi-row-group variants.
    #[arg(long, default_value_t = 256 * 1024)]
    row_group_rows: usize,

    /// Page compression.
    #[arg(long, value_enum, default_value_t = Codec::Zstd)]
    compression: Codec,

    /// Random seed (generation is deterministic for a given seed).
    #[arg(long, default_value_t = 42)]
    seed: u64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum Variant {
    /// Main file of `--size`, several row groups, with page index (column + offset index).
    Main,
    /// `--aux-size`, statistics per column chunk only, no column index and no offset index.
    NoPageIndex,
    /// `--aux-size`, everything in one huge row group.
    SingleRowGroup,
    /// Valid file with the full schema and 0 rows.
    Empty,
    /// Valid file with its footer cut off (last bytes truncated).
    Corrupt,
    /// A CSV text file with a .parquet extension.
    NotParquet,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum Codec {
    None,
    Snappy,
    Zstd,
}

impl Codec {
    fn compression(self) -> Compression {
        match self {
            Codec::None => Compression::UNCOMPRESSED,
            Codec::Snappy => Compression::SNAPPY,
            Codec::Zstd => Compression::ZSTD(ZstdLevel::try_new(1).expect("valid zstd level")),
        }
    }
}

/// How a data file is laid out.
#[derive(Clone, Copy)]
enum Layout {
    PageIndex,
    NoPageIndex,
    SingleRowGroup,
}

struct Report {
    path: PathBuf,
    rows: u64,
    row_groups: usize,
    bytes: u64,
    seconds: f64,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if !(0.0..=1.0).contains(&args.null_ratio) {
        bail!("--null-ratio must be within 0.0..=1.0");
    }
    let out = match &args.out {
        Some(dir) => dir.clone(),
        None => default_out_dir()?,
    };
    fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;

    let variants = if args.only.is_empty() {
        Variant::value_variants().to_vec()
    } else {
        args.only.clone()
    };

    let mut reports = Vec::new();
    for variant in variants {
        let report = match variant {
            Variant::Main => {
                let name = format!("main_{}.parquet", size_label(args.size));
                write_data(&args, &out.join(name), args.size, Layout::PageIndex)?
            }
            Variant::NoPageIndex => write_data(
                &args,
                &out.join("no_page_index.parquet"),
                args.aux_size,
                Layout::NoPageIndex,
            )?,
            Variant::SingleRowGroup => write_data(
                &args,
                &out.join("single_row_group.parquet"),
                args.aux_size,
                Layout::SingleRowGroup,
            )?,
            Variant::Empty => write_data(&args, &out.join("empty.parquet"), 0, Layout::PageIndex)?,
            Variant::Corrupt => write_corrupt(&args, &out.join("corrupt_footer.parquet"))?,
            Variant::NotParquet => write_not_parquet(&out.join("not_parquet.parquet"))?,
        };
        eprintln!(
            "  -> {}: {} rows, {} row groups, {}, {:.1} s",
            report.path.display(),
            report.rows,
            report.row_groups,
            format_bytes(report.bytes),
            report.seconds
        );
        reports.push(report);
    }

    write_manifest(&out, &reports)?;
    Ok(())
}

fn default_out_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("HOME is not set; pass --out")?;
    Ok(PathBuf::from(home).join("parketer-testdata"))
}

fn size_label(bytes: u64) -> String {
    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;
    if bytes >= GIB && bytes.is_multiple_of(GIB) {
        format!("{}GB", bytes / GIB)
    } else if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{}MB", bytes / MIB)
    } else {
        format!("{bytes}B")
    }
}

fn properties(args: &Args, layout: Layout) -> WriterProperties {
    let builder = WriterProperties::builder()
        .set_compression(args.compression.compression())
        .set_created_by(format!(
            "parketer gen-testdata {}",
            env!("CARGO_PKG_VERSION")
        ));
    let builder = match layout {
        Layout::PageIndex => builder
            .set_statistics_enabled(EnabledStatistics::Page)
            .set_max_row_group_row_count(Some(args.row_group_rows)),
        Layout::NoPageIndex => builder
            .set_statistics_enabled(EnabledStatistics::Chunk)
            .set_offset_index_disabled(true)
            // Smaller row groups so that even a small file has several of them.
            .set_max_row_group_row_count(Some(args.row_group_rows.min(64 * 1024))),
        Layout::SingleRowGroup => builder
            .set_statistics_enabled(EnabledStatistics::Page)
            .set_max_row_group_row_count(None),
    };
    builder.build()
}

/// Writes record batches until the file reaches `target` bytes (0 = schema only).
fn write_data(args: &Args, path: &Path, target: u64, layout: Layout) -> Result<Report> {
    eprintln!(
        "writing {} (target {})",
        path.display(),
        format_bytes(target)
    );
    let started = Instant::now();
    let mut generator = Generator::new(args.seed, args.null_ratio);
    let schema = generator.schema();

    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut writer = ArrowWriter::try_new(file, schema, Some(properties(args, layout)))?;

    let mut rows = 0u64;
    let mut next_progress = 0.1;
    loop {
        let written = (writer.bytes_written() + writer.in_progress_size()) as u64;
        // target == 0 writes the schema only (the empty-file variant).
        if written >= target {
            break;
        }
        let progress = written as f64 / target as f64;
        if progress >= next_progress {
            eprintln!(
                "  {:>3.0}%  {} rows  {:.0} s",
                progress * 100.0,
                rows,
                started.elapsed().as_secs_f64()
            );
            next_progress += 0.1;
        }
        let batch = generator.next_batch(data::BATCH_ROWS)?;
        rows += batch.num_rows() as u64;
        writer.write(&batch)?;
    }

    let metadata = writer.close()?;
    let bytes = fs::metadata(path)?.len();
    Ok(Report {
        path: path.to_owned(),
        rows,
        row_groups: metadata.num_row_groups(),
        bytes,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// A small valid file whose footer (metadata + length + magic) is cut off.
fn write_corrupt(args: &Args, path: &Path) -> Result<Report> {
    let started = Instant::now();
    let size = args.aux_size.min(8 << 20);
    let mut report = write_data(args, path, size, Layout::PageIndex)?;
    let len = fs::metadata(path)?.len();
    // Cut deep enough to lose the "PAR1" magic, the footer length and part of the metadata.
    let cut = (len / 100).clamp(64, 4096).min(len);
    File::options().write(true).open(path)?.set_len(len - cut)?;
    report.bytes = len - cut;
    report.row_groups = 0;
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

fn write_not_parquet(path: &Path) -> Result<Report> {
    let started = Instant::now();
    let mut file = File::create(path)?;
    writeln!(file, "id,name,city")?;
    for i in 0..1000 {
        writeln!(file, "{i},Пользователь {i},Бишкек")?;
    }
    drop(file);
    Ok(Report {
        path: path.to_owned(),
        rows: 0,
        row_groups: 0,
        bytes: fs::metadata(path)?.len(),
        seconds: started.elapsed().as_secs_f64(),
    })
}

fn write_manifest(out: &Path, reports: &[Report]) -> Result<()> {
    let path = out.join("MANIFEST.txt");
    let mut text = String::from(
        "# Generated by parketer gen-testdata\n# file\trows\trow_groups\tbytes\tseconds\n",
    );
    for r in reports {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{:.1}\n",
            r.path.file_name().unwrap_or_default().to_string_lossy(),
            r.rows,
            r.row_groups,
            r.bytes,
            r.seconds
        ));
    }
    // Append so that runs with --only accumulate a history instead of losing it.
    let mut file = File::options().create(true).append(true).open(&path)?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use parquet::file::metadata::ParquetMetaDataReader;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("parketer-gen-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args() -> Args {
        Args::parse_from(["gen-testdata", "--row-group-rows", "20000"])
    }

    fn metadata(path: &Path) -> parquet::errors::Result<parquet::file::metadata::ParquetMetaData> {
        let file = File::open(path).unwrap();
        ParquetMetaDataReader::new().parse_and_finish(&file)
    }

    #[test]
    fn variants_have_expected_layout() {
        let dir = temp_dir("layout");
        let args = args();

        let main =
            write_data(&args, &dir.join("main.parquet"), 4 << 20, Layout::PageIndex).unwrap();
        assert!(main.bytes >= (4 << 20) * 9 / 10, "size {}", main.bytes);
        let meta = metadata(&main.path).unwrap();
        assert!(meta.num_row_groups() > 1);
        let chunk = meta.row_group(0).column(0);
        assert!(
            chunk.column_index_offset().is_some(),
            "column index expected"
        );
        assert!(
            chunk.offset_index_offset().is_some(),
            "offset index expected"
        );

        let plain = write_data(
            &args,
            &dir.join("plain.parquet"),
            2 << 20,
            Layout::NoPageIndex,
        )
        .unwrap();
        let meta = metadata(&plain.path).unwrap();
        for rg in meta.row_groups() {
            for chunk in rg.columns() {
                assert!(chunk.column_index_offset().is_none());
                assert!(chunk.offset_index_offset().is_none());
            }
        }

        let single = write_data(
            &args,
            &dir.join("single.parquet"),
            4 << 20,
            Layout::SingleRowGroup,
        )
        .unwrap();
        assert!(single.rows > 20_000);
        assert_eq!(metadata(&single.path).unwrap().num_row_groups(), 1);

        let empty = write_data(&args, &dir.join("empty.parquet"), 0, Layout::PageIndex).unwrap();
        let meta = metadata(&empty.path).unwrap();
        assert_eq!(meta.file_metadata().num_rows(), 0);
        assert_eq!(
            meta.file_metadata()
                .schema_descr()
                .root_schema()
                .get_fields()
                .len(),
            15
        );

        let corrupt = write_corrupt(&args, &dir.join("corrupt.parquet")).unwrap();
        assert!(metadata(&corrupt.path).is_err());

        let text = write_not_parquet(&dir.join("text.parquet")).unwrap();
        assert!(metadata(&text.path).is_err());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn round_trip_matches_generator() {
        use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

        let dir = temp_dir("roundtrip");
        let args = args();
        let report =
            write_data(&args, &dir.join("rt.parquet"), 1 << 20, Layout::PageIndex).unwrap();
        let reader = ParquetRecordBatchReaderBuilder::try_new(File::open(&report.path).unwrap())
            .unwrap()
            .with_batch_size(data::BATCH_ROWS)
            .build()
            .unwrap();
        let mut expected = Generator::new(args.seed, args.null_ratio);
        let mut rows = 0;
        for batch in reader {
            let batch = batch.unwrap();
            assert_eq!(batch, expected.next_batch(batch.num_rows()).unwrap());
            rows += batch.num_rows() as u64;
        }
        assert_eq!(rows, report.rows);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn size_labels() {
        assert_eq!(size_label(1 << 30), "1GB");
        assert_eq!(size_label(10 << 30), "10GB");
        assert_eq!(size_label(64 << 20), "64MB");
        assert_eq!(size_label(1000), "1000B");
    }
}
