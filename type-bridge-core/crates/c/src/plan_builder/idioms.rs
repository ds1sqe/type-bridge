//! Typed C carriers borrow a step value or hold a literal. Arithmetic and
//! comparisons use the builder of a step operand. A literal alone acquires
//! an ID when a statement consumes it through *_step_value.
use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind};
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::query_steps::{Condition, Value};

const LITERAL: u32 = 1;
const POISON: u32 = 4;
/// A step value (carrier) or a step condition (`tb_cond_t`) named by its id.
const STEP: u32 = 6;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct ValueBase {
    pub(super) builder: *mut c_void,
    pub(super) kind: u32,
    pub(super) id: u32,
    pub(super) owner: u32,
    pub(super) field: u32,
}
impl ValueBase {
    const LITERAL: Self = Self {
        builder: ptr::null_mut(),
        kind: LITERAL,
        id: 0,
        owner: 0,
        field: 0,
    };
    fn poison(constructor: u32) -> Self {
        Self {
            kind: POISON,
            id: constructor,
            ..Self::LITERAL
        }
    }
}

macro_rules! constructor_messages {
    ($($name:literal),* $(,)?) => { &[$(concat!($name, ": no operand carried a builder")),*] };
}
const CONSTRUCTOR_MESSAGES: &[&str] = constructor_messages![
    "typed value",
    "tb_integer_64_add",
    "tb_integer_64_sub",
    "tb_integer_64_mul",
    "tb_integer_64_div",
    "tb_double_64_add",
    "tb_double_64_sub",
    "tb_double_64_mul",
    "tb_double_64_div",
    "typed field",
    "tb_integer_64_eq",
    "tb_integer_64_ne",
    "tb_integer_64_lt",
    "tb_integer_64_le",
    "tb_integer_64_gt",
    "tb_integer_64_ge",
    "tb_double_64_eq",
    "tb_double_64_ne",
    "tb_double_64_lt",
    "tb_double_64_le",
    "tb_double_64_gt",
    "tb_double_64_ge",
    "tb_bool_eq",
    "tb_bool_ne",
    "tb_bool_lt",
    "tb_bool_le",
    "tb_bool_gt",
    "tb_bool_ge",
    "tb_string_eq",
    "tb_string_ne",
    "tb_string_lt",
    "tb_string_le",
    "tb_string_gt",
    "tb_string_ge",
    "tb_date_eq",
    "tb_date_ne",
    "tb_date_lt",
    "tb_date_le",
    "tb_date_gt",
    "tb_date_ge",
    "tb_datetime_eq",
    "tb_datetime_ne",
    "tb_datetime_lt",
    "tb_datetime_le",
    "tb_datetime_gt",
    "tb_datetime_ge",
    "tb_datetime_tz_eq",
    "tb_datetime_tz_ne",
    "tb_datetime_tz_lt",
    "tb_datetime_tz_le",
    "tb_datetime_tz_gt",
    "tb_datetime_tz_ge",
    "tb_decimal_eq",
    "tb_decimal_ne",
    "tb_decimal_lt",
    "tb_decimal_le",
    "tb_decimal_gt",
    "tb_decimal_ge",
    "tb_duration_eq",
    "tb_duration_ne",
    "tb_duration_lt",
    "tb_duration_le",
    "tb_duration_gt",
    "tb_duration_ge",
    "tb_string_contains",
    "tb_string_starts_with",
    "tb_string_ends_with",
    "tb_string_like",
    "tb_vector_eq",
    "tb_vector_ne",
    "typed function",
];
/// The constructor id of a `*_step_function` carrier.
const FUNCTION_CONSTRUCTOR: u32 = 70;
fn constructor_error(id: u32) -> SdkExecutionDiagnostic {
    invalid(
        ErrorCode::C_PLAN_CONSTRUCTOR_MISSING_BUILDER,
        CONSTRUCTOR_MESSAGES
            .get(id as usize)
            .copied()
            .unwrap_or("typed constructor: no operand carried a builder"),
    )
}

