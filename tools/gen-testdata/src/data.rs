//! Deterministic synthetic rows covering every column type Parketer must show.

use std::sync::Arc;

use anyhow::Result;
use arrow::array::{
    ArrayRef, BinaryBuilder, BooleanBuilder, Date32Builder, Decimal128Builder, Float64Builder,
    Int32Array, Int32Builder, Int64Array, ListArray, MapBuilder, StringArray, StringBuilder,
    StructArray, TimestampMillisecondBuilder,
};
use arrow::buffer::{NullBuffer, OffsetBuffer};
use arrow::datatypes::{DataType, Field, Fields, SchemaRef};
use arrow::record_batch::RecordBatch;

pub const BATCH_ROWS: usize = 8192;

const CITIES: [&str; 10] = [
    "Бишкек",
    "Алматы",
    "Москва",
    "Санкт-Петербург",
    "Ош",
    "Berlin",
    "São Paulo",
    "Zürich",
    "東京",
    "New York",
];

const WORDS: [&str; 24] = [
    "паркет",
    "данные",
    "строка",
    "колонка",
    "фильтр",
    "экспорт",
    "ёжик",
    "щётка",
    "съёмка",
    "parquet",
    "arrow",
    "column",
    "page",
    "index",
    "row",
    "group",
    "decimal",
    "timestamp",
    "Ünïcödé",
    "emoji🙂",
    "日本語",
    "ελληνικά",
    "",
    "\t tab",
];

const CATEGORIES: [&str; 6] = ["A", "B", "C", "розница", "опт", "интернет"];

const TAG_KEYS: [&str; 5] = ["color", "size", "цвет", "source", "priority"];

/// SplitMix64: small, fast, deterministic; good enough for test data.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len() as u64) as usize]
    }
}

pub struct Generator {
    rng: Rng,
    null_ratio: f64,
    next_id: i64,
}

impl Generator {
    pub fn new(seed: u64, null_ratio: f64) -> Self {
        Self {
            rng: Rng(seed),
            null_ratio,
            next_id: 0,
        }
    }

    pub fn schema(&mut self) -> SchemaRef {
        // Build an empty batch so that the schema always matches the data exactly.
        let saved = (self.rng.0, self.next_id);
        let schema = self.next_batch(0).expect("empty batch").schema();
        (self.rng.0, self.next_id) = saved;
        schema
    }

    fn is_null(&mut self) -> bool {
        self.rng.chance(self.null_ratio)
    }

    fn sentence(&mut self, min_words: u64, max_words: u64) -> String {
        let words = min_words + self.rng.below(max_words - min_words + 1);
        let mut text = String::new();
        for i in 0..words {
            if i > 0 {
                text.push(' ');
            }
            text.push_str(self.rng.pick(&WORDS));
        }
        text
    }

