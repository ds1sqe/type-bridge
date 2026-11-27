//! Schema authority and identity shared by generated queries and staged plans.

use crate::OwnedTransaction as Transaction;
use crate::plan_lowering::failure;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, LazyLock, OnceLock};
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory};
use type_bridge_contract::error_code::ErrorCategory;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::limits::QueryLimits;
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::schema::{DeclaredSchema, decode_declared_schema};
use type_bridge_contract::schema_delta::ManagedSchemaState;
use type_bridge_query::MigrationAssertionValidationContext;
use type_bridge_schema::{ManagedDeltaContext, ResolvedSchema};

/// Opaque identity of one exact [`QueryAuthority`].
///
/// Equality is allocation identity, not schema-value equality: separately
/// constructed authorities remain distinct even when their canonical schema
/// bytes are equal.
#[derive(Clone)]
pub struct QueryAuthorityIdentity(Arc<()>);

impl QueryAuthorityIdentity {
    pub(crate) fn fresh() -> Self {
        Self(Arc::new(()))
    }
}

impl PartialEq for QueryAuthorityIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for QueryAuthorityIdentity {}

impl fmt::Debug for QueryAuthorityIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("QueryAuthorityIdentity([OPAQUE])")
    }
}

/// One owned schema authority prepared plans validate against.
pub struct QueryAuthority {
    // The schema views are shared, not copied, by rebound authorities and
    // by every staged transaction or stack prepared under this authority.
    pub(crate) declared: Arc<DeclaredSchema>,
    pub(crate) delta_context: ManagedDeltaContext,
    identity: QueryAuthorityIdentity,
    limits: QueryLimits,
    pub(crate) managed: Arc<ManagedSchemaState>,
    resolved: Arc<ResolvedSchema>,
    adapter_authority: OnceLock<Arc<crate::_registry::InstalledSchemaAuthority>>,
    /// Digest of the canonical schema-authority bytes this authority was
    /// verified from, when it was built from them.
    authority_fingerprint: Option<Arc<str>>,
}

impl QueryAuthority {
    pub(crate) fn adapter_authority(&self) -> Arc<crate::_registry::InstalledSchemaAuthority> {
        Arc::clone(self.adapter_authority.get_or_init(|| {
            Arc::new(crate::_registry::InstalledSchemaAuthority::new(
                Arc::clone(&self.declared),
                self.resolved.as_ref().clone(),
                self.managed.as_ref().clone(),
            ))
        }))
    }

    pub(crate) fn scope_id(&self) -> &ManagedScopeId {
        self.delta_context.scope_id()
    }

    /// The declared schema plans are decoded and validated against.
    #[must_use]
    pub fn declared(&self) -> &DeclaredSchema {
        &self.declared
    }

    /// The declared schema as a share, for a staged transaction or stack
    /// that keeps it for its lifetime.
    #[must_use]
    pub fn shared_declared(&self) -> Arc<DeclaredSchema> {
        Arc::clone(&self.declared)
    }
}

impl QueryAuthority {
    /// Test whether this authority resolves to one exact semantic schema
    /// fingerprint.
    #[doc(hidden)]
    pub fn matches_semantic_fingerprint(
        &self,
        fingerprint: &type_bridge_contract::schema_fingerprint::SemanticSchemaFingerprint,
    ) -> bool {
        self.resolved.semantic_fingerprint() == fingerprint
    }