#[derive(Clone)]
enum LiteralInput {
    Long(i64),
    Double(f64),
    Boolean(u8),
    Text {
        view: TypeBridgeByteView,
        parse: fn(&str, type_bridge_contract::limits::CodecLimits) -> Option<CanonicalValue>,
    },
    Vector(crate::abi::TypeBridgeFloatView),
}
impl LiteralInput {
    fn parse(
        self,
        limits: type_bridge_contract::limits::CodecLimits,
    ) -> Result<CanonicalValue, SdkExecutionDiagnostic> {
        match self {
            Self::Long(value) => Ok(CanonicalValue::Long(value)),
            Self::Double(value) => CanonicalDouble::new(value)
                .map(CanonicalValue::Double)
                .map_err(|_| wrong_scalar_domain()),
            Self::Boolean(0) => Ok(CanonicalValue::Boolean(false)),
            Self::Boolean(1) => Ok(CanonicalValue::Boolean(true)),
            Self::Boolean(_) => Err(wrong_scalar_domain()),
            Self::Text { view, parse } => {
                if view.length > limits.max_string_bytes.min(limits.max_bytes)
                    || (view.data.is_null() && view.length != 0)
                {
                    return Err(value_invalid());
                }
                let bytes = if view.length == 0 {
                    &[][..]
                } else {
                    // SAFETY: literal views remain readable until their consuming statement or constructor finishes.
                    unsafe { std::slice::from_raw_parts(view.data, view.length) }
                };
                std::str::from_utf8(bytes)
                    .ok()
                    .and_then(|text| parse(text, limits))
                    .ok_or_else(value_invalid)
            }
            // SAFETY: literal views remain readable until their consuming statement or constructor finishes.
            Self::Vector(view) => unsafe { view.snapshot() }
                .map(CanonicalValue::Vector)
                .map_err(|error| SdkExecutionDiagnostic::from_code(error.code())),
        }
    }
}

#[derive(Clone)]
struct OperandValue {
    base: ValueBase,
    literal: LiteralInput,
}
impl TypeBridgePlanBuilder {
    /// A step carrier or literal yields a value. Poison reports its constructor.
    fn step_operand(&mut self, operand: &OperandValue) -> Option<Value> {
        match operand.base.kind {
            STEP => self.step_value(operand.base.id),
            LITERAL => match operand.literal.clone().parse(self.core.limits().codec) {
                Ok(value) => Some(Value::literal(value)),
                Err(error) => {
                    self.fail(error);
                    None
                }
            },
            POISON => {
                self.fail(constructor_error(operand.base.id));
                None
            }
            _ => {
                self.fail(operand_invalid());
                None
            }
        }
    }

    /// The step condition a typed condition of this builder names. A
    /// poisoned one reports its constructor; a foreign one is
    /// unknown here.
    pub(super) fn lower_condition(
        &mut self,
        pointer: *mut TypeBridgePlanBuilder,
        condition: TypeBridgePlanCondition,
    ) -> Option<Condition> {
        if condition.kind == POISON {
            self.fail(constructor_error(condition.id));
            None
        } else if condition.kind != STEP || condition.builder != pointer.cast() {
            self.fail(id_unknown());
            None
        } else {
            self.step_condition(condition.id)
        }
    }

    /// Name a carrier of this builder as a step value id.
    fn lower_step_value(
        &mut self,
        pointer: *mut TypeBridgePlanBuilder,
        value: OperandValue,
    ) -> u32 {
        let value = if !value.base.builder.is_null() && value.base.builder != pointer.cast() {
            self.fail(id_unknown());
            None
        } else if value.base.kind == STEP {
            // Keep the id: the identity of a value is its step value.
            return match self.step_value(value.base.id) {
                Some(_) => value.base.id,
                None => self.push_value(None),
            };
        } else {
            let first = self.error.is_none();
            let value = self.step_operand(&value);
            if value.is_none() && self.literal_refused(first) {
                return self.push_refused_value();
            }
            value
        };
        self.push_value(value)
    }

