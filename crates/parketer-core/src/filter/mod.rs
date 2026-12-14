//! Row filters: conditions on columns, joined with AND.
//!
//! A [`Condition`] is what the user picked (column, operator, typed text).
//! [`Filter::new`] checks and compiles the conditions against the schema;
//! [`FilterScan`] runs the filter over the file in the background and serves
//! pages of the result.
//!
//! Rules (see also the README):
//! - NULL passes no comparison; only "is empty" matches it.
//! - Text "=" / "≠" are exact; "contains" ignores case (Unicode, so Cyrillic
//!   too).
//! - Numbers accept `.` or `,` as the decimal separator and spaces between
//!   digits. Integers and decimals compare exactly (no floating point): `> 2.5`
//!   on an integer column means `>= 3`, `= 2.5` matches nothing.
//! - Floating point: NaN is a value, not empty. It passes only "≠ x"
//!   (any number x) and "= NaN"; `>`, `<`, `≥`, `≤` never match NaN and cannot
//!   be used with NaN as the value. `0` and `-0` are equal.
//! - Dates and times are typed as `YYYY-MM-DD`, `YYYY-MM-DD HH:MM`,
//!   `YYYY-MM-DD HH:MM:SS` or with a fraction `HH:MM:SS.fff`, in the time zone
//!   of the column (timestamps without a zone are taken as they are). A value
//!   means the whole period it names: `= 2024-03-01` matches every moment of
//!   that day, `> 2024-03-01` starts on the next day, `= 2024-03-01 10:15`
//!   matches that minute.

mod eval;
mod scan;
mod value;

use arrow::datatypes::{DataType, SchemaRef};

pub use scan::{FilterScan, ScanProgress};
pub use value::ValueError;

/// Reads a typed boolean: `true`/`false` (also `да`/`нет`, `1`/`0`, `yes`/`no`).
pub fn parse_bool(text: &str) -> Result<bool, ValueError> {
    value::parse_bool(text)
}

use crate::types::TypeCategory;
use crate::{Lang, ParketerError};

pub(crate) use eval::Compiled;

/// Comparison chosen by the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Eq,
    Ne,
    Contains,
    Gt,
    Ge,
    Lt,
    Le,
    IsNull,
    NotNull,
}

impl Op {
    pub const ALL: [Op; 9] = [
        Op::Eq,
        Op::Ne,
        Op::Contains,
        Op::Gt,
        Op::Ge,
        Op::Lt,
        Op::Le,
        Op::IsNull,
        Op::NotNull,
    ];

    /// Operators offered for a column type.
    pub fn for_category(category: TypeCategory) -> &'static [Op] {
        use TypeCategory::*;
        match category {
            Text | Uuid => &[Op::Eq, Op::Ne, Op::Contains, Op::IsNull, Op::NotNull],
            Integer | Float | Decimal | Date | Time | Timestamp => &[
                Op::Eq,
                Op::Ne,
                Op::Gt,
                Op::Ge,
                Op::Lt,
                Op::Le,
                Op::IsNull,
                Op::NotNull,
            ],
            Boolean => &[Op::Eq, Op::IsNull, Op::NotNull],
            _ => &[Op::IsNull, Op::NotNull],
        }
    }

    /// Operators offered for a column of this Arrow type.
    pub fn for_type(data_type: &DataType) -> &'static [Op] {
        Self::for_category(TypeCategory::of(data_type))
    }

    pub fn needs_value(self) -> bool {
        !matches!(self, Op::IsNull | Op::NotNull)
    }

    /// Short label: a symbol or a word.
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::Ne => "≠",
            Op::Contains => lang.pick("содержит", "contains"),
            Op::Gt => ">",
            Op::Ge => "≥",
            Op::Lt => "<",
            Op::Le => "≤",
            Op::IsNull => lang.pick("пусто", "is empty"),
            Op::NotNull => lang.pick("не пусто", "is not empty"),
        }
    }
}

/// One condition as the user entered it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Condition {
    /// Index of a top-level column.
    pub column: usize,
    pub op: Op,
    /// Typed text; ignored for [`Op::IsNull`] / [`Op::NotNull`].
    pub value: String,
}

impl Condition {
    pub fn new(column: usize, op: Op, value: impl Into<String>) -> Self {
        Self {
            column,
            op,
            value: value.into(),
        }
    }
}

/// Why a condition cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConditionError {
    NoSuchColumn,
    /// The operator is not offered for this column type.
    Operator,
    Value(ValueError),
}

impl ConditionError {
    pub fn message(&self, lang: Lang) -> &'static str {
        match self {
            ConditionError::NoSuchColumn => lang.pick("Нет такой колонки", "No such column"),
            ConditionError::Operator => lang.pick(
                "Это условие не подходит для типа колонки",
                "This condition does not fit the column type",
            ),
            ConditionError::Value(e) => e.message(lang),
        }
    }
}

/// Checks one condition against the schema, without building a filter.
/// The UI uses it to validate the value field as the user types.
pub fn check(schema: &SchemaRef, condition: &Condition) -> Result<(), ConditionError> {
    eval::compile(schema, condition).map(|_| ())
}

/// A checked set of conditions, joined with AND.
#[derive(Clone, Debug)]
pub struct Filter {
    conditions: Vec<Condition>,
    compiled: Vec<Compiled>,
}

impl Filter {
    pub fn new(schema: &SchemaRef, conditions: Vec<Condition>) -> Result<Self, ConditionError> {
        let compiled = conditions
            .iter()
            .map(|c| eval::compile(schema, c))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            conditions,
            compiled,
        })
    }

    pub fn conditions(&self) -> &[Condition] {
        &self.conditions
    }

    pub fn is_empty(&self) -> bool {
        self.conditions.is_empty()
    }

    /// Top-level columns the filter reads, sorted, without repeats.
    pub fn columns(&self) -> Vec<usize> {
        let mut columns: Vec<usize> = self.compiled.iter().map(|c| c.column).collect();
        columns.sort_unstable();
        columns.dedup();
        columns
    }

    pub(crate) fn compiled(&self) -> &[Compiled] {
        &self.compiled
    }

    /// Evaluates the filter on a batch holding (at least) the filter's
    /// columns, found by name. Used by the scan and by tests.
    pub fn evaluate(
        &self,
        batch: &arrow::array::RecordBatch,
    ) -> Result<arrow::buffer::BooleanBuffer, ParketerError> {
        eval::evaluate_all(&self.compiled, batch)
    }
}

#[cfg(test)]
mod tests;
