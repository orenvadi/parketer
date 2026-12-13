use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::*;
use arrow::buffer::NullBuffer;
use arrow::datatypes::{DataType, Field, Fields, Int32Type};
use parquet::arrow::ArrowWriter;
use parquet::file::properties::WriterProperties;

use super::*;
use crate::testutil::{self, Options};

/// Every kind of value, with NULLs: row 0 typical values, row 1 edge
/// cases, row 2 NULL everywhere but `id`.
fn reference_batch() -> RecordBatch {
    let obj_fields = Fields::from(vec![
        Field::new("city", DataType::Utf8, true),
        Field::new("zip", DataType::Int32, true),
    ]);
    let obj = StructArray::new(
        obj_fields,
        vec![
            Arc::new(StringArray::from(vec![Some("Бишкек"), None, None])),
            Arc::new(Int32Array::from(vec![Some(720000), None, None])),
        ],
        Some(NullBuffer::from(vec![true, true, false])),
    );
    let list = ListArray::from_iter_primitive::<Int32Type, _, _>(vec![
        Some(vec![Some(1), None, Some(3)]),
        Some(vec![]),
        None,
    ]);
    let ms = 1_704_067_200_123; // 2024-01-01T00:00:00.123Z
    let columns: Vec<(&str, ArrayRef)> = vec![
        ("id", Arc::new(Int64Array::from(vec![1, 2, 3]))),
        (
            "small",
            Arc::new(Int32Array::from(vec![Some(-5), Some(0), None])),
        ),
        (
            "big",
            Arc::new(Int64Array::from(vec![Some((1 << 53) + 1), Some(-1), None])),
        ),
        (
            "f64",
            Arc::new(Float64Array::from(vec![Some(1.5), Some(f64::NAN), None])),
        ),
        (
            "f32",
            Arc::new(Float32Array::from(vec![
                Some(0.1),
                Some(f32::INFINITY),
                None,
            ])),
        ),
        (
            "dec",
            Arc::new(
                Decimal128Array::from(vec![Some(123_456), Some(-5), None])
                    .with_precision_and_scale(12, 2)
                    .unwrap(),
            ),
        ),
        (
            "dec38",
            Arc::new(
                Decimal128Array::from(vec![
                    Some(123_456_789_012_345_678_901_234_567_890),
                    Some(10_000_000_000),
                    None,
                ])
                .with_precision_and_scale(38, 10)
                .unwrap(),
            ),
        ),
        (
            "flag",
            Arc::new(BooleanArray::from(vec![Some(true), Some(false), None])),
        ),
        (
            "text",
            Arc::new(StringArray::from(vec![
                Some("Привет; \"мир\"\nновая строка"),
                Some(""),
                None,
            ])),
        ),
        (
            "date",
            Arc::new(Date32Array::from(vec![Some(19_723), Some(-25_568), None])),
        ),
        (
            "ts_utc",
            Arc::new(
                TimestampMillisecondArray::from(vec![Some(ms), Some(0), None]).with_timezone("UTC"),
            ),
        ),
        (
            "ts_local",
            Arc::new(
                TimestampMillisecondArray::from(vec![Some(ms), Some(0), None])
                    .with_timezone("Asia/Bishkek"),
            ),
        ),
        (
            "ts_naive",
            Arc::new(TimestampMicrosecondArray::from(vec![
                Some(1),
                Some(-1),
                None,
            ])),
        ),
        (
            "time",
            Arc::new(Time64MicrosecondArray::from(vec![
                Some(3_723_000_042),
                Some(0),
                None,
            ])),
        ),
        (
            "bin",
            Arc::new(BinaryArray::from(vec![
                Some(&b"\x00\x01\x02"[..]),
                Some(&b""[..]),
                None,
            ])),
        ),
        ("obj", Arc::new(obj)),
        ("list", Arc::new(list)),
    ];
    RecordBatch::try_from_iter(columns).unwrap()
}

fn write_reference(dir: &Path) -> Arc<ParquetFile> {
    let path = dir.join("reference.parquet");
    let batch = reference_batch();
    let mut writer = ArrowWriter::try_new(
        File::create(&path).unwrap(),
        batch.schema(),
        Some(WriterProperties::builder().build()),
    )
    .unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();
    Arc::new(ParquetFile::open(&path).unwrap())
}