    /// Whether this call recorded the first error, a refused scalar literal.
    fn literal_refused(&self, first: bool) -> bool {
        first
            && self.error.as_ref().is_some_and(|error| {
                matches!(
                    error.code(),
                    ErrorCode::WRONG_SCALAR_DOMAIN | ErrorCode::INVALID_CANONICAL_SCALAR
                )
            })
    }
}

fn arithmetic(left: OperandValue, right: OperandValue, op: ArithOp, constructor: u32) -> ValueBase {
    let source = if !left.base.builder.is_null() {
        left.base
    } else {
        right.base
    };
    if source.builder.is_null() {
        return ValueBase::poison(constructor);
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null builder-bearing values borrow their live, exclusively used builder.
        let builder = unsafe { &mut *source.builder.cast::<TypeBridgePlanBuilder>() };
        if (!left.base.builder.is_null() && left.base.builder != source.builder)
            || (!right.base.builder.is_null() && right.base.builder != source.builder)
        {
            builder.fail(invalid(
                ErrorCode::PLAN_CONTEXT_MISSING,
                "the operands belong to different builders",
            ));
            return ValueBase::poison(constructor);
        }
        let value = match (builder.step_operand(&left), builder.step_operand(&right)) {
            (Some(lhs), Some(rhs)) => Value::arith(op, lhs, rhs),
            _ => return ValueBase::poison(constructor),
        };
        ValueBase {
            kind: STEP,
            id: builder.push_value(Some(value)),
            ..source
        }
    }))
    .unwrap_or_else(|_| ValueBase::poison(constructor))
}

macro_rules! scalar {
    ($ty:ident, $host:ty, $literal:ident, $variant:ident) => {
        #[doc = concat!("A typed ", stringify!($host), " plan value borrowed from its builder, or one caller literal.")]
        #[repr(C)]
        #[derive(Clone, Copy)]
        pub struct $ty { base: ValueBase, literal: $host }
        impl $ty {
            fn operand(self) -> OperandValue { OperandValue { base: self.base, literal: LiteralInput::$variant(self.literal) } }
        }
        #[doc = concat!("Construct one ", stringify!($host), " literal; validation occurs when applied to a builder.")]
        #[unsafe(no_mangle)]
        pub extern "C" fn $literal(value: $host) -> $ty { $ty { base: ValueBase::LITERAL, literal: value } }
    };
}
scalar!(
    TypeBridgePlanInteger64,
    i64,
    type_bridge_plan_integer_64_literal,
    Long
);
scalar!(
    TypeBridgePlanDouble64,
    f64,
    type_bridge_plan_double_64_literal,
    Double
);

macro_rules! arithmetic {
    ($ty:ident, $output:ident, $function:ident, $op:ident, $constructor:expr) => {
        /// Record arithmetic using the builder carried by either operand; two literals yield a poison value.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(left: $ty, right: $ty) -> $output {
            $output {
                base: arithmetic(left.operand(), right.operand(), ArithOp::$op, $constructor),
                literal: 0 as _,
            }
        }
    };
}
arithmetic!(
    TypeBridgePlanInteger64,
    TypeBridgePlanInteger64,
    type_bridge_plan_integer_64_add,
    Add,
    1
);
arithmetic!(
    TypeBridgePlanInteger64,
    TypeBridgePlanInteger64,
    type_bridge_plan_integer_64_sub,
    Sub,
    2
);
arithmetic!(
    TypeBridgePlanInteger64,
    TypeBridgePlanInteger64,
    type_bridge_plan_integer_64_mul,
    Mul,
    3
);
arithmetic!(
    TypeBridgePlanInteger64,
    TypeBridgePlanDouble64,
    type_bridge_plan_integer_64_div,
    Div,
    4
);
arithmetic!(
    TypeBridgePlanDouble64,
    TypeBridgePlanDouble64,
    type_bridge_plan_double_64_add,
    Add,
    5
);
arithmetic!(
    TypeBridgePlanDouble64,
    TypeBridgePlanDouble64,
    type_bridge_plan_double_64_sub,
    Sub,
    6
);
arithmetic!(
    TypeBridgePlanDouble64,
    TypeBridgePlanDouble64,
    type_bridge_plan_double_64_mul,
    Mul,
    7
);
arithmetic!(
    TypeBridgePlanDouble64,
    TypeBridgePlanDouble64,
    type_bridge_plan_double_64_div,
    Div,
    8
);

