//! The 2.x surface: managers, the query session, recorded plans, staged
//! transactions and lifecycle hooks. It is not public API. It stays only so
//! the conformance producers run until the step layer replaces them, and
//! then it goes.

/// Typed aggregate selections of the query session.
pub mod aggregate {
    pub use crate::aggregate::*;
}

/// Rust-only lifecycle hooks on the entity and relation managers.
pub mod hooks {
    pub use crate::hooks::*;
}

/// Recorded `query-plan/v3` programs.
pub mod plan {
    pub use crate::plan::*;
}

/// The owner-branded query session.
pub mod query {
    pub use crate::query::*;
}

/// Staged transactions over recorded plans.
pub mod staged {
    pub use crate::staged::*;
}

pub use crate::entity_manager::{EntityManager, EntitySubtypeManager};
pub use crate::hooks::{
    CrudOperation, HookContext, HookError, HookFuture, LifecycleHook, ModelKind, PreHookResult,
};
pub use crate::manager_target::{FilterExplain, ManagerExplain};
pub use crate::projected_filter::{
    ProjectedEntityFilter, ProjectedRelationFilter, ProjectedSubtypeFilter, ReadEntityManager,
    ReadRelationManager,
};
pub use crate::query::{
    Binding, BoundField, BoundRole, Collected, Exact, FunctionArgument, FunctionCall,
    FunctionInput, FunctionScalarArgument, GroupKey, GroupedQuery, GroupedQueryExplain,
    NamedSelection, Order, OrderedOperand, Page, PageOptions, Predicate, Query, QueryExplain,
    QueryOperand, QuerySession, RowsOptions, Selectable, SelectedRowSpec, SelectedShape,
    SelectedSlot, SelectionMode, SingularSelectedShape, Slot, SortScope, Subtypes,
};
pub use crate::relation_manager::{RelationManager, RelationSubtypeManager};
pub use crate::staged::Transaction;
pub use crate::transaction::{
    ReadTransaction, TransactionEntityManager, TransactionRelationManager, WriteTransaction,
};
pub use type_bridge_orm::{BatchWriteResult, ProjectedManagerComparison, WriteResult};
pub use type_bridge_orm_derive::SelectedRow;
