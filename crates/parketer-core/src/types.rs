//! Schema as a tree of columns with friendly type names for the schema panel.

use arrow::datatypes::{DataType, Field, Fields, IntervalUnit, TimeUnit};
use parquet::schema::types::Type as ParquetType;

use crate::Lang;

/// Broad family of a column type, used for friendly names and icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeCategory {
    Integer,
    Float,
    Decimal,
    Text,
    Boolean,
    Date,
    Time,
    Timestamp,
    Duration,
    Binary,
    /// `FIXED_LEN_BYTE_ARRAY(16)` with the UUID logical type: shown as text.
    Uuid,
    List,
    Struct,
    Map,
    Null,
    Other,
}

impl TypeCategory {
    pub fn of(data_type: &DataType) -> Self {
        use DataType::*;
        match data_type {
            Int8 | Int16 | Int32 | Int64 | UInt8 | UInt16 | UInt32 | UInt64 => Self::Integer,
            Float16 | Float32 | Float64 => Self::Float,
            Decimal32(..) | Decimal64(..) | Decimal128(..) | Decimal256(..) => Self::Decimal,
            Utf8 | LargeUtf8 | Utf8View => Self::Text,
            Boolean => Self::Boolean,
            Date32 | Date64 => Self::Date,
            Time32(_) | Time64(_) => Self::Time,
            Timestamp(..) => Self::Timestamp,
            Duration(_) | Interval(_) => Self::Duration,
            Binary | LargeBinary | BinaryView | FixedSizeBinary(_) => Self::Binary,
            List(_) | LargeList(_) | FixedSizeList(..) | ListView(_) | LargeListView(_) => {
                Self::List
            }
            Struct(_) => Self::Struct,
            Map(..) => Self::Map,
            Null => Self::Null,
            Dictionary(_, value) => Self::of(value),
            RunEndEncoded(_, values) => Self::of(values.data_type()),
            _ => Self::Other,
        }
    }

    /// Like [`TypeCategory::of`], but also tells UUID columns from other
    /// binary ones (that needs the field's extension metadata).
    pub fn of_field(field: &Field) -> Self {
        if crate::uuid::is_uuid(field) {
            Self::Uuid
        } else {
            Self::of(field.data_type())
        }
    }

    /// Friendly name for the schema panel.
    pub fn label(self, lang: Lang) -> &'static str {
        use TypeCategory::*;
        match self {
            Integer => lang.pick("Целое", "Integer"),
            Float => lang.pick("Дробное", "Floating point"),
            Decimal => lang.pick("Десятичное", "Decimal"),
            Text => lang.pick("Текст", "Text"),
            Boolean => lang.pick("Да/нет", "Boolean"),
            Date => lang.pick("Дата", "Date"),
            Time => lang.pick("Время", "Time"),
            Timestamp => lang.pick("Дата и время", "Date & time"),
            Duration => lang.pick("Интервал", "Duration"),
            Binary => lang.pick("Двоичные данные", "Binary"),
            Uuid => "UUID",
            List => lang.pick("Список", "List"),
            Struct => lang.pick("Структура", "Struct"),
            Map => lang.pick("Словарь", "Map"),
            Null => lang.pick("Пусто", "Null"),
            Other => lang.pick("Другое", "Other"),
        }
    }
}

/// One column (or nested field) of the schema.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeNode {
    pub name: String,
    pub category: TypeCategory,
    /// Compact technical type: `int64`, `decimal(12,2)`, `timestamp(ms, UTC)`,
    /// `list<struct<sku: string, …>>`.
    pub type_name: String,
    /// Parquet schema text of a top-level column, e.g.
    /// `OPTIONAL INT64 ts (TIMESTAMP(MILLIS,true));` (multi-line for groups).
    pub parquet_type: Option<String>,
    pub nullable: bool,
    /// Struct fields, the list element, or the map key and value.
    pub children: Vec<TypeNode>,
}

impl TypeNode {
    pub fn from_field(field: &Field) -> Self {
        let data_type = unwrap_dictionary(field.data_type());
        let children = match data_type {
            DataType::Struct(fields) => fields.iter().map(|f| Self::from_field(f)).collect(),
            DataType::List(item)
            | DataType::LargeList(item)
            | DataType::ListView(item)
            | DataType::LargeListView(item)
            | DataType::FixedSizeList(item, _) => vec![Self::from_field(item)],
            DataType::Map(entries, _) => match entries.data_type() {
                DataType::Struct(kv) => kv.iter().map(|f| Self::from_field(f)).collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        Self {
            name: field.name().clone(),
            category: match field.data_type() {
                DataType::Dictionary(..) => TypeCategory::of(data_type),
                _ => TypeCategory::of_field(field),
            },
            type_name: type_name(data_type),
            parquet_type: None,
            nullable: field.is_nullable(),
            children,
        }
    }

    /// Builds the tree for the top-level fields, attaching the Parquet
    /// schema text of each top-level column.
    pub fn from_schema(fields: &Fields, parquet_root: &ParquetType) -> Vec<Self> {
        let parquet_fields = parquet_root.get_fields();
        fields
            .iter()
            .enumerate()
            .map(|(ix, field)| {
                let mut node = Self::from_field(field);
                node.parquet_type = parquet_fields
                    .get(ix)
                    .filter(|pt| pt.name() == field.name())
                    .map(|pt| parquet_text(pt));
                node
            })
            .collect()
    }

    /// Friendly type name, e.g. "Десятичное".
    pub fn label(&self, lang: Lang) -> &'static str {
        self.category.label(lang)
    }
}

fn parquet_text(tp: &ParquetType) -> String {
    let mut out = Vec::new();
    parquet::schema::printer::print_schema(&mut out, tp);
    String::from_utf8_lossy(&out).trim().to_string()
}

fn unwrap_dictionary(data_type: &DataType) -> &DataType {
    match data_type {
        DataType::Dictionary(_, value) => unwrap_dictionary(value),
        other => other,
    }
}

fn unit(unit: &TimeUnit) -> &'static str {
    match unit {
        TimeUnit::Second => "s",
        TimeUnit::Millisecond => "ms",
        TimeUnit::Microsecond => "us",
        TimeUnit::Nanosecond => "ns",
    }
}

