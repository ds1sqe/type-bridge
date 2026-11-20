//! Input modes inferred by generated model constructors and setters.

use std::convert::Infallible;
use std::marker::PhantomData;

use super::{Argument, Expr, PlayerReference, Scalar, Value};
use crate::Result;

mod sealed {
    pub trait Sealed {}
}

/// A value admitted by the consumer's inferred write mode.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is incompatible with the write input `{T}`",
    note = "Use literal scalars in any mode, bound expressions and handles in recording mode, and concrete role players in manager mode."
)]
pub trait WriteInputFor<T> {
    /// Convert an input after the consumer's mode has been inferred.
    fn into_write_input(self) -> T;
}
#[diagnostic::do_not_recommend]
impl<T, U: Into<T>> WriteInputFor<T> for U {
    fn into_write_input(self) -> T {
        self.into()
    }
}

/// A generated write input's statically admitted scalar and role arguments.
pub trait WriteMode: sealed::Sealed {
    /// The representation of an owned attribute input.
    type Field<T: Scalar>;
    /// The representation of a role player.
    type Role<T>;
}

/// A row containing literal scalar values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiteralInput;

/// An input that may refer to bindings from a plan recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordingInput;

/// An input that may carry concrete projected role players.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManagerInput;

impl sealed::Sealed for LiteralInput {}
impl sealed::Sealed for RecordingInput {}
impl sealed::Sealed for ManagerInput {}

impl WriteMode for LiteralInput {
    type Field<T: Scalar> = T;
    type Role<T> = Infallible;
}

impl WriteMode for ManagerInput {
    type Field<T: Scalar> = T;
    type Role<T> = T;
}

impl WriteMode for RecordingInput {
    type Field<T: Scalar> = Argument<T>;
    type Role<T> = Result<PlayerReference>;
}

/// Conversion used by a generated scalar setter to infer its resulting mode.
#[doc(hidden)]
pub struct FieldInput<T: Scalar, Start: WriteMode, End: WriteMode>(
    pub End::Field<T>,
    PhantomData<Start>,
);

impl<T: Scalar> From<T> for FieldInput<T, LiteralInput, LiteralInput> {
    fn from(value: T) -> Self {
        Self(value, PhantomData)
    }
}

impl<T: Scalar> From<T> for FieldInput<T, ManagerInput, ManagerInput> {
    fn from(value: T) -> Self {
        Self(value, PhantomData)
    }
}

impl<T: Scalar> From<T> for FieldInput<T, RecordingInput, RecordingInput> {
    fn from(value: T) -> Self {
        Self(Argument::Scalar(value), PhantomData)
    }
}

macro_rules! recording_inputs {
    ($start:ty) => {
        impl<T: Scalar> From<Value<T>> for FieldInput<T, $start, RecordingInput> {
            fn from(value: Value<T>) -> Self {
                Self(Argument::Value(value), PhantomData)
            }
        }
        impl<T: Scalar> From<Expr<T>> for FieldInput<T, $start, RecordingInput> {
            fn from(value: Expr<T>) -> Self {
                Self(Argument::Expression(value), PhantomData)
            }
        }
    };
}
recording_inputs!(LiteralInput);
recording_inputs!(RecordingInput);

macro_rules! literal_conversion {
    ($source:ty, $target:ty) => {
        impl<M: WriteMode> From<$source> for FieldInput<$target, M, M>
        where
            Self: From<$target>,
        {
            fn from(value: $source) -> Self {
                Self::from(<$target>::from(value))
            }
        }
    };
}
literal_conversion!(&str, String);
literal_conversion!(crate::value::Date, crate::__codegen::Date);
literal_conversion!(crate::value::DateTime, crate::__codegen::DateTime);
literal_conversion!(crate::value::DateTimeTz, crate::__codegen::DateTimeTz);
literal_conversion!(crate::value::Decimal, crate::__codegen::Decimal);
literal_conversion!(crate::value::Duration, crate::__codegen::Duration);

/// Conversion used by generated role setters to retain nominal player evidence.
#[doc(hidden)]
pub struct RoleInput<T, Accepted, Start: WriteMode, End: WriteMode>(
    pub End::Role<T>,
    PhantomData<(Accepted, Start)>,
);

macro_rules! manager_players {
    ($start:ty) => {
        impl<T, Accepted> From<T> for RoleInput<T, Accepted, $start, ManagerInput> {
            fn from(value: T) -> Self {
                Self(value, PhantomData)
            }
        }
    };
}
manager_players!(LiteralInput);
manager_players!(ManagerInput);

macro_rules! recording_players {
    ($start:ty) => {
        impl<T, Accepted, H: super::Player<Accepted> + ?Sized> From<&H>
            for RoleInput<T, Accepted, $start, RecordingInput>
        {
            fn from(handle: &H) -> Self {
                Self(handle.player_reference(), PhantomData)
            }
        }
    };
}
recording_players!(LiteralInput);
recording_players!(RecordingInput);
