//! The public error vocabulary: one category set and one code table.
//!
//! Every SDK reports a failure with an [`ErrorCategory`](crate::error_code::ErrorCategory),
//! an [`ErrorCode`](crate::error_code::ErrorCode)
//! and the code's message. A code has exactly one category and one
//! message; both come from the table in this module. Codes are stable
//! identifiers; messages may change.

use std::fmt;
use std::str::FromStr;

/// The stable category of a TypeBridge error, the same in every SDK.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ErrorCategory {
    /// A value, model or argument does not satisfy the generated SDK contract.
    InvalidInput,
    /// A plan or query is invalid; it was refused before any I/O.
    InvalidPlan,
    /// Canonical bytes, a handle or a wire value are malformed or inconsistent.
    InvalidContract,
    /// A terminal's required count was not met.
    Cardinality,
    /// The provider, runtime or remote lacks a required feature.
    UnsupportedCapability,
    /// The provider's schema no longer matches the caller's schema authority.
    StaleSchema,
    /// A byte, item, statement, depth or time ceiling was crossed.
    ResourceLimit,
    /// A package, projection, fingerprint, signature or evidence identity
    /// does not match.
    Integrity,
    /// Provider evidence does not match the validated request.
    ResultDecode,
    /// The database provider could not complete an operation.
    Provider,
    /// A transaction lifecycle step or commit outcome prevents a result.
    Transaction,
    /// Cooperative cancellation interrupted the operation.
    Cancelled,
    /// TypeBridge failed internally; no implementation detail is exposed.
    Internal,
}

impl ErrorCategory {
    /// Every category, in documentation order.
    pub const ALL: [Self; 13] = [
        Self::InvalidInput,
        Self::InvalidPlan,
        Self::InvalidContract,
        Self::Cardinality,
        Self::UnsupportedCapability,
        Self::StaleSchema,
        Self::ResourceLimit,
        Self::Integrity,
        Self::ResultDecode,
        Self::Provider,
        Self::Transaction,
        Self::Cancelled,
        Self::Internal,
    ];

    /// Return the stable language-neutral category spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::InvalidPlan => "invalid_plan",
            Self::InvalidContract => "invalid_contract",
            Self::Cardinality => "cardinality",
            Self::UnsupportedCapability => "unsupported_capability",
            Self::StaleSchema => "stale_schema",
            Self::ResourceLimit => "resource_limit",
            Self::Integrity => "integrity",
            Self::ResultDecode => "result_decode",
            Self::Provider => "provider",
            Self::Transaction => "transaction",
            Self::Cancelled => "cancelled",
            Self::Internal => "internal",
        }
    }
}

impl fmt::Display for ErrorCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A spelling that names no [`ErrorCategory`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnknownErrorCategory;

impl fmt::Display for UnknownErrorCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown error category")
    }
}

impl std::error::Error for UnknownErrorCategory {}

impl FromStr for ErrorCategory {
    type Err = UnknownErrorCategory;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == value)
            .ok_or(UnknownErrorCategory)
    }
}

impl From<crate::diagnostic::DiagnosticCategory> for ErrorCategory {
    fn from(value: crate::diagnostic::DiagnosticCategory) -> Self {
        use crate::diagnostic::DiagnosticCategory;
        match value {
            DiagnosticCategory::InvalidContract => Self::InvalidContract,
            DiagnosticCategory::UnsupportedCapability => Self::UnsupportedCapability,
            DiagnosticCategory::ResourceLimit => Self::ResourceLimit,
            DiagnosticCategory::Cancelled => Self::Cancelled,
            DiagnosticCategory::Integrity => Self::Integrity,
        }
    }
}

impl From<crate::sdk_diagnostic::SdkDiagnosticCategory> for ErrorCategory {
    fn from(value: crate::sdk_diagnostic::SdkDiagnosticCategory) -> Self {
        use crate::sdk_diagnostic::SdkDiagnosticCategory;
        match value {
            SdkDiagnosticCategory::InvalidInput => Self::InvalidInput,
            SdkDiagnosticCategory::UnsupportedCapability => Self::UnsupportedCapability,
            SdkDiagnosticCategory::ResourceLimit => Self::ResourceLimit,
            SdkDiagnosticCategory::Integrity => Self::Integrity,
            SdkDiagnosticCategory::Provider => Self::Provider,
            SdkDiagnosticCategory::Transaction => Self::Transaction,
            SdkDiagnosticCategory::Cancelled => Self::Cancelled,
            SdkDiagnosticCategory::Internal => Self::Internal,
        }
    }
}

