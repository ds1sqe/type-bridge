//! Public Rust client library for TypeBridge.
//!
//! Provides top-level [`Database`], [`ConnectionOptions`], [`SchemaPackage`],
//! and owner-branded schema/model primitives. [`step`] builds plans as typed
//! step values, and `db.read(plan)`, `db.write(plan)` and the typed
//! transaction blocks fire them.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

extern crate self as type_bridge;

pub mod __codegen;
#[doc(hidden)]
pub mod __legacy;
#[doc(hidden)]
pub mod __steps;
mod aggregate;
mod canonical_codec;
mod connection;
mod create;
/// Plan and IO tracing for an application without a subscriber of its own.
pub mod debug {
    /// When `RUST_LOG` is set, install a stderr subscriber that prints each
    /// event as one JSON line. `RUST_LOG` is the whole filter: name the
    /// `type_bridge` targets in it (`RUST_LOG=type_bridge=debug`) to see only
    /// this library's events. An installed subscriber keeps ownership;
    /// calling this again does nothing.
    pub fn init() {
        type_bridge_orm::debug::init();
    }
}
#[allow(dead_code)]
mod entity_codec;
mod entity_manager;
pub mod error;
/// Value-only provider failure vocabulary used by Error::failure.
/// Diagnostic-only phase timestamps on one execution clock.
pub use type_bridge_contract::execution_timeline::{
    ExecutionPhase, ExecutionPhaseStamp, ExecutionTimeline,
};
pub use type_bridge_contract::failure;
mod hooks;
mod manager_target;
pub mod migration;
pub mod model;
mod plan;
mod projected_batch;
mod projected_codec;
mod projected_filter;
mod query;
pub mod raw;
#[allow(dead_code)]
mod relation_codec;
mod relation_manager;
mod remote;
pub mod schema;
#[cfg(test)]
#[path = "../../../../tests/support/sdk_profile_matrix.rs"]
#[allow(dead_code)]
mod sdk_profile_matrix;
pub mod session;
mod staged;
pub mod step;
mod transaction;
pub mod value;

// The legacy names stay reachable at the root inside the crate only.
#[allow(unused_imports)]
use __legacy::*;
// Generated crates re-export these from the root in their fixed
// `runtime.rs`, whose digest is part of the Rust projection fingerprint;
// they leave with that line in 12.7, when the fingerprint moves once.
#[doc(hidden)]
pub use __legacy::{
    FunctionArgument, FunctionCall, FunctionInput, FunctionScalarArgument, QuerySession,
};

pub use canonical_codec::{CanonicalCodecLimits, CanonicalCodecOptions};
pub use connection::{Connection, ConnectionPolicy};
#[doc(hidden)]
pub use create::__serialize_model;
pub use create::{Create, IntoCreate};
pub use error::{
    CommitFailure, Error, ErrorCategory, ErrorCode, ErrorDetail, ErrorPathSegment,
    QueryDiagnosticPathKind, Result,
};
#[cfg(feature = "typedb")]
pub use migration::MigrationTransaction;
pub use migration::{
    MigrationApprovalBuilder, MigrationApprovalSet, MigrationCatalog, MigrationHistoryEntry,
    MigrationPlan, MigrationPreview, MigrationPreviewEntry,
};
pub use raw::RawTransaction;
pub use remote::{ProxyConnectionPolicy, ProxyDatabase, ProxyExchange};
pub use schema::{PlanSchema, Schema, SchemaAuthority, SchemaPackage, Unbound};
#[doc(hidden)]
pub use serde as __serde;
pub use session::{ConnectionOptions, Database, DatabaseCreateOutcome, DatabaseDeleteOutcome};
#[cfg(feature = "typedb")]
pub use session::{
    ManagedDatabaseDeleteOutcome, ManagedDatabaseDeletionPlan, ManagedDatabasePairState,
};
pub use type_bridge_contract::id::Iid;
pub use type_bridge_contract::limits::{QueryLimits, QueryLimitsError};
#[cfg(feature = "typedb")]
pub use type_bridge_orm::DirectConnectionPolicy;
pub use type_bridge_orm::{
    AnswerCancellation, AnswerTransport, DEFAULT_DIRECT_QUERY_ATTRIBUTE_VALUES,
    DEFAULT_DIRECT_QUERY_BYTES, DEFAULT_DIRECT_QUERY_COLLECTION_MEMBERS,
    DEFAULT_DIRECT_QUERY_GRAPH_NODES, DEFAULT_DIRECT_QUERY_ITEMS,
    DEFAULT_DIRECT_QUERY_ROLE_PLAYERS, DEFAULT_DIRECT_QUERY_STATEMENTS,
    DEFAULT_DIRECT_QUERY_TIMEOUT_MILLISECONDS, DEFAULT_PROXY_QUERY_ATTRIBUTE_VALUES,
    DEFAULT_PROXY_QUERY_BYTES, DEFAULT_PROXY_QUERY_COLLECTION_MEMBERS,
    DEFAULT_PROXY_QUERY_GRAPH_NODES, DEFAULT_PROXY_QUERY_ITEMS, DEFAULT_PROXY_QUERY_ROLE_PLAYERS,
    DEFAULT_PROXY_QUERY_STATEMENTS, DEFAULT_PROXY_QUERY_TIMEOUT_MILLISECONDS, MAX_QUERY_STATEMENTS,
    QueryExecutionDeadline, QueryExecutionLimitOutOfRange, QueryExecutionLimitsError,
    QueryExecutionResourceLimits, QueryTimeout,
};
pub use type_bridge_orm::{ProxyEndpoint, TlsPolicy};
#[cfg(feature = "typedb")]
pub use type_bridge_schema_migration::{
    MAX_MIGRATION_BACKFILL_OBSERVATIONS, MAX_MIGRATION_EXECUTION_GROUPS,
    MigrationBackfillObservation, MigrationCancellation, MigrationDriftFinding,
    MigrationExecutionControl, MigrationExecutionDirection, MigrationExecutionReport,
    MigrationExecutionReportPosition, MigrationExecutionResourceLimits, MigrationExecutionStatus,
    MigrationVerifyReport,
};
