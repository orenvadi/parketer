//! Manual check of parketer-core from the terminal: file info, schema, a page,
//! and timings (`bench`, `filter`, `export`).

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand, ValueEnum};
use parketer_core::{
    Condition, ErrorKind, Export, ExportFormat, ExportOptions, ExportOutcome, Filter, FilterScan,
    FormatOptions, IndexPresence, Lang, MAX_PAGE_ROWS, Op, ParketerError, ParquetFile, TypeNode,
    format_bytes,
};

#[derive(Parser)]
#[command(about = "Inspect a Parquet file with parketer-core")]
struct Args {
    #[command(subcommand)]
    command: Command,

    /// Language of messages and type names.
    #[arg(long, value_enum, global = true, default_value_t = LangArg::Ru)]
    lang: LangArg,
}

#[derive(Subcommand)]
enum Command {
    /// File info, row groups and the schema tree.
    Info {
        file: PathBuf,
        /// List every row group.
        #[arg(long)]
        row_groups: bool,
    },
    /// Print page N (0-based) of the file.
    Page {
        file: PathBuf,
        #[arg(default_value_t = 0)]
        number: u64,
        /// Rows per page (at most 1000).
        #[arg(long, default_value_t = MAX_PAGE_ROWS)]
        size: usize,
        /// How many rows of the page to print.
        #[arg(long, default_value_t = 20)]
        rows: usize,
        /// Cut cells longer than this many characters.
        #[arg(long, default_value_t = 40)]
        width: usize,
        /// Print every row as `column = value` lines instead of a table.
        #[arg(long)]
        vertical: bool,
    },
    /// Time open + first page, random pages and the last page; peak memory.
    Bench {
        file: PathBuf,
        /// Number of random pages.
        #[arg(long, default_value_t = 5)]
        random: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// Run a filter: time to the first page of results, full time, peak memory.
    ///
    /// Conditions are `column op value`, op one of = != > >= < <= contains
    /// null notnull, e.g. `-w "category contains alpha" -w "id > 100"`.
    Filter {
        file: PathBuf,
        #[arg(short = 'w', long = "where", required = true)]
        conditions: Vec<String>,
        /// Scanning threads (0 = automatic).
        #[arg(long, default_value_t = 0)]
        workers: usize,
        /// Result rows to print.
        #[arg(long, default_value_t = 5)]
        rows: usize,
    },
    /// Export the whole file: time, output size, peak memory.
    Export {
        file: PathBuf,
        #[arg(value_enum)]
        format: FormatArg,
        /// Output path (default: next to the file, new extension).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Decoding threads (0 = automatic).
        #[arg(long, default_value_t = 0)]
        workers: usize,
        /// Excel: data rows per sheet.
        #[arg(long, default_value_t = parketer_core::export::XLSX_ROWS_PER_SHEET)]
        rows_per_sheet: u32,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    Csv,
    Xlsx,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum LangArg {
    Ru,
    En,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let lang = match args.lang {
        LangArg::Ru => Lang::Ru,
        LangArg::En => Lang::En,
    };
    let result = match args.command {
        Command::Info { file, row_groups } => info(&file, row_groups, lang),
        Command::Page {
            file,
            number,
            size,
            rows,
            width,
            vertical,
        } => page(&file, number, size, rows, width, vertical, lang),
        Command::Bench { file, random, seed } => bench(&file, random, seed),
        Command::Filter {
            file,
            conditions,
            workers,
            rows,
        } => filter(&file, &conditions, workers, rows, lang),
        Command::Export {
            file,
            format,
            output,
            workers,
            rows_per_sheet,
        } => {
            let format = match format {
                FormatArg::Csv => ExportFormat::Csv,
                FormatArg::Xlsx => ExportFormat::Xlsx,
                FormatArg::Json => ExportFormat::Json,
            };
            let options = ExportOptions {
                workers,
                rows_per_sheet,
                ..ExportOptions::new(format)
            };
            export(&file, output, options, lang)
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", e.message(lang));
            if let Some(path) = &e.path {
                eprintln!("  {}: {}", lang.pick("файл", "file"), path.display());
            }
            eprintln!("  {:?}: {}", e.kind, e.details);
            ExitCode::FAILURE
        }
    }
}

fn presence(p: IndexPresence, lang: Lang) -> &'static str {
    match p {
        IndexPresence::All => lang.pick("есть", "yes"),
        IndexPresence::Partial => lang.pick("частично", "partial"),
        IndexPresence::None => lang.pick("нет", "no"),
    }
}

fn info(path: &PathBuf, all_groups: bool, lang: Lang) -> Result<(), ParketerError> {
    let started = Instant::now();
    let file = ParquetFile::open(path)?;
    let elapsed = started.elapsed();
    let info = file.info();
    let l = |ru, en| lang.pick(ru, en);

    println!("{}: {}", l("Файл", "File"), info.path.display());
    println!(
        "{}: {} ({} байт)",
        l("Размер", "Size"),
        format_bytes(info.file_bytes),
        info.file_bytes
    );
    println!("{}: {}", l("Строк", "Rows"), info.num_rows);
    println!(
        "{}: {}, {}: {}",
        l("Колонок", "Columns"),
        info.schema.len(),
        l("листовых", "leaf"),
        info.leaf_columns
    );
    println!("Row groups: {}", info.row_groups.len());
    println!(
        "{}: {}",
        l("Сжатие", "Compression"),
        info.compression.join(", ")
    );
    println!(
        "{}: column index {}, offset index {}",
        l("Индекс страниц", "Page index"),
        presence(info.page_index.column_index, lang),
        presence(info.page_index.offset_index, lang)
    );
    println!(
        "{}: {}",
        l("Создан", "Created by"),
        info.created_by.as_deref().unwrap_or("-")
    );
    println!(
        "{}: {}",
        l("Версия формата", "Format version"),
        info.format_version
    );
    println!(
        "{}: {:.1} ms",
        l("Открытие", "Open time"),
        elapsed.as_secs_f64() * 1e3
    );

    println!();
    let groups = &info.row_groups;
    let shown: Vec<_> = if all_groups || groups.len() <= 6 {
        groups.iter().collect()
    } else {
        groups[..3]
            .iter()
            .chain(&groups[groups.len() - 2..])
            .collect()
    };
    for (i, rg) in shown.iter().enumerate() {
        if !all_groups && groups.len() > 6 && i == 3 {
            println!("  … {} …", groups.len() - 5);
        }
        println!(
            "  RG {:>4}: {} {:>10}..{:<10} ({} {}), {}",
            rg.index,
            l("строки", "rows"),
            rg.first_row,
            rg.end_row(),
            rg.num_rows,
            l("шт.", "rows"),
            format_bytes(rg.compressed_bytes)
        );
    }

    println!();
    println!("{}:", l("Схема", "Schema"));
    for node in &info.schema {
        print_node(node, 1, lang);
    }
    Ok(())
}

fn print_node(node: &TypeNode, depth: usize, lang: Lang) {
    let null = if node.nullable { "" } else { " NOT NULL" };
    println!(
        "{}{}: {} — {}{null}",
        "  ".repeat(depth),
        node.name,
        node.label(lang),
        node.type_name
    );
    if let Some(pq) = &node.parquet_type
        && !pq.contains('\n')
    {
        println!("{}    parquet: {pq}", "  ".repeat(depth));
    }
    for child in &node.children {
        print_node(child, depth + 1, lang);
    }
}

fn cut(text: &str, width: usize) -> String {
    let one_line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if one_line.chars().count() <= width {
        one_line
    } else {
        let mut s: String = one_line.chars().take(width.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

fn page(
    path: &PathBuf,
    number: u64,
    size: usize,
    rows: usize,
    width: usize,
    vertical: bool,
    lang: Lang,
) -> Result<(), ParketerError> {
    let file = ParquetFile::open(path)?;
    let started = Instant::now();
    let page = file.read_page_number(number, size)?;
    let elapsed = started.elapsed();
    let opts = FormatOptions {
        lang,
        ..FormatOptions::default()
    };
    let empty = lang.pick("пусто", "empty");

    println!(
        "{} {} / {}: {} {}..{} ({} {}), {:.1} ms",
        lang.pick("Страница", "Page"),
        number,
        file.page_count(size),
        lang.pick("строки", "rows"),
        page.offset,
        page.offset + page.num_rows() as u64,
        page.num_rows(),
        lang.pick("шт.", "rows"),
        elapsed.as_secs_f64() * 1e3
    );
    let names: Vec<String> = page
        .batch
        .schema()
        .fields()
        .iter()
        .map(|f| f.name().clone())
        .collect();
    let shown = rows.min(page.num_rows());

    if vertical {
        for row in 0..shown {
            println!("--- #{}", page.offset + row as u64);
            for (col, name) in names.iter().enumerate() {
                let value = page.cell(row, col, &opts);
                println!(
                    "  {name} = {}",
                    value.map_or(format!("<{empty}>"), |v| cut(&v, width))
                );
            }
        }
        return Ok(());
    }

    let mut table: Vec<Vec<String>> = vec![
        std::iter::once("#".to_string())
            .chain(names.iter().map(|n| cut(n, width)))
            .collect(),
    ];
    for row in 0..shown {
        let mut line = vec![(page.offset + row as u64).to_string()];
        for col in 0..names.len() {
            line.push(
                page.cell(row, col, &opts)
                    .map_or(format!("<{empty}>"), |v| cut(&v, width)),
            );
        }
        table.push(line);
    }
    let widths: Vec<usize> = (0..table[0].len())
        .map(|c| {
            table
                .iter()
                .map(|r| r[c].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for line in &table {
        let cells: Vec<String> = line
            .iter()
            .zip(&widths)
            .map(|(cell, w)| format!("{cell}{}", " ".repeat(w - cell.chars().count())))
            .collect();
        println!("{}", cells.join(" │ ").trim_end());
    }
    if shown < page.num_rows() {
        println!(
            "… {} {}",
            page.num_rows() - shown,
            lang.pick("строк не показано (--rows)", "more rows (--rows)")
        );
    }
    Ok(())
}

/// Peak resident memory of this process (Linux), in bytes.
fn peak_rss() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

fn bench(path: &PathBuf, random: usize, seed: u64) -> Result<(), ParketerError> {
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    // Render every cell, as the UI would, so formatting cost is included.
    let opts = FormatOptions::default();
    let touch = |page: &parketer_core::Page| {
        let mut chars = 0usize;
        for row in 0..page.num_rows() {
            for col in 0..page.num_columns() {
                chars += page.cell(row, col, &opts).map_or(0, |s| s.len());
            }
        }
        chars
    };

    let t = Instant::now();
    let file = ParquetFile::open(path)?;
    let open_ms = ms(t);
    let first = file.read_page_number(0, MAX_PAGE_ROWS)?;
    touch(&first);
    let first_ms = ms(t);

    let pages = file.page_count(MAX_PAGE_ROWS);
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut random_ms = Vec::with_capacity(random);
    for _ in 0..random {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let number = state % pages;
        let t = Instant::now();
        let page = file.read_page_number(number, MAX_PAGE_ROWS)?;
        touch(&page);
        random_ms.push(ms(t));
    }

    let t = Instant::now();
    let last = file.read_page_number(pages - 1, MAX_PAGE_ROWS)?;
    touch(&last);
    let last_ms = ms(t);

    let random_max = random_ms.iter().cloned().fold(0.0, f64::max);
    let random_avg = random_ms.iter().sum::<f64>() / random_ms.len().max(1) as f64;
    let peak = peak_rss().unwrap_or(0);
    let info = file.info();
    println!("file            {}", path.display());
    println!(
        "size            {} ({} rows, {} row groups, offset index {:?})",
        format_bytes(info.file_bytes),
        info.num_rows,
        info.row_groups.len(),
        info.page_index.offset_index
    );
    println!("open            {open_ms:.1} ms");
    println!("open+first page {first_ms:.1} ms");
    println!("random pages    avg {random_avg:.1} ms, max {random_max:.1} ms ({random} pages)");
    println!("last page       {last_ms:.1} ms");
    println!("peak RSS        {}", format_bytes(peak));
    println!(
        "TSV\t{}\t{}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        info.file_bytes,
        open_ms,
        first_ms,
        random_avg,
        random_max,
        last_ms,
        peak
    );
    Ok(())
}

fn parse_condition(text: &str, file: &ParquetFile) -> Result<Condition, ParketerError> {
    let bad = |why: &str| ParketerError::new(ErrorKind::Unsupported, format!("{text:?}: {why}"));
    let mut parts = text.trim().splitn(3, ' ');
    let name = parts.next().unwrap_or_default();
    let op = match parts.next().unwrap_or_default() {
        "=" | "==" => Op::Eq,
        "!=" | "≠" => Op::Ne,
        ">" => Op::Gt,
        ">=" | "≥" => Op::Ge,
        "<" => Op::Lt,
        "<=" | "≤" => Op::Le,
        "contains" | "содержит" => Op::Contains,
        "null" => Op::IsNull,
        "notnull" => Op::NotNull,
        other => return Err(bad(&format!("unknown operator {other:?}"))),
    };
    let column = file
        .schema()
        .index_of(name)
        .map_err(|_| bad("no such column"))?;
    Ok(Condition::new(column, op, parts.next().unwrap_or_default()))
}

fn filter(
    path: &PathBuf,
    texts: &[String],
    workers: usize,
    print_rows: usize,
    lang: Lang,
) -> Result<(), ParketerError> {
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let started = Instant::now();
    let file = Arc::new(ParquetFile::open(path)?);
    let conditions = texts
        .iter()
        .map(|t| parse_condition(t, &file))
        .collect::<Result<Vec<_>, _>>()?;
    let filter = Filter::new(file.schema(), conditions)
        .map_err(|e| ParketerError::new(ErrorKind::Unsupported, e.message(lang).to_string()))?;
    let opened = started.elapsed();

    let scan_started = Instant::now();
    let scan = FilterScan::start_with_workers(file.clone(), filter, workers);
    let mut first_page = None;
    let mut last_percent = 0;
    let progress = loop {
        let p = scan.progress();
        if first_page.is_none() {
            let t = Instant::now();
            if let Some(page) = scan.read_page(0, MAX_PAGE_ROWS)? {
                first_page = Some((scan_started.elapsed(), ms(t.elapsed()), page));
            }
        }
        if p.done {
            break p;
        }
        if p.percent() >= last_percent + 25 {
            last_percent = p.percent();
            eprintln!("  {}% {:.0} ms", last_percent, ms(scan_started.elapsed()));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let full = scan_started.elapsed();
    if let Some(e) = progress.error {
        return Err(e);
    }

    let (first, first_read, page) = first_page.expect("scan finished");
    println!("open:              {:>9.1} ms", ms(opened));
    println!(
        "first page:        {:>9.1} ms  ({} rows, read {:.1} ms)",
        ms(first),
        page.num_rows(),
        first_read
    );
    println!("full scan:         {:>9.1} ms", ms(full));
    println!(
        "found:             {:>9} of {} rows",
        progress.found, progress.total_rows
    );
    println!(
        "row groups:        {:>9} skipped of {}",
        progress.skipped_groups,
        file.info().row_groups.len()
    );
    let total = progress.found;
    if total > 0 {
        let last = (total - 1) / MAX_PAGE_ROWS as u64;
        let t = Instant::now();
        let page = scan.read_page(last, MAX_PAGE_ROWS)?.expect("scan finished");
        println!(
            "last page ({:>6}): {:>9.1} ms  ({} rows)",
            last + 1,
            ms(t.elapsed()),
            page.num_rows()
        );
    }
    if let Some(rss) = peak_rss() {
        println!("peak memory:       {:>9}", format_bytes(rss));
    }
    let opts = FormatOptions {
        lang,
        ..FormatOptions::default()
    };
    for row in 0..page.num_rows().min(print_rows) {
        let mut json = page.row_json(row, &opts);
        if json.chars().count() > 160 {
            json = json.chars().take(160).collect::<String>() + "…";
        }
        println!("#{} {}", page.row_number(row), json);
    }
    Ok(())
}

fn export(
    path: &PathBuf,
    output: Option<PathBuf>,
    options: ExportOptions,
    lang: Lang,
) -> Result<(), ParketerError> {
    let file = Arc::new(ParquetFile::open(path)?);
    let target =
        output.unwrap_or_else(|| parketer_core::export::default_target(path, options.format));
    let started = Instant::now();
    let export = Export::start(file.clone(), target.clone(), options);
    let mut last_percent = 0;
    let mut finishing = None;
    let outcome = loop {
        let p = export.progress();
        if let Some(outcome) = p.outcome {
            break outcome;
        }
        if p.percent() >= last_percent + 10 {
            last_percent = p.percent();
            eprintln!(
                "  {}% {:.1} s",
                last_percent,
                started.elapsed().as_secs_f64()
            );
        }
        if p.finishing && finishing.is_none() {
            finishing = Some(started.elapsed());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let total = started.elapsed();
    if let ExportOutcome::Failed(e) = &outcome {
        eprintln!("{}", e.message(lang));
        return Err(ParketerError::new(ErrorKind::Io, e.details.clone()));
    }
    println!("output:            {}", target.display());
    println!("rows:              {:>9}", file.num_rows());
    println!("time:              {:>9.1} s", total.as_secs_f64());
    if let Some(f) = finishing {
        println!("  of it finishing: {:>9.1} s", (total - f).as_secs_f64());
    }
    let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
    println!("output size:       {:>9}", format_bytes(size));
    if let Some(rss) = peak_rss() {
        println!("peak memory:       {:>9}", format_bytes(rss));
    }
    Ok(())
}