    /// Build an authority from canonical declared-schema bytes.
    ///
    /// # Errors
    ///
    /// Returns `unsupported_semantic_profile` for a profile no generated
    /// package connects with, including the retired `typedb-3.12.1/v1`.
    pub fn from_declared_bytes(
        bytes: &[u8],
        scope: &str,
        profile: &str,
    ) -> Result<Self, Diagnostic> {
        let declared = decode_declared_schema(bytes)?;
        let profile = SemanticProfileId::new(profile)?;
        require_selectable_profile(&profile)?;
        let resolved = type_bridge_schema::resolve_schema_with_capabilities(
            &declared,
            &profile,
            declared.required_capabilities(),
        )
        .map_err(|_| schema_rejected())?;
        let delta_context = ManagedDeltaContext::new(
            ManagedScopeId::new(scope)?,
            profile,
            declared.required_capabilities().clone(),
        );
        let managed = type_bridge_schema::managed_schema_state(&declared, &delta_context).map_err(
            |error| match error {
                type_bridge_schema::DeltaError::Contract(diagnostic) => diagnostic,
                type_bridge_schema::DeltaError::Schema(_) => schema_rejected(),
            },
        )?;
        Ok(Self {
            declared: Arc::new(declared),
            delta_context,
            identity: QueryAuthorityIdentity::fresh(),
            limits: QueryLimits::CANONICAL,
            managed: Arc::new(managed),
            resolved: Arc::new(resolved),
            adapter_authority: OnceLock::new(),
            authority_fingerprint: None,
        })
    }

    /// Build an authority from canonical schema-authority bytes, such as a
    /// generated package embeds or `GET /v3/authority` serves, verified
    /// against `fingerprint`, the 64-hex authority fingerprint they embed (the
    /// domain-separated `typebridge.fingerprint/v1` digest of the authority
    /// content, not a hash of the bytes).
    ///
    /// No generated package is needed: plans built under the result carry
    /// the same managed semantics as plans built under the package that
    /// embeds the same bytes.
    ///
    /// # Errors
    ///
    /// Returns `schema_authority_fingerprint_invalid` for a malformed
    /// fingerprint, the authority decode diagnostic, or
    /// `schema_authority_fingerprint_mismatch` when the bytes are not the
    /// ones `fingerprint` names, and `unsupported_semantic_profile` as
    /// [`Self::from_verified_schema_authority`] does.
    pub fn from_schema_authority(bytes: &[u8], fingerprint: &str) -> Result<Self, Diagnostic> {
        let verified = verify_schema_authority(bytes, fingerprint)?;
        Self::from_verified_schema_authority(&verified)
    }

    /// Build an authority from an already verified schema authority,
    /// retaining its fingerprint.
    ///
    /// # Errors
    ///
    /// Returns `unsupported_semantic_profile` for a profile no generated
    /// package connects with, including the retired `typedb-3.12.1/v1`.
    pub fn from_verified_schema_authority(
        verified: &type_bridge_schema::VerifiedSchemaAuthority,
    ) -> Result<Self, Diagnostic> {
        require_selectable_profile(verified.semantic_profile().id())?;
        // The verified views are reused as they are, not recomputed.
        let declared = verified.shared_declared_schema();
        let delta_context = ManagedDeltaContext::new(
            verified.managed_scope().id().clone(),
            verified.semantic_profile().id().clone(),
            declared.required_capabilities().clone(),
        );
        debug_assert_eq!(
            type_bridge_schema::managed_schema_state(&declared, &delta_context)
                .ok()
                .as_ref(),
            Some(verified.managed_state()),
            "a verified authority's managed state is the one its declaration derives"
        );
        Ok(Self {
            declared,
            delta_context,
            identity: QueryAuthorityIdentity::fresh(),
            limits: QueryLimits::CANONICAL,
            managed: Arc::new(verified.managed_state().clone()),
            resolved: Arc::new(verified.resolved_schema().clone()),
            adapter_authority: OnceLock::new(),
            authority_fingerprint: Some(verified.authority_fingerprint().digest().to_hex().into()),
        })
    }

    /// The 64-hex authority fingerprint embedded in the canonical bytes this
    /// authority was built from, comparable with a proxy's
    /// `GET /v3/authority/fingerprint`; `None` when it was built from
    /// declared-schema bytes alone.
    #[must_use]
    pub fn authority_fingerprint(&self) -> Option<&str> {
        self.authority_fingerprint.as_deref()
    }

