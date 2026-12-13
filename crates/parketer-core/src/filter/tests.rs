use std::sync::Arc;
use std::time::{Duration, Instant};

use arrow::array::*;
use arrow::datatypes::*;
use parquet::arrow::ArrowWriter;
use parquet::file::properties::{EnabledStatistics, WriterProperties};

use super::*;
use crate::ParquetFile;

/// Row indices of `batch` passing `op value` on column `name`.
fn rows(batch: &RecordBatch, name: &str, op: Op, value: &str) -> Vec<usize> {
    let schema = batch.schema();
    let column = schema.index_of(name).unwrap();
    let filter = Filter::new(&schema, vec![Condition::new(column, op, value)])
        .unwrap_or_else(|e| panic!("{name} {op:?} {value:?}: {e:?}"));
    let bits = filter.evaluate(batch).unwrap();
    bits.set_indices().collect()
}

fn err(batch: &RecordBatch, name: &str, op: Op, value: &str) -> ConditionError {
    let schema = batch.schema();
    let column = schema.index_of(name).unwrap();
    Filter::new(&schema, vec![Condition::new(column, op, value)]).unwrap_err()
}

fn one(name: &str, array: ArrayRef) -> RecordBatch {
    RecordBatch::try_from_iter_with_nullable([(name, array, true)]).unwrap()
}

#[test]
fn operators_per_type() {
    use TypeCategory::*;
    assert_eq!(Op::for_category(Text).len(), 5);
    assert!(Op::for_category(Text).contains(&Op::Contains));
    assert!(!Op::for_category(Text).contains(&Op::Gt));
    for c in [Integer, Float, Decimal, Date, Time, Timestamp] {
        assert_eq!(
            Op::for_category(c),
            &[
                Op::Eq,
                Op::Ne,
                Op::Gt,
                Op::Ge,
                Op::Lt,
                Op::Le,
                Op::IsNull,
                Op::NotNull
            ]
        );
    }
    assert_eq!(
        Op::for_category(Boolean),
        &[Op::Eq, Op::IsNull, Op::NotNull]
    );
    for c in [Struct, List, Map, Binary] {
        assert_eq!(Op::for_category(c), &[Op::IsNull, Op::NotNull]);
    }
    let b = one("s", Arc::new(StringArray::from(vec!["a"])));
    assert_eq!(err(&b, "s", Op::Gt, "a"), ConditionError::Operator);
}