fn run(file: &Arc<ParquetFile>, target: &Path, options: ExportOptions) -> ExportOutcome {
    Export::start(file.clone(), target.to_path_buf(), options).wait()
}

fn export(file: &Arc<ParquetFile>, dir: &Path, format: ExportFormat) -> PathBuf {
    let target = dir.join(format!("out.{}", format.extension()));
    let outcome = run(file, &target, ExportOptions::new(format));
    assert!(matches!(outcome, ExportOutcome::Saved), "{outcome:?}");
    assert_only(dir, &target);
    target
}

/// No temporary file is left next to the target.
fn assert_only(dir: &Path, target: &Path) {
    assert_eq!(target.parent(), Some(dir));
    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".parketer-part"), "left over: {name}");
    }
}

fn xlsx_part(path: &Path, part: &str) -> String {
    let mut zip = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    zip.by_name(part)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn csv_reference() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_reference(dir.path());
    let text = std::fs::read_to_string(export(&file, dir.path(), ExportFormat::Csv)).unwrap();
    let expected = concat!(
        "\u{feff}id;small;big;f64;f32;dec;dec38;flag;text;date;ts_utc;ts_local;ts_naive;time;bin;obj;list\r\n",
        "1;-5;9007199254740993;1.5;0.1;1234.56;12345678901234567890.1234567890;true;",
        "\"Привет; \"\"мир\"\"\nновая строка\";2024-01-01;2024-01-01T00:00:00.123Z;",
        "2024-01-01T06:00:00.123+06:00;1970-01-01T00:00:00.000001;01:02:03.000042;AAEC;",
        "\"{\"\"city\"\":\"\"Бишкек\"\",\"\"zip\"\":720000}\";[1,null,3]\r\n",
        "2;0;-1;NaN;inf;-0.05;1.0000000000;false;;1899-12-31;1970-01-01T00:00:00.000Z;",
        "1970-01-01T06:00:00.000+06:00;1969-12-31T23:59:59.999999;00:00:00.000000;;",
        "\"{\"\"city\"\":null,\"\"zip\"\":null}\";[]\r\n",
        "3;;;;;;;;;;;;;;;;\r\n",
    );
    assert_eq!(text, expected);
}

#[test]
fn json_reference() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_reference(dir.path());
    let text = std::fs::read_to_string(export(&file, dir.path(), ExportFormat::Json)).unwrap();
    let expected = concat!(
        "[\n",
        r#"{"id":1,"small":-5,"big":9007199254740993,"f64":1.5,"f32":0.1,"dec":1234.56,"#,
        r#""dec38":12345678901234567890.1234567890,"flag":true,"#,
        r#""text":"Привет; \"мир\"\nновая строка","date":"2024-01-01","#,
        r#""ts_utc":"2024-01-01T00:00:00.123Z","ts_local":"2024-01-01T06:00:00.123+06:00","#,
        r#""ts_naive":"1970-01-01T00:00:00.000001","time":"01:02:03.000042","bin":"AAEC","#,
        r#""obj":"{\"city\":\"Бишкек\",\"zip\":720000}","list":"[1,null,3]"},"#,
        "\n",
        r#"{"id":2,"small":0,"big":-1,"f64":null,"f32":null,"dec":-0.05,"dec38":1.0000000000,"#,
        r#""flag":false,"text":"","date":"1899-12-31","ts_utc":"1970-01-01T00:00:00.000Z","#,
        r#""ts_local":"1970-01-01T06:00:00.000+06:00","ts_naive":"1969-12-31T23:59:59.999999","#,
        r#""time":"00:00:00.000000","bin":"","obj":"{\"city\":null,\"zip\":null}","list":"[]"},"#,
        "\n",
        r#"{"id":3,"small":null,"big":null,"f64":null,"f32":null,"dec":null,"dec38":null,"#,
        r#""flag":null,"text":null,"date":null,"ts_utc":null,"ts_local":null,"ts_naive":null,"#,
        r#""time":null,"bin":null,"obj":null,"list":null}"#,
        "\n]\n",
    );
    assert_eq!(text, expected);

    // Valid JSON, and the big integer stays exact.
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value[0]["big"].as_i64(), Some(9_007_199_254_740_993));
    assert_eq!(value.as_array().unwrap().len(), 3);
    let obj: serde_json::Value = serde_json::from_str(value[0]["obj"].as_str().unwrap()).unwrap();
    assert_eq!(obj["city"], "Бишкек");
}

