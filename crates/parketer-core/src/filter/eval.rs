//! Compiling conditions to Arrow comparisons, evaluating them on batches and
//! on row-group statistics.

use std::sync::Arc;

use arrow::array::*;
use arrow::buffer::BooleanBuffer;
use arrow::compute::cast;
use arrow::compute::kernels::cmp;
use arrow::datatypes::{DataType, Field, Schema, SchemaRef, TimeUnit, i256};
use arrow::error::ArrowError;
use chrono::{NaiveDateTime, TimeDelta, TimeZone};
use parquet::arrow::arrow_reader::statistics::StatisticsConverter;
use parquet::file::metadata::ParquetMetaData;

use super::value::{self, ValueError};
use super::{Condition, ConditionError, Op};
use crate::ParketerError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// `column <op> scalar`; the scalar is a one-element array of the
/// evaluation type.
#[derive(Clone, Debug)]
struct Atom {
    op: CmpOp,
    scalar: ArrayRef,
    /// A float atom at ±0 (statistics may not tell -0 from 0).
    float_zero: bool,
}

#[derive(Clone, Debug)]
enum Expr {
    /// `true`: every non-NULL row; `false`: no row.
    Const(bool),
    And(Vec<Atom>),
    Or(Vec<Atom>),
    IsNull,
    NotNull,
    /// Case-insensitive substring (Unicode case folding by the regex engine,
    /// which searches for all case variants at once).
    Contains(regex::Regex),
    /// `= NaN` (true) or `≠ NaN` (false).
    NanEq(bool),
}

/// A condition ready to run.
#[derive(Clone, Debug)]
pub(crate) struct Compiled {
    pub column: usize,
    pub name: String,
    /// Columns are cast to this type before comparing (dictionaries are
    /// decoded, half floats widened).
    eval_type: DataType,
    expr: Expr,
    /// Rows holding NaN never match (float comparisons).
    exclude_nan: bool,
    float: bool,
    /// Flat column: row-group statistics describe it.
    has_stats: bool,
}

fn unwrap_dictionary(data_type: &DataType) -> &DataType {
    match data_type {
        DataType::Dictionary(_, value) => value,
        other => other,
    }
}

pub(crate) fn compile(schema: &SchemaRef, c: &Condition) -> Result<Compiled, ConditionError> {
    let field = schema
        .fields()
        .get(c.column)
        .ok_or(ConditionError::NoSuchColumn)?;
    let data_type = unwrap_dictionary(field.data_type());
    // UUIDs are compared as their canonical text (see `Compiled::evaluate`).
    let is_uuid = crate::uuid::is_uuid(field);
    let allowed = if is_uuid {
        Op::for_category(crate::types::TypeCategory::Uuid)
    } else {
        Op::for_type(data_type)
    };
    if !allowed.contains(&c.op) {
        return Err(ConditionError::Operator);
    }
    let eval_type = match data_type {
        _ if is_uuid => DataType::Utf8,
        DataType::Float16 => DataType::Float32,
        other => other.clone(),
    };
    let float = matches!(eval_type, DataType::Float32 | DataType::Float64);
    let mut exclude_nan = false;
    let expr = match c.op {
        Op::IsNull => Expr::IsNull,
        Op::NotNull => Expr::NotNull,
        _ => {
            let value = c.value.as_str();
            let v = |e: ValueError| ConditionError::Value(e);
            match &eval_type {
                _ if is_uuid && c.op != Op::Contains => {
                    let text = crate::uuid::normalize(value).ok_or(v(ValueError::Uuid))?;
                    text_expr(&eval_type, c.op, &text).map_err(v)?
                }
                DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => {
                    text_expr(&eval_type, c.op, value).map_err(v)?
                }
                DataType::Boolean => {
                    let b = value::parse_bool(value).map_err(v)?;
                    Expr::And(vec![atom(CmpOp::Eq, Arc::new(BooleanArray::from(vec![b])))])
                }
                DataType::Float32 | DataType::Float64 => {
                    let (expr, nan) = float_expr(&eval_type, c.op, value).map_err(v)?;
                    exclude_nan = nan;
                    expr
                }
                other => {
                    let (lo, hi) = integer_range(field, other, value).map_err(v)?;
                    range_expr(other, c.op, lo, hi)?
                }
            }
        }
    };
    Ok(Compiled {
        column: c.column,
        name: field.name().clone(),
        // UUID statistics are bytes, not the text being compared.
        has_stats: !data_type.is_nested() && !is_uuid,
        eval_type,
        expr,
        exclude_nan,
        float,
    })
}