    pub fn next_batch(&mut self, rows: usize) -> Result<RecordBatch> {
        let ids: Int64Array = (self.next_id..self.next_id + rows as i64).collect();
        self.next_id += rows as i64;

        let mut int32 = Int32Builder::with_capacity(rows);
        let mut float64 = Float64Builder::with_capacity(rows);
        let mut dec_small = Decimal128Builder::with_capacity(rows);
        let mut dec_big = Decimal128Builder::with_capacity(rows);
        let mut ts = TimestampMillisecondBuilder::with_capacity(rows);
        let mut date = Date32Builder::with_capacity(rows);
        let mut flag = BooleanBuilder::with_capacity(rows);
        let mut category = StringBuilder::new();
        let mut name = StringBuilder::new();
        let mut long_text = StringBuilder::new();
        let mut payload = BinaryBuilder::new();

        // 2020-01-01T00:00:00Z in ms, and a ~7 year span.
        const TS_BASE: i64 = 1_577_836_800_000;
        const TS_SPAN: u64 = 7 * 365 * 24 * 3600 * 1000;

        for _ in 0..rows {
            let v = (!self.is_null()).then(|| self.rng.next() as i32);
            int32.append_option(v);

            let v = (!self.is_null()).then(|| match self.rng.below(1000) {
                0 => f64::NAN,
                1 => f64::INFINITY,
                2 => -0.0,
                _ => (self.rng.unit() - 0.5) * 2e6,
            });
            float64.append_option(v);

            // decimal(12,2): up to ±9_999_999_999.99
            let v = (!self.is_null())
                .then(|| self.rng.below(2 * 999_999_999_999) as i128 - 999_999_999_999);
            dec_small.append_option(v);

            // decimal(38,10): close to the full 38-digit range.
            let v = (!self.is_null()).then(|| {
                let hi = (self.rng.next() % 10_000_000_000_000_000_000) as i128;
                let lo = (self.rng.next() % 10_000_000_000_000_000_000) as i128;
                let v = hi * 10_000_000_000_000_000_000 + lo;
                if self.rng.chance(0.5) { -v } else { v }
            });
            dec_big.append_option(v);

            let v = (!self.is_null()).then(|| TS_BASE + self.rng.below(TS_SPAN) as i64);
            ts.append_option(v);

            // Dates from 1900 to 2100, including pre-epoch values.
            let v = (!self.is_null()).then(|| self.rng.below(73_000) as i32 - 25_567);
            date.append_option(v);

            let v = (!self.is_null()).then(|| self.rng.chance(0.5));
            flag.append_option(v);

            category.append_value(self.rng.pick(&CATEGORIES));

            if self.is_null() {
                name.append_null();
            } else {
                let city = self.rng.pick(&CITIES);
                let word = self.rng.pick(&WORDS);
                name.append_value(format!("{city} {word}"));
            }

            if self.is_null() {
                long_text.append_null();
            } else if self.rng.chance(0.0005) {
                // Very long value (~100-300 KB) to stress cells, tooltips and copy.
                long_text.append_value(self.sentence(10_000, 30_000));
            } else {
                long_text.append_value(self.sentence(3, 40));
            }

            if self.is_null() {
                payload.append_null();
            } else {
                let len = self.rng.below(48) as usize;
                let bytes: Vec<u8> = (0..len).map(|_| self.rng.next() as u8).collect();
                payload.append_value(bytes);
            }
        }

        let address = self.address(rows);
        let items = self.items(rows)?;
        let tags = self.tags(rows)?;

        let batch = RecordBatch::try_from_iter_with_nullable([
            ("id", Arc::new(ids) as ArrayRef, false),
            ("int32_col", Arc::new(int32.finish()) as ArrayRef, true),
            ("double_col", Arc::new(float64.finish()) as ArrayRef, true),
            (
                "decimal_12_2",
                Arc::new(dec_small.finish().with_precision_and_scale(12, 2)?) as ArrayRef,
                true,
            ),
            (
                "decimal_38_10",
                Arc::new(dec_big.finish().with_precision_and_scale(38, 10)?) as ArrayRef,
                true,
            ),
            (
                "ts_ms_utc",
                Arc::new(ts.finish().with_timezone("UTC")) as ArrayRef,
                true,
            ),
            ("date_col", Arc::new(date.finish()) as ArrayRef, true),
            ("bool_col", Arc::new(flag.finish()) as ArrayRef, true),
            ("category", Arc::new(category.finish()) as ArrayRef, false),
            ("name", Arc::new(name.finish()) as ArrayRef, true),
            ("long_text", Arc::new(long_text.finish()) as ArrayRef, true),
            ("payload", Arc::new(payload.finish()) as ArrayRef, true),
            ("address", address, true),
            ("items", items, true),
            ("tags", tags, true),
        ])?;
        Ok(batch)
    }