    /// Author, decode, and validate every plan of this authority under
    /// `limits` instead of the canonical defaults.
    ///
    /// The caller admits untrusted values with [`QueryLimits::validate`]
    /// first.
    #[must_use]
    pub fn with_limits(mut self, limits: QueryLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Derive a distinct authority over the same schema that holds its plans
    /// to `limits`.
    ///
    /// The result has a fresh identity: handles and plans authored under one
    /// limits policy cannot be replayed under another.
    #[must_use]
    pub fn rebound_with_limits(&self, limits: QueryLimits) -> Self {
        Self {
            declared: Arc::clone(&self.declared),
            delta_context: self.delta_context.clone(),
            identity: QueryAuthorityIdentity::fresh(),
            limits,
            managed: Arc::clone(&self.managed),
            resolved: Arc::clone(&self.resolved),
            adapter_authority: self.adapter_authority.clone(),
            authority_fingerprint: self.authority_fingerprint.clone(),
        }
    }

    /// Return the limits plans of this authority are held to.
    #[must_use]
    pub const fn limits(&self) -> QueryLimits {
        self.limits
    }

    /// Borrow the validation context this authority represents.
    #[must_use]
    pub fn context(&self) -> MigrationAssertionValidationContext<'_> {
        MigrationAssertionValidationContext::new(&self.resolved, &self.managed)
    }

    /// Return the opaque identity of this exact authority instance.
    #[must_use]
    pub fn identity(&self) -> QueryAuthorityIdentity {
        self.identity.clone()
    }
}

/// Decode canonical schema-authority bytes and verify they are the ones
/// `fingerprint` (64 lowercase hex characters) names.
///
/// Every SDK entry that builds a plan authority from downloaded bytes uses
/// this one check.
///
/// # Errors
///
/// Returns `schema_authority_fingerprint_invalid`, the authority decode
/// diagnostic, or `schema_authority_fingerprint_mismatch`.
pub fn verify_schema_authority(
    bytes: &[u8],
    fingerprint: &str,
) -> Result<type_bridge_schema::VerifiedSchemaAuthority, Diagnostic> {
    if !is_authority_fingerprint(fingerprint) {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "schema_authority_fingerprint_invalid",
            "a schema authority fingerprint is 64 lowercase hexadecimal characters",
        ));
    }
    if bytes.len() > type_bridge_schema::MAX_SCHEMA_AUTHORITY_BYTES {
        return Err(failure(
            DiagnosticCategory::ResourceLimit,
            "schema_authority_too_large",
            "schema authority exceeds the canonical byte ceiling",
        ));
    }
    let verified = type_bridge_schema::decode_schema_authority(
        bytes,
        &type_bridge_schema::schema_authority_capability_vocabulary(),
    )
    .map_err(|error| {
        error.contract().cloned().unwrap_or_else(|| {
            failure(
                DiagnosticCategory::InvalidContract,
                "schema_authority_invalid",
                "the bytes are not a verifiable canonical schema authority",
            )
        })
    })?;
    if verified.authority_fingerprint().digest().to_hex() != fingerprint {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "schema_authority_fingerprint_mismatch",
            "the schema authority bytes do not match the expected fingerprint",
        ));
    }
    Ok(verified)
}

/// Read a `GET /v3/authority/fingerprint` body: exactly
/// `{"fingerprint":"<64 lowercase hex>"}`, with no other or repeated key.
#[must_use]
pub fn decode_authority_fingerprint(body: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        fingerprint: String,
    }
    let decoded: Body = serde_json::from_slice(body).ok()?;
    is_authority_fingerprint(&decoded.fingerprint).then_some(decoded.fingerprint)
}

fn is_authority_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Plans run only on a profile some generated package connects with. A
/// retired profile keeps its defaults for migration replay alone.
fn require_selectable_profile(profile: &SemanticProfileId) -> Result<(), Diagnostic> {
    if type_bridge_core_lib::version::GeneratedPackageRelease::for_profile(profile.as_str())
        .is_none()
    {
        return Err(failure(
            DiagnosticCategory::UnsupportedCapability,
            "unsupported_semantic_profile",
            "semantic profile is not supported by this release",
        )
        .with_detail("semantic_profile", profile.as_str().to_owned()));
    }
    Ok(())
}

