//! Public Rust client library for TypeBridge.
//!
//! Provides top-level [`Database`], [`ConnectionOptions`], [`SchemaPackage`],
//! and owner-branded schema/model primitives. [`plan`] builds typed
//! `query-plan/v3` programs and [`staged`] runs them in staged transactions.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

extern crate self as type_bridge;

pub mod __codegen;
pub mod aggregate;
mod canonical_codec;
mod connection;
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
pub mod hooks;
mod manager_target;
pub mod migration;
pub mod model;
pub mod plan;
mod projected_batch;
mod projected_codec;
mod projected_filter;
pub mod query;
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
pub mod staged;
mod transaction;
pub mod value;

pub use canonical_codec::{CanonicalCodecLimits, CanonicalCodecOptions};
pub use connection::{Connection, ConnectionPolicy};
pub use entity_manager::{EntityManager, EntitySubtypeManager};
pub use error::{
    Error, ErrorCategory, ErrorDetail, ErrorDiagnostic, ErrorPathSegment, ModelValidationPhase,
    QueryDiagnosticCategory, QueryDiagnosticPathKind, Result,
};
pub use hooks::{
    CrudOperation, HookContext, HookError, HookFuture, LifecycleHook, ModelKind, PreHookResult,
};
pub use manager_target::{FilterExplain, ManagerExplain};
#[cfg(feature = "typedb")]
pub use migration::MigrationTransaction;
pub use migration::{
    MigrationApprovalBuilder, MigrationApprovalSet, MigrationCatalog, MigrationHistoryEntry,
    MigrationPlan, MigrationPreview, MigrationPreviewEntry,
};
pub use projected_filter::{
    ProjectedEntityFilter, ProjectedRelationFilter, ProjectedSubtypeFilter, ReadEntityManager,
    ReadRelationManager,
};
pub use query::{
    Binding, BoundField, BoundRole, Collected, Exact, FunctionArgument, FunctionCall,
    FunctionInput, FunctionScalarArgument, GroupKey, GroupedQuery, GroupedQueryExplain,
    NamedSelection, Order, OrderedOperand, Page, PageOptions, Predicate, Query, QueryExplain,
    QueryOperand, QuerySession, RowsOptions, Selectable, SelectedRowSpec, SelectedShape,
    SelectedSlot, SelectionMode, SingularSelectedShape, Slot, SortScope, Subtypes,
};
pub use raw::{RawQueryError, RawTransaction};
pub use relation_manager::{RelationManager, RelationSubtypeManager};
pub use remote::{ProxyConnectionPolicy, ProxyDatabase, ProxyExchange};
pub use schema::{Schema, SchemaAuthority, SchemaPackage, Unbound};
pub use session::{ConnectionOptions, Database, DatabaseCreateOutcome, DatabaseDeleteOutcome};
#[cfg(feature = "typedb")]
pub use session::{
    ManagedDatabaseDeleteOutcome, ManagedDatabaseDeletionPlan, ManagedDatabasePairState,
};
pub use staged::Transaction;
pub use transaction::{
    ReadTransaction, TransactionEntityManager, TransactionRelationManager, WriteTransaction,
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
    ProjectedManagerComparison, QueryExecutionDeadline, QueryExecutionLimitOutOfRange,
    QueryExecutionLimitsError, QueryExecutionResourceLimits, QueryTimeout,
};
pub use type_bridge_orm::{BatchWriteResult, WriteResult};
pub use type_bridge_orm::{ProxyEndpoint, TlsPolicy};
pub use type_bridge_orm_derive::SelectedRow;
#[cfg(feature = "typedb")]
pub use type_bridge_schema_migration::{
    MAX_MIGRATION_BACKFILL_OBSERVATIONS, MAX_MIGRATION_EXECUTION_GROUPS,
    MigrationBackfillObservation, MigrationCancellation, MigrationDriftFinding,
    MigrationExecutionControl, MigrationExecutionDirection, MigrationExecutionReport,
    MigrationExecutionReportPosition, MigrationExecutionResourceLimits, MigrationExecutionStatus,
    MigrationVerifyReport,
};