#[test]
fn integers() {
    let b = one(
        "i",
        Arc::new(Int32Array::from(vec![
            Some(-3),
            Some(0),
            Some(2),
            Some(3),
            None,
            Some(i32::MAX),
        ])),
    );
    assert_eq!(rows(&b, "i", Op::Eq, "2"), vec![2]);
    assert_eq!(rows(&b, "i", Op::Ne, "2"), vec![0, 1, 3, 5]);
    assert_eq!(rows(&b, "i", Op::Gt, "2"), vec![3, 5]);
    assert_eq!(rows(&b, "i", Op::Ge, "2"), vec![2, 3, 5]);
    assert_eq!(rows(&b, "i", Op::Lt, "2"), vec![0, 1]);
    assert_eq!(rows(&b, "i", Op::Le, "2"), vec![0, 1, 2]);
    assert_eq!(rows(&b, "i", Op::IsNull, ""), vec![4]);
    assert_eq!(rows(&b, "i", Op::NotNull, ""), vec![0, 1, 2, 3, 5]);
    // Fractions on an integer column.
    assert_eq!(rows(&b, "i", Op::Eq, "2,5"), Vec::<usize>::new());
    assert_eq!(rows(&b, "i", Op::Ne, "2.5"), vec![0, 1, 2, 3, 5]);
    assert_eq!(rows(&b, "i", Op::Gt, "2.5"), vec![3, 5]);
    assert_eq!(rows(&b, "i", Op::Ge, "2.5"), vec![3, 5]);
    assert_eq!(rows(&b, "i", Op::Lt, "2.5"), vec![0, 1, 2]);
    assert_eq!(rows(&b, "i", Op::Le, "-2.5"), vec![0]);
    // Beyond the type's range.
    assert_eq!(rows(&b, "i", Op::Lt, "99999999999"), vec![0, 1, 2, 3, 5]);
    assert_eq!(rows(&b, "i", Op::Gt, "99999999999"), Vec::<usize>::new());
    assert_eq!(rows(&b, "i", Op::Eq, "2147483647"), vec![5]);
    assert_eq!(rows(&b, "i", Op::Gt, "-99999999999"), vec![0, 1, 2, 3, 5]);
    assert_eq!(rows(&b, "i", Op::Ne, "-99999999999"), vec![0, 1, 2, 3, 5]);
    assert_eq!(rows(&b, "i", Op::Eq, " 1 000 "), Vec::<usize>::new());
    assert_eq!(
        err(&b, "i", Op::Eq, "abc"),
        ConditionError::Value(ValueError::Integer)
    );
    assert_eq!(
        err(&b, "i", Op::Eq, ""),
        ConditionError::Value(ValueError::Empty)
    );

    let u = one("u", Arc::new(UInt64Array::from(vec![0, u64::MAX, 5])));
    assert_eq!(rows(&u, "u", Op::Eq, "18446744073709551615"), vec![1]);
    assert_eq!(rows(&u, "u", Op::Gt, "-1"), vec![0, 1, 2]);
    assert_eq!(rows(&u, "u", Op::Lt, "0"), Vec::<usize>::new());
    let small = one("s", Arc::new(Int8Array::from(vec![-128, 127, 0])));
    assert_eq!(rows(&small, "s", Op::Ge, "127"), vec![1]);
    assert_eq!(rows(&small, "s", Op::Le, "-128"), vec![0]);
    assert_eq!(rows(&small, "s", Op::Gt, "127"), Vec::<usize>::new());
}

#[test]
fn decimals_compare_exactly() {
    let d = Decimal128Array::from(vec![
        Some(150),
        Some(-1),
        Some(99_999_999_999),
        None,
        Some(0),
    ])
    .with_precision_and_scale(12, 2)
    .unwrap();
    let b = one("d", Arc::new(d));
    assert_eq!(rows(&b, "d", Op::Eq, "1.5"), vec![0]);
    assert_eq!(rows(&b, "d", Op::Eq, "1,50"), vec![0]);
    assert_eq!(rows(&b, "d", Op::Eq, "1.501"), Vec::<usize>::new());
    assert_eq!(rows(&b, "d", Op::Gt, "1.499"), vec![0, 2]);
    assert_eq!(rows(&b, "d", Op::Ge, "1.501"), vec![2]);
    assert_eq!(rows(&b, "d", Op::Le, "1.501"), vec![0, 1, 4]);
    assert_eq!(rows(&b, "d", Op::Lt, "-0.001"), vec![1]);
    assert_eq!(rows(&b, "d", Op::Eq, "-0.01"), vec![1]);
    assert_eq!(rows(&b, "d", Op::Eq, "999999999.99"), vec![2]);
    assert_eq!(rows(&b, "d", Op::Ge, "999999999.99"), vec![2]);
    assert_eq!(rows(&b, "d", Op::Gt, "999999999.99"), Vec::<usize>::new());
    assert_eq!(rows(&b, "d", Op::Eq, "0"), vec![4]);
    assert_eq!(rows(&b, "d", Op::Ne, "0"), vec![0, 1, 2]);

    // decimal(38,10) with values near the 38-digit limit.
    let big = 10i128.pow(37) + 1;
    let d = Decimal128Array::from(vec![big, -big, 1])
        .with_precision_and_scale(38, 10)
        .unwrap();
    let b = one("d", Arc::new(d));
    let text = "1000000000000000000000000000.0000000001";
    assert_eq!(rows(&b, "d", Op::Eq, text), vec![0]);
    assert_eq!(rows(&b, "d", Op::Eq, &format!("-{text}")), vec![1]);
    assert_eq!(rows(&b, "d", Op::Lt, text), vec![1, 2]);
    assert_eq!(rows(&b, "d", Op::Eq, "0.0000000001"), vec![2]);
    assert_eq!(rows(&b, "d", Op::Gt, "0.00000000005"), vec![0, 2]);

    let d = Decimal256Array::from(vec![i256::from_i128(12345), i256::MAX])
        .with_precision_and_scale(76, 3)
        .unwrap();
    let b = one("d", Arc::new(d));
    assert_eq!(rows(&b, "d", Op::Eq, "12.345"), vec![0]);
    assert_eq!(rows(&b, "d", Op::Gt, "12.345"), vec![1]);
}