/// A condition borrowed from its builder; a zero value has no condition.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TypeBridgePlanCondition {
    builder: *mut c_void,
    kind: u32,
    id: u32,
}
impl TypeBridgePlanCondition {
    /// A step condition of `builder`.
    pub(super) fn step(builder: *mut TypeBridgePlanBuilder, id: u32) -> Self {
        Self {
            builder: builder.cast(),
            kind: STEP,
            id,
        }
    }
    /// A condition that failed before any builder held it.
    pub(super) fn poisoned() -> Self {
        Self::poison(0)
    }
    fn poison(id: u32) -> Self {
        Self {
            builder: ptr::null_mut(),
            kind: POISON,
            id,
        }
    }
}
fn comparison(
    left: OperandValue,
    right: OperandValue,
    comparator: ValueComparator,
    constructor: u32,
) -> TypeBridgePlanCondition {
    let source = if !left.base.builder.is_null() {
        left.base
    } else {
        right.base
    };
    if source.builder.is_null() {
        return TypeBridgePlanCondition::poison(constructor);
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: operand values borrow the live, exclusively used builder.
        let builder = unsafe { &mut *source.builder.cast::<TypeBridgePlanBuilder>() };
        if (!left.base.builder.is_null() && left.base.builder != source.builder)
            || (!right.base.builder.is_null() && right.base.builder != source.builder)
        {
            builder.fail(invalid(
                ErrorCode::PLAN_CONTEXT_MISSING,
                "the operands belong to different builders",
            ));
            return TypeBridgePlanCondition::poison(constructor);
        }
        let first = builder.error.is_none();
        let condition = match (builder.step_operand(&left), builder.step_operand(&right)) {
            (Some(lhs), Some(rhs)) => lhs.compare(comparator, &rhs),
            _ => {
                // A literal refused against a field read names the field.
                let read = [(&left, &right), (&right, &left)]
                    .into_iter()
                    .find(|(read, literal)| read.base.kind == STEP && literal.base.kind == LITERAL)
                    .and_then(|(read, _)| builder.read_field(read.base.id));
                if let Some(field) = read
                    && builder.literal_refused(first)
                {
                    builder.name_field(&field);
                }
                return TypeBridgePlanCondition::poison(constructor);
            }
        };
        TypeBridgePlanCondition {
            builder: source.builder,
            kind: STEP,
            id: builder.push_condition(Some(condition)),
        }
    }))
    .unwrap_or_else(|_| TypeBridgePlanCondition::poison(constructor))
}
macro_rules! comparisons {
    ($ty:ident; $($function:ident => $op:ident, $constructor:expr);* $(;)?) => {$(
        /// Record a comparison using a builder-bearing operand; literal-only comparisons yield poison.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(left: $ty, right: $ty) -> TypeBridgePlanCondition {
            comparison(left.operand(), right.operand(), ValueComparator::$op, $constructor)
        }
    )*};
}
comparisons!(TypeBridgePlanInteger64;
    type_bridge_plan_integer_64_eq => Equal, 10; type_bridge_plan_integer_64_ne => NotEqual, 11;
    type_bridge_plan_integer_64_lt => Less, 12; type_bridge_plan_integer_64_le => LessOrEqual, 13;
    type_bridge_plan_integer_64_gt => Greater, 14; type_bridge_plan_integer_64_ge => GreaterOrEqual, 15);