fn schema_rejected() -> Diagnostic {
    failure(
        DiagnosticCategory::InvalidContract,
        "query_prepared_schema_rejected",
        "the declared schema does not resolve under this profile",
    )
}

fn cancelled() -> Diagnostic {
    failure(
        DiagnosticCategory::Cancelled,
        "provider_cancelled",
        "provider answer processing was cancelled",
    )
}

pub(crate) fn check_authority_cancellation(
    cancellation: &crate::session::backend::AnswerCancellation,
) -> Result<(), Diagnostic> {
    if cancellation.is_cancelled() {
        Err(cancelled())
    } else {
        Ok(())
    }
}

pub(crate) async fn await_authority_stage<F>(
    future: F,
    deadline: Option<std::time::Instant>,
    cancellation: &crate::session::backend::AnswerCancellation,
) -> Result<F::Output, Diagnostic>
where
    F: Future,
{
    check_authority_cancellation(cancellation)?;
    tokio::pin!(future);
    let output = match deadline {
        Some(deadline) => {
            let timeout = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline));
            tokio::pin!(timeout);
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(cancelled()),
                _ = &mut timeout => return Err(deadline_exceeded()),
                output = &mut future => output,
            }
        }
        None => {
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(cancelled()),
                output = &mut future => output,
            }
        }
    };
    check_authority_cancellation(cancellation)?;
    if deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
        return Err(deadline_exceeded());
    }
    Ok(output)
}

/// Verify the one global managed control row inside the same schema-fenced
/// transaction that will execute a plan.
#[doc(hidden)]
pub async fn verify_managed_query_control_scope(
    transaction: &mut Transaction,
    expected_scope: &ManagedScopeId,
    deadline: Option<std::time::Instant>,
    cancellation: &crate::session::backend::AnswerCancellation,
) -> Result<(), Diagnostic> {
    verify_query_control_scope(
        transaction,
        expected_scope,
        deadline,
        cancellation,
        managed_control_plans(false)?,
    )
    .await
}

/// Validate retained old authority only while detecting a pending journal import.
#[doc(hidden)]
pub async fn verify_import_pending_query_control_scope(
    transaction: &mut Transaction,
    expected_scope: &ManagedScopeId,
    current_schema_present: bool,
    deadline: Option<std::time::Instant>,
    cancellation: &crate::session::backend::AnswerCancellation,
) -> Result<(), Diagnostic> {
    let pending =
        query_import_pending(transaction, current_schema_present, deadline, cancellation).await?;
    verify_query_control_scope(
        transaction,
        expected_scope,
        deadline,
        cancellation,
        managed_control_plans(pending)?,
    )
    .await
}

/// Whether the old authority is still needed before a current mirror exists.
/// New authority remnants without a valid current row cannot revive the old fence.
#[doc(hidden)]
pub async fn query_import_pending(
    transaction: &mut Transaction,
    current_schema_present: bool,
    deadline: Option<std::time::Instant>,
    cancellation: &crate::session::backend::AnswerCancellation,
) -> Result<bool, Diagnostic> {
    if !current_schema_present {
        return Ok(true);
    }
    let plans = managed_control_plans(false)?;
    let answer = managed_control_answer(transaction, &plans[0], deadline, cancellation).await?;
    if !managed_control_documents(&answer, &plans[0])?.is_empty() {
        return Ok(false);
    }
    for plan in current_authority_presence_plans()? {
        match managed_control_answer(transaction, plan, deadline, cancellation).await? {
            crate::session::staged::PlanAnswer::Exists(false) => {}
            _ => {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "query_prepared_control_invalid",
                    "new managed authority exists without exactly one valid control row",
                ));
            }
        }
    }
    Ok(true)
}