#[test]
fn xlsx_reference() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_reference(dir.path());
    let path = export(&file, dir.path(), ExportFormat::Xlsx);

    let book = xlsx_part(&path, "xl/workbook.xml");
    assert!(book.contains(r#"<sheet name="Данные 1""#), "{book}");
    assert!(!book.contains("Данные 2"));

    let sheet = xlsx_part(&path, "xl/worksheets/sheet1.xml");
    // Frozen header row.
    assert!(
        sheet.contains(
            r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>"#
        ),
        "{sheet}"
    );
    // Header + 3 rows.
    assert_eq!(sheet.matches("<row ").count(), 4);
    let row = |n: usize| -> String {
        let start = sheet.find(&format!(r#"<row r="{n}""#)).unwrap();
        let end = start + sheet[start..].find("</row>").unwrap();
        sheet[start..end].to_string()
    };
    let header = row(1);
    assert!(
        header.contains("<t>ts_local</t>") && header.contains(r#"s="1""#),
        "{header}"
    );

    let first = row(2);
    // Numbers: -5, 1.5, 0.1 (from f32, not 0.100000001…), 1234.56.
    assert!(first.contains(r#"<c r="B2"><v>-5</v></c>"#), "{first}");
    assert!(first.contains(r#"<c r="D2"><v>1.5</v></c>"#), "{first}");
    assert!(first.contains(r#"<c r="E2"><v>0.1</v></c>"#), "{first}");
    assert!(
        first.contains(r#"<c r="F2" s="2"><v>1234.56</v></c>"#),
        "{first}"
    );
    // Beyond Excel's precision: text.
    assert!(first.contains("<t>9007199254740993</t>"), "{first}");
    assert!(
        first.contains("<t>12345678901234567890.1234567890</t>"),
        "{first}"
    );
    // Boolean, Cyrillic text with quotes and a newline, base64, JSON.
    assert!(first.contains(r#"<c r="H2" t="b"><v>1</v></c>"#), "{first}");
    assert!(
        first.contains("<t>Привет; \"мир\"\nновая строка</t>"),
        "{first}"
    );
    assert!(first.contains("<t>AAEC</t>"), "{first}");
    assert!(
        first.contains(r#"<t>{"city":"Бишкек","zip":720000}</t>"#),
        "{first}"
    );
    // 2024-01-01 is Excel day 45292; Bishkek is 6 hours ahead of UTC.
    // Dates and times are numbers with a date format (style s="N").
    assert!(
        first.contains(r#"<c r="J2" s="3"><v>45292</v></c>"#),
        "{first}"
    );
    assert!(
        first.contains(r#"<c r="K2" s="4"><v>45292.0000014236"#),
        "{first}"
    );
    assert!(
        first.contains(r#"<c r="L2" s="4"><v>45292.2500014236"#),
        "{first}"
    );
    // 1 µs after the epoch, to the millisecond; 01:02:03.
    assert!(
        first.contains(r#"<c r="M2" s="4"><v>25569</v></c>"#),
        "{first}"
    );
    assert!(
        first.contains(r#"<c r="N2" s="5"><v>0.04309027777"#),
        "{first}"
    );

    // The styles behind s="2".."5", in order of first use.
    let styles = xlsx_part(&path, "xl/styles.xml");
    let codes: Vec<&str> = ["0.00", "yyyy-mm-dd", "yyyy-mm-dd hh:mm:ss.000", "hh:mm:ss"]
        .into_iter()
        .filter(|code| styles.contains(&format!(r#"formatCode="{code}""#)))
        .collect();
    assert_eq!(codes.len(), 4, "{styles}");

    let second = row(3);
    // NaN and inf are text; 1899-12-31 is before Excel's dates.
    assert!(
        second.contains("<t>NaN</t>") && second.contains("<t>inf</t>"),
        "{second}"
    );
    assert!(second.contains("<t>1899-12-31</t>"), "{second}");
    assert!(
        second.contains(r#"<c r="H3" t="b"><v>0</v></c>"#),
        "{second}"
    );

    // NULLs are empty cells: only `id` is written.
    let third = row(4);
    assert_eq!(third.matches("<c ").count(), 1, "{third}");
}

#[test]
fn xlsx_splits_into_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let source = testutil::write_file(dir.path(), "rows.parquet", 1000, Options::default());
    let file = Arc::new(ParquetFile::open(&source).unwrap());
    let target = dir.path().join("out.xlsx");
    let options = ExportOptions {
        rows_per_sheet: 300,
        workers: 3,
        ..ExportOptions::new(ExportFormat::Xlsx)
    };
    assert!(matches!(run(&file, &target, options), ExportOutcome::Saved));
    assert_eq!(xlsx_sheet_count(1000, 300), 4);

    let book = xlsx_part(&target, "xl/workbook.xml");
    for n in 1..=4 {
        assert!(
            book.contains(&format!(r#"<sheet name="Данные {n}""#)),
            "{book}"
        );
    }
    let mut next_id = 0;
    for (n, rows) in [(1, 300), (2, 300), (3, 300), (4, 100)] {
        let sheet = xlsx_part(&target, &format!("xl/worksheets/sheet{n}.xml"));
        assert_eq!(sheet.matches("<row ").count(), rows + 1, "sheet {n}");
        assert!(sheet.contains("<t>id</t>") && sheet.contains(r#"state="frozen""#));
        // Rows continue in file order across sheets.
        assert!(
            sheet.contains(&format!(r#"<c r="A2"><v>{next_id}</v></c>"#)),
            "sheet {n}"
        );
        next_id += rows;
    }
}

#[test]
fn rows_stay_in_file_order() {
    let dir = tempfile::tempdir().unwrap();
    let source = testutil::write_file(dir.path(), "rows.parquet", 5000, Options::default());
    let file = Arc::new(ParquetFile::open(&source).unwrap());
    for format in [ExportFormat::Csv, ExportFormat::Json] {
        let target = dir.path().join(format!("out.{}", format.extension()));
        let options = ExportOptions {
            workers: 4,
            ..ExportOptions::new(format)
        };
        let export = Export::start(file.clone(), target.clone(), options);
        assert!(matches!(export.wait(), ExportOutcome::Saved));
        let progress = export.progress();
        assert_eq!((progress.rows_done, progress.total_rows), (5000, 5000));
        assert_eq!(progress.percent(), 100);

        let text = std::fs::read_to_string(&target).unwrap();
        let ids: Vec<i64> = match format {
            ExportFormat::Csv => text
                .split("\r\n")
                .skip(1)
                .filter(|l| !l.is_empty())
                .map(|l| l.split(';').next().unwrap().parse().unwrap())
                .collect(),
            _ => serde_json::from_str::<Vec<serde_json::Value>>(&text)
                .unwrap()
                .iter()
                .map(|v| v["id"].as_i64().unwrap())
                .collect(),
        };
        assert_eq!(ids, (0..5000).collect::<Vec<_>>(), "{format:?}");
    }
}

#[test]
fn empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = testutil::write_file(dir.path(), "empty.parquet", 0, Options::default());
    let file = Arc::new(ParquetFile::open(&source).unwrap());
    let csv = export(&file, dir.path(), ExportFormat::Csv);
    assert_eq!(
        std::fs::read_to_string(csv).unwrap(),
        "\u{feff}id;name;amount;ts\r\n"
    );
    let json = export(&file, dir.path(), ExportFormat::Json);
    let text = std::fs::read_to_string(&json).unwrap();
    assert_eq!(text, "[\n]\n");
    assert!(
        serde_json::from_str::<Vec<serde_json::Value>>(&text)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn replaces_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_reference(dir.path());
    let target = dir.path().join("out.csv");
    std::fs::write(&target, "old").unwrap();
    assert!(matches!(
        run(&file, &target, ExportOptions::new(ExportFormat::Csv)),
        ExportOutcome::Saved
    ));
    assert!(
        std::fs::read_to_string(&target)
            .unwrap()
            .starts_with("\u{feff}id;")
    );
}

fn big_file(dir: &Path) -> Arc<ParquetFile> {
    let options = Options {
        rows_per_group: 1000,
        ..Options::default()
    };
    let source = testutil::write_file(dir, "big.parquet", 300_000, options);
    Arc::new(ParquetFile::open(&source).unwrap())
}

#[test]
fn cancel_deletes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = big_file(dir.path());
    for format in ExportFormat::ALL {
        let target = dir.path().join(format!("out.{}", format.extension()));
        let export = Export::start(file.clone(), target.clone(), ExportOptions::new(format));
        export.cancel();
        assert!(
            matches!(export.wait(), ExportOutcome::Cancelled),
            "{format:?}"
        );
        assert!(!target.exists());
        assert_only(dir.path(), &target);
    }
}

#[test]
fn dropping_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let file = big_file(dir.path());
    let target = dir.path().join("out.csv");
    let export = Export::start(
        file.clone(),
        target.clone(),
        ExportOptions::new(ExportFormat::Csv),
    );
    let thread = export.thread.lock().unwrap().take().unwrap();
    drop(export);
    thread.join().unwrap();
    assert!(!target.exists());
    assert_only(dir.path(), &target);
}

#[test]
fn write_error_deletes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = big_file(dir.path());
    for format in [ExportFormat::Csv, ExportFormat::Json] {
        let target = dir.path().join(format!("out.{}", format.extension()));
        std::fs::write(&target, "old").unwrap();
        let options = ExportOptions {
            fail_after_bytes: Some(3 << 20),
            ..ExportOptions::new(format)
        };
        let ExportOutcome::Failed(error) = run(&file, &target, options) else {
            panic!("{format:?} should fail");
        };
        assert_eq!(error.kind, ExportErrorKind::DiskFull);
        assert_eq!(error.message(Lang::Ru), "Не хватает места на диске");
        // The old file is untouched, the partial one is gone.
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
        assert_only(dir.path(), &target);
    }
}

#[test]
fn missing_folder_and_no_permission() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let file = write_reference(dir.path());
    for format in ExportFormat::ALL {
        let target = dir
            .path()
            .join("missing")
            .join(format!("out.{}", format.extension()));
        let ExportOutcome::Failed(error) = run(&file, &target, ExportOptions::new(format)) else {
            panic!("{format:?} should fail");
        };
        assert_eq!(error.kind, ExportErrorKind::NoFolder, "{format:?}");
    }

    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root ignores permissions: nothing to check then.
    if File::create(locked.join("probe")).is_err() {
        for format in ExportFormat::ALL {
            let target = locked.join(format!("out.{}", format.extension()));
            let ExportOutcome::Failed(error) = run(&file, &target, ExportOptions::new(format))
            else {
                panic!("{format:?} should fail");
            };
            assert_eq!(error.kind, ExportErrorKind::PermissionDenied, "{format:?}");
            assert_eq!(error.message(Lang::Ru), "Нет прав на запись в эту папку");
        }
        assert_eq!(std::fs::read_dir(&locked).unwrap().count(), 0);
    }
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn helpers() {
    assert_eq!(
        default_target(Path::new("/data/sales.parquet"), ExportFormat::Xlsx),
        PathBuf::from("/data/sales.xlsx")
    );
    assert_eq!(
        default_target(Path::new("/data/noext"), ExportFormat::Csv),
        PathBuf::from("/data/noext.csv")
    );
    assert_eq!(
        temp_path(Path::new("/data/a.csv")),
        PathBuf::from("/data/.a.csv.parketer-part")
    );
    assert_eq!(
        ExportFormat::from_path(Path::new("x.XLSX")),
        Some(ExportFormat::Xlsx)
    );
    assert_eq!(ExportFormat::from_path(Path::new("x.txt")), None);
    assert_eq!(xlsx_sheet_count(0, 1_000_000), 1);
    assert_eq!(xlsx_sheet_count(1_000_000, 1_000_000), 1);
    assert_eq!(xlsx_sheet_count(1_000_001, 1_000_000), 2);
    assert_eq!(xlsx_sheet_count(12_483_920, 1_000_000), 13);

    let mut out = String::new();
    text::push_csv_field("a;b", &mut out);
    text::push_csv_field("\"q\"", &mut out);
    text::push_csv_field("plain", &mut out);
    text::push_csv_field("cr\rlf", &mut out);
    assert_eq!(out, "\"a;b\"\"\"\"q\"\"\"plain\"cr\rlf\"");
    out.clear();
    text::push_json_string("a\"b\\c\n\u{1}я", &mut out);
    assert_eq!(out, r#""a\"b\\c\n\u0001я""#);
}

#[test]
fn xlsx_text_is_cut_to_excel_limit() {
    let long = "я".repeat(40_000);
    assert_eq!(xlsx::truncate_for_test(&long).chars().count(), 32_767);
    // A character outside the BMP counts twice, as in Excel.
    let emoji = "😀".repeat(20_000);
    assert_eq!(xlsx::truncate_for_test(&emoji).chars().count(), 16_383);
    assert_eq!(xlsx::truncate_for_test("short"), "short");
}