comparisons!(TypeBridgePlanDouble64;
    type_bridge_plan_double_64_eq => Equal, 16; type_bridge_plan_double_64_ne => NotEqual, 17;
    type_bridge_plan_double_64_lt => Less, 18; type_bridge_plan_double_64_le => LessOrEqual, 19;
    type_bridge_plan_double_64_gt => Greater, 20; type_bridge_plan_double_64_ge => GreaterOrEqual, 21);

/// The value of a step thing's registered field as a step carrier.
fn step_field(builder: *mut TypeBridgePlanBuilder, thing: u32, field: u32) -> ValueBase {
    if builder.is_null() {
        return ValueBase::poison(9);
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller lends its live, exclusively used builder.
        let recorder = unsafe { &mut *builder };
        let id = match (recorder.step_thing(thing), recorder.field_id(field)) {
            (Some(thing), Some(field)) => {
                recorder.push_field_read(thing.field(field.attribute().clone()), field)
            }
            _ => return ValueBase::poison(9),
        };
        ValueBase {
            builder: builder.cast(),
            kind: STEP,
            id,
            owner: 0,
            field: 0,
        }
    }))
    .unwrap_or_else(|_| ValueBase::poison(9))
}

/// A scalar schema function's result over step values, as a step carrier.
/// The function is named by its generated token, checked against the
/// plan's package; each argument is a step value id.
///
/// # Safety
/// `builder` is null or live and exclusively borrowed; a non-null `function`
/// names one readable token; `arguments` names `count` readable ids.
unsafe fn step_function(
    builder: *mut TypeBridgePlanBuilder,
    function: *const crate::projected_token::TypeBridgeProjectedTokenV1,
    arguments: *const u32,
    count: usize,
) -> ValueBase {
    let poison = ValueBase::poison(FUNCTION_CONSTRUCTOR);
    let Ok(listed) = array_range(arguments, count) else {
        return poison;
    };
    // A null token is read by the token check, which names it.
    let token = (
        function.cast(),
        if function.is_null() {
            0
        } else {
            size_of::<crate::projected_token::TypeBridgeProjectedTokenV1>()
        },
    );
    // SAFETY: forwarded pointer contract; no output slot.
    if unsafe { enter(builder, &[], &[listed, token]) }.is_err() {
        return poison;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: a live handle, exclusively borrowed by contract.
        let recorder = unsafe { &mut *builder };
        // SAFETY: the token is readable or null; the ids are readable.
        let function = unsafe { recorder.function_token(function) };
        let values = unsafe { ids(arguments, count) }
            .into_iter()
            .map(|id| recorder.step_value(id))
            .collect::<Option<Vec<_>>>();
        let (Some(function), Some(values)) = (function, values) else {
            return poison;
        };
        ValueBase {
            builder: builder.cast(),
            kind: STEP,
            id: recorder.push_value(Some(Value::function(function, values))),
            owner: 0,
            field: 0,
        }
    }))
    .unwrap_or(poison)
}

/// The step carriers of one domain: a field of a step thing, and a scalar
/// schema function's result.
macro_rules! step_field {
    ($ty:ident, $function:ident, $call:ident, $empty:expr) => {
        /// The value of a step thing's registered field, typed; an unknown
        /// thing or field is kept on the plan and gives a poisoned value.
        ///
        /// # Safety
        /// `builder` is null or live and exclusively borrowed for the call.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            builder: *mut TypeBridgePlanBuilder,
            thing: u32,
            field: u32,
        ) -> $ty {
            $ty {
                base: step_field(builder, thing, field),
                literal: $empty,
            }
        }

        /// A scalar schema function's result, typed: `function` is its
        /// generated token, `arguments` its `count` step value ids in
        /// parameter order. A bad token or id is kept on the plan and
        /// gives a poisoned value.
        ///
        /// # Safety
        /// `builder` is null or live and exclusively borrowed; a non-null
        /// `function` names one readable token; `arguments` names `count`
        /// readable ids.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $call(
            builder: *mut TypeBridgePlanBuilder,
            function: *const crate::projected_token::TypeBridgeProjectedTokenV1,
            arguments: *const u32,
            count: usize,
        ) -> $ty {
            $ty {
                // SAFETY: forwarded pointer contract.
                base: unsafe { step_function(builder, function, arguments, count) },
                literal: $empty,
            }
        }
    };
}