fn current_authority_presence_plans()
-> Result<&'static Vec<type_bridge_contract::query_plan::QueryPlan>, Diagnostic> {
    use type_bridge_contract::{
        id::{TypeId, TypeKind},
        migration_assertion::{AssertionBinding, BindingId, QueryVariable},
        query_plan::{Operation, PlanSpec, QueryOutput, QueryPattern, QueryPlan, Stage},
        reserved::*,
        schema::DocumentId,
        schema_fingerprint::ManagedSemanticSchemaFingerprint,
    };
    static PLANS: LazyLock<Result<Vec<QueryPlan>, Diagnostic>> = LazyLock::new(|| {
        let schema = type_bridge_schema_compat::typeql_to_declared(
            DocumentId::new("current-authority-presence.typeql")?,
            MANAGED_FENCE_SCHEMA_TYPEQL,
        )
        .map_err(|_| {
            failure(
                DiagnosticCategory::InvalidContract,
                "query_prepared_control_invalid",
                "the frozen managed control schema is invalid",
            )
        })?;
        let semantics = ManagedSemanticSchemaFingerprint::compute(
            SemanticProfileId::new("typedb-3.13.6/v1")?,
            MANAGED_FENCE_SCHEMA_TYPEQL.as_bytes(),
        )?;
        [
            MANAGED_CONTROL_ENTITY,
            LEGACY_CUTOVER_ANCHOR_ENTITY,
            DATA_STEP_ENTITY,
        ]
        .into_iter()
        .map(|label| {
            let root = BindingId::new(0)?;
            QueryPlan::new(
                PlanSpec {
                    bindings: vec![AssertionBinding::new(
                        root,
                        QueryVariable::new("authority")?,
                    )],
                    inputs: vec![],
                    given_rows: None,
                    operation: Operation::Exists,
                    pipeline: vec![Stage::Match {
                        patterns: vec![
                            QueryPattern::Isa {
                                binding: root,
                                type_id: TypeId::new(TypeKind::Entity, label)?,
                                include_subtypes: true,
                            }
                            .into(),
                        ],
                    }],
                    output: QueryOutput::Rows { columns: vec![] },
                    managed_semantics: semantics.clone(),
                    functions: vec![],
                },
                &schema,
            )
        })
        .collect()
    });
    PLANS.as_ref().map_err(Clone::clone)
}

async fn verify_query_control_scope(
    transaction: &mut Transaction,
    expected_scope: &ManagedScopeId,
    deadline: Option<std::time::Instant>,
    cancellation: &crate::session::backend::AnswerCancellation,
    plans: &[type_bridge_contract::query_plan::QueryPlan; 2],
) -> Result<(), Diagnostic> {
    let answer = managed_control_answer(transaction, &plans[0], deadline, cancellation).await?;
    let documents = managed_control_documents(&answer, &plans[0])?;
    if documents.len() != 1 {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "query_prepared_control_invalid",
            "the executor database must have exactly one managed control row",
        ));
    }
    let scalar = |key: &str| {
        documents[0]
            .get(key)
            .and_then(provider_scalar)
            .ok_or_else(|| {
                failure(
                    DiagnosticCategory::Integrity,
                    "query_prepared_control_invalid",
                    "the executor managed control row is malformed",
                )
            })
    };
    if scalar("scope")? != expected_scope.as_str() {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "query_prepared_managed_scope_mismatch",
            "the executor database is bound to a different managed scope",
        ));
    }
    let fence = scalar("fence")?;
    let parsed_fence = fence.parse::<u64>().map_err(|_| {
        failure(
            DiagnosticCategory::Integrity,
            "query_prepared_control_invalid",
            "the executor managed fence is not a canonical unsigned integer",
        )
    })?;
    if parsed_fence == 0 || parsed_fence.to_string() != fence {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "query_prepared_control_invalid",
            "the executor managed fence is not a canonical unsigned integer",
        ));
    }
    if scalar("state")? != "free" {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "query_prepared_migration_in_progress",
            "the executor database has an active or invalid migration fence",
        ));
    }
    let holder = managed_control_answer(transaction, &plans[1], deadline, cancellation).await?;
    let crate::session::staged::PlanAnswer::Exists(held) = holder else {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "query_prepared_control_invalid",
            "the executor managed holder authority returned an invalid answer",
        ));
    };
    if held {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "query_prepared_migration_in_progress",
            "the executor database has an active or invalid migration fence",
        ));
    }
    if deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
        return Err(deadline_exceeded());
    }
    Ok(())
}