#[test]
fn floats_and_nan() {
    let f = Float64Array::from(vec![
        Some(1.5),
        Some(f64::NAN),
        Some(-0.0),
        Some(0.0),
        None,
        Some(f64::INFINITY),
        Some(-2.0),
    ]);
    let b = one("f", Arc::new(f));
    assert_eq!(rows(&b, "f", Op::Eq, "1,5"), vec![0]);
    assert_eq!(rows(&b, "f", Op::Eq, "0"), vec![2, 3]);
    assert_eq!(rows(&b, "f", Op::Eq, "-0"), vec![2, 3]);
    // NaN passes "≠" only.
    assert_eq!(rows(&b, "f", Op::Ne, "1.5"), vec![1, 2, 3, 5, 6]);
    assert_eq!(rows(&b, "f", Op::Ne, "0"), vec![0, 1, 5, 6]);
    assert_eq!(rows(&b, "f", Op::Gt, "1"), vec![0, 5]);
    assert_eq!(rows(&b, "f", Op::Ge, "0"), vec![0, 2, 3, 5]);
    assert_eq!(rows(&b, "f", Op::Lt, "0"), vec![6]);
    assert_eq!(rows(&b, "f", Op::Le, "0"), vec![2, 3, 6]);
    assert_eq!(rows(&b, "f", Op::Eq, "NaN"), vec![1]);
    assert_eq!(rows(&b, "f", Op::Ne, "nan"), vec![0, 2, 3, 5, 6]);
    assert_eq!(rows(&b, "f", Op::Eq, "inf"), vec![5]);
    assert_eq!(rows(&b, "f", Op::IsNull, ""), vec![4]);
    assert_eq!(
        err(&b, "f", Op::Gt, "NaN"),
        ConditionError::Value(ValueError::NanOrder)
    );

    // Float32 compares in its own precision.
    let f = Float32Array::from(vec![0.1f32, 0.2, f32::NAN]);
    let b = one("f", Arc::new(f));
    assert_eq!(rows(&b, "f", Op::Eq, "0.1"), vec![0]);
    assert_eq!(rows(&b, "f", Op::Gt, "0.1"), vec![1]);
}