macro_rules! step_value {
    ($ty:ident, $function:ident) => {
        /// Name a typed value of this plan object (a step value or a
        /// literal) as a step value id. A literal is validated here; a
        /// poisoned or foreign value is kept on the plan and named
        /// by an id that fails when the statement is built.
        ///
        /// # Safety
        /// `builder` is null or live and exclusively borrowed; a literal's
        /// bytes are readable for the call; `out_value` is one writable,
        /// possibly unaligned, slot.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            builder: *mut TypeBridgePlanBuilder,
            value: $ty,
            out_value: *mut u32,
        ) -> TypeBridgeStatus {
            // SAFETY: forwarded pointer contract.
            unsafe {
                super::run(builder, Some(out_value), &[], |b| {
                    b.lower_step_value(builder, value.operand())
                })
            }
        }
    };
}

pub(super) fn statement_status(recorder: &TypeBridgePlanBuilder) -> TypeBridgeStatus {
    recorder
        .error
        .as_ref()
        .map(crate::execution_diagnostic::status_for)
        .unwrap_or(TypeBridgeStatus::Ok)
}

scalar!(
    TypeBridgePlanBoolean,
    u8,
    type_bridge_plan_bool_literal,
    Boolean
);

macro_rules! text_scalar {
    ($ty:ident, $literal:ident, $parse:expr) => {
        /// A typed textual scalar, borrowing a builder or literal bytes until consumed.
        #[repr(C)]
        #[derive(Clone, Copy)]
        pub struct $ty {
            base: ValueBase,
            literal: TypeBridgeByteView,
        }
        impl $ty {
            fn operand(self) -> OperandValue {
                OperandValue {
                    base: self.base,
                    literal: LiteralInput::Text {
                        view: self.literal,
                        parse: $parse,
                    },
                }
            }
        }
        /// Borrow canonical literal bytes, which must remain readable until consumed by a statement or condition.
        #[unsafe(no_mangle)]
        pub extern "C" fn $literal(value: TypeBridgeByteView) -> $ty {
            $ty {
                base: ValueBase::LITERAL,
                literal: value,
            }
        }
    };
}
text_scalar!(
    TypeBridgePlanString,
    type_bridge_plan_string_literal,
    |text, limits| CanonicalString::new_with_limits(text, limits)
        .ok()
        .map(CanonicalValue::String)
);
text_scalar!(
    TypeBridgePlanDate,
    type_bridge_plan_date_literal,
    |text, _limits| CanonicalDate::from_str(text).ok().map(CanonicalValue::Date)
);
text_scalar!(
    TypeBridgePlanDateTime,
    type_bridge_plan_datetime_literal,
    |text, _limits| CanonicalDateTime::from_str(text)
        .ok()
        .map(CanonicalValue::DateTime)
);
text_scalar!(
    TypeBridgePlanDateTimeTz,
    type_bridge_plan_datetime_tz_literal,
    |text, _limits| crate::projected_value::parse_datetime_tz(text).map(CanonicalValue::DateTimeTz)
);
text_scalar!(
    TypeBridgePlanDecimal,
    type_bridge_plan_decimal_literal,
    |text, _limits| DecimalValue::new(text)
        .ok()
        .filter(|value| value.as_str() == text)
        .map(CanonicalValue::Decimal)
);
text_scalar!(
    TypeBridgePlanDuration,
    type_bridge_plan_duration_literal,
    |text, _limits| CanonicalDuration::from_str(text)
        .ok()
        .map(CanonicalValue::Duration)
);