async fn managed_control_answer(
    transaction: &mut Transaction,
    plan: &type_bridge_contract::query_plan::QueryPlan,
    deadline: Option<std::time::Instant>,
    cancellation: &crate::session::backend::AnswerCancellation,
) -> Result<crate::session::staged::PlanAnswer, Diagnostic> {
    let policy = crate::QueryExecutionResourceLimits::default();
    let plan_deadline = deadline.map_or_else(
        || crate::QueryExecutionDeadline::from_timeout_milliseconds(0),
        crate::QueryExecutionDeadline::from_instant,
    );
    let query = transaction.execute_plans(
        std::slice::from_ref(plan),
        &policy,
        cancellation,
        plan_deadline,
    );
    let result = await_authority_stage(query, deadline, cancellation)
        .await?
        .map_err(|error| {
            if matches!(&error, crate::OrmError::Match(error) if matches!(error.category(), ErrorCategory::ResultDecode)) {
                return failure(DiagnosticCategory::Integrity, "query_prepared_control_invalid", "the executor managed control row is malformed");
            }
            failure(
                DiagnosticCategory::Integrity,
                "query_prepared_control_unavailable",
                "the executor could not read managed control authority",
            )
        })?;
    result.into_iter().next().ok_or_else(|| {
        failure(
            DiagnosticCategory::Integrity,
            "query_prepared_control_invalid",
            "the executor managed control returned no answer",
        )
    })
}

fn managed_control_documents(
    answer: &crate::session::staged::PlanAnswer,
    plan: &type_bridge_contract::query_plan::QueryPlan,
) -> Result<Vec<serde_json::Value>, Diagnostic> {
    let invalid = || {
        failure(
            DiagnosticCategory::Integrity,
            "query_prepared_control_invalid",
            "the executor managed control row is malformed",
        )
    };
    answer
        .scalar_rows(plan)
        .map_err(|_| invalid())?
        .into_iter()
        .map(|row| {
            let fields = plan.bindings()[1..]
                .iter()
                .zip(row)
                .map(|(binding, value)| {
                    let type_bridge_contract::value::CanonicalValue::String(value) = value else {
                        return Err(invalid());
                    };
                    Ok((
                        binding.variable().as_str().to_owned(),
                        serde_json::Value::String(value.as_str().to_owned()),
                    ))
                })
                .collect::<Result<serde_json::Map<_, _>, Diagnostic>>()?;
            Ok(serde_json::Value::Object(fields))
        })
        .collect()
}

fn provider_scalar(value: &serde_json::Value) -> Option<&str> {
    match value {
        serde_json::Value::String(value) => Some(value),
        serde_json::Value::Object(value) => value.get("value").and_then(provider_scalar),
        _ => None,
    }
}

pub(crate) fn deadline_exceeded() -> Diagnostic {
    failure(
        DiagnosticCategory::ResourceLimit,
        "transaction_deadline_exceeded",
        "provider transaction deadline expired",
    )
}