#[test]
fn text_case_and_cyrillic() {
    let s = StringArray::from(vec![
        Some("Москва"),
        Some("МОСКВА-Сити"),
        Some("москва"),
        None,
        Some(""),
        Some("Ёлка"),
        Some("100% scale_x"),
        Some("Straße"),
    ]);
    let b = one("s", Arc::new(s));
    assert_eq!(rows(&b, "s", Op::Eq, "Москва"), vec![0]);
    assert_eq!(rows(&b, "s", Op::Eq, ""), vec![4]);
    assert_eq!(rows(&b, "s", Op::Ne, "Москва"), vec![1, 2, 4, 5, 6, 7]);
    assert_eq!(rows(&b, "s", Op::Contains, "москв"), vec![0, 1, 2]);
    assert_eq!(rows(&b, "s", Op::Contains, "СИТИ"), vec![1]);
    assert_eq!(rows(&b, "s", Op::Contains, "ёЛ"), vec![5]);
    assert_eq!(rows(&b, "s", Op::Contains, "%"), vec![6]);
    assert_eq!(rows(&b, "s", Op::Contains, "_X"), vec![6]);
    assert_eq!(rows(&b, "s", Op::Contains, "STRASSE"), Vec::<usize>::new());
    assert_eq!(rows(&b, "s", Op::Contains, "STRAßE"), vec![7]);
    assert_eq!(rows(&b, "s", Op::IsNull, ""), vec![3]);
    assert_eq!(rows(&b, "s", Op::NotNull, ""), vec![0, 1, 2, 4, 5, 6, 7]);
    assert_eq!(
        err(&b, "s", Op::Contains, ""),
        ConditionError::Value(ValueError::Empty)
    );

    // Other string layouts and dictionaries behave the same.
    let large = LargeStringArray::from(vec!["Привет", "мир"]);
    let b = one("l", Arc::new(large));
    assert_eq!(rows(&b, "l", Op::Contains, "ПРИ"), vec![0]);
    let view = StringViewArray::from(vec!["Привет", "a much longer string than twelve"]);
    let b = one("v", Arc::new(view));
    assert_eq!(rows(&b, "v", Op::Contains, "LONGER"), vec![1]);
    assert_eq!(rows(&b, "v", Op::Eq, "Привет"), vec![0]);
    let dict: DictionaryArray<Int32Type> = vec![Some("Альфа"), None, Some("бета"), Some("Альфа")]
        .into_iter()
        .collect();
    let b = one("d", Arc::new(dict));
    assert_eq!(rows(&b, "d", Op::Eq, "Альфа"), vec![0, 3]);
    assert_eq!(rows(&b, "d", Op::Contains, "БЕТ"), vec![2]);
    assert_eq!(rows(&b, "d", Op::IsNull, ""), vec![1]);
}

#[test]
fn booleans() {
    let b = one(
        "b",
        Arc::new(BooleanArray::from(vec![Some(true), Some(false), None])),
    );
    assert_eq!(rows(&b, "b", Op::Eq, "да"), vec![0]);
    assert_eq!(rows(&b, "b", Op::Eq, "нет"), vec![1]);
    assert_eq!(rows(&b, "b", Op::IsNull, ""), vec![2]);
    assert_eq!(rows(&b, "b", Op::NotNull, ""), vec![0, 1]);
    assert_eq!(
        err(&b, "b", Op::Eq, "maybe"),
        ConditionError::Value(ValueError::Boolean)
    );
}

#[test]
fn dates() {
    // 2024-02-28, 2024-02-29, 2024-03-01, NULL.
    let d = Date32Array::from(vec![Some(19781), Some(19782), Some(19783), None]);
    let b = one("d", Arc::new(d));
    assert_eq!(rows(&b, "d", Op::Eq, "2024-02-29"), vec![1]);
    assert_eq!(rows(&b, "d", Op::Gt, "2024-02-29"), vec![2]);
    assert_eq!(rows(&b, "d", Op::Ge, "2024-02-29"), vec![1, 2]);
    assert_eq!(rows(&b, "d", Op::Lt, "2024-02-29"), vec![0]);
    assert_eq!(rows(&b, "d", Op::Le, "2024-02-29"), vec![0, 1]);
    assert_eq!(rows(&b, "d", Op::Ne, "2024-02-29"), vec![0, 2]);
    // A moment inside a day: "after noon of the 29th" starts on the 1st.
    assert_eq!(rows(&b, "d", Op::Gt, "2024-02-29 12:00"), vec![2]);
    assert_eq!(
        rows(&b, "d", Op::Eq, "2024-02-29 12:00"),
        Vec::<usize>::new()
    );
    assert_eq!(
        err(&b, "d", Op::Eq, "29.02.2024"),
        ConditionError::Value(ValueError::Date)
    );
}