impl From<crate::sdk_diagnostic::SdkQueryDiagnosticCategory> for ErrorCategory {
    fn from(value: crate::sdk_diagnostic::SdkQueryDiagnosticCategory) -> Self {
        use crate::sdk_diagnostic::SdkQueryDiagnosticCategory;
        match value {
            SdkQueryDiagnosticCategory::InvalidPlan => Self::InvalidPlan,
            SdkQueryDiagnosticCategory::Cardinality => Self::Cardinality,
            SdkQueryDiagnosticCategory::UnsupportedCapability => Self::UnsupportedCapability,
            SdkQueryDiagnosticCategory::StaleSchema => Self::StaleSchema,
            SdkQueryDiagnosticCategory::ResourceLimit => Self::ResourceLimit,
            SdkQueryDiagnosticCategory::Cancelled => Self::Cancelled,
            SdkQueryDiagnosticCategory::Provider => Self::Provider,
            SdkQueryDiagnosticCategory::ResultDecode => Self::ResultDecode,
        }
    }
}

/// A stable code from the TypeBridge error code table.
///
/// The associated constants are the table, one per code
/// (`ErrorCode::COMMIT_OUTCOME_UNKNOWN`); they work as `match` patterns.
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ErrorCode(&'static str);

impl ErrorCode {
    /// The code that names `value`, if the table has it.
    #[must_use]
    pub fn find(value: &str) -> Option<Self> {
        TABLE
            .binary_search_by(|(code, _, _)| code.0.cmp(value))
            .ok()
            .map(|index| TABLE[index].0)
    }

    /// Every code, in code order.
    pub fn all() -> impl ExactSizeIterator<Item = Self> {
        TABLE.iter().map(|(code, _, _)| *code)
    }

    /// The stable code spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }

    /// The category of this code.
    #[must_use]
    pub fn category(self) -> ErrorCategory {
        self.row().1
    }

    /// The public message of this code.
    #[must_use]
    pub fn message(self) -> &'static str {
        self.row().2
    }

    fn row(self) -> &'static (Self, ErrorCategory, &'static str) {
        let index = TABLE
            .binary_search_by(|(code, _, _)| code.0.cmp(self.0))
            .expect("an ErrorCode constant is a table row");
        &TABLE[index]
    }
}

impl fmt::Debug for ErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "ErrorCode({})", self.0)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl PartialEq<str> for ErrorCode {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for ErrorCode {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

/// How a failed commit ended, when a failure is about a commit.
///
/// `Conflict` is the `Rejected` case in which a concurrent commit won; SDKs
/// with exception classes make `CommitConflict` a subclass of
/// `CommitRejected`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CommitFailure {
    /// The provider proves the transaction did not commit.
    Rejected,
    /// The transaction lost a concurrent commit and did not commit; running
    /// it again on a fresh snapshot can succeed.
    Conflict,
    /// The commit may have applied; reconcile before repeating it.
    OutcomeUnknown,
}

impl CommitFailure {
    /// Return the stable language-neutral spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "rejected",
            Self::Conflict => "conflict",
            Self::OutcomeUnknown => "outcome_unknown",
        }
    }

    /// The commit failure a typed provider failure and a commit-outcome
    /// detail describe, if either is about a commit.
    #[must_use]
    pub fn classify(
        failure: Option<&crate::failure::Failure>,
        outcome: Option<crate::sdk_diagnostic::SdkCommitFailureOutcome>,
    ) -> Option<Self> {
        use crate::failure::{Failure, Phase, Reason};
        use crate::sdk_diagnostic::SdkCommitFailureOutcome;
        match (failure, outcome) {
            (Some(Failure::Indeterminate { .. }), _)
            | (_, Some(SdkCommitFailureOutcome::Unknown)) => Some(Self::OutcomeUnknown),
            (
                Some(Failure::Rejected {
                    phase: Phase::Commit,
                    reason: Reason::Conflict { .. },
                    ..
                }),
                _,
            ) => Some(Self::Conflict),
            (
                Some(Failure::Rejected {
                    phase: Phase::Commit,
                    ..
                }),
                _,
            )
            | (_, Some(SdkCommitFailureOutcome::DefinitelyAborted)) => Some(Self::Rejected),
            _ => None,
        }
    }
}