/// A typed vector value, borrowing a builder or literal floats until consumed.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TypeBridgePlanVector {
    base: ValueBase,
    literal: crate::abi::TypeBridgeFloatView,
}
impl TypeBridgePlanVector {
    fn operand(self) -> OperandValue {
        OperandValue {
            base: self.base,
            literal: LiteralInput::Vector(self.literal),
        }
    }
}
/// Borrow literal floats, which must remain readable until consumed by a
/// statement or condition. The length is the vector's; the plan refuses one
/// unlike its field's.
#[unsafe(no_mangle)]
pub extern "C" fn type_bridge_plan_vector_literal(
    value: crate::abi::TypeBridgeFloatView,
) -> TypeBridgePlanVector {
    TypeBridgePlanVector {
        base: ValueBase::LITERAL,
        literal: value,
    }
}
// TypeDB compares vectors by equality only.
comparisons!(TypeBridgePlanVector;
    type_bridge_plan_vector_eq => Equal, 68;
    type_bridge_plan_vector_ne => NotEqual, 69;
);
step_value!(TypeBridgePlanVector, type_bridge_plan_vector_step_value);
step_field!(
    TypeBridgePlanVector,
    type_bridge_plan_vector_step_field,
    type_bridge_plan_vector_step_function,
    crate::abi::TypeBridgeFloatView::EMPTY
);

comparisons!(TypeBridgePlanBoolean;
    type_bridge_plan_bool_eq => Equal, 22;
    type_bridge_plan_bool_ne => NotEqual, 23;
    type_bridge_plan_bool_lt => Less, 24;
    type_bridge_plan_bool_le => LessOrEqual, 25;
    type_bridge_plan_bool_gt => Greater, 26;
    type_bridge_plan_bool_ge => GreaterOrEqual, 27;
);

comparisons!(TypeBridgePlanString;
    type_bridge_plan_string_eq => Equal, 28;
    type_bridge_plan_string_ne => NotEqual, 29;
    type_bridge_plan_string_lt => Less, 30;
    type_bridge_plan_string_le => LessOrEqual, 31;
    type_bridge_plan_string_gt => Greater, 32;
    type_bridge_plan_string_ge => GreaterOrEqual, 33;
);
comparisons!(TypeBridgePlanString;
    type_bridge_plan_string_contains => Contains, 64;
    type_bridge_plan_string_starts_with => StartsWith, 65;
    type_bridge_plan_string_ends_with => EndsWith, 66;
    type_bridge_plan_string_like => Like, 67;
);

comparisons!(TypeBridgePlanDate;
    type_bridge_plan_date_eq => Equal, 34;
    type_bridge_plan_date_ne => NotEqual, 35;
    type_bridge_plan_date_lt => Less, 36;
    type_bridge_plan_date_le => LessOrEqual, 37;
    type_bridge_plan_date_gt => Greater, 38;
    type_bridge_plan_date_ge => GreaterOrEqual, 39;
);

comparisons!(TypeBridgePlanDateTime;
    type_bridge_plan_datetime_eq => Equal, 40;
    type_bridge_plan_datetime_ne => NotEqual, 41;
    type_bridge_plan_datetime_lt => Less, 42;
    type_bridge_plan_datetime_le => LessOrEqual, 43;
    type_bridge_plan_datetime_gt => Greater, 44;
    type_bridge_plan_datetime_ge => GreaterOrEqual, 45;
);

comparisons!(TypeBridgePlanDateTimeTz;
    type_bridge_plan_datetime_tz_eq => Equal, 46;
    type_bridge_plan_datetime_tz_ne => NotEqual, 47;
    type_bridge_plan_datetime_tz_lt => Less, 48;
    type_bridge_plan_datetime_tz_le => LessOrEqual, 49;
    type_bridge_plan_datetime_tz_gt => Greater, 50;
    type_bridge_plan_datetime_tz_ge => GreaterOrEqual, 51;
);

