//! The filter row: column ▾ · condition ▾ · value, and texts for applied
//! filters.

use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{SelectEvent, SelectItem, SelectState};
use gpui_kit::*;
use parketer_core::filter::{self, Condition, Op};
use parketer_core::{Lang, TypeCategory};

use crate::i18n::{self, T, t};
use crate::view::ParketerWindow;

type Schema = parketer_core::SchemaRef;

/// One entry of a drop-down.
#[derive(Clone, Debug)]
pub struct Choice {
    pub value: usize,
    pub title: SharedString,
}

impl SelectItem for Choice {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &usize {
        &self.value
    }
}

pub type ChoiceSelect = Entity<SelectState<Vec<Choice>>>;

fn category(schema: &Schema, column: usize) -> TypeCategory {
    TypeCategory::of_field(schema.field(column))
}

fn op_choices(schema: &Schema, column: usize, lang: Lang) -> Vec<Choice> {
    Op::for_category(category(schema, column))
        .iter()
        .map(|op| Choice {
            value: Op::ALL.iter().position(|o| o == op).unwrap_or(0),
            title: op.label(lang).into(),
        })
        .collect()
}

/// Hint shown in an empty value field.
pub fn placeholder(category: TypeCategory) -> &'static str {
    match category {
        TypeCategory::Text => t(T::HintText),
        TypeCategory::Uuid => "123e4567-e89b-12d3-a456-426614174000",
        TypeCategory::Date => t(T::HintDate),
        TypeCategory::Timestamp => t(T::HintDateTime),
        TypeCategory::Time => t(T::HintTime),
        TypeCategory::Boolean => "true / false",
        _ => t(T::HintNumber),
    }
}

/// `колонка оператор «значение»`.
pub fn chip_text(schema: &Schema, c: &Condition, lang: Lang) -> String {
    let name = schema.field(c.column).name();
    let op = c.op.label(lang);
    if !c.op.needs_value() {
        return format!("{name} {op}");
    }
    if category(schema, c.column) == TypeCategory::Boolean {
        // true / false in every language; "да" / "нет" are accepted as input.
        let value = match parketer_core::filter::parse_bool(&c.value) {
            Ok(b) => b.to_string(),
            Err(_) => c.value.clone(),
        };
        return format!("{name} {op} {value}");
    }
    format!("{name} {op} «{}»", c.value)
}

/// State of the filter row while the user builds a condition.
pub struct FilterEditor {
    schema: Schema,
    pub column: ChoiceSelect,
    pub op: ChoiceSelect,
    pub value: Entity<InputState>,
    /// `true` / `false` for boolean columns, the same in every language.
    pub flag: ChoiceSelect,
    /// What is wrong with the value, if anything.
    pub error: Option<&'static str>,
    pub _subscriptions: Vec<Subscription>,
}

impl FilterEditor {
    pub fn new(schema: Schema, window: &mut Window, cx: &mut Context<ParketerWindow>) -> Self {
        let lang = i18n::lang();
        let columns: Vec<Choice> = schema
            .fields()
            .iter()
            .enumerate()
            .map(|(i, f)| Choice {
                value: i,
                title: f.name().clone().into(),
            })
            .collect();
        let column = cx.new(|cx| {
            SelectState::new(columns, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let op = cx.new(|cx| {
            SelectState::new(
                op_choices(&schema, 0, lang),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let flags = vec![
            Choice {
                value: 1,
                title: "true".into(),
            },
            Choice {
                value: 0,
                title: "false".into(),
            },
        ];
        let flag = cx.new(|cx| SelectState::new(flags, Some(IndexPath::new(0)), window, cx));
        let value =
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder(category(&schema, 0))));

        let subscriptions =
            vec![
                cx.subscribe_in(
                    &column,
                    window,
                    |this, _, _: &SelectEvent<Vec<Choice>>, window, cx| {
                        this.filter_column_changed(window, cx);
                    },
                ),
                cx.subscribe_in(
                    &op,
                    window,
                    |this, _, _: &SelectEvent<Vec<Choice>>, _, cx| {
                        this.filter_editor_changed(cx);
                    },
                ),
                cx.subscribe_in(&value, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change => this.filter_editor_changed(cx),
                        InputEvent::PressEnter { .. } => this.apply_filter_editor(window, cx),
                        _ => {}
                    }
                }),
            ];
        Self {
            schema,
            column,
            op,
            value,
            flag,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn selected_column(&self, cx: &App) -> usize {
        self.column.read(cx).selected_value().copied().unwrap_or(0)
    }

    pub fn selected_op(&self, cx: &App) -> Op {
        let i = self.op.read(cx).selected_value().copied().unwrap_or(0);
        Op::ALL.get(i).copied().unwrap_or(Op::Eq)
    }

    /// The value is picked from "да / нет" instead of typed.
    pub fn uses_flag(&self, cx: &App) -> bool {
        category(&self.schema, self.selected_column(cx)) == TypeCategory::Boolean
            && self.selected_op(cx).needs_value()
    }

    pub fn condition(&self, cx: &App) -> Condition {
        let column = self.selected_column(cx);
        let op = self.selected_op(cx);
        let value = if !op.needs_value() {
            String::new()
        } else if self.uses_flag(cx) {
            let yes = self.flag.read(cx).selected_value().copied().unwrap_or(1) == 1;
            (if yes { "true" } else { "false" }).to_string()
        } else {
            self.value.read(cx).value().to_string()
        };
        Condition::new(column, op, value)
    }

    /// Re-checks the value; returns whether the condition can be applied.
    pub fn validate(&mut self, cx: &App) -> bool {
        let c = self.condition(cx);
        let typed_empty = c.op.needs_value() && !self.uses_flag(cx) && c.value.trim().is_empty();
        let text = category(&self.schema, c.column) == TypeCategory::Text;
        self.error = match filter::check(&self.schema, &c) {
            Ok(()) => None,
            // An empty field is not an error yet, just not ready.
            Err(_) if typed_empty => None,
            Err(e) => Some(e.message(i18n::lang())),
        };
        self.error.is_none() && (!typed_empty || (text && c.op != Op::Contains))
    }

    /// After a language switch: the same choices, in the new language.
    pub fn relabel(&mut self, window: &mut Window, cx: &mut App) {
        let column = self.selected_column(cx);
        let op = self.op.read(cx).selected_index(cx);
        let choices = op_choices(&self.schema, column, i18n::lang());
        self.op.update(cx, |state, cx| {
            state.set_items(choices, window, cx);
            state.set_selected_index(op, window, cx);
        });
        let hint = placeholder(category(&self.schema, column));
        self.value
            .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
        self.validate(cx);
    }

    /// After a new column: offer its operators and the matching hint.
    pub fn column_changed(&mut self, window: &mut Window, cx: &mut App) {
        let column = self.selected_column(cx);
        let choices = op_choices(&self.schema, column, i18n::lang());
        self.op.update(cx, |state, cx| {
            state.set_items(choices, window, cx);
            state.set_selected_index(Some(IndexPath::new(0)), window, cx);
        });
        let hint = placeholder(category(&self.schema, column));
        self.value
            .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
        self.validate(cx);
    }
}