fn atom(op: CmpOp, scalar: ArrayRef) -> Atom {
    Atom {
        op,
        scalar,
        float_zero: false,
    }
}

fn text_expr(data_type: &DataType, op: Op, value: &str) -> Result<Expr, ValueError> {
    let scalar: ArrayRef = match data_type {
        DataType::LargeUtf8 => Arc::new(LargeStringArray::from(vec![value])),
        DataType::Utf8View => Arc::new(StringViewArray::from(vec![value])),
        _ => Arc::new(StringArray::from(vec![value])),
    };
    Ok(match op {
        Op::Eq => Expr::And(vec![atom(CmpOp::Eq, scalar)]),
        Op::Ne => Expr::Or(vec![atom(CmpOp::Ne, scalar)]),
        Op::Contains => {
            if value.is_empty() {
                return Err(ValueError::Empty);
            }
            let pattern = format!("(?i){}", regex::escape(value));
            Expr::Contains(
                regex::RegexBuilder::new(&pattern)
                    .size_limit(64 << 20)
                    .build()
                    .map_err(|_| ValueError::Empty)?,
            )
        }
        _ => unreachable!("checked by Op::for_type"),
    })
}

fn float_scalar(data_type: &DataType, v: f64) -> ArrayRef {
    match data_type {
        DataType::Float32 => Arc::new(Float32Array::from(vec![v as f32])),
        _ => Arc::new(Float64Array::from(vec![v])),
    }
}

/// Floats compare as the closed range `[lo, hi]` (`[-0, +0]` for zero),
/// since Arrow orders -0 before +0 and NaN after everything.
fn float_expr(data_type: &DataType, op: Op, value: &str) -> Result<(Expr, bool), ValueError> {
    let v = value::parse_float(value)?;
    if v.is_nan() {
        return match op {
            Op::Eq => Ok((Expr::NanEq(true), false)),
            Op::Ne => Ok((Expr::NanEq(false), false)),
            _ => Err(ValueError::NanOrder),
        };
    }
    let zero = v == 0.0;
    let (lo, hi) = if zero { (-0.0, 0.0) } else { (v, v) };
    let a = |op, x| Atom {
        op,
        scalar: float_scalar(data_type, x),
        float_zero: zero,
    };
    Ok(match op {
        Op::Eq => (Expr::And(vec![a(CmpOp::Ge, lo), a(CmpOp::Le, hi)]), true),
        // NaN sorts outside every range, so it passes "≠" by itself.
        Op::Ne => (Expr::Or(vec![a(CmpOp::Lt, lo), a(CmpOp::Gt, hi)]), false),
        Op::Gt => (Expr::And(vec![a(CmpOp::Gt, hi)]), true),
        Op::Ge => (Expr::And(vec![a(CmpOp::Ge, lo)]), true),
        Op::Lt => (Expr::And(vec![a(CmpOp::Lt, lo)]), true),
        Op::Le => (Expr::And(vec![a(CmpOp::Le, hi)]), true),
        _ => unreachable!("checked by Op::for_type"),
    })
}

const NANOS_PER_DAY: i128 = 86_400 * 1_000_000_000;

fn unit_nanos(unit: &TimeUnit) -> i128 {
    match unit {
        TimeUnit::Second => 1_000_000_000,
        TimeUnit::Millisecond => 1_000_000,
        TimeUnit::Microsecond => 1_000,
        TimeUnit::Nanosecond => 1,
    }
}

fn ceil_div(a: i128, d: i128) -> i128 {
    -((-a).div_euclid(d))
}

fn naive_nanos(t: NaiveDateTime) -> i128 {
    let utc = t.and_utc();
    utc.timestamp() as i128 * 1_000_000_000 + utc.timestamp_subsec_nanos() as i128
}

/// Nanoseconds since the epoch of a wall-clock time in `tz`. Ambiguous times
/// take the earlier moment; times skipped by a clock change move forward.
fn instant(t: NaiveDateTime, tz: Option<&arrow::array::timezone::Tz>) -> i128 {
    let Some(tz) = tz else {
        return naive_nanos(t);
    };
    let local = tz.from_local_datetime(&t).earliest().or_else(|| {
        tz.from_local_datetime(&(t + TimeDelta::hours(1)))
            .earliest()
    });
    match local {
        Some(dt) => naive_nanos(dt.naive_utc()),
        None => naive_nanos(t),
    }
}