comparisons!(TypeBridgePlanDecimal;
    type_bridge_plan_decimal_eq => Equal, 52;
    type_bridge_plan_decimal_ne => NotEqual, 53;
    type_bridge_plan_decimal_lt => Less, 54;
    type_bridge_plan_decimal_le => LessOrEqual, 55;
    type_bridge_plan_decimal_gt => Greater, 56;
    type_bridge_plan_decimal_ge => GreaterOrEqual, 57;
);

comparisons!(TypeBridgePlanDuration;
    type_bridge_plan_duration_eq => Equal, 58;
    type_bridge_plan_duration_ne => NotEqual, 59;
    type_bridge_plan_duration_lt => Less, 60;
    type_bridge_plan_duration_le => LessOrEqual, 61;
    type_bridge_plan_duration_gt => Greater, 62;
    type_bridge_plan_duration_ge => GreaterOrEqual, 63;
);

step_value!(
    TypeBridgePlanInteger64,
    type_bridge_plan_integer_64_step_value
);
step_value!(
    TypeBridgePlanDouble64,
    type_bridge_plan_double_64_step_value
);
step_value!(TypeBridgePlanBoolean, type_bridge_plan_bool_step_value);
step_value!(TypeBridgePlanString, type_bridge_plan_string_step_value);
step_value!(TypeBridgePlanDate, type_bridge_plan_date_step_value);
step_value!(TypeBridgePlanDateTime, type_bridge_plan_datetime_step_value);
step_value!(
    TypeBridgePlanDateTimeTz,
    type_bridge_plan_datetime_tz_step_value
);
step_value!(TypeBridgePlanDecimal, type_bridge_plan_decimal_step_value);
step_value!(TypeBridgePlanDuration, type_bridge_plan_duration_step_value);

step_field!(
    TypeBridgePlanInteger64,
    type_bridge_plan_integer_64_step_field,
    type_bridge_plan_integer_64_step_function,
    0
);
step_field!(
    TypeBridgePlanDouble64,
    type_bridge_plan_double_64_step_field,
    type_bridge_plan_double_64_step_function,
    0.0
);
step_field!(
    TypeBridgePlanBoolean,
    type_bridge_plan_bool_step_field,
    type_bridge_plan_bool_step_function,
    0
);
step_field!(
    TypeBridgePlanString,
    type_bridge_plan_string_step_field,
    type_bridge_plan_string_step_function,
    TypeBridgeByteView {
        data: ptr::null(),
        length: 0
    }
);
step_field!(
    TypeBridgePlanDate,
    type_bridge_plan_date_step_field,
    type_bridge_plan_date_step_function,
    TypeBridgeByteView {
        data: ptr::null(),
        length: 0
    }
);
step_field!(
    TypeBridgePlanDateTime,
    type_bridge_plan_datetime_step_field,
    type_bridge_plan_datetime_step_function,
    TypeBridgeByteView {
        data: ptr::null(),
        length: 0
    }
);
step_field!(
    TypeBridgePlanDateTimeTz,
    type_bridge_plan_datetime_tz_step_field,
    type_bridge_plan_datetime_tz_step_function,
    TypeBridgeByteView {
        data: ptr::null(),
        length: 0
    }
);
step_field!(
    TypeBridgePlanDecimal,
    type_bridge_plan_decimal_step_field,
    type_bridge_plan_decimal_step_function,
    TypeBridgeByteView {
        data: ptr::null(),
        length: 0
    }
);
step_field!(
    TypeBridgePlanDuration,
    type_bridge_plan_duration_step_field,
    type_bridge_plan_duration_step_function,
    TypeBridgeByteView {
        data: ptr::null(),
        length: 0
    }
);