/// Compact technical name of an Arrow type.
pub fn type_name(data_type: &DataType) -> String {
    use DataType::*;
    match data_type {
        Null => "null".into(),
        Boolean => "bool".into(),
        Int8 => "int8".into(),
        Int16 => "int16".into(),
        Int32 => "int32".into(),
        Int64 => "int64".into(),
        UInt8 => "uint8".into(),
        UInt16 => "uint16".into(),
        UInt32 => "uint32".into(),
        UInt64 => "uint64".into(),
        Float16 => "float16".into(),
        Float32 => "float".into(),
        Float64 => "double".into(),
        Decimal32(p, s) | Decimal64(p, s) => format!("decimal({p},{s})"),
        Decimal128(p, s) | Decimal256(p, s) => format!("decimal({p},{s})"),
        Utf8 | LargeUtf8 | Utf8View => "string".into(),
        Binary | LargeBinary | BinaryView => "binary".into(),
        FixedSizeBinary(n) => format!("fixed_binary({n})"),
        Date32 | Date64 => "date".into(),
        Time32(u) | Time64(u) => format!("time({})", unit(u)),
        Timestamp(u, None) => format!("timestamp({})", unit(u)),
        Timestamp(u, Some(tz)) => format!("timestamp({}, {tz})", unit(u)),
        Duration(u) => format!("duration({})", unit(u)),
        Interval(IntervalUnit::YearMonth) => "interval(year_month)".into(),
        Interval(IntervalUnit::DayTime) => "interval(day_time)".into(),
        Interval(IntervalUnit::MonthDayNano) => "interval(month_day_nano)".into(),
        List(item) | LargeList(item) | ListView(item) | LargeListView(item) => {
            format!("list<{}>", type_name(item.data_type()))
        }
        FixedSizeList(item, n) => format!("list<{}>[{n}]", type_name(item.data_type())),
        Struct(fields) => {
            let inner: Vec<String> = fields
                .iter()
                .map(|f| format!("{}: {}", f.name(), type_name(f.data_type())))
                .collect();
            format!("struct<{}>", inner.join(", "))
        }
        Map(entries, _) => match entries.data_type() {
            Struct(kv) if kv.len() == 2 => format!(
                "map<{}, {}>",
                type_name(kv[0].data_type()),
                type_name(kv[1].data_type())
            ),
            other => format!("map<{}>", type_name(other)),
        },
        Dictionary(_, value) => type_name(value),
        RunEndEncoded(_, values) => type_name(values.data_type()),
        other => other.to_string().to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn technical_names() {
        assert_eq!(type_name(&DataType::Int64), "int64");
        assert_eq!(type_name(&DataType::Decimal128(12, 2)), "decimal(12,2)");
        assert_eq!(
            type_name(&DataType::Timestamp(
                TimeUnit::Millisecond,
                Some("UTC".into())
            )),
            "timestamp(ms, UTC)"
        );
        let item = Field::new(
            "item",
            DataType::Struct(Fields::from(vec![
                Field::new("sku", DataType::Utf8, false),
                Field::new("price", DataType::Decimal128(12, 2), true),
            ])),
            true,
        );
        assert_eq!(
            type_name(&DataType::List(Arc::new(item))),
            "list<struct<sku: string, price: decimal(12,2)>>"
        );
        assert_eq!(
            type_name(&DataType::Dictionary(
                Box::new(DataType::Int32),
                Box::new(DataType::Utf8)
            )),
            "string"
        );
    }

    #[test]
    fn friendly_labels() {
        let label = |dt: DataType, lang| TypeCategory::of(&dt).label(lang);
        assert_eq!(label(DataType::Int32, Lang::Ru), "Целое");
        assert_eq!(label(DataType::Decimal128(38, 10), Lang::Ru), "Десятичное");
        assert_eq!(
            label(DataType::Timestamp(TimeUnit::Millisecond, None), Lang::Ru),
            "Дата и время"
        );
        assert_eq!(label(DataType::Utf8, Lang::Ru), "Текст");
        assert_eq!(label(DataType::Boolean, Lang::Ru), "Да/нет");
        assert_eq!(label(DataType::Binary, Lang::Ru), "Двоичные данные");
        assert_eq!(label(DataType::Boolean, Lang::En), "Boolean");
    }

    #[test]
    fn nested_tree() {
        let map = Field::new_map(
            "tags",
            "entries",
            Field::new("keys", DataType::Utf8, false),
            Field::new("values", DataType::Int32, true),
            false,
            true,
        );
        let node = TypeNode::from_field(&map);
        assert_eq!(node.category, TypeCategory::Map);
        assert_eq!(node.label(Lang::Ru), "Словарь");
        assert_eq!(node.type_name, "map<string, int32>");
        assert_eq!(node.children.len(), 2);
        assert_eq!(node.children[0].name, "keys");
        assert!(!node.children[0].nullable);

        let list = Field::new_list(
            "items",
            Field::new_struct(
                "element",
                vec![Field::new("qty", DataType::Int32, false)],
                true,
            ),
            true,
        );
        let node = TypeNode::from_field(&list);
        assert_eq!(node.label(Lang::Ru), "Список");
        assert_eq!(node.children[0].label(Lang::Ru), "Структура");
        assert_eq!(node.children[0].children[0].type_name, "int32");
    }
}