    /// struct<city: utf8, zip: int32, lat: double>
    fn address(&mut self, rows: usize) -> ArrayRef {
        let mut city = Vec::with_capacity(rows);
        let mut zip = Vec::with_capacity(rows);
        let mut lat = Float64Builder::with_capacity(rows);
        let mut valid = Vec::with_capacity(rows);
        for _ in 0..rows {
            valid.push(!self.is_null());
            city.push(Some(self.rng.pick(&CITIES)));
            zip.push((!self.is_null()).then(|| 100_000 + self.rng.below(900_000) as i32));
            lat.append_value((self.rng.unit() - 0.5) * 180.0);
        }
        let fields = Fields::from(vec![
            Field::new("city", DataType::Utf8, true),
            Field::new("zip", DataType::Int32, true),
            Field::new("lat", DataType::Float64, true),
        ]);
        let arrays: Vec<ArrayRef> = vec![
            Arc::new(StringArray::from(city)),
            Arc::new(Int32Array::from(zip)),
            Arc::new(lat.finish()),
        ];
        Arc::new(StructArray::new(
            fields,
            arrays,
            Some(NullBuffer::from(valid)),
        ))
    }

    /// list<struct<sku: utf8, qty: int32, price: decimal(12,2)>>, 0..6 items.
    fn items(&mut self, rows: usize) -> Result<ArrayRef> {
        let mut lengths = Vec::with_capacity(rows);
        let mut valid = Vec::with_capacity(rows);
        let mut sku = StringBuilder::new();
        let mut qty = Int32Builder::new();
        let mut price = Decimal128Builder::new();
        for _ in 0..rows {
            let is_valid = !self.is_null();
            let len = if is_valid {
                self.rng.below(6) as usize
            } else {
                0
            };
            valid.push(is_valid);
            lengths.push(len);
            for _ in 0..len {
                sku.append_value(format!("SKU-{:06}", self.rng.below(1_000_000)));
                qty.append_value(1 + self.rng.below(20) as i32);
                price.append_option((!self.is_null()).then(|| self.rng.below(10_000_000) as i128));
            }
        }
        let item_fields = Fields::from(vec![
            Field::new("sku", DataType::Utf8, false),
            Field::new("qty", DataType::Int32, false),
            Field::new("price", DataType::Decimal128(12, 2), true),
        ]);
        let values = StructArray::try_new(
            item_fields.clone(),
            vec![
                Arc::new(sku.finish()),
                Arc::new(qty.finish()),
                Arc::new(price.finish().with_precision_and_scale(12, 2)?),
            ],
            None,
        )?;
        let item = Arc::new(Field::new("item", DataType::Struct(item_fields), true));
        let list = ListArray::try_new(
            item,
            OffsetBuffer::from_lengths(lengths),
            Arc::new(values),
            Some(NullBuffer::from(valid)),
        )?;
        Ok(Arc::new(list))
    }

    /// map<utf8, utf8>, 0..4 entries with distinct keys.
    fn tags(&mut self, rows: usize) -> Result<ArrayRef> {
        let mut map = MapBuilder::new(None, StringBuilder::new(), StringBuilder::new());
        for _ in 0..rows {
            if self.is_null() {
                map.append(false)?;
                continue;
            }
            let count = self.rng.below(4) as usize;
            let start = self.rng.below(TAG_KEYS.len() as u64) as usize;
            for k in 0..count {
                map.keys()
                    .append_value(TAG_KEYS[(start + k) % TAG_KEYS.len()]);
                if self.is_null() {
                    map.values().append_null();
                } else {
                    map.values().append_value(self.rng.pick(&WORDS));
                }
            }
            map.append(true)?;
        }
        Ok(Arc::new(map.finish()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_match_schema_and_are_deterministic() {
        let mut a = Generator::new(7, 0.1);
        let mut b = Generator::new(7, 0.1);
        let schema = a.schema();
        let batch_a = a.next_batch(500).unwrap();
        let batch_b = b.next_batch(500).unwrap();
        assert_eq!(batch_a.schema(), schema);
        assert_eq!(batch_a.num_rows(), 500);
        assert_eq!(batch_a.num_columns(), 15);
        assert_eq!(batch_a, batch_b);
    }

    #[test]
    fn null_ratio_is_respected() {
        let mut generator = Generator::new(1, 0.25);
        let batch = generator.next_batch(20_000).unwrap();
        let nulls = batch.column_by_name("int32_col").unwrap().null_count();
        let ratio = nulls as f64 / 20_000.0;
        assert!((0.22..0.28).contains(&ratio), "ratio {ratio}");
        assert_eq!(batch.column_by_name("id").unwrap().null_count(), 0);
    }
}