/// The half-open range `[lo, hi)` of stored integers the value stands for.
fn integer_range(
    field: &Field,
    data_type: &DataType,
    text: &str,
) -> Result<(i256, i256), ValueError> {
    use DataType::*;
    let nanos_range = |lo: i128, hi: i128, unit: i128| {
        (
            i256::from_i128(ceil_div(lo, unit)),
            i256::from_i128(ceil_div(hi, unit)),
        )
    };
    match data_type {
        Int8 | Int16 | Int32 | Int64 | UInt8 | UInt16 | UInt32 | UInt64 => {
            let e = value::parse_exact(text).map_err(|e| match e {
                ValueError::Number => ValueError::Integer,
                e => e,
            })?;
            Ok(value::exact_range(e, 0))
        }
        Decimal32(_, s) | Decimal64(_, s) | Decimal128(_, s) | Decimal256(_, s) => {
            let e = value::parse_exact(text)?;
            Ok(value::exact_range(e, (*s).max(0) as u32))
        }
        Timestamp(unit, tz) => {
            let m = value::parse_moment(text)?;
            let tz = tz
                .as_deref()
                .and_then(|z| z.parse::<arrow::array::timezone::Tz>().ok());
            let (lo, hi) = (instant(m.start, tz.as_ref()), instant(m.end(), tz.as_ref()));
            Ok(nanos_range(lo, hi, unit_nanos(unit)))
        }
        Date32 | Date64 => {
            let m = value::parse_moment(text).map_err(|e| match e {
                ValueError::DateTime => ValueError::Date,
                e => e,
            })?;
            let unit = if matches!(data_type, Date32) {
                NANOS_PER_DAY
            } else {
                1_000_000
            };
            Ok(nanos_range(
                naive_nanos(m.start),
                naive_nanos(m.end()),
                unit,
            ))
        }
        Time32(unit) | Time64(unit) => {
            let (t, step) = value::parse_time(text).ok_or(if text.trim().is_empty() {
                ValueError::Empty
            } else {
                ValueError::Time
            })?;
            let midnight = t.signed_duration_since(chrono::NaiveTime::MIN);
            let lo = midnight.num_nanoseconds().unwrap_or(0) as i128;
            let hi = lo + step.num_nanoseconds().unwrap_or(0) as i128;
            Ok(nanos_range(lo, hi, unit_nanos(unit)))
        }
        _ => {
            let _ = field;
            Err(ValueError::Number)
        }
    }
}

/// Smallest and largest stored value of an integer-like type.
fn domain(data_type: &DataType) -> (i256, i256) {
    use DataType::*;
    let r = |lo: i128, hi: i128| (i256::from_i128(lo), i256::from_i128(hi));
    match data_type {
        Int8 => r(i8::MIN as i128, i8::MAX as i128),
        Int16 => r(i16::MIN as i128, i16::MAX as i128),
        Int32 | Decimal32(..) | Date32 | Time32(_) => r(i32::MIN as i128, i32::MAX as i128),
        Int64 | Decimal64(..) | Date64 | Time64(_) | Timestamp(..) => {
            r(i64::MIN as i128, i64::MAX as i128)
        }
        UInt8 => r(0, u8::MAX as i128),
        UInt16 => r(0, u16::MAX as i128),
        UInt32 => r(0, u32::MAX as i128),
        UInt64 => r(0, u64::MAX as i128),
        Decimal128(..) => r(i128::MIN, i128::MAX),
        _ => (i256::MIN, i256::MAX),
    }
}