fn build_managed_control_plans(
    legacy: bool,
) -> Result<[type_bridge_contract::query_plan::QueryPlan; 2], Diagnostic> {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
    use type_bridge_contract::query_plan::{Operation, PlanSpec, QueryPlan, Stage};
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm, QueryOutput, QueryPattern};
    use type_bridge_contract::reserved::{
        MANAGED_CONTROL_ENTITY, MANAGED_CONTROL_LEASE_FENCE, MANAGED_CONTROL_LEASE_HOLDER,
        MANAGED_CONTROL_LEASE_STATE, MANAGED_CONTROL_SCOPE,
    };
    use type_bridge_contract::schema::DocumentId;
    use type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint;
    use type_bridge_schema_compat::MANAGED_FENCE_SCHEMA_TYPEQL;

    let source = if legacy {
        type_bridge_contract::reserved::IMPORT_LEGACY_MANAGED_FENCE_SCHEMA_TYPEQL
    } else {
        MANAGED_FENCE_SCHEMA_TYPEQL
    };
    let label = |value: &str| {
        if legacy {
            value.replacen(
                type_bridge_contract::reserved::TYPEBRIDGE_INTERNAL_PREFIX,
                type_bridge_contract::reserved::IMPORT_LEGACY_INTERNAL_PREFIX,
                1,
            )
        } else {
            value.to_owned()
        }
    };
    let schema = type_bridge_schema_compat::typeql_to_declared(
        DocumentId::new("managed-control-plans.typeql")?,
        source,
    )
    .map_err(|_| {
        failure(
            DiagnosticCategory::InvalidContract,
            "query_prepared_control_invalid",
            "the frozen managed control schema is invalid",
        )
    })?;
    let semantics = ManagedSemanticSchemaFingerprint::compute(
        SemanticProfileId::new("typedb-3.13.6/v1")?,
        source.as_bytes(),
    )?;
    let read = |columns: &[(&str, &str)], limit: Option<u64>| {
        let root = BindingId::new(0)?;
        let mut bindings = vec![AssertionBinding::new(root, QueryVariable::new("control")?)];
        let mut patterns = vec![
            QueryPattern::Isa {
                binding: root,
                type_id: TypeId::new(TypeKind::Entity, label(MANAGED_CONTROL_ENTITY))?,
                include_subtypes: true,
            }
            .into(),
        ];
        let mut output = Vec::new();
        for (index, (attribute, alias)) in columns.iter().enumerate() {
            let binding = BindingId::new((index + 1) as u16)?;
            bindings.push(AssertionBinding::new(binding, QueryVariable::new(*alias)?));
            patterns.push(
                QueryPattern::Has {
                    owner: root,
                    attribute: binding,
                    attribute_id: AttributeId::new(label(attribute))?,
                }
                .into(),
            );
            output.push(binding);
        }
        let mut pipeline = vec![Stage::Match { patterns }];
        if let Some(rows) = limit {
            // Native truncation requires ordering. Sorting scope preserves the
            // duplicate-row check; a valid control table has only one row.
            pipeline.push(Stage::Sort {
                terms: vec![OrderTerm::new(
                    BindingId::new(1)?,
                    OrderDirection::Ascending,
                )],
            });
            pipeline.push(Stage::Limit { rows });
        }
        QueryPlan::new(
            PlanSpec {
                bindings,
                inputs: vec![],
                given_rows: None,
                operation: if limit.is_some() {
                    Operation::Rows
                } else {
                    Operation::Exists
                },
                pipeline,
                output: QueryOutput::Rows { columns: output },
                managed_semantics: semantics.clone(),
                functions: vec![],
            },
            &schema,
        )
    };
    Ok([
        read(
            &[
                (MANAGED_CONTROL_SCOPE, "scope"),
                (MANAGED_CONTROL_LEASE_FENCE, "fence"),
                (MANAGED_CONTROL_LEASE_STATE, "state"),
            ],
            Some(2),
        )?,
        read(&[(MANAGED_CONTROL_LEASE_HOLDER, "holder")], None)?,
    ])
}

fn managed_control_plans(
    legacy: bool,
) -> Result<&'static [type_bridge_contract::query_plan::QueryPlan; 2], Diagnostic> {
    static CURRENT: LazyLock<Result<[type_bridge_contract::query_plan::QueryPlan; 2], Diagnostic>> =
        LazyLock::new(|| build_managed_control_plans(false));
    static OLD: LazyLock<Result<[type_bridge_contract::query_plan::QueryPlan; 2], Diagnostic>> =
        LazyLock::new(|| build_managed_control_plans(true));
    (if legacy { &OLD } else { &CURRENT })
        .as_ref()
        .map_err(Clone::clone)
}

#[cfg(test)]
mod tests;
