//! Canonical, provider-neutral typed match request and result contract.
//!
//! Language bindings normalize their public query APIs into this algebra. A
//! request remains untrusted until the validator resolves its descriptor
//! identities, checks topology and resource limits, and binds it to a schema
//! fingerprint and live invocation token.

pub mod capability;
pub(crate) mod descriptor_plan;
pub mod diagnostic;
pub mod error;
pub mod handles;
pub mod ids;
pub mod limits;
pub mod model;
#[cfg(test)]
pub(crate) mod model_outcome_fixture;
pub(crate) mod plan_adapter;
pub(crate) mod plan_diagnostic;
pub(crate) mod plan_fetch_stack;
pub(crate) mod plan_hydration;
pub(crate) mod plan_result;
pub(crate) mod provider_order;
pub mod recording;
pub(crate) mod reducer;
pub mod result;
pub(crate) mod result_validation;
pub(crate) mod selected_result_executor;
pub mod validation;

pub use capability::{Capability, CapabilitySet, derive_required_capabilities};
pub use diagnostic::{
    MATCH_DIAGNOSTIC_VERSION_V1, MatchDiagnosticVersion, UnvalidatedMatchRequest,
};
pub use error::{MatchError, MatchErrorDetailValue, MatchErrorPath, MatchErrorPathSegment};
pub use handles::{
    BindingHandle, FieldHandle, FunctionArgumentHandle, FunctionCallHandle, FunctionHandle,
    FunctionValueHandle, OrderHandle, PredicateHandle, QueryHandle, RoleHandle, SelectionHandle,
    SessionHandle, ShapeHandle,
};
pub use ids::{
    BindingId, BoundFieldId, DescriptorId, FieldId, RequestToken, ResultShapeId, RoleEdgeId,
    RoleId, SchemaFingerprint, SessionBindingToken, SessionId,
};
pub use limits::*;
pub use model::*;
pub use plan_fetch_stack::{
    ColumnModels, OwnedPlanFetchResult, PlanFetchCell, PlanFetchResult, PlanFetchStack,
    build_bulk_plan_fetch_stack, build_collected_plan_fetch_stack, build_plan_fetch_stack,
};
pub use recording::{RecordingMatchExecutor, RecordingMatchResponse};
pub use result::*;
pub use result_validation::validated_match_result_from_plan;
pub use selected_result_executor::MatchExecutionLimits;
pub use validation::{
    StableOrderOrigin, StableOrderSpec, StableOrderTerm, ValidatedMatchRequest,
    validate_field_group_count, validate_function_argument_count, validate_match_request,
    validate_match_request_with_limits, validate_order_term_count,
    validate_public_function_argument_count, validate_public_order_term_count,
    validate_reducer_count, validate_selection_count,
};

/// The table codes a source text names as `ErrorCode::NAME`, for the
/// tests that check every emitted code has a released mapping.
#[cfg(test)]
pub(crate) fn emitted_codes(
    source: &str,
) -> impl Iterator<Item = type_bridge_contract::error_code::ErrorCode> + '_ {
    source.split("ErrorCode::").skip(1).filter_map(|rest| {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
            .collect();
        type_bridge_contract::error_code::ErrorCode::find(&name.to_ascii_lowercase())
    })
}