/// One-element array of `data_type` holding `v` (inside [`domain`]).
fn integer_scalar(data_type: &DataType, v: i256) -> Result<ArrayRef, ConditionError> {
    use DataType::*;
    let n = v.to_i128().unwrap_or_default();
    let typed = |a: ArrayRef| cast(&a, data_type).map_err(|_| ConditionError::Operator);
    Ok(match data_type {
        Int8 => Arc::new(Int8Array::from(vec![n as i8])),
        Int16 => Arc::new(Int16Array::from(vec![n as i16])),
        Int32 => Arc::new(Int32Array::from(vec![n as i32])),
        Int64 => Arc::new(Int64Array::from(vec![n as i64])),
        UInt8 => Arc::new(UInt8Array::from(vec![n as u8])),
        UInt16 => Arc::new(UInt16Array::from(vec![n as u16])),
        UInt32 => Arc::new(UInt32Array::from(vec![n as u32])),
        UInt64 => Arc::new(UInt64Array::from(vec![n as u64])),
        Decimal32(p, s) => Arc::new(
            Decimal32Array::from(vec![n as i32])
                .with_precision_and_scale(*p, *s)
                .map_err(|_| ConditionError::Operator)?,
        ),
        Decimal64(p, s) => Arc::new(
            Decimal64Array::from(vec![n as i64])
                .with_precision_and_scale(*p, *s)
                .map_err(|_| ConditionError::Operator)?,
        ),
        Decimal128(p, s) => Arc::new(
            Decimal128Array::from(vec![n])
                .with_precision_and_scale(*p, *s)
                .map_err(|_| ConditionError::Operator)?,
        ),
        Decimal256(p, s) => Arc::new(
            Decimal256Array::from(vec![v])
                .with_precision_and_scale(*p, *s)
                .map_err(|_| ConditionError::Operator)?,
        ),
        Date32 | Time32(_) => typed(Arc::new(Int32Array::from(vec![n as i32])))?,
        Date64 | Time64(_) | Timestamp(..) => typed(Arc::new(Int64Array::from(vec![n as i64])))?,
        _ => return Err(ConditionError::Operator),
    })
}

/// An atom on an integer-like column, or what it always evaluates to.
enum Part {
    Always(bool),
    Atom(Atom),
}

fn integer_atom(data_type: &DataType, op: CmpOp, b: i256) -> Result<Part, ConditionError> {
    let (min, max) = domain(data_type);
    let always = match op {
        CmpOp::Ge if b <= min => Some(true),
        CmpOp::Ge if b > max => Some(false),
        CmpOp::Lt if b <= min => Some(false),
        CmpOp::Lt if b > max => Some(true),
        CmpOp::Eq if b < min || b > max => Some(false),
        CmpOp::Ne if b < min || b > max => Some(true),
        _ => None,
    };
    Ok(match always {
        Some(x) => Part::Always(x),
        None => Part::Atom(atom(op, integer_scalar(data_type, b)?)),
    })
}

/// Turns `[lo, hi)` and the operator into comparisons:
/// `=` is `lo <= x < hi`, `≠` its complement, `>` is `x >= hi`, `≥` is
/// `x >= lo`, `<` is `x < lo`, `≤` is `x < hi`.
fn range_expr(data_type: &DataType, op: Op, lo: i256, hi: i256) -> Result<Expr, ConditionError> {
    let single = lo.checked_add(i256::ONE) == Some(hi);
    let (all, parts) = match op {
        Op::Eq if lo >= hi => return Ok(Expr::Const(false)),
        Op::Ne if lo >= hi => return Ok(Expr::Const(true)),
        Op::Eq if single => (true, vec![(CmpOp::Eq, lo)]),
        Op::Eq => (true, vec![(CmpOp::Ge, lo), (CmpOp::Lt, hi)]),
        Op::Ne if single => (false, vec![(CmpOp::Ne, lo)]),
        Op::Ne => (false, vec![(CmpOp::Lt, lo), (CmpOp::Ge, hi)]),
        Op::Gt => (true, vec![(CmpOp::Ge, hi)]),
        Op::Ge => (true, vec![(CmpOp::Ge, lo)]),
        Op::Lt => (true, vec![(CmpOp::Lt, lo)]),
        Op::Le => (true, vec![(CmpOp::Lt, hi)]),
        _ => return Err(ConditionError::Operator),
    };
    let mut atoms = Vec::new();
    for (op, b) in parts {
        match integer_atom(data_type, op, b)? {
            // AND: a false part decides; OR: a true part decides.
            Part::Always(x) if x != all => return Ok(Expr::Const(x)),
            Part::Always(_) => {}
            Part::Atom(a) => atoms.push(a),
        }
    }
    Ok(match (atoms.is_empty(), all) {
        (true, x) => Expr::Const(x),
        (false, true) => Expr::And(atoms),
        (false, false) => Expr::Or(atoms),
    })
}

// ----- evaluation --------------------------------------------------------------

/// Values of a boolean result, NULL counting as false.
fn bits(result: &BooleanArray) -> BooleanBuffer {
    match result.nulls() {
        Some(nulls) => result.values() & nulls.inner(),
        None => result.values().clone(),
    }
}