#[test]
fn timestamps_in_column_zone() {
    // 2024-03-01 00:00:00 UTC and neighbours, in milliseconds.
    let base = 1_709_251_200_000i64;
    let values = vec![
        Some(base - 1),          // 2024-02-29 23:59:59.999 UTC
        Some(base),              // 2024-03-01 00:00:00 UTC
        Some(base + 37_230_500), // 2024-03-01 10:20:30.500 UTC
        Some(base + 86_400_000), // 2024-03-02 00:00:00 UTC
        None,
    ];
    let utc = TimestampMillisecondArray::from(values.clone()).with_timezone("UTC");
    let b = one("t", Arc::new(utc));
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01"), vec![1, 2]);
    assert_eq!(rows(&b, "t", Op::Ne, "2024-03-01"), vec![0, 3]);
    assert_eq!(rows(&b, "t", Op::Gt, "2024-03-01"), vec![3]);
    assert_eq!(rows(&b, "t", Op::Ge, "2024-03-01"), vec![1, 2, 3]);
    assert_eq!(rows(&b, "t", Op::Lt, "2024-03-01"), vec![0]);
    assert_eq!(rows(&b, "t", Op::Le, "2024-03-01"), vec![0, 1, 2]);
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01 10:20:30"), vec![2]);
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01 10:20"), vec![2]);
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01T10:20:30.5"), vec![2]);
    assert_eq!(
        rows(&b, "t", Op::Eq, "2024-03-01 10:20:30.499"),
        Vec::<usize>::new()
    );
    assert_eq!(rows(&b, "t", Op::Eq, "2024-02-29 23:59:59.999"), vec![0]);
    assert_eq!(rows(&b, "t", Op::Gt, "2024-02-29 23:59:59"), vec![1, 2, 3]);

    // Moscow (UTC+3): local midnight of March 1st is 21:00 UTC on Feb 29th.
    let msk = TimestampMillisecondArray::from(values.clone()).with_timezone("Europe/Moscow");
    let b = one("t", Arc::new(msk));
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01"), vec![0, 1, 2]);
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01 03:00:00"), vec![1]);
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-02"), vec![3]);
    let offset = TimestampMillisecondArray::from(values.clone()).with_timezone("+03:00");
    let b = one("t", Arc::new(offset));
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01 03:00"), vec![1]);

    // No zone: the wall-clock value as stored, any unit.
    let naive = TimestampMicrosecondArray::from(
        values
            .iter()
            .map(|v| v.map(|x| x * 1000))
            .collect::<Vec<_>>(),
    );
    let b = one("t", Arc::new(naive));
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01"), vec![1, 2]);
    assert_eq!(rows(&b, "t", Op::Eq, "2024-03-01 10:20:30.500000"), vec![2]);
    let secs = TimestampSecondArray::from(vec![1_709_251_200i64, 1_709_251_201]);
    let b = one("t", Arc::new(secs));
    // A fraction finer than the column: 00:00:00.5 lies between two stored seconds.
    assert_eq!(rows(&b, "t", Op::Gt, "2024-03-01 00:00:00.5"), vec![1]);
    assert_eq!(
        rows(&b, "t", Op::Eq, "2024-03-01 00:00:00.5"),
        Vec::<usize>::new()
    );
    assert_eq!(
        err(&b, "t", Op::Eq, "вчера"),
        ConditionError::Value(ValueError::DateTime)
    );
}

#[test]
fn times() {
    let t = Time64MicrosecondArray::from(vec![
        Some(0),
        Some(37_230_500_000), // 10:20:30.5
        Some(86_399_999_999), // 23:59:59.999999
        None,
    ]);
    let b = one("t", Arc::new(t));
    assert_eq!(rows(&b, "t", Op::Eq, "10:20:30"), vec![1]);
    assert_eq!(rows(&b, "t", Op::Eq, "10:20"), vec![1]);
    assert_eq!(rows(&b, "t", Op::Gt, "10:20"), vec![2]);
    assert_eq!(rows(&b, "t", Op::Lt, "00:00:01"), vec![0]);
    assert_eq!(rows(&b, "t", Op::Ge, "23:59:59"), vec![2]);
    let t = Time32SecondArray::from(vec![60, 120]);
    let b = one("t", Arc::new(t));
    assert_eq!(rows(&b, "t", Op::Eq, "00:01:00"), vec![0]);
    assert_eq!(
        err(&b, "t", Op::Eq, "2024-01-01"),
        ConditionError::Value(ValueError::Time)
    );
}