macro_rules! codes {
    ($($name:ident = $code:literal, $category:ident, $message:literal;)*) => {
        impl ErrorCode {
            $(
                #[doc = $message]
                pub const $name: Self = Self($code);
            )*
        }

        pub(super) static TABLE: &[(ErrorCode, ErrorCategory, &str)] = &[
            $((ErrorCode::$name, ErrorCategory::$category, $message),)*
        ];
    };
}
mod table;
use table::TABLE;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_unique_and_every_message_is_one_trimmed_line() {
        for pair in TABLE.windows(2) {
            assert!(
                pair[0].0.0 < pair[1].0.0,
                "{} before {}",
                pair[0].0.0,
                pair[1].0.0
            );
        }
        for (code, _, message) in TABLE {
            let valid = !code.0.is_empty()
                && code.0.len() <= crate::diagnostic::MAX_DIAGNOSTIC_CODE_BYTES
                && crate::diagnostic::DiagnosticCode::new(code.0).is_ok();
            assert!(valid, "code {code}");
            assert!(
                !message.is_empty()
                    && message.trim() == *message
                    && !message.chars().any(char::is_control)
                    && message.len() <= crate::sdk_diagnostic::MAX_SDK_DIAGNOSTIC_MESSAGE_BYTES,
                "message of {code}: {message:?}"
            );
        }
    }

    #[test]
    fn codes_find_their_row_and_categories_parse_their_spelling() {
        for code in ErrorCode::all() {
            assert_eq!(ErrorCode::find(code.as_str()), Some(code));
        }
        assert_eq!(ErrorCode::find("not_a_table_code"), None);
        for category in ErrorCategory::ALL {
            assert_eq!(category.as_str().parse(), Ok(category));
        }
        assert_eq!(
            ErrorCode::QUERY_PLAN_DURATION_RANGE.category(),
            ErrorCategory::InvalidPlan
        );
        assert!(matches!(
            ErrorCode::find("commit_outcome_unknown"),
            Some(ErrorCode::COMMIT_OUTCOME_UNKNOWN)
        ));
    }

    #[test]
    fn commit_failures_follow_the_outcome_before_the_failure() {
        use crate::failure::{Failure, LockKind, Phase, Reason};
        use crate::sdk_diagnostic::SdkCommitFailureOutcome;
        let rejected = |phase, reason| Failure::Rejected {
            phase,
            reason,
            op_index: None,
        };
        let conflict = Reason::Conflict {
            lock: LockKind::Exclusive,
        };
        for (failure, outcome, expected) in [
            (
                None,
                Some(SdkCommitFailureOutcome::Unknown),
                Some(CommitFailure::OutcomeUnknown),
            ),
            (
                Some(Failure::Indeterminate { code: None }),
                None,
                Some(CommitFailure::OutcomeUnknown),
            ),
            (
                Some(rejected(Phase::Commit, conflict.clone())),
                Some(SdkCommitFailureOutcome::DefinitelyAborted),
                Some(CommitFailure::Conflict),
            ),
            (
                Some(rejected(Phase::Commit, Reason::Unique)),
                None,
                Some(CommitFailure::Rejected),
            ),
            (
                None,
                Some(SdkCommitFailureOutcome::DefinitelyAborted),
                Some(CommitFailure::Rejected),
            ),
            (Some(rejected(Phase::Query, conflict)), None, None),
            (None, None, None),
        ] {
            assert_eq!(CommitFailure::classify(failure.as_ref(), outcome), expected);
        }
    }
}