fn compare(op: CmpOp, left: &dyn Datum, right: &dyn Datum) -> Result<BooleanArray, ArrowError> {
    match op {
        CmpOp::Eq => cmp::eq(left, right),
        CmpOp::Ne => cmp::neq(left, right),
        CmpOp::Lt => cmp::lt(left, right),
        CmpOp::Le => cmp::lt_eq(left, right),
        CmpOp::Gt => cmp::gt(left, right),
        CmpOp::Ge => cmp::gt_eq(left, right),
    }
}

fn valid_bits(array: &dyn Array) -> BooleanBuffer {
    match array.logical_nulls() {
        Some(nulls) => nulls.inner().clone(),
        None => BooleanBuffer::new_set(array.len()),
    }
}

fn nan_bits(array: &dyn Array) -> BooleanBuffer {
    if let Some(a) = array.as_primitive_opt::<arrow::datatypes::Float64Type>() {
        let v = a.values();
        BooleanBuffer::collect_bool(v.len(), |i| v[i].is_nan())
    } else if let Some(a) = array.as_primitive_opt::<arrow::datatypes::Float32Type>() {
        let v = a.values();
        BooleanBuffer::collect_bool(v.len(), |i| v[i].is_nan())
    } else {
        BooleanBuffer::new_unset(array.len())
    }
}

fn contains_in<'a>(
    len: usize,
    valid: &BooleanBuffer,
    value: impl Fn(usize) -> &'a str,
    re: &regex::Regex,
) -> BooleanBuffer {
    BooleanBuffer::collect_bool(len, |i| valid.value(i) && re.is_match(value(i)))
}

fn contains_bits(array: &dyn Array, re: &regex::Regex) -> BooleanBuffer {
    let valid = valid_bits(array);
    let len = array.len();
    if let Some(a) = array.as_string_opt::<i32>() {
        contains_in(len, &valid, |i| a.value(i), re)
    } else if let Some(a) = array.as_string_opt::<i64>() {
        contains_in(len, &valid, |i| a.value(i), re)
    } else if let Some(a) = array.as_string_view_opt() {
        contains_in(len, &valid, |i| a.value(i), re)
    } else {
        BooleanBuffer::new_unset(len)
    }
}

impl Compiled {
    /// Rows of `column` that pass the condition.
    pub fn evaluate(&self, column: &ArrayRef) -> Result<BooleanBuffer, ArrowError> {
        let column = if column.data_type() == &self.eval_type {
            column.clone()
        } else if matches!(column.data_type(), DataType::FixedSizeBinary(16))
            && self.eval_type == DataType::Utf8
        {
            Arc::new(crate::uuid::to_text_array(column.as_ref()))
        } else {
            cast(column, &self.eval_type)?
        };
        let col = column.as_ref();
        let len = col.len();
        let mut out = match &self.expr {
            Expr::Const(true) | Expr::NotNull => valid_bits(col),
            Expr::Const(false) => BooleanBuffer::new_unset(len),
            Expr::IsNull => !&valid_bits(col),
            Expr::And(atoms) | Expr::Or(atoms) => {
                let and = matches!(self.expr, Expr::And(_));
                let mut acc: Option<BooleanBuffer> = None;
                for a in atoms {
                    let b = bits(&compare(a.op, &col, &Scalar::new(a.scalar.clone()))?);
                    acc = Some(match acc {
                        None => b,
                        Some(x) if and => &x & &b,
                        Some(x) => &x | &b,
                    });
                }
                acc.unwrap_or_else(|| BooleanBuffer::new_set(len))
            }
            Expr::Contains(re) => contains_bits(col, re),
            Expr::NanEq(eq) => {
                let nan = nan_bits(col);
                let valid = valid_bits(col);
                if *eq { &nan & &valid } else { &valid & &!&nan }
            }
        };
        if self.exclude_nan {
            out = &out & &!&nan_bits(col);
        }
        Ok(out)
    }