#[test]
fn nested_only_null_checks() {
    let list = ListArray::from_iter_primitive::<Int32Type, _, _>(vec![
        Some(vec![Some(1)]),
        None,
        Some(vec![]),
    ]);
    let b = one("l", Arc::new(list));
    assert_eq!(rows(&b, "l", Op::IsNull, ""), vec![1]);
    assert_eq!(rows(&b, "l", Op::NotNull, ""), vec![0, 2]);
    assert_eq!(err(&b, "l", Op::Eq, "1"), ConditionError::Operator);
    let bin = BinaryArray::from(vec![Some(&b"x"[..]), None]);
    let b = one("b", Arc::new(bin));
    assert_eq!(rows(&b, "b", Op::IsNull, ""), vec![1]);
}

#[test]
fn conditions_join_with_and() {
    let batch = RecordBatch::try_from_iter([
        (
            "a",
            Arc::new(Int64Array::from(vec![1, 2, 3, 4])) as ArrayRef,
        ),
        (
            "s",
            Arc::new(StringArray::from(vec!["x", "y", "x", "x"])) as ArrayRef,
        ),
    ])
    .unwrap();
    let filter = Filter::new(
        &batch.schema(),
        vec![
            Condition::new(0, Op::Ge, "2"),
            Condition::new(1, Op::Eq, "x"),
        ],
    )
    .unwrap();
    assert_eq!(filter.columns(), vec![0, 1]);
    let got: Vec<usize> = filter.evaluate(&batch).unwrap().set_indices().collect();
    assert_eq!(got, vec![2, 3]);
}

// ----- scanning files ----------------------------------------------------------

const ROWS: usize = 5_000;

/// A file with many types, row groups of 512 rows and pages of 64, written in
/// id order so that statistics can prune row groups.
fn mixed_batch(start: usize, n: usize) -> RecordBatch {
    let ids: Vec<i64> = (start as i64..(start + n) as i64).collect();
    let opt = |i: i64, every: i64| i % every != 0;
    let words = ["Альфа", "бета", "Gamma", "дельта", "ЭПСИЛОН"];
    let text: StringArray = ids
        .iter()
        .map(|&i| opt(i, 11).then(|| format!("{} {}", words[(i % 5) as usize], i % 97)))
        .collect();
    let float: Float64Array = ids
        .iter()
        .map(|&i| {
            opt(i, 13).then(|| match i % 50 {
                0 => f64::NAN,
                1 => -0.0,
                _ => (i % 200) as f64 / 4.0 - 10.0,
            })
        })
        .collect();
    let dec = Decimal128Array::from(
        ids.iter()
            .map(|&i| opt(i, 17).then_some((i % 1000) as i128 * 37 - 9000))
            .collect::<Vec<_>>(),
    )
    .with_precision_and_scale(12, 2)
    .unwrap();
    let flag: BooleanArray = ids
        .iter()
        .map(|&i| opt(i, 7).then_some(i % 3 == 0))
        .collect();
    let day: Date32Array = ids
        .iter()
        .map(|&i| opt(i, 19).then_some(19_700 + (i % 60) as i32))
        .collect();
    let ts = TimestampMillisecondArray::from(
        ids.iter()
            .map(|&i| opt(i, 23).then_some(1_700_000_000_000 + i * 3_600_000))
            .collect::<Vec<_>>(),
    )
    .with_timezone("Europe/Moscow");
    let list = ListArray::from_iter_primitive::<Int32Type, _, _>(
        ids.iter()
            .map(|&i| opt(i, 29).then(|| vec![Some(i as i32)])),
    );
    RecordBatch::try_from_iter_with_nullable([
        (
            "id",
            Arc::new(Int64Array::from(ids.clone())) as ArrayRef,
            false,
        ),
        ("text", Arc::new(text) as ArrayRef, true),
        ("float", Arc::new(float) as ArrayRef, true),
        ("dec", Arc::new(dec) as ArrayRef, true),
        ("flag", Arc::new(flag) as ArrayRef, true),
        ("day", Arc::new(day) as ArrayRef, true),
        ("ts", Arc::new(ts) as ArrayRef, true),
        ("list", Arc::new(list) as ArrayRef, true),
    ])
    .unwrap()
}