    /// For each row group: can any row pass? `true` when unsure.
    fn may_match(&self, meta: &ParquetMetaData, schema: &Schema) -> Option<Vec<bool>> {
        if !self.has_stats {
            return None;
        }
        let converter =
            StatisticsConverter::try_new(&self.name, schema, meta.file_metadata().schema_descr())
                .ok()?;
        let groups = meta.row_groups();
        let n = groups.len();
        let nulls = converter.row_group_null_counts(groups).ok()?;
        let rows = converter.row_group_row_counts(groups).ok().flatten();
        let known = |a: &UInt64Array, g: usize| a.is_valid(g).then(|| a.value(g));
        let all_null: Vec<bool> = (0..n)
            .map(|g| {
                let r = rows.as_ref().and_then(|r| known(r, g));
                matches!((known(&nulls, g), r), (Some(x), Some(y)) if x == y)
            })
            .collect();

        let atoms = match &self.expr {
            Expr::Const(false) => return Some(vec![false; n]),
            Expr::IsNull => return Some((0..n).map(|g| known(&nulls, g) != Some(0)).collect()),
            Expr::And(atoms) | Expr::Or(atoms) => atoms,
            _ => return Some(all_null.iter().map(|x| !x).collect()),
        };
        let and = matches!(self.expr, Expr::And(_));
        // Floats: statistics leave out NaN, which "≠" matches.
        let by_stats = !(self.float && (!and || atoms.iter().any(|a| a.float_zero)));
        let ranges = if by_stats {
            self.atoms_may_match(&converter, meta, atoms, and)
        } else {
            None
        };
        Some(
            (0..n)
                .map(|g| !all_null[g] && ranges.as_ref().is_none_or(|r| r.value(g)))
                .collect(),
        )
    }

    fn atoms_may_match(
        &self,
        converter: &StatisticsConverter<'_>,
        meta: &ParquetMetaData,
        atoms: &[Atom],
        and: bool,
    ) -> Option<BooleanBuffer> {
        let groups = meta.row_groups();
        let fit = |a: ArrayRef| -> Option<ArrayRef> {
            if a.data_type() == &self.eval_type {
                Some(a)
            } else {
                cast(&a, &self.eval_type).ok()
            }
        };
        let mins = fit(converter.row_group_mins(groups).ok()?)?;
        let maxs = fit(converter.row_group_maxes(groups).ok()?)?;
        // NULL (statistics missing) counts as "maybe".
        let maybe = |r: BooleanArray| -> BooleanBuffer {
            match r.nulls() {
                Some(nulls) => r.values() | &!nulls.inner(),
                None => r.values().clone(),
            }
        };
        let mut acc: Option<BooleanBuffer> = None;
        for a in atoms {
            let s = Scalar::new(a.scalar.clone());
            let r = match a.op {
                CmpOp::Lt | CmpOp::Le => maybe(compare(a.op, &mins, &s).ok()?),
                CmpOp::Gt | CmpOp::Ge => maybe(compare(a.op, &maxs, &s).ok()?),
                CmpOp::Eq => {
                    &maybe(cmp::lt_eq(&mins, &s).ok()?) & &maybe(cmp::gt_eq(&maxs, &s).ok()?)
                }
                // Only a group whose every value equals the scalar is out.
                CmpOp::Ne => &maybe(cmp::neq(&mins, &s).ok()?) | &maybe(cmp::neq(&maxs, &s).ok()?),
            };
            acc = Some(match acc {
                None => r,
                Some(x) if and => &x & &r,
                Some(x) => &x | &r,
            });
        }
        acc
    }
}

/// Rows of `batch` passing every condition.
pub(crate) fn evaluate_all(
    compiled: &[Compiled],
    batch: &RecordBatch,
) -> Result<BooleanBuffer, ParketerError> {
    let mut acc = BooleanBuffer::new_set(batch.num_rows());
    for c in compiled {
        let column = batch.column_by_name(&c.name).ok_or_else(|| {
            ParketerError::new(crate::ErrorKind::Io, format!("column {} not read", c.name))
        })?;
        let b = c.evaluate(column).map_err(ParketerError::from_arrow)?;
        acc = &acc & &b;
    }
    Ok(acc)
}

/// For each row group: can it hold a matching row? Uses min/max and NULL
/// counts from the footer; `true` whenever statistics are missing.
pub(crate) fn row_groups_may_match(
    compiled: &[Compiled],
    meta: &ParquetMetaData,
    schema: &Schema,
) -> Vec<bool> {
    let mut may = vec![true; meta.num_row_groups()];
    for c in compiled {
        if let Some(m) = c.may_match(meta, schema) {
            for (x, y) in may.iter_mut().zip(m) {
                *x &= y;
            }
        }
    }
    may
}