fn write_mixed(dir: &std::path::Path, rows: usize) -> std::path::PathBuf {
    let path = dir.join("mixed.parquet");
    let props = WriterProperties::builder()
        .set_max_row_group_row_count(Some(512))
        .set_data_page_row_count_limit(64)
        .set_write_batch_size(64)
        .set_statistics_enabled(EnabledStatistics::Page)
        .build();
    let schema = mixed_batch(0, 0).schema();
    let mut w =
        ArrowWriter::try_new(std::fs::File::create(&path).unwrap(), schema, Some(props)).unwrap();
    let mut at = 0;
    while at < rows {
        let n = (rows - at).min(300);
        w.write(&mixed_batch(at, n)).unwrap();
        at += n;
    }
    w.close().unwrap();
    path
}

fn wait(scan: &FilterScan) -> ScanProgress {
    let started = Instant::now();
    loop {
        let p = scan.progress();
        if p.done {
            return p;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "scan hangs");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// All result ids, read page by page.
fn result_ids(scan: &FilterScan, page_size: usize) -> Vec<i64> {
    let mut out = Vec::new();
    for page in 0.. {
        let p = scan
            .read_page(page, page_size)
            .unwrap()
            .expect("scan finished");
        if p.num_rows() == 0 {
            break;
        }
        let ids = p.batch.column(0).as_primitive::<Int64Type>();
        for row in 0..p.num_rows() {
            // Row numbers are file row numbers, which equal ids here.
            assert_eq!(p.row_number(row), ids.value(row) as u64);
            out.push(ids.value(row));
        }
        assert_eq!(p.offset, (page as usize * page_size) as u64);
    }
    out
}

#[test]
fn scan_matches_brute_force() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_mixed(dir.path(), ROWS);
    let file = Arc::new(ParquetFile::open(&path).unwrap());
    let schema = file.schema().clone();
    let all = mixed_batch(0, ROWS);
    let col = |n: &str| schema.index_of(n).unwrap();

    let cases: Vec<Vec<Condition>> = vec![
        vec![Condition::new(col("id"), Op::Gt, "4000")],
        vec![Condition::new(col("id"), Op::Lt, "100")],
        vec![Condition::new(col("id"), Op::Eq, "2500")],
        vec![Condition::new(col("id"), Op::Eq, "99999")],
        vec![Condition::new(col("id"), Op::Ne, "7")],
        vec![Condition::new(col("text"), Op::Contains, "альф")],
        vec![Condition::new(col("text"), Op::Eq, "бета 1")],
        vec![Condition::new(col("text"), Op::IsNull, "")],
        vec![Condition::new(col("float"), Op::Gt, "5,5")],
        vec![Condition::new(col("float"), Op::Eq, "0")],
        vec![Condition::new(col("float"), Op::Ne, "0")],
        vec![Condition::new(col("float"), Op::Eq, "NaN")],
        vec![Condition::new(col("dec"), Op::Le, "-50.5")],
        vec![Condition::new(col("dec"), Op::Eq, "0.25")],
        vec![Condition::new(col("flag"), Op::Eq, "да")],
        vec![Condition::new(col("day"), Op::Ge, "2023-12-30")],
        vec![Condition::new(col("ts"), Op::Lt, "2023-11-20 12:00")],
        vec![Condition::new(col("ts"), Op::Eq, "2023-12-01")],
        vec![Condition::new(col("list"), Op::IsNull, "")],
        vec![Condition::new(col("list"), Op::NotNull, "")],
        vec![
            Condition::new(col("id"), Op::Ge, "1000"),
            Condition::new(col("text"), Op::Contains, "ЭПС"),
            Condition::new(col("float"), Op::NotNull, ""),
        ],
    ];
    for conditions in cases {
        let filter = Filter::new(&schema, conditions.clone()).unwrap();
        let expected: Vec<i64> = filter
            .evaluate(&all)
            .unwrap()
            .set_indices()
            .map(|i| i as i64)
            .collect();
        for workers in [1, 3] {
            let scan = FilterScan::start_with_workers(file.clone(), filter.clone(), workers);
            let p = wait(&scan);
            assert!(p.error.is_none(), "{:?}", p.error);
            assert_eq!(p.total(), Some(expected.len() as u64), "{conditions:?}");
            assert_eq!(p.percent(), 100);
            assert_eq!(result_ids(&scan, 1000), expected, "{conditions:?}");
            assert_eq!(result_ids(&scan, 333), expected, "{conditions:?}");
        }
    }
}

#[test]
fn statistics_skip_row_groups() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_mixed(dir.path(), ROWS);
    let file = Arc::new(ParquetFile::open(&path).unwrap());
    let groups = file.info().row_groups.len();
    let schema = file.schema().clone();
    let run = |c: Condition| {
        let scan = FilterScan::start(file.clone(), Filter::new(&schema, vec![c]).unwrap());
        wait(&scan)
    };
    // ids are sorted: only the last group can hold id > 4900.
    let p = run(Condition::new(0, Op::Gt, "4900"));
    assert_eq!(p.skipped_groups, groups - 1);
    assert_eq!(p.total(), Some(99));
    let p = run(Condition::new(0, Op::Eq, "-1"));
    assert_eq!(p.skipped_groups, groups);
    assert_eq!(p.total(), Some(0));
    // id has no NULLs.
    let p = run(Condition::new(0, Op::IsNull, ""));
    assert_eq!(p.skipped_groups, groups);
    // Substrings cannot use min/max.
    let p = run(Condition::new(1, Op::Contains, "zzz"));
    assert_eq!(p.skipped_groups, 0);
    assert_eq!(p.total(), Some(0));
}

#[test]
fn first_page_before_the_end_and_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_mixed(dir.path(), 60_000);
    let file = Arc::new(ParquetFile::open(&path).unwrap());
    let schema = file.schema().clone();
    let filter = Filter::new(&schema, vec![Condition::new(1, Op::Contains, "а")]).unwrap();

    let scan = FilterScan::start_with_workers(file.clone(), filter.clone(), 2);
    let started = Instant::now();
    let page = loop {
        if let Some(page) = scan.read_page(0, 1000).unwrap() {
            break page;
        }
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(page.num_rows(), 1000);
    let p = wait(&scan);
    assert!(p.total().unwrap() > 1000);

    // Cancel stops the workers quickly and keeps what is known.
    let scan = FilterScan::start_with_workers(file.clone(), filter.clone(), 1);
    scan.cancel();
    let started = Instant::now();
    let p = wait(&scan);
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(p.cancelled);
    assert_eq!(p.total(), None);
}

#[test]
fn empty_file_and_empty_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_mixed(dir.path(), 0);
    let file = Arc::new(ParquetFile::open(&path).unwrap());
    let schema = file.schema().clone();
    let filter = Filter::new(&schema, vec![Condition::new(0, Op::Gt, "1")]).unwrap();
    let scan = FilterScan::start(file.clone(), filter);
    let p = wait(&scan);
    assert_eq!(p.total(), Some(0));
    assert_eq!(p.percent(), 100);
    let page = scan.read_page(0, 1000).unwrap().unwrap();
    assert_eq!(page.num_rows(), 0);
    assert_eq!(page.num_columns(), 8);
}
