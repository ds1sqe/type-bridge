//! Descriptor managers build native plans under their registry's authority.

use std::sync::Arc;
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::{AssertionRolePlayer, BindingId, ValueComparator};
use type_bridge_contract::query_plan::{
    AttachItem, DeleteItem, DocumentRole, Expr, InsertThing, Operation, Pattern, Stage,
    ThingDocument, WriteReturns,
};
use type_bridge_contract::query_plan::{
    OrderDirection, OrderTerm, QueryOperand, QueryOutput, QueryPattern, ReduceAssignment, Reducer,
};
use type_bridge_contract::schema::{OwnsFactId, SchemaFactId};
use type_bridge_contract::value::CanonicalValue;

use crate::_descriptor::TypeDescriptorRef;
use crate::_dynamic::{
    DynamicAggregate, DynamicAttributeMap, DynamicComparisonOp, DynamicExpr,
    DynamicRolePlayerInput, DynamicSort,
};
use crate::_registry::DescriptorRegistry;
use crate::error::{OrmError, Result};
use crate::expr::SortDir;
use crate::match_request::{MatchError, PlanFetchStack};

use super::authority::PlanAuthority;
use super::reference::{Reference, ReferenceIdentity, reference_binding};
use super::{BuiltPlan, PlanDraft, ValueTransport};

/// Shared across owned and borrowed forms of one registry-backed manager.
#[derive(Clone)]
pub(crate) struct ManagerPlans {
    pub(crate) registry: Arc<DescriptorRegistry>,
    pub(crate) transport: ValueTransport,
    authority: Option<Arc<PlanAuthority>>,
}

/// Explicit match source shared by reads and mutations.
#[derive(Clone, Copy)]
pub(crate) enum ManagerSelection<'a> {
    Iid(&'a str),
    Filter(&'a [DynamicExpr]),
}

pub(crate) fn orm_error(code: ErrorCode, message: &'static str) -> OrmError {
    MatchError::new(code, message).into()
}

pub(crate) fn diagnostic(error: Diagnostic) -> OrmError {
    MatchError::new(error.code(), "Manager plan construction failed").into()
}

pub(crate) fn canonical(value: &crate::AttributeValue) -> Result<CanonicalValue> {
    // Dynamic callers may spell a duration in any valid ISO-8601 form; fold it
    // losslessly (months, days and time stay separate) as native match inputs do.
    if let crate::AttributeValue::Duration(spelling) = value {
        return crate::match_request::result_validation::native_duration(spelling)
            .map(CanonicalValue::Duration)
            .ok_or_else(|| {
                orm_error(
                    ErrorCode::MANAGER_VALUE_INVALID,
                    "A manager value is outside its canonical scalar domain",
                )
            });
    }
    crate::runtime_projection::canonical_attribute_value(value).map_err(|_| {
        orm_error(
            ErrorCode::MANAGER_VALUE_INVALID,
            "A manager value is outside its canonical scalar domain",
        )
    })
}

impl ManagerPlans {
    pub(crate) fn new(registry: Arc<DescriptorRegistry>) -> Self {
        Self {
            registry,
            transport: ValueTransport::Given,
            authority: None,
        }
    }

    pub(crate) fn with_query_limits(
        mut self,
        limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Self {
        if let (Some(limits), Some(installed)) =
            (limits, self.registry.installed_schema_authority())
        {
            self.authority = Some(Arc::new(
                installed
                    .plan_authority()
                    .clone()
                    .with_query_limits(Arc::clone(limits)),
            ));
        }
        self
    }

    pub(crate) fn authority(&self) -> Result<&PlanAuthority> {
        if let Some(authority) = &self.authority {
            return Ok(authority);
        }
        let installed = self.registry.installed_schema_authority().ok_or_else(|| {
            orm_error(
                ErrorCode::MANAGER_PLAN_AUTHORITY_UNAVAILABLE,
                "A registry-backed manager requires installed schema authority",
            )
        })?;
        Ok(installed.plan_authority())
    }

    pub(crate) fn type_id(&self, name: &str) -> Result<TypeId> {
        self.authority()?;
        let kind = match self
            .registry
            .get(name)
            .ok_or_else(|| OrmError::DescriptorNotFound(name.into()))?
        {
            TypeDescriptorRef::Entity(_) => TypeKind::Entity,
            TypeDescriptorRef::Relation(_) => TypeKind::Relation,
        };
        TypeId::new(kind, name).map_err(diagnostic)
    }

    fn attributes(&self, type_id: &TypeId) -> Result<TypeDescriptorRef> {
        self.registry
            .get(type_id.label().as_str())
            .ok_or_else(|| OrmError::DescriptorNotFound(type_id.label().as_str().into()))
    }

    fn attribute(&self, type_id: &TypeId, name: &str) -> Result<AttributeId> {
        let descriptor = self
            .registry
            .get(type_id.label().as_str())
            .ok_or_else(|| OrmError::DescriptorNotFound(type_id.label().as_str().into()))?;
        let attribute = match &descriptor {
            TypeDescriptorRef::Entity(descriptor) => descriptor.attribute(name),
            TypeDescriptorRef::Relation(descriptor) => descriptor.attribute(name),
        }
        .ok_or_else(|| {
            orm_error(
                ErrorCode::MANAGER_FIELD_UNKNOWN,
                "The manager field is absent from its descriptor",
            )
        })?;
        AttributeId::new(&attribute.attr_name).map_err(diagnostic)
    }

    fn ownership(&self, type_id: &TypeId, name: &str) -> Result<OwnsFactId> {
        let attribute = self.attribute(type_id, name)?;
        let installed = self
            .registry
            .installed_schema_authority()
            .expect("authority checked");
        let effective = installed
            .resolved()
            .types()
            .get(type_id)
            .and_then(|model| model.owns().get(&attribute))
            .ok_or_else(|| {
                orm_error(
                    ErrorCode::MANAGER_FIELD_AUTHORITY_MISMATCH,
                    "The manager field is absent from schema authority",
                )
            })?;
        match effective.origin().declared() {
            SchemaFactId::Owns(id) => Ok(id.clone()),
            _ => Err(orm_error(
                ErrorCode::MANAGER_FIELD_AUTHORITY_MISMATCH,
                "The field has invalid declaring authority",
            )),
        }
    }

    fn role(&self, type_id: &TypeId, name: &str) -> Result<RoleId> {
        let installed = self
            .registry
            .installed_schema_authority()
            .expect("authority checked");
        installed
            .resolved()
            .types()
            .get(type_id)
            .and_then(|model| {
                model
                    .relates()
                    .keys()
                    .find(|role| role.label().as_str() == name)
            })
            .cloned()
            .ok_or_else(|| {
                orm_error(
                    ErrorCode::MANAGER_ROLE_UNKNOWN,
                    "The manager role is absent from schema authority",
                )
            })
    }

    pub(crate) fn document_roles(&self, type_id: &TypeId) -> Result<Vec<DocumentRole>> {
        let installed = self
            .registry
            .installed_schema_authority()
            .expect("authority checked");
        let model = installed.resolved().types().get(type_id).ok_or_else(|| {
            orm_error(
                ErrorCode::MANAGER_TYPE_UNKNOWN,
                "The manager type is absent from schema authority",
            )
        })?;
        Ok(model
            .relates()
            .keys()
            .cloned()
            .map(|role| DocumentRole::new(role, false))
            .collect())
    }

    fn fields(
        &self,
        type_id: &TypeId,
        attributes: &DynamicAttributeMap,
    ) -> Result<Vec<(OwnsFactId, CanonicalValue)>> {
        attributes
            .iter()
            .map(|(name, value)| Ok((self.ownership(type_id, name)?, canonical(value)?)))
            .collect()
    }

    fn field_pattern(
        &self,
        draft: &mut PlanDraft,
        owner: BindingId,
        type_id: &TypeId,
        name: &str,
    ) -> Result<(BindingId, QueryPattern)> {
        let attribute = draft.bind("field").map_err(diagnostic)?;
        Ok((
            attribute,
            QueryPattern::Has {
                owner,
                attribute,
                attribute_id: self.attribute(type_id, name)?,
            },
        ))
    }

    fn links(
        &self,
        relation: BindingId,
        type_id: &TypeId,
        player: AssertionRolePlayer,
        include_subtypes: bool,
    ) -> Result<QueryPattern> {
        let schema = self
            .registry
            .installed_schema_authority()
            .expect("authority checked")
            .resolved();
        let model = &schema.types()[type_id];
        let mut branches = Vec::new();
        for candidate in
            std::iter::once(type_id).chain(model.subtypes().iter().filter(|_| include_subtypes))
        {
            let roles = schema.types()[candidate]
                .relates()
                .iter()
                .filter(|(role, effective)| {
                    *role == player.role() || effective.replaced_roles().contains(player.role())
                })
                .map(|(role, _)| role);
            let before = branches.len();
            for role in roles {
                branches.push(vec![QueryPattern::Links {
                    include_subtypes: false,
                    relation,
                    relation_id: candidate.clone(),
                    players: vec![AssertionRolePlayer::new(role.clone(), player.player())],
                }]);
            }
            if branches.len() == before {
                return Err(OrmError::ExecutionDiagnostic(Box::new(
                    type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic::internal_failure(
                    ),
                )));
            }
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap().pop().unwrap())
        } else {
            Ok(QueryPattern::Or { branches })
        }
    }

    fn expression(
        &self,
        draft: &mut PlanDraft,
        thing: BindingId,
        type_id: &TypeId,
        expression: &DynamicExpr,
        include_subtypes: bool,
    ) -> Result<Vec<QueryPattern>> {
        Ok(match expression {
            DynamicExpr::Compare {
                attr_name,
                operator,
                value,
            } => {
                let (attribute, has) = self.field_pattern(draft, thing, type_id, attr_name)?;
                let right = draft.value(canonical(value)?).map_err(diagnostic)?;
                draft
                    .mark_literal_comparison(attribute, "filter_value")
                    .map_err(diagnostic)?;
                let comparator = match operator {
                    DynamicComparisonOp::Eq => ValueComparator::Equal,
                    DynamicComparisonOp::Neq => ValueComparator::NotEqual,
                    DynamicComparisonOp::Gt => ValueComparator::Greater,
                    DynamicComparisonOp::Gte => ValueComparator::GreaterOrEqual,
                    DynamicComparisonOp::Lt => ValueComparator::Less,
                    DynamicComparisonOp::Lte => ValueComparator::LessOrEqual,
                    DynamicComparisonOp::Contains => ValueComparator::Contains,
                    DynamicComparisonOp::Like => ValueComparator::Like,
                    DynamicComparisonOp::StartsWith => ValueComparator::StartsWith,
                    DynamicComparisonOp::EndsWith => ValueComparator::EndsWith,
                };
                vec![
                    has,
                    QueryPattern::Value {
                        comparator,
                        left: QueryOperand::Binding { binding: attribute },
                        right,
                    },
                ]
            }
            DynamicExpr::Iid { iid } => {
                if !type_bridge_contract::id::is_canonical_thing_iid(iid) {
                    return Err(orm_error(
                        ErrorCode::QUERY_PLAN_INVALID_IID,
                        "Manager IID filters require a canonical IID",
                    ));
                }
                draft.mark_iid_binding(thing, false);
                vec![QueryPattern::Iid {
                    binding: thing,
                    iid: QueryOperand::Literal {
                        value: CanonicalValue::String(
                            type_bridge_contract::value::CanonicalString::new(iid)
                                .map_err(diagnostic)?,
                        ),
                    },
                }]
            }
            DynamicExpr::IsNull { attr_name, is_null } => {
                let (_, has) = self.field_pattern(draft, thing, type_id, attr_name)?;
                if *is_null {
                    vec![QueryPattern::Not {
                        patterns: vec![has],
                    }]
                } else {
                    vec![has]
                }
            }
            DynamicExpr::And { exprs } => {
                let mut patterns = Vec::new();
                for child in exprs {
                    patterns.extend(self.expression(
                        draft,
                        thing,
                        type_id,
                        child,
                        include_subtypes,
                    )?);
                }
                patterns
            }
            DynamicExpr::Or { exprs } => vec![QueryPattern::Or {
                branches: exprs
                    .iter()
                    .map(|child| self.expression(draft, thing, type_id, child, include_subtypes))
                    .collect::<Result<_>>()?,
            }],
            DynamicExpr::Not { expr } => vec![QueryPattern::Not {
                patterns: self.expression(draft, thing, type_id, expr, include_subtypes)?,
            }],
            DynamicExpr::RolePlayer { role_name, expr } => {
                let role = self.role(type_id, role_name)?;
                let installed = self
                    .registry
                    .installed_schema_authority()
                    .expect("authority checked");
                let accepted = installed.resolved().roles().get(&role).ok_or_else(|| {
                    orm_error(
                        ErrorCode::MANAGER_ROLE_UNKNOWN,
                        "The manager role has no player authority",
                    )
                })?;
                let player = draft.bind("player").map_err(diagnostic)?;
                draft.mark_iid_binding(player, true);
                let mut branches = Vec::new();
                for candidate in accepted.accepted_players() {
                    let mut branch = vec![
                        QueryPattern::Isa {
                            binding: player,
                            type_id: candidate.clone(),
                            include_subtypes: false,
                        },
                        self.links(
                            thing,
                            type_id,
                            AssertionRolePlayer::new(role.clone(), player),
                            include_subtypes,
                        )?,
                    ];
                    branch.extend(self.expression(draft, player, candidate, expr, false)?);
                    branches.push(branch);
                }
                vec![QueryPattern::Or { branches }]
            }
        })
    }

    fn select(
        &self,
        draft: &mut PlanDraft,
        root: BindingId,
        type_id: &TypeId,
        selection: ManagerSelection<'_>,
        include_subtypes: bool,
        patterns: &mut Vec<Pattern>,
    ) -> Result<()> {
        match selection {
            ManagerSelection::Iid(iid) => draft.push_initial_root_iid(patterns, root, iid),
            ManagerSelection::Filter(expressions) => {
                for expression in expressions {
                    if let DynamicExpr::Iid { iid } = expression {
                        draft.push_initial_root_iid(patterns, root, iid);
                    } else {
                        patterns.extend(
                            self.expression(draft, root, type_id, expression, include_subtypes)?
                                .into_iter()
                                .map(Pattern::Read),
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn read(
        &self,
        name: &str,
        exact: bool,
        expressions: &[DynamicExpr],
        sorts: &[DynamicSort],
        limit: Option<u64>,
        offset: Option<u64>,
        role_filters: &[DynamicRolePlayerInput],
        terminal: ReadTerminal,
    ) -> Result<ManagerRead> {
        let type_id = self.type_id(name)?;
        let exact = exact && !self.attributes(&type_id)?.is_abstract();
        let mut draft = self.authority()?.draft(self.transport);
        let root = draft.bind("root").map_err(diagnostic)?;
        let mut patterns = vec![Pattern::Read(QueryPattern::Isa {
            binding: root,
            type_id: type_id.clone(),
            include_subtypes: !exact,
        })];
        self.select(
            &mut draft,
            root,
            &type_id,
            ManagerSelection::Filter(expressions),
            !exact,
            &mut patterns,
        )?;
        for (role, player) in
            self.player_bindings(&mut draft, &type_id, role_filters, !exact, &mut patterns)?
        {
            patterns.push(
                self.links(
                    root,
                    &type_id,
                    AssertionRolePlayer::new(role, player),
                    !exact,
                )?
                .into(),
            );
        }
        let mut terms = Vec::new();
        for sort in sorts {
            let (attribute, direction) = match sort {
                DynamicSort::Attribute {
                    attr_name,
                    direction,
                } => {
                    let (attribute, has) =
                        self.field_pattern(&mut draft, root, &type_id, attr_name)?;
                    patterns.push(has.into());
                    (attribute, direction)
                }
                DynamicSort::RolePlayerAttribute {
                    role_name,
                    attr_name,
                    direction,
                } => {
                    let role = self.role(&type_id, role_name)?;
                    let installed = self
                        .registry
                        .installed_schema_authority()
                        .expect("authority checked");
                    let accepted = installed.resolved().roles().get(&role).ok_or_else(|| {
                        orm_error(
                            ErrorCode::MANAGER_ROLE_UNKNOWN,
                            "The manager role has no player authority",
                        )
                    })?;
                    let player = draft.bind("sortplayer").map_err(diagnostic)?;
                    let attribute = draft.bind("sortfield").map_err(diagnostic)?;
                    let mut branches = Vec::new();
                    for candidate in accepted.accepted_players() {
                        if let Ok(attribute_id) = self.attribute(candidate, attr_name) {
                            branches.push(vec![
                                QueryPattern::Isa {
                                    binding: player,
                                    type_id: candidate.clone(),
                                    include_subtypes: false,
                                },
                                self.links(
                                    root,
                                    &type_id,
                                    AssertionRolePlayer::new(role.clone(), player),
                                    !exact,
                                )?,
                                QueryPattern::Has {
                                    owner: player,
                                    attribute,
                                    attribute_id,
                                },
                            ]);
                        }
                    }
                    if branches.is_empty() {
                        return Err(orm_error(
                            ErrorCode::MANAGER_FIELD_UNKNOWN,
                            "No role player owns the requested sort field",
                        ));
                    }
                    patterns.push(QueryPattern::Or { branches }.into());
                    (attribute, direction)
                }
            };
            terms.push(OrderTerm::new(
                attribute,
                match direction {
                    SortDir::Asc => OrderDirection::Ascending,
                    SortDir::Desc => OrderDirection::Descending,
                },
            ));
        }
        let mut pipeline = Vec::new();
        let output = match terminal {
            ReadTerminal::Fetch | ReadTerminal::Identity => {
                if limit.is_some() || offset.is_some() || !terms.is_empty() {
                    let iid = draft.bind("identity").map_err(diagnostic)?;
                    patterns.push(Pattern::Let {
                        binding: iid,
                        expr: Expr::Iid { binding: root },
                    });
                    terms.push(OrderTerm::new(iid, OrderDirection::Ascending));
                }
                pipeline.push(Stage::Match { patterns });
                let mut retained = vec![root];
                retained.extend(terms.iter().map(OrderTerm::binding));
                retained.sort();
                retained.dedup();
                pipeline.push(Stage::Select { bindings: retained });
                pipeline.push(Stage::Distinct);
                if !terms.is_empty() {
                    pipeline.push(Stage::Sort { terms });
                }
                if let Some(offset) = offset.filter(|offset| *offset != 0) {
                    pipeline.push(Stage::Offset { rows: offset });
                }
                if let Some(limit) = limit {
                    pipeline.push(Stage::Limit { rows: limit });
                }
                QueryOutput::Rows {
                    columns: vec![root],
                }
            }
            // A count projects its distinct roots; the lowered plan counts
            // them on the server, as every read plan's count does.
            ReadTerminal::Count => {
                pipeline.extend([
                    Stage::Match { patterns },
                    Stage::Select {
                        bindings: vec![root],
                    },
                    Stage::Distinct,
                ]);
                QueryOutput::Rows { columns: vec![] }
            }
            ReadTerminal::Exists => {
                pipeline.extend([
                    Stage::Match { patterns },
                    Stage::Select {
                        bindings: vec![root],
                    },
                    Stage::Distinct,
                ]);
                QueryOutput::Rows {
                    columns: vec![root],
                }
            }
        };
        let plan = draft
            .finish(
                self.authority()?,
                pipeline,
                match terminal {
                    ReadTerminal::Exists => Operation::Exists,
                    ReadTerminal::Count => Operation::Count,
                    ReadTerminal::Fetch | ReadTerminal::Identity => Operation::Rows,
                },
                output,
            )
            .map_err(diagnostic)?;
        if matches!(terminal, ReadTerminal::Fetch) {
            let descriptor = self.registry.descriptor_id(name).ok_or_else(|| {
                orm_error(
                    ErrorCode::MANAGER_TYPE_UNKNOWN,
                    "The manager descriptor is absent from its registry",
                )
            })?;
            let stack = crate::match_request::plan_fetch_stack::build_unique_plan_fetch_stack(
                &self.registry,
                plan.local(),
                &[(root, descriptor)],
            )
            .map_err(diagnostic)?;
            Ok(ManagerRead::Fetch(stack))
        } else {
            Ok(ManagerRead::Scalar { plan })
        }
    }

    fn player_bindings(
        &self,
        draft: &mut PlanDraft,
        type_id: &TypeId,
        players: &[DynamicRolePlayerInput],
        include_subtypes: bool,
        patterns: &mut Vec<Pattern>,
    ) -> Result<Vec<(RoleId, BindingId)>> {
        let mut links = Vec::new();
        for (index, player) in players.iter().enumerate() {
            let candidate = self.type_id(&player.player_type_name)?;
            let installed = self
                .registry
                .installed_schema_authority()
                .expect("authority checked");
            let model = installed
                .resolved()
                .types()
                .get(&candidate)
                .ok_or_else(|| {
                    orm_error(
                        ErrorCode::MANAGER_TYPE_UNKNOWN,
                        "Role-player type is absent from schema authority",
                    )
                })?;
            let mut candidates = vec![candidate.clone()];
            if include_subtypes {
                candidates.extend(model.subtypes().iter().cloned());
            }
            let key_attribute = player
                .key
                .as_ref()
                .map(|(name, _)| self.attribute(&candidate, name))
                .transpose()?;
            let identity = match (&player.iid, &player.key, &key_attribute) {
                (Some(iid), _, _) => ReferenceIdentity::Iid(iid),
                (None, Some((_, value)), Some(attribute)) => ReferenceIdentity::Key {
                    attribute,
                    value: canonical(value)?,
                },
                _ => {
                    return Err(orm_error(
                        ErrorCode::MANAGER_PLAYER_IDENTITY_MISSING,
                        "A role player requires an IID or key",
                    ));
                }
            };
            let binding = reference_binding(
                draft,
                &Reference {
                    candidates: &candidates,
                    identity,
                },
                patterns,
            )
            .map_err(diagnostic)?;
            let role = self.role(type_id, &player.role_name)?;
            if !players[..index].contains(player) {
                links.push((role, binding));
            }
        }
        Ok(links)
    }

    pub(crate) fn insert(
        &self,
        name: &str,
        attributes: &DynamicAttributeMap,
        players: &[DynamicRolePlayerInput],
        put: bool,
        exact_players: bool,
        returning: bool,
    ) -> Result<BuiltPlan> {
        let type_id = self.type_id(name)?;
        let mut draft = self.authority()?.draft(self.transport);
        let root = draft.bind("root").map_err(diagnostic)?;
        let mut patterns = Vec::new();
        let links =
            self.player_bindings(&mut draft, &type_id, players, !exact_players, &mut patterns)?;
        let fields = self
            .fields(&type_id, attributes)?
            .into_iter()
            .map(|(field, value)| Ok((field, draft.value(value).map_err(diagnostic)?)))
            .collect::<Result<_>>()?;
        let thing = InsertThing {
            binding: root,
            type_id: type_id.clone(),
            fields,
            players: links,
        };
        let mut pipeline = Vec::new();
        if !patterns.is_empty() {
            pipeline.push(Stage::Match { patterns });
        }
        pipeline.push(if put {
            Stage::Put {
                things: vec![thing],
                include_subtypes: true,
            }
        } else {
            Stage::Insert {
                things: vec![thing],
            }
        });
        pipeline.push(Stage::Select {
            bindings: vec![root],
        });
        pipeline.push(Stage::Distinct);
        if returning {
            pipeline.push(Stage::Fetch(ThingDocument::new(
                root,
                self.returning_roles(&type_id, !put)?,
            )));
        }
        draft
            .finish_caller_write(
                self.authority()?,
                pipeline,
                Operation::Write {
                    returns: WriteReturns::Rows,
                },
                QueryOutput::Rows {
                    columns: if returning { vec![] } else { vec![root] },
                },
            )
            .map_err(diagnostic)
    }

    pub(crate) fn single_write(
        &self,
        name: &str,
        kind: super::bulk_write::WriteKind,
        iid: Option<&str>,
        attributes: &DynamicAttributeMap,
        players: &[DynamicRolePlayerInput],
    ) -> Result<BuiltPlan> {
        use super::bulk_write::WriteKind;
        match kind {
            WriteKind::Insert => self.insert(name, attributes, players, false, false, true),
            WriteKind::PartialPut if self.type_id(name)?.kind() == TypeKind::Entity => {
                self.entity_put(name, attributes, false)
            }
            WriteKind::PartialPut => self.insert(name, attributes, players, true, false, true),
            WriteKind::Put => self.keyed_put(name, attributes, players, true),
            WriteKind::Update | WriteKind::PartialUpdate => self
                .update_with_output(
                    name,
                    iid,
                    attributes,
                    players,
                    kind == WriteKind::Update,
                    true,
                )?
                .ok_or_else(|| {
                    orm_error(
                        ErrorCode::MANAGER_PLAN_INVARIANT,
                        "Returning write requires a plan",
                    )
                }),
            _ => Err(orm_error(
                ErrorCode::MANAGER_WRITE_OPERATION,
                "Single dynamic writes require insert, put or update",
            )),
        }
    }

    pub(crate) fn update_key_checks(
        &self,
        name: &str,
        items: &[(String, DynamicAttributeMap)],
    ) -> Result<Vec<(usize, BuiltPlan)>> {
        let type_id = self.type_id(name)?;
        let descriptors = self.attributes(&type_id)?;
        let mut checks = Vec::new();
        for (ordinal, (iid, attributes)) in items.iter().enumerate() {
            let keys = self
                .fields(&type_id, attributes)?
                .into_iter()
                .filter(|(field, _)| {
                    descriptors.owned_attributes().iter().any(|descriptor| {
                        descriptor.is_key()
                            && descriptor.attr_name == field.attribute().label().as_str()
                    })
                })
                .collect::<Vec<_>>();
            if !keys.is_empty() {
                checks.push((
                    ordinal,
                    super::write::mismatched_keys(
                        self.authority()?,
                        self.transport,
                        &type_id,
                        super::write::UpdateSelection::Iid(iid),
                        &keys,
                    )
                    .map_err(diagnostic)?,
                ));
            }
        }
        Ok(checks)
    }

    pub(crate) fn single_write_program(
        &self,
        name: &str,
        kind: super::bulk_write::WriteKind,
        iid: Option<&str>,
        attributes: &DynamicAttributeMap,
        players: &[DynamicRolePlayerInput],
    ) -> Result<ManagerWrite> {
        match self.single_write(name, kind, iid, attributes, players) {
            Ok(plan) => Ok(ManagerWrite::One(plan)),
            Err(OrmError::Match(error))
                if super::bulk_write::forces_pieces_code(error.code().as_str()) =>
            {
                self.write_rows(name, kind, &[(iid, attributes, players)], true)
                    .map(ManagerWrite::Pieces)
            }
            Err(error) => Err(error),
        }
    }

    fn keyed_put(
        &self,
        name: &str,
        attributes: &DynamicAttributeMap,
        players: &[DynamicRolePlayerInput],
        exact: bool,
    ) -> Result<BuiltPlan> {
        let type_id = self.type_id(name)?;
        let fields = self.fields(&type_id, attributes)?;
        let descriptors = self.attributes(&type_id)?;
        let mut keys = Vec::new();
        let mut attached = Vec::new();
        let mut cleared = std::collections::BTreeSet::new();
        for (field, value) in fields {
            if descriptors.owned_attributes().iter().any(|attribute| {
                attribute.is_key() && attribute.attr_name == field.attribute().label().as_str()
            }) {
                keys.push((field, value));
            } else {
                cleared.insert(field.clone());
                attached.push((field, value));
            }
        }
        if keys.is_empty() {
            return self.insert(name, attributes, players, !exact, exact, true);
        }
        if exact {
            for attribute in descriptors
                .owned_attributes()
                .iter()
                .filter(|attribute| !attribute.is_key())
            {
                cleared.insert(self.ownership(&type_id, &attribute.attr_name)?);
            }
        }
        let cleared = cleared.into_iter().collect::<Vec<_>>();
        let put = super::put::KeyedPut {
            include_subtypes: !exact,
            return_document: true,
            type_id: &type_id,
            keys: &keys,
            fields: &[],
            cleared: &cleared,
            attached: &attached,
        };
        if type_id.kind() == TypeKind::Entity {
            return super::put::keyed_entity_put(self.authority()?, self.transport, &put)
                .map_err(diagnostic);
        }
        let candidates = players
            .iter()
            .map(|player| self.type_id(&player.player_type_name).map(|id| vec![id]))
            .collect::<Result<Vec<_>>>()?;
        let key_attributes = players
            .iter()
            .zip(&candidates)
            .map(|(player, types)| {
                player
                    .key
                    .as_ref()
                    .map(|(name, _)| self.attribute(&types[0], name))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let references = players
            .iter()
            .zip(&candidates)
            .zip(&key_attributes)
            .map(|((player, candidates), attribute)| {
                let identity = match (&player.iid, &player.key, attribute) {
                    (Some(iid), _, _) => ReferenceIdentity::Iid(iid),
                    (None, Some((_, value)), Some(attribute)) => ReferenceIdentity::Key {
                        attribute,
                        value: canonical(value)?,
                    },
                    _ => {
                        return Err(orm_error(
                            ErrorCode::MANAGER_PLAYER_IDENTITY_MISSING,
                            "A role player requires an IID or key",
                        ));
                    }
                };
                Ok((
                    self.role(&type_id, &player.role_name)?,
                    Reference {
                        candidates,
                        identity,
                    },
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let roles = self
            .document_roles(&type_id)?
            .into_iter()
            .map(|role| role.role)
            .collect::<Vec<_>>();
        super::put::keyed_relation_put(
            self.authority()?,
            self.transport,
            &put,
            super::put::RelationPut {
                players: &references,
                cleared_roles: &roles,
                document_roles: self.returning_roles(&type_id, exact)?,
            },
        )
        .map_err(diagnostic)
    }

    pub(crate) fn entity_put(
        &self,
        name: &str,
        attributes: &DynamicAttributeMap,
        exact: bool,
    ) -> Result<BuiltPlan> {
        self.keyed_put(name, attributes, &[], exact)
    }

    pub(crate) fn key_expressions(
        &self,
        name: &str,
        attributes: &DynamicAttributeMap,
    ) -> Result<Vec<DynamicExpr>> {
        let type_id = self.type_id(name)?;
        Ok(self
            .attributes(&type_id)?
            .owned_attributes()
            .iter()
            .filter(|attribute| attribute.is_key())
            .filter_map(|attribute| {
                attributes
                    .iter()
                    .find(|(name, _)| *name == attribute.attr_name || *name == attribute.field_name)
                    .map(|(_, value)| DynamicExpr::Compare {
                        attr_name: attribute.attr_name.clone(),
                        operator: DynamicComparisonOp::Eq,
                        value: value.clone(),
                    })
            })
            .collect())
    }

    pub(crate) fn delete_identity(
        &self,
        name: &str,
        iid: Option<&str>,
        attributes: &DynamicAttributeMap,
        players: &[DynamicRolePlayerInput],
    ) -> Result<BuiltPlan> {
        if let Some(iid) = iid {
            return self.delete(name, iid, false, false);
        }
        let type_id = self.type_id(name)?;
        let keys = self.key_expressions(name, attributes)?;
        if keys.is_empty() && players.is_empty() {
            return Err(orm_error(
                ErrorCode::MANAGER_IDENTITY_MISSING,
                "Deletion requires an IID, key attributes, or role players",
            ));
        }
        let mut draft = self.authority()?.draft(self.transport);
        let root = draft.bind("root").map_err(diagnostic)?;
        let mut patterns = vec![
            QueryPattern::Isa {
                binding: root,
                type_id: type_id.clone(),
                include_subtypes: true,
            }
            .into(),
        ];
        for key in &keys {
            patterns.extend(
                self.expression(&mut draft, root, &type_id, key, true)?
                    .into_iter()
                    .map(Pattern::Read),
            );
        }
        for (role, player) in
            self.player_bindings(&mut draft, &type_id, players, true, &mut patterns)?
        {
            patterns.push(
                self.links(root, &type_id, AssertionRolePlayer::new(role, player), true)?
                    .into(),
            );
        }
        draft
            .finish(
                self.authority()?,
                vec![
                    Stage::Match { patterns },
                    Stage::Delete {
                        items: vec![DeleteItem::Thing { binding: root }],
                    },
                ],
                Operation::Write {
                    returns: WriteReturns::Matched,
                },
                QueryOutput::Rows { columns: vec![] },
            )
            .map_err(diagnostic)
    }

    pub(crate) fn aggregate(
        &self,
        name: &str,
        expressions: &[DynamicExpr],
        groups: &[String],
        aggregates: &[DynamicAggregate],
    ) -> Result<ManagerRead> {
        let type_id = self.type_id(name)?;
        let mut draft = self.authority()?.draft(self.transport);
        let root = draft.bind("root").map_err(diagnostic)?;
        let mut patterns = vec![Pattern::Read(QueryPattern::Isa {
            binding: root,
            type_id: type_id.clone(),
            include_subtypes: true,
        })];
        for expression in expressions {
            patterns.extend(
                self.expression(&mut draft, root, &type_id, expression, true)?
                    .into_iter()
                    .map(Pattern::Read),
            );
        }
        let mut group_bindings = Vec::new();
        let mut columns = Vec::new();
        let mut keys = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            let (binding, has) = self.field_pattern(&mut draft, root, &type_id, group)?;
            patterns.push(has.into());
            group_bindings.push(binding);
            columns.push(binding);
            keys.push(format!("group{index}"));
        }
        let mut assignments = Vec::new();
        for aggregate in aggregates {
            let reducer = match aggregate.function.as_str() {
                "count" => Reducer::Count,
                "sum" => Reducer::Sum,
                "min" => Reducer::Min,
                "max" => Reducer::Max,
                "mean" => Reducer::Mean,
                "median" => Reducer::Median,
                "std" => Reducer::Std,
                _ => {
                    return Err(orm_error(
                        ErrorCode::MANAGER_REDUCER_UNKNOWN,
                        "The manager aggregate has an unknown reduction",
                    ));
                }
            };
            let input = if let Some(attribute) = &aggregate.attr_name {
                let (binding, has) = self.field_pattern(&mut draft, root, &type_id, attribute)?;
                patterns.push(has.into());
                Some(binding)
            } else if reducer == Reducer::Count {
                None
            } else {
                return Err(orm_error(
                    ErrorCode::MANAGER_REDUCER_INPUT_MISSING,
                    "This manager reduction requires a field",
                ));
            };
            let assigned = draft.bind("reduced").map_err(diagnostic)?;
            assignments.push(ReduceAssignment::new(assigned, reducer, input));
            columns.push(assigned);
            keys.push(aggregate.result_key.clone());
        }
        if group_bindings.is_empty()
            && assignments
                .iter()
                .any(|term| !matches!(term.reducer(), Reducer::Count | Reducer::Sum))
        {
            let anchor = draft.bind("anchor").map_err(diagnostic)?;
            patterns.push(Pattern::Let {
                binding: anchor,
                expr: Expr::Operand(QueryOperand::Literal {
                    value: CanonicalValue::Long(1),
                }),
            });
            group_bindings.push(anchor);
        }
        group_bindings.sort();
        let plan = draft
            .finish(
                self.authority()?,
                vec![
                    Stage::Match { patterns },
                    Stage::Reduce {
                        assignments,
                        groups: group_bindings,
                    },
                ],
                Operation::Rows,
                QueryOutput::Rows { columns },
            )
            .map_err(diagnostic)?;
        Ok(ManagerRead::Aggregate { plan, keys })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update_with_output(
        &self,
        name: &str,
        iid: Option<&str>,
        attributes: &DynamicAttributeMap,
        players: &[DynamicRolePlayerInput],
        exact: bool,
        returning: bool,
    ) -> Result<Option<BuiltPlan>> {
        self.update_matching(
            name,
            iid.map(ManagerSelection::Iid),
            attributes,
            players,
            exact,
            returning,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update_matching(
        &self,
        name: &str,
        selection: Option<ManagerSelection<'_>>,
        attributes: &DynamicAttributeMap,
        players: &[DynamicRolePlayerInput],
        exact: bool,
        returning: bool,
    ) -> Result<Option<BuiltPlan>> {
        let type_id = self.type_id(name)?;
        let mut draft = self.authority()?.draft(self.transport);
        let root = draft.bind("root").map_err(diagnostic)?;
        let mut retained = vec![root];
        let mut patterns: Vec<Pattern> = vec![
            QueryPattern::Isa {
                binding: root,
                type_id: type_id.clone(),
                include_subtypes: !exact,
            }
            .into(),
        ];
        if let Some(selection) = selection {
            self.select(&mut draft, root, &type_id, selection, !exact, &mut patterns)?;
        }
        if selection.is_none() && (type_id.kind() == TypeKind::Entity || players.is_empty()) {
            let mut keys = 0;
            for attribute in self
                .attributes(&type_id)?
                .owned_attributes()
                .iter()
                .filter(|attribute| attribute.is_key())
            {
                if let Some((_, value)) = attributes
                    .iter()
                    .find(|(name, _)| *name == attribute.attr_name || *name == attribute.field_name)
                {
                    let (field, has) =
                        self.field_pattern(&mut draft, root, &type_id, &attribute.attr_name)?;
                    draft
                        .mark_literal_comparison(field, "reference_key")
                        .map_err(diagnostic)?;
                    patterns.push(has.into());
                    patterns.push(
                        QueryPattern::Value {
                            comparator: ValueComparator::Equal,
                            left: QueryOperand::Binding { binding: field },
                            right: draft.value(canonical(value)?).map_err(diagnostic)?,
                        }
                        .into(),
                    );
                    keys += 1;
                }
            }
            if keys == 0 {
                return Err(orm_error(
                    ErrorCode::MANAGER_IDENTITY_MISSING,
                    "Mutation requires an IID or key attributes",
                ));
            }
        }
        let fields = self.fields(&type_id, attributes)?;
        let keys: std::collections::BTreeSet<_> = self
            .attributes(&type_id)?
            .owned_attributes()
            .iter()
            .filter(|field| field.is_key())
            .map(|field| field.attr_name.clone())
            .collect();
        let mut attached = Vec::new();
        let mut cleared = std::collections::BTreeSet::new();
        for (field, value) in fields {
            if !keys.contains(field.attribute().label().as_str()) {
                cleared.insert(field.clone());
                let binding = draft.bind("replacement").map_err(diagnostic)?;
                if self.transport == ValueTransport::Literal {
                    draft.literal_assignments.push(binding);
                }
                patterns.push(Pattern::Let {
                    binding,
                    expr: Expr::Operand(draft.value(value).map_err(diagnostic)?),
                });
                retained.push(binding);
                attached.push(AttachItem::Has {
                    optional: false,
                    owner: root,
                    field,
                    operand: QueryOperand::Binding { binding },
                });
            }
        }
        if exact {
            for attribute in self
                .attributes(&type_id)?
                .owned_attributes()
                .iter()
                .filter(|attribute| !attribute.is_key())
            {
                cleared.insert(self.ownership(&type_id, &attribute.attr_name)?);
            }
        }
        let mut deleted: Vec<_> = cleared
            .into_iter()
            .map(|field| DeleteItem::Has {
                optional: false,
                owner: root,
                field,
            })
            .collect();
        let player_start = retained.len();
        if !players.is_empty() {
            let links =
                self.player_bindings(&mut draft, &type_id, players, !exact, &mut patterns)?;
            for (role, binding) in &links {
                retained.push(*binding);
                if exact {
                    attached.push(AttachItem::Links {
                        optional: false,
                        relation: root,
                        role: role.clone(),
                        player: *binding,
                    });
                } else if selection.is_none() {
                    patterns.push(
                        self.links(
                            root,
                            &type_id,
                            AssertionRolePlayer::new(role.clone(), *binding),
                            true,
                        )?
                        .into(),
                    );
                }
            }
            if exact {
                deleted.extend(self.document_roles(&type_id)?.into_iter().map(|role| {
                    DeleteItem::Players {
                        relation: root,
                        role: role.role,
                    }
                }));
            }
        }
        if deleted.is_empty()
            && attached.is_empty()
            && players.is_empty()
            && !returning
            && (selection.is_none() || type_id.kind() != TypeKind::Relation)
        {
            return Ok(None);
        }
        let writes = !deleted.is_empty() || !attached.is_empty();
        let mut pipeline = vec![Stage::Match { patterns }];
        for item in deleted {
            pipeline.push(Stage::Delete { items: vec![item] });
            pipeline.push(Stage::Select {
                bindings: retained.clone(),
            });
            pipeline.push(Stage::Distinct);
        }
        if !attached.is_empty() {
            pipeline.push(Stage::Attach { items: attached });
        }
        drop(retained.drain(1..player_start));
        if !matches!(pipeline.as_slice(), [.., Stage::Select { bindings }, Stage::Distinct] if bindings == &retained)
        {
            pipeline.push(Stage::Select { bindings: retained });
            pipeline.push(Stage::Distinct);
        }
        if returning {
            pipeline.push(Stage::Fetch(ThingDocument::new(
                root,
                self.returning_roles(&type_id, exact)?,
            )));
        }
        draft
            .finish(
                self.authority()?,
                pipeline,
                if writes {
                    Operation::Write {
                        returns: if returning {
                            WriteReturns::Rows
                        } else {
                            WriteReturns::Matched
                        },
                    }
                } else if returning {
                    Operation::Rows
                } else {
                    Operation::Count
                },
                QueryOutput::Rows { columns: vec![] },
            )
            .map(Some)
            .map_err(diagnostic)
    }

    pub(crate) fn delete(
        &self,
        name: &str,
        iid: &str,
        exact: bool,
        returning: bool,
    ) -> Result<BuiltPlan> {
        self.delete_matching(name, ManagerSelection::Iid(iid), exact, returning)
    }

    pub(crate) fn delete_matching(
        &self,
        name: &str,
        selection: ManagerSelection<'_>,
        exact: bool,
        returning: bool,
    ) -> Result<BuiltPlan> {
        let type_id = self.type_id(name)?;
        let mut draft = self.authority()?.draft(self.transport);
        let root = draft.bind("root").map_err(diagnostic)?;
        let mut patterns = vec![
            QueryPattern::Isa {
                binding: root,
                type_id: type_id.clone(),
                include_subtypes: !exact,
            }
            .into(),
        ];
        self.select(&mut draft, root, &type_id, selection, !exact, &mut patterns)?;
        let mut pipeline = vec![Stage::Match { patterns }];
        if returning {
            pipeline.push(Stage::Fetch(ThingDocument::new(
                root,
                self.document_roles(&type_id)?,
            )));
        }
        pipeline.push(Stage::Delete {
            items: vec![DeleteItem::Thing { binding: root }],
        });
        draft
            .finish(
                self.authority()?,
                pipeline,
                Operation::Write {
                    returns: if returning {
                        WriteReturns::Rows
                    } else {
                        WriteReturns::Matched
                    },
                },
                QueryOutput::Rows { columns: vec![] },
            )
            .map_err(diagnostic)
    }

    pub(crate) fn delete_many_program(
        &self,
        name: &str,
        iids: &[String],
        exact: bool,
        returning: bool,
    ) -> Result<super::bulk_write::WriteProgram> {
        let limits = self.authority()?.query_limits();
        let maximum = limits
            .structural
            .input_rows
            .min(super::bulk_write::INDEXED_IID_ROWS);
        let ceiling = limits.codec.max_bytes as u64;
        let mut plans = Vec::new();
        for batch in iids.chunks(maximum) {
            let mut remaining = batch;
            while !remaining.is_empty() {
                let (take, plan, bytes) = crate::iid_hydration::fit_rendered_chunk(
                    remaining.len(),
                    ceiling,
                    |error| matches!(error, OrmError::Match(e) if crate::iid_hydration::structural_split(e.code().as_str())),
                    |take| -> Result<_> {
                        let plan = self.delete_many(name, &remaining[..take], exact, returning)?;
                        let bytes = crate::iid_hydration::mutation_bytes(plan.local())
                            .map_err(diagnostic)?;
                        Ok((plan, bytes))
                    },
                )?;
                if bytes as u64 > ceiling {
                    return Err(OrmError::ExecutionDiagnostic(Box::new(
                        crate::projected_batch_executor::resource_limit(
                            type_bridge_contract::error_code::ErrorCode::STATEMENT_SIZE_LIMIT,
                            "Raise the statement byte ceiling to admit a single deletion identity",
                            "plan_bytes",
                            bytes as u64,
                            ceiling,
                        ),
                    )));
                }
                plans.push(plan);
                remaining = &remaining[take..];
            }
        }
        Ok(super::bulk_write::WriteProgram::compact(plans))
    }

    pub(crate) fn delete_many(
        &self,
        name: &str,
        iids: &[String],
        exact: bool,
        returning: bool,
    ) -> Result<BuiltPlan> {
        self.identity_batch(name, iids, exact, returning, true)
    }

    fn returning_roles(&self, type_id: &TypeId, exact: bool) -> Result<Vec<DocumentRole>> {
        let resolved = self
            .registry
            .installed_schema_authority()
            .expect("authority checked")
            .resolved();
        let model = resolved.types().get(type_id).ok_or_else(|| {
            orm_error(
                ErrorCode::MANAGER_TYPE_UNKNOWN,
                "The manager type is absent from schema authority",
            )
        })?;
        let mut roles = model.relates().clone();
        if !exact {
            for child in model.subtypes() {
                roles.extend(resolved.types()[child].relates().clone());
            }
        }
        Ok(roles
            .into_iter()
            .map(|(role, projection)| {
                if projection.collection_mode().is_unordered() {
                    DocumentRole::collected(role)
                } else {
                    DocumentRole::new(role, false)
                }
            })
            .collect())
    }

    pub(crate) fn write_many(
        &self,
        name: &str,
        kind: super::bulk_write::WriteKind,
        items: &[(
            Option<&str>,
            &DynamicAttributeMap,
            &[DynamicRolePlayerInput],
        )],
    ) -> Result<super::bulk_write::WriteProgram> {
        self.write_rows(name, kind, items, false)
    }

    fn write_rows(
        &self,
        name: &str,
        mut kind: super::bulk_write::WriteKind,
        items: &[(
            Option<&str>,
            &DynamicAttributeMap,
            &[DynamicRolePlayerInput],
        )],
        single: bool,
    ) -> Result<super::bulk_write::WriteProgram> {
        use super::bulk_write::{WriteRow, WriteShape};
        let type_id = self.type_id(name)?;
        let keys = self
            .attributes(&type_id)?
            .owned_attributes()
            .iter()
            .filter(|field| field.is_key())
            .map(|field| self.ownership(&type_id, &field.attr_name))
            .collect::<Result<Vec<_>>>()?;
        let fields = items
            .iter()
            .map(|(iid, attributes, _)| {
                if matches!(
                    kind,
                    super::bulk_write::WriteKind::Delete
                        | super::bulk_write::WriteKind::DeleteReturning
                ) {
                    if iid.is_some() {
                        return Ok(Vec::new());
                    }
                    return self
                        .attributes(&type_id)?
                        .owned_attributes()
                        .iter()
                        .filter(|field| field.is_key())
                        .filter_map(|field| {
                            attributes
                                .iter()
                                .find(|(name, _)| {
                                    name == &field.attr_name || name == &field.field_name
                                })
                                .map(|(_, value)| (field, value))
                        })
                        .map(|(field, value)| {
                            Ok((
                                self.ownership(&type_id, &field.attr_name)?,
                                canonical(value)?,
                            ))
                        })
                        .collect();
                }
                self.fields(&type_id, attributes)
            })
            .collect::<Result<Vec<_>>>()?;
        let supplied_keys = fields
            .iter()
            .map(|fields| {
                fields
                    .iter()
                    .filter(|(field, _)| keys.contains(field))
                    .map(|(field, _)| field.clone())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        if kind == super::bulk_write::WriteKind::PartialPut
            && supplied_keys.iter().all(Vec::is_empty)
        {
            kind = super::bulk_write::WriteKind::MatchPut;
        }
        let candidates = items
            .iter()
            .map(|(_, _, players)| {
                players
                    .iter()
                    .map(|player| {
                        self.type_id(&player.player_type_name).map(|id| {
                            let mut candidates = vec![id.clone()];
                            if matches!(
                                kind,
                                super::bulk_write::WriteKind::MatchPut
                                    | super::bulk_write::WriteKind::Insert
                                    | super::bulk_write::WriteKind::Delete
                                    | super::bulk_write::WriteKind::DeleteReturning
                            ) {
                                candidates.extend(
                                    self.registry
                                        .installed_schema_authority()
                                        .expect("checked authority")
                                        .resolved()
                                        .types()[&id]
                                        .subtypes()
                                        .iter()
                                        .cloned(),
                                );
                            }
                            candidates
                        })
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        let key_attributes = items
            .iter()
            .zip(&candidates)
            .map(|((_, _, players), candidates)| {
                players
                    .iter()
                    .zip(candidates)
                    .map(|(player, types)| {
                        player
                            .key
                            .as_ref()
                            .map(|(name, _)| self.attribute(&types[0], name))
                            .transpose()
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        let references = items
            .iter()
            .zip(&candidates)
            .zip(&key_attributes)
            .map(|(((_, _, players), candidates), attributes)| {
                players
                    .iter()
                    .zip(candidates)
                    .zip(attributes)
                    .map(|((player, candidates), attribute)| {
                        let identity = match (&player.iid, &player.key, attribute) {
                            (Some(iid), _, _) => ReferenceIdentity::Iid(iid),
                            (None, Some((_, value)), Some(attribute)) => ReferenceIdentity::Key {
                                attribute,
                                value: canonical(value)?,
                            },
                            _ => {
                                return Err(orm_error(
                                    ErrorCode::MANAGER_PLAYER_IDENTITY_MISSING,
                                    "A role player requires an IID or key",
                                ));
                            }
                        };
                        Ok((
                            self.role(&type_id, &player.role_name)?,
                            Reference {
                                candidates,
                                identity,
                            },
                        ))
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        let rows = items
            .iter()
            .zip(&fields)
            .zip(&references)
            .map(|(((iid, _, _), fields), players)| WriteRow {
                iid: *iid,
                fields,
                players,
            })
            .collect::<Vec<_>>();
        let descriptor = self.attributes(&type_id)?;
        let keys = descriptor
            .owned_attributes()
            .iter()
            .filter(|field| field.is_key())
            .map(|field| self.ownership(&type_id, &field.attr_name))
            .collect::<Result<Vec<_>>>()?;
        let keys = if kind == super::bulk_write::WriteKind::PartialPut
            && supplied_keys.windows(2).all(|pair| pair[0] == pair[1])
        {
            supplied_keys.first().cloned().unwrap_or(keys)
        } else {
            keys
        };
        let cleared_fields = descriptor
            .owned_attributes()
            .iter()
            .filter(|field| !field.is_key() && !field.is_ordered)
            .map(|field| self.ownership(&type_id, &field.attr_name))
            .collect::<Result<Vec<_>>>()?;
        let document_roles = if single || kind == super::bulk_write::WriteKind::DeleteReturning {
            self.returning_roles(
                &type_id,
                matches!(
                    kind,
                    super::bulk_write::WriteKind::Put | super::bulk_write::WriteKind::Update
                ),
            )?
        } else {
            self.document_roles(&type_id)?
        };
        let cleared_roles = document_roles
            .iter()
            .map(|role| role.role.clone())
            .collect::<Vec<_>>();
        super::bulk_write::write_many(
            self.authority()?,
            kind,
            WriteShape {
                references_see_prior_writes: !single,
                single_input: single,
                type_id: &type_id,
                keys: &keys,
                cleared_fields: &cleared_fields,
                cleared_roles: &cleared_roles,
                document_roles,
                include_subtypes: matches!(
                    kind,
                    super::bulk_write::WriteKind::PartialPut
                        | super::bulk_write::WriteKind::PartialUpdate
                ),
                return_documents: single
                    || !matches!(
                        kind,
                        super::bulk_write::WriteKind::PartialPut
                            | super::bulk_write::WriteKind::MatchPut
                            | super::bulk_write::WriteKind::PartialUpdate
                            | super::bulk_write::WriteKind::Delete
                    ),
            },
            &rows,
        )
        .map_err(diagnostic)
    }

    fn identity_batch(
        &self,
        name: &str,
        iids: &[String],
        exact: bool,
        returning: bool,
        delete: bool,
    ) -> Result<BuiltPlan> {
        let type_id = self.type_id(name)?;
        let exact = exact
            || self
                .registry
                .installed_schema_authority()
                .expect("authority checked")
                .resolved()
                .types()[&type_id]
                .subtypes()
                .is_empty();
        let mut draft = self.authority()?.draft(self.transport);
        let root = draft.bind("root").map_err(diagnostic)?;
        let iid = draft.bind("identity").map_err(diagnostic)?;
        let values = iids
            .iter()
            .map(|iid| {
                if !type_bridge_contract::id::is_canonical_thing_iid(iid) {
                    return Err(orm_error(
                        ErrorCode::QUERY_PLAN_INVALID_IID,
                        "Deletion requires canonical IIDs",
                    ));
                }
                type_bridge_contract::value::CanonicalString::new(iid.to_ascii_lowercase())
                    .map(CanonicalValue::String)
                    .map_err(diagnostic)
            })
            .collect::<Result<Vec<_>>>()?;
        let input = draft
            .value(values.first().cloned().ok_or_else(|| {
                orm_error(
                    ErrorCode::MANAGER_EMPTY_DELETE,
                    "A deletion plan requires at least one IID",
                )
            })?)
            .map_err(diagnostic)?;
        let mut patterns = vec![
            QueryPattern::Isa {
                binding: root,
                type_id: type_id.clone(),
                include_subtypes: !exact,
            }
            .into(),
        ];
        if self.transport == ValueTransport::Given {
            patterns.extend([
                Pattern::Let {
                    binding: iid,
                    expr: Expr::Iid { binding: root },
                },
                QueryPattern::Value {
                    comparator: ValueComparator::Equal,
                    left: QueryOperand::Binding { binding: iid },
                    right: input,
                }
                .into(),
            ]);
        } else if let [value] = values.as_slice() {
            let CanonicalValue::String(value) = value else {
                unreachable!("validated IID");
            };
            draft.mark_iid_binding(root, false);
            patterns.push(Pattern::Iid {
                binding: root,
                iid: value.as_str().to_owned(),
            });
        } else {
            draft.mark_iid_binding(root, false);
            patterns.push(
                QueryPattern::Or {
                    branches: values
                        .iter()
                        .map(|value| {
                            vec![QueryPattern::Iid {
                                binding: root,
                                iid: QueryOperand::Literal {
                                    value: value.clone(),
                                },
                            }]
                        })
                        .collect(),
                }
                .into(),
            );
        }
        let mut pipeline = vec![Stage::Match { patterns }];
        if returning {
            pipeline.push(Stage::Fetch(ThingDocument::new(
                root,
                self.returning_roles(&type_id, exact)?,
            )));
        }
        if delete {
            pipeline.push(Stage::Delete {
                items: vec![DeleteItem::Thing { binding: root }],
            });
        }
        draft
            .finish_rows(
                self.authority()?,
                pipeline,
                if delete {
                    Operation::Write {
                        returns: if returning {
                            WriteReturns::Rows
                        } else {
                            WriteReturns::Matched
                        },
                    }
                } else {
                    Operation::Rows
                },
                QueryOutput::Rows { columns: vec![] },
                (self.transport == ValueTransport::Given).then(|| {
                    values
                        .into_iter()
                        .map(|value| {
                            type_bridge_contract::query_plan::InputRow::new(vec![Some(value)])
                        })
                        .collect()
                }),
            )
            .map_err(diagnostic)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ReadTerminal {
    Fetch,
    Identity,
    Count,
    Exists,
}

#[allow(
    clippy::large_enum_variant,
    reason = "small single writes retain their allocation-free plan path"
)]
pub(crate) enum ManagerWrite {
    One(BuiltPlan),
    Pieces(super::bulk_write::WriteProgram),
}

pub(crate) enum ManagerRead {
    Fetch(PlanFetchStack),
    Scalar { plan: BuiltPlan },
    Aggregate { plan: BuiltPlan, keys: Vec<String> },
}

impl ManagerRead {
    pub(crate) fn prepare_hydration(
        &mut self,
        registry: &DescriptorRegistry,
        supported: bool,
        provider_bytes: u64,
    ) -> Result<()> {
        if supported && let Self::Fetch(stack) = self {
            stack
                .prepare_manager_hydration(registry, provider_bytes)
                .map_err(diagnostic)?;
        }
        Ok(())
    }

    pub(crate) fn execution_program(&self) -> crate::execution_program::ExecutionProgram<'_> {
        match self {
            Self::Fetch(stack) => stack.execution_program(),
            _ => crate::execution_program::ExecutionProgram::Bound(self.plans()),
        }
    }

    pub(crate) fn plans(&self) -> &[type_bridge_contract::query_plan::QueryPlan] {
        match self {
            Self::Fetch(stack) => stack.plans(),
            Self::Scalar { plan, .. } | Self::Aggregate { plan, .. } => {
                std::slice::from_ref(plan.local())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_durations_accept_iso_spellings_and_keep_components() {
        let canonical_of =
            |spelling: &str| match canonical(&crate::AttributeValue::Duration(spelling.into())) {
                Ok(CanonicalValue::Duration(value)) => Some(value.to_string()),
                Ok(other) => panic!("unexpected value {other:?}"),
                Err(_) => None,
            };
        // Time units fold into seconds; months and days stay separate.
        assert_eq!(canonical_of("PT2H30M").as_deref(), Some("PT9000S"));
        assert_eq!(canonical_of("PT9000S").as_deref(), Some("PT9000S"));
        assert_eq!(canonical_of("PT0.5S").as_deref(), Some("PT0.5S"));
        assert_eq!(canonical_of("P1D").as_deref(), Some("P1D"));
        assert_eq!(canonical_of("PT24H").as_deref(), Some("PT86400S"));
        assert_eq!(canonical_of("P1Y2M3DT4H").as_deref(), Some("P14M3DT14400S"));
        for garbage in ["", "P", "PT", "2H30M", "PT2X", "PT1.5H", "provider-secret"] {
            assert_eq!(canonical_of(garbage), None, "{garbage}");
        }
    }

    #[test]
    fn inherited_key_order_and_write_ownership_keep_their_canonical_identities() {
        use crate::match_request::{
            MissingOrder, RowCardinality, SessionHandle, SortDirection, Window,
        };
        use sha2::{Digest, Sha256};
        use type_bridge_contract::fingerprint::SemanticProfileId;
        use type_bridge_contract::projection::{
            BindingTarget, ProjectionConfig, ProjectionHandler,
        };
        use type_bridge_contract::schema::DocumentId;
        use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
        let declared = normalize_documents(&SchemaDocumentSet::parse([(
            DocumentId::new("inherited-order.yaml").unwrap(),
            "format: typebridge.schema/v2\nattributes:\n  name: { value: string }\nentities:\n  person:\n    owns:\n      name: { key: true }\n  employee: { sub: person }\n",
        )]).unwrap()).unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = crate::InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Rust,
                &ProjectionConfig::rust(),
                &[ProjectionHandler::rust_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let registry = installed.manager_registry().unwrap();
        let session = SessionHandle::new(Arc::clone(&registry));
        let employee = session.exact("employee").unwrap();
        let direct = employee.field("name").unwrap();
        let inherited = employee.field_owned_by("person", "name").unwrap();
        assert_eq!(inherited.field_id(), direct.field_id());
        let query = session
            .query(session.positional([employee.one()]).unwrap())
            .unwrap();
        let mut bytes = Vec::new();
        for field in [direct, inherited] {
            let request = query
                .validate_fetch_rows(
                    &[field.order(SortDirection::Ascending, MissingOrder::Reject)],
                    Window {
                        offset: 0,
                        limit: 2,
                    },
                    RowCardinality::BoundedMany,
                )
                .unwrap();
            assert_eq!(request.stable_order().terms().len(), 1);
            let stack =
                crate::match_request::plan_adapter::adapt_match_request(&registry, &request)
                    .unwrap();
            let Stage::Match { patterns } = &stack.plans[0].pipeline()[0] else {
                panic!("match prefix")
            };
            assert_eq!(patterns.iter().filter(|pattern| matches!(pattern,
                Pattern::Read(QueryPattern::Has { attribute_id, .. }) if attribute_id.label().as_str() == "name"
            )).count(), 1);
            let sort = stack.plans[0]
                .pipeline()
                .iter()
                .find_map(|stage| match stage {
                    Stage::Sort { terms } => Some(terms),
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                sort.len(),
                1,
                "the public key field orders the root totally, without an IID tie breaker"
            );
            bytes.push(type_bridge_contract::codec::to_canonical_json(&stack.plans).unwrap());
        }
        assert_eq!(bytes[0], bytes[1]);
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes[0])),
            "20ee9eee84dea1c502707da159f74a7e5ce62c29cfb44cd391f6d46d02afabfb"
        );
        let plans = ManagerPlans::new(registry);
        let insert = plans
            .insert(
                "employee",
                &vec![("name".into(), crate::AttributeValue::String("Ada".into()))],
                &[],
                false,
                true,
                false,
            )
            .unwrap();
        let Stage::Insert { things } = &insert.local().pipeline()[0] else {
            panic!("insert stage")
        };
        assert_eq!(things[0].fields[0].0.owner().label().as_str(), "person");
    }

    #[test]
    fn clear_only_updates_keep_one_projection_after_each_delete() {
        use sha2::{Digest, Sha256};
        use type_bridge_contract::fingerprint::SemanticProfileId;
        use type_bridge_contract::projection::{
            BindingTarget, ProjectionConfig, ProjectionHandler,
        };
        use type_bridge_contract::schema::DocumentId;
        use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(
                DocumentId::new("clear-update.yaml").unwrap(),
                "format: typebridge.schema/v2\nattributes:\n  note: { value: string }\n  tag: { value: string }\nentities:\n  person:\n    owns:\n      note: { card: { min: 0, max: 1 } }\n      tag: { card: { min: 0, max: 1 } }\nrelations:\n  membership:\n    owns:\n      note: { card: { min: 0, max: 1 } }\n      tag: { card: { min: 0, max: 1 } }\n    relates:\n      member: { card: { min: 1, max: 1 } }\nplays:\n  person:\n    membership: [member]\n",
            )])
            .unwrap(),
        )
        .unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = crate::InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Rust,
                &ProjectionConfig::rust(),
                &[ProjectionHandler::rust_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let plans = ManagerPlans::new(installed.manager_registry().unwrap());
        let expressions = [
            DynamicExpr::Or {
                exprs: vec![
                    DynamicExpr::Iid { iid: "0x10".into() },
                    DynamicExpr::Iid { iid: "0x20".into() },
                ],
            },
            DynamicExpr::Compare {
                attr_name: "note".into(),
                operator: DynamicComparisonOp::Eq,
                value: crate::AttributeValue::String("before".into()),
            },
        ];
        for exact in [false, true] {
            for name in ["person", "membership"] {
                let selection = ManagerSelection::Filter(&expressions);
                let update = plans
                    .update_matching(
                        name,
                        Some(selection),
                        &vec![("note".into(), crate::AttributeValue::String("after".into()))],
                        &[],
                        exact,
                        false,
                    )
                    .unwrap()
                    .unwrap();
                let delete = plans
                    .delete_matching(name, selection, exact, false)
                    .unwrap();
                for plan in [update, delete] {
                    let Stage::Match { patterns } = &plan.local().pipeline()[0] else {
                        panic!("match prefix")
                    };
                    assert!(
                        matches!(&patterns[0], Pattern::Read(QueryPattern::Isa { include_subtypes, .. }) if *include_subtypes != exact)
                    );
                    assert!(
                        matches!(&patterns[1], Pattern::Read(QueryPattern::Or { branches }) if branches.len() == 2)
                    );
                    assert!(
                        patterns.iter().any(|pattern| matches!(
                            pattern,
                            Pattern::Read(QueryPattern::Has { .. })
                        ))
                    );
                    assert!(
                        !plan
                            .local()
                            .pipeline()
                            .iter()
                            .any(|stage| matches!(stage, Stage::Limit { .. })),
                        "filtered mutations affect every match"
                    );
                }
            }
        }
        let mut digests = Vec::new();
        for name in ["person", "membership"] {
            for attributes in [
                vec![],
                vec![("note".into(), crate::AttributeValue::String("after".into()))],
            ] {
                let plan = plans
                    .update_with_output(name, Some("0x10"), &attributes, &[], true, false)
                    .unwrap()
                    .unwrap();
                let expressions = [DynamicExpr::Iid { iid: "0x10".into() }];
                for returning in [false, true] {
                    let filtered = plans
                        .update_matching(
                            name,
                            Some(ManagerSelection::Filter(&expressions)),
                            &attributes,
                            &[],
                            true,
                            returning,
                        )
                        .unwrap()
                        .unwrap();
                    let original = plans
                        .update_with_output(name, Some("0x10"), &attributes, &[], true, returning)
                        .unwrap()
                        .unwrap();
                    assert_eq!(
                        filtered.local().canonical_bytes().unwrap(),
                        original.local().canonical_bytes().unwrap()
                    );
                    let filtered = plans
                        .delete_matching(
                            name,
                            ManagerSelection::Filter(&expressions),
                            true,
                            returning,
                        )
                        .unwrap();
                    let original = plans.delete(name, "0x10", true, returning).unwrap();
                    assert_eq!(
                        filtered.local().canonical_bytes().unwrap(),
                        original.local().canonical_bytes().unwrap()
                    );
                }
                let stages = plan.local().pipeline();
                let returning = plans
                    .update_with_output(name, Some("0x10"), &attributes, &[], true, true)
                    .unwrap()
                    .unwrap();
                let (fetch, prefix) = returning.local().pipeline().split_last().unwrap();
                assert!(matches!(fetch, Stage::Fetch(_)));
                assert_eq!(
                    prefix, stages,
                    "returning updates reuse the complete replacement pipeline"
                );
                let [
                    Stage::Match { .. },
                    Stage::Delete { .. },
                    Stage::Select { bindings: first },
                    Stage::Distinct,
                    Stage::Delete { .. },
                    Stage::Select { bindings: second },
                    Stage::Distinct,
                    tail @ ..,
                ] = stages
                else {
                    panic!("each delete must retain its deduplication pair: {stages:?}");
                };
                assert_eq!(first, second);
                if attributes.is_empty() {
                    assert_eq!(first.len(), 1);
                    assert!(tail.is_empty(), "clear-only already selects the root");
                } else {
                    assert_eq!(first.len(), 2);
                    assert!(
                        matches!(tail, [Stage::Attach { .. }, Stage::Select { bindings }, Stage::Distinct] if bindings == &first[..1])
                    );
                }
                digests.push(format!(
                    "{:x}",
                    Sha256::digest(plan.local().canonical_bytes().unwrap())
                ));
            }
        }
        assert_eq!(
            digests,
            [
                "9036347ec757cdef5445d7bf9aa25b2a0e7eea7d8ad3c600dbe0a33cea4d54c5",
                "5c8876b7a256fb61abb6c0404f852a8e79f298155195d640d20ed3742299d671",
                "bd9b9adc58609d815addadb097c424efca90383c0db698cc6e6202f3e5ce9eec",
                "53b0015b36d771158d4ef3ed76f7e91fcdf5ac3fa3ec700197a4e9ab56879578",
            ]
        );
    }

    #[test]
    fn leaf_manager_reads_use_one_shared_plan_and_returning_variants_have_identical_bytes() {
        use type_bridge_contract::fingerprint::SemanticProfileId;
        use type_bridge_contract::projection::{
            BindingTarget, ProjectionConfig, ProjectionHandler,
        };
        use type_bridge_contract::schema::DocumentId;
        use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(
                DocumentId::new("manager-parity.yaml").unwrap(),
                "format: typebridge.schema/v2\nentities:\n  person: {}\n",
            )])
            .unwrap(),
        )
        .unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = crate::InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Rust,
                &ProjectionConfig::rust(),
                &[ProjectionHandler::rust_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let plans = ManagerPlans::new(installed.manager_registry().unwrap());
        let read = plans
            .read(
                "person",
                false,
                &[],
                &[],
                None,
                None,
                &[],
                ReadTerminal::Fetch,
            )
            .unwrap();
        assert_eq!(read.plans().len(), 1);
        let generic = plans
            .delete_many("person", &["0x10".into()], false, true)
            .unwrap();
        let exact = plans
            .delete_many("person", &["0x10".into()], true, true)
            .unwrap();
        assert_eq!(
            generic.local().canonical_bytes().unwrap(),
            exact.local().canonical_bytes().unwrap()
        );
    }

    #[test]
    fn returning_delete_lowers_unique_iids_without_a_row_join() {
        let plans = read_fixture();
        for exact in [false, true] {
            let built = plans
                .delete_many("person", &["0x11".into(), "0x22".into()], exact, true)
                .unwrap();
            let plan = built.local();
            assert_eq!(plan.given_rows().unwrap().len(), 2);
            let query = crate::query_plan_exec::staged_query(plan, true).unwrap();
            assert!(query.rows.is_none());
            assert_eq!(query.value_bearing_inputs, ["root_iids".to_owned()].into());
            for (display, wire) in [
                (query.redacted_typeql.as_ref().unwrap(), &query.typeql),
                (
                    query.redacted_snapshot.as_ref().unwrap(),
                    &query.snapshot.as_ref().unwrap().0,
                ),
            ] {
                assert!(
                    wire.contains(if exact { "isa! person" } else { "isa person" }),
                    "{wire}"
                );
                assert!(
                    !wire.contains("given ") && !wire.contains("let $identity"),
                    "{wire}"
                );
                assert_eq!(
                    &display.replace(
                        "$root0 iid {root_iids};",
                        "{ $root0 iid 0x11; } or { $root0 iid 0x22; };"
                    ),
                    wire
                );
            }
        }
        let upper = plans
            .delete_many("person", &["0xAB".into(), "0xCD".into()], true, true)
            .unwrap();
        let query = crate::query_plan_exec::staged_query(upper.local(), true).unwrap();
        assert!(query.rows.is_none());
        assert!(query.typeql.contains("$root0 iid 0xab"));
        assert!(query.typeql.contains("$root0 iid 0xcd"));
        let repeated = plans
            .delete_many("person", &["0x11".into(), "0x11".into()], true, true)
            .unwrap();
        let query = crate::query_plan_exec::staged_query(repeated.local(), true).unwrap();
        assert_eq!(query.rows.unwrap().rows.len(), 2);
    }

    #[test]
    fn narrow_term_ceiling_preserves_existing_delete_statement_admission() {
        let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
        limits.structural.boolean_terms = 8;
        let plans = read_fixture().with_query_limits(Some(&Arc::new(limits)));
        let iids = (0..9).map(|i| format!("0x1{i}")).collect::<Vec<_>>();
        let program = plans
            .delete_many_program("person", &iids, true, true)
            .unwrap()
            .into_static()
            .unwrap();
        assert_eq!(program.len(), 1);
        let query = crate::query_plan_exec::staged_query(program[0].local(), true).unwrap();
        assert!(query.snapshot.is_some());
        assert!(query.rows.is_none());
        assert!(query.typeql.contains("{ { $root0 iid 0x10; }"));
        for iid in iids {
            assert!(query.typeql.contains(&iid));
        }
        assert!(
            query
                .redacted_typeql
                .unwrap()
                .contains("$root0 iid {root_iids}")
        );
    }

    #[test]
    fn a_wide_relation_capture_splits_through_the_manager_entry_point() {
        let mut yaml =
            String::from("format: typebridge.schema/v2\nrelations:\n  meeting:\n    relates:\n");
        for i in 0..80 {
            yaml.push_str(&format!(
                "      member-{i:02}: {{ card: {{ min: 0, max: 1 }} }}\n"
            ));
        }
        let plans = manager_fixture(&yaml);
        let ids = (0..64).map(|i| format!("0x1e{i:020x}")).collect::<Vec<_>>();
        let batch = plans.delete_many("meeting", &ids, true, true).unwrap();
        let physical = crate::iid_hydration::mutation_bytes(batch.local()).unwrap();
        let canonical = batch.local().canonical_bytes().unwrap().len();
        assert!(
            physical > canonical,
            "physical={physical}, canonical={canonical}"
        );
        for (limit, count) in [(physical, 1), (physical - 1, 2)] {
            let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
            limits.codec.max_bytes = limit;
            let bounded = plans.clone().with_query_limits(Some(&Arc::new(limits)));
            let program = bounded
                .delete_many_program("meeting", &ids, true, true)
                .unwrap();
            let chunks = program.into_static().unwrap();
            assert_eq!(chunks.len(), count);
        }
        let single = plans.delete_many("meeting", &ids[..1], true, true).unwrap();
        let size = crate::iid_hydration::mutation_bytes(single.local()).unwrap();
        let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
        limits.codec.max_bytes = size - 1;
        let bounded = plans.with_query_limits(Some(&Arc::new(limits)));
        let Err(OrmError::ExecutionDiagnostic(diagnostic)) =
            bounded.delete_many_program("meeting", &ids[..1], true, true)
        else {
            panic!("expected a single identity to exceed the statement-byte ceiling");
        };
        assert_eq!(diagnostic.code().as_str(), "statement_size_limit");
        assert!(diagnostic.message().as_str().contains("byte ceiling"));
    }

    #[test]
    fn physical_returning_delete_request_accounts_for_both_given_transmissions() {
        let plans = read_fixture();
        let ids = (0..64).map(|i| format!("0x1e{i:020x}")).collect::<Vec<_>>();
        let request = |ids: &[String]| {
            let plan = plans.delete_many("person", ids, true, true).unwrap();
            let query = crate::query_plan_exec::staged_query(plan.local(), true).unwrap();
            let rows = query
                .rows
                .as_ref()
                .map(crate::projected_batch_executor::given_rows_bytes)
                .transpose()
                .unwrap()
                .unwrap_or_default();
            (query.snapshot.unwrap().0.len(), query.typeql.len(), rows)
        };
        let current = request(&ids);
        // Repeated rows on authored plans keep the original Given program.
        // Both spellings have the same length, including their JSON encoding.
        let mut historical_rows = ids.clone();
        historical_rows[1] = ids[0].clone();
        let historical = request(&historical_rows);
        assert_eq!(historical, (219, 110, 2590));
        assert_eq!(current, (2963, 2854, 0));
        assert_eq!(
            (historical.0 + historical.1) as u64 + 2 * historical.2,
            5509
        );
        assert_eq!(current.0 + current.1, 5817);
    }

    #[test]
    fn rendered_returning_delete_splits_only_below_the_measured_byte_ceiling() {
        let ids = (0..64).map(|i| format!("0x1e{i:020x}")).collect::<Vec<_>>();
        for width in [256, 3] {
            let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
            limits.structural.boolean_terms = width;
            let plans = read_fixture().with_query_limits(Some(&Arc::new(limits)));
            let bytes = |take| -> Result<_> {
                let plan = plans.delete_many("person", &ids[..take], true, true)?;
                let size =
                    crate::iid_hydration::mutation_bytes(plan.local()).map_err(diagnostic)?;
                Ok((plan, size))
            };
            let (full, threshold) = bytes(64).unwrap();
            assert!(full.local().canonical_bytes().unwrap().len() > threshold);
            for (ceiling, expected) in [(threshold, 64), (threshold - 1, 32)] {
                let (take, _, actual) =
                    crate::iid_hydration::fit_rendered_chunk(64, ceiling as u64, |_| false, bytes)
                        .unwrap();
                assert_eq!(take, expected);
                assert!(actual <= ceiling);
            }
        }
    }

    #[test]
    fn two_literal_iid_branches_fit_one_binding_and_no_transport_bytes() {
        let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
        limits.structural.bindings = 1;
        limits.structural.selected_slots = 1;
        limits.structural.input_bytes = 1;
        let plans = read_fixture().with_query_limits(Some(&Arc::new(limits)));
        let mut shapes = Vec::new();
        let mut exact = Vec::new();
        for ids in [["0xdead", "0xbeef"], ["0xabcd", "0xfedc"]] {
            let filters = [DynamicExpr::Or {
                exprs: ids
                    .iter()
                    .map(|iid| DynamicExpr::Iid {
                        iid: iid.to_string(),
                    })
                    .collect(),
            }];
            let built = plans
                .delete_matching("person", ManagerSelection::Filter(&filters), true, false)
                .unwrap();
            let plan = built.local();
            assert_eq!(plan.bindings().len(), 1);
            assert!(plan.inputs().is_empty());
            let query = crate::query_plan_exec::staged_query(plan, true).unwrap();
            assert!(query.rows.is_none());
            let display = query.redacted_typeql.unwrap();
            assert_eq!(
                display
                    .replace("{root_iid_0}", ids[0])
                    .replace("{root_iid_1}", ids[1]),
                query.typeql
            );
            let template = String::from_utf8(plan.inspection_shape_bytes().unwrap()).unwrap();
            for iid in ids {
                assert!(!display.contains(iid));
                assert!(!template.contains(iid));
            }
            shapes.push(plan.shape_fingerprint().unwrap());
            exact.push(plan.fingerprint().unwrap());
        }
        assert_eq!(shapes[0], shapes[1]);
        assert_ne!(exact[0], exact[1]);
    }

    #[test]
    fn manager_transport_preserves_literal_root_admission() {
        let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
        limits.structural.input_bytes = 1;
        limits.structural.bindings = 1;
        limits.structural.selected_slots = 1;
        for transport in [ValueTransport::Given, ValueTransport::Literal] {
            let mut plans = read_fixture().with_query_limits(Some(&Arc::new(limits)));
            plans.transport = transport;
            let plan = plans.delete("person", "0xdeadbeef", true, false).unwrap();
            assert!(plan.local().inputs().is_empty());
            let query = crate::query_plan_exec::staged_query(plan.local(), true).unwrap();
            assert!(query.rows.is_none());
            assert!(query.typeql.contains("iid 0xdeadbeef"));
            assert!(query.redacted_typeql.unwrap().contains("iid {root_iid_0}"));
        }
    }

    #[test]
    fn manager_filter_placeholders_restore_the_wire_literal_in_every_domain() {
        use crate::_dynamic::DynamicComparisonOp;
        use crate::value::AttributeValue as V;
        for (domain, value, literal) in [
            (
                "string",
                V::String("private-domain".into()),
                "\"private-domain\"",
            ),
            ("integer", V::Long(4183), "4183"),
            ("double", V::Double(83.25), "83.25"),
            ("boolean", V::Boolean(true), "true"),
            ("decimal", V::Decimal("81.23".into()), "81.23dec"),
            ("date", V::Date("2024-02-03".into()), "2024-02-03"),
            (
                "datetime",
                V::DateTime("2024-02-03T01:02:03".into()),
                "2024-02-03T01:02:03",
            ),
            (
                "datetime-tz",
                V::DateTimeTZ("2024-02-03T01:02:03+01:00".into()),
                "2024-02-03T01:02:03+01:00",
            ),
            ("duration", V::Duration("P2D".into()), "P2D"),
        ] {
            let mut manager = manager_fixture(&format!(
                "format: typebridge.schema/v2\nattributes:\n  metric: {{ value: {domain} }}\nentities:\n  sample:\n    owns:\n      metric: {{}}\n"
            ));
            manager.transport = ValueTransport::Literal;
            let read = manager
                .read(
                    "sample",
                    true,
                    &[DynamicExpr::Compare {
                        attr_name: "metric".into(),
                        operator: DynamicComparisonOp::Eq,
                        value,
                    }],
                    &[],
                    None,
                    None,
                    &[],
                    ReadTerminal::Fetch,
                )
                .unwrap();
            let plan = &read.plans()[0];
            let query = crate::query_plan_exec::staged_query(plan, false).unwrap();
            let explanation = crate::plan_explain::explain(plan).unwrap();
            let statement = &explanation.statements[0];
            assert!(
                statement.contains("{filter_value_0}"),
                "{domain}: {statement}"
            );
            let tql = type_bridge_core_lib::__internal::literal_source(literal).unwrap();
            let literal = type_bridge_core_lib::__internal::render_expression(&tql);
            assert_eq!(
                statement.replace("{filter_value_0}", &literal),
                query.typeql,
                "{domain}"
            );
        }
    }

    fn read_fixture() -> ManagerPlans {
        manager_fixture(
            r#"format: typebridge.schema/v2
attributes:
  note: { value: string }
  identifier: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
  employee:
    sub: person
    owns:
      note: { card: { min: 0, max: 1 } }
relations:
  membership:
    owns:
      note: { card: { min: 0, max: 1 } }
    relates:
      member: { card: { min: 1, max: 1 } }
  employment:
    sub: membership
    relates:
      worker: { as: member, card: 1 }
plays:
  person:
    membership: [member]
    employment: [worker]
"#,
        )
    }

    fn manager_fixture(yaml: &str) -> ManagerPlans {
        use type_bridge_contract::fingerprint::SemanticProfileId;
        use type_bridge_contract::projection::{
            BindingTarget, ProjectionConfig, ProjectionHandler,
        };
        use type_bridge_contract::schema::DocumentId;
        use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(DocumentId::new("manager-fetch.yaml").unwrap(), yaml)])
                .unwrap(),
        )
        .unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = crate::InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Rust,
                &ProjectionConfig::rust(),
                &[ProjectionHandler::rust_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        ManagerPlans::new(installed.manager_registry().unwrap())
    }

    #[test]
    fn unique_manager_fetches_keep_witnesses_and_partition_baselines() {
        let plans = read_fixture();
        let role_lookup = plans
            .read(
                "membership",
                true,
                &[DynamicExpr::RolePlayer {
                    role_name: "member".into(),
                    expr: Box::new(DynamicExpr::Iid { iid: "0x10".into() }),
                }],
                &[],
                Some(1),
                None,
                &[],
                ReadTerminal::Fetch,
            )
            .unwrap();
        assert_eq!(
            role_lookup.plans().len(),
            1,
            "non-selected role witnesses keep one complete fetch"
        );
        assert!(role_lookup.plans()[0].fetch_document_shape().is_some());
        let mut heterogeneous = plans
            .read(
                "person",
                false,
                &[],
                &[],
                Some(1),
                None,
                &[],
                ReadTerminal::Fetch,
            )
            .unwrap();
        assert_eq!(
            heterogeneous.plans().len(),
            4,
            "selection, mapping and two hydration partitions"
        );
        heterogeneous
            .prepare_hydration(&plans.registry, false, 4096)
            .unwrap();
        assert_eq!(heterogeneous.plans().len(), 4);
        heterogeneous
            .prepare_hydration(&plans.registry, true, 4096)
            .unwrap();
        let explanation = heterogeneous.execution_program().explain().unwrap();
        assert_eq!(explanation.steps.len(), 3);
        assert!(matches!(
            explanation.steps[0],
            crate::execution_program::ExplainedStep::Bound { .. }
        ));
        assert!(explanation.steps[1..].iter().all(|step| matches!(
            step,
            crate::execution_program::ExplainedStep::DeferredProgram { .. }
        )));
        let ManagerRead::Fetch(stack) = heterogeneous else {
            panic!("model fetch")
        };
        assert_eq!(
            stack.mapping,
            Some(0),
            "split manager hydration uses the selection itself as its mapping"
        );
    }

    #[cfg(feature = "typedb")]
    #[tokio::test]
    #[ignore = "requires a live TypeDB (TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS / TYPEDB_HTTP_PORT)"]
    async fn direct_manager_streaming_statements_match_explain() {
        use crate::_manager::DynamicEntityManager;
        use crate::{AttributeValue, ConnectOptions, Database, TxType};
        use std::sync::Mutex;
        use tracing::instrument::WithSubscriber;
        use tracing_subscriber::layer::SubscriberExt;

        #[derive(Clone, Default)]
        struct Statements(Arc<Mutex<Vec<String>>>);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Statements {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _: tracing_subscriber::layer::Context<'_, S>,
            ) {
                struct Visitor<'a>(&'a Mutex<Vec<String>>);
                impl tracing::field::Visit for Visitor<'_> {
                    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {
                    }
                    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                        if field.name() == "statement" {
                            self.0.lock().unwrap().push(value.to_owned());
                        }
                    }
                }
                if event.metadata().target() == "type_bridge.io" {
                    event.record(&mut Visitor(&self.0));
                }
            }
        }
        let db = Database::connect_with_options(
            &std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS").unwrap(),
            &crate::live_database::name("manager_trace"),
            "admin",
            "password",
            {
                let mut options = ConnectOptions::default();
                options.http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap().parse().unwrap();
                options
            },
        )
        .await
        .unwrap();
        db.create_database().await.unwrap();
        let outcome = async {
            db.execute_raw("define attribute identifier, value string; attribute note, value string; entity person, owns identifier @key, plays membership:member, plays employment:worker; entity employee sub person, owns note @card(0..1); relation membership, relates member @card(1), owns note @card(0..1); relation employment sub membership, relates worker as member @card(1);", TxType::Schema).await?;
            let plans = read_fixture();
            let manager = DynamicEntityManager::from_registry(&db, Arc::clone(&plans.registry), plans.registry.entity("employee").unwrap());
            let attributes = vec![("identifier".into(), AttributeValue::String("trace-employee".into()))];
            let insert = plans.single_write("employee", super::super::bulk_write::WriteKind::Insert, None, &attributes, &[])?;
            let expected_insert = crate::plan_explain::explain(insert.local()).unwrap().statements;
            let read = plans.read("employee", false, &[], &[], None, None, &[], ReadTerminal::Fetch)?;
            let expected_read: Vec<_> = read.plans().iter().flat_map(|plan| crate::plan_explain::explain(plan).unwrap().statements).collect();
            let events = Statements::default();
            let subscriber = tracing_subscriber::registry().with(events.clone());
            let result = async {
                let inserted = manager.insert(&attributes).await?;
                let insert_events = std::mem::take(&mut *events.0.lock().unwrap());
                let selected = manager.all().await?;
                let read_events = std::mem::take(&mut *events.0.lock().unwrap());
                Ok::<_, crate::OrmError>((inserted.count(), selected.len(), insert_events, read_events))
            }.with_subscriber(crate::debug::scoped(subscriber)).await?;
            Ok::<_, crate::OrmError>((result, expected_insert, expected_read))
        }.await;
        db.delete_database().await.unwrap();
        let (result, expected_insert, expected_read) = outcome.unwrap();
        assert_eq!(result.0, 1);
        assert_eq!(result.1, 1);
        assert_eq!(result.2, expected_insert);
        assert_eq!(result.3, expected_read);
    }

    #[cfg(feature = "typedb")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires a live TypeDB (TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS / TYPEDB_HTTP_PORT)"]
    async fn specialized_role_manager_callers_preserve_exact_and_inclusive_mutations() {
        use crate::_manager::{DynamicEntityManager, DynamicRelationManager};
        use crate::{AttributeValue, ConnectOptions, Database, TxType};
        let address = std::env::var("TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS").unwrap();
        let name = crate::live_database::name("manager_roles");
        let db = Database::connect_with_options(&address, &name, "admin", "password", {
            let mut options = ConnectOptions::default();
            options.http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap().parse().unwrap();
            options
        })
        .await
        .unwrap();
        db.create_database().await.unwrap();
        db.execute_raw("define attribute identifier, value string; attribute note, value string; entity person, owns identifier @key, plays membership:member, plays employment:worker; entity employee sub person, owns note @card(0..1); relation membership, relates member @card(1), owns note @card(0..1); relation employment sub membership, relates worker as member @card(1);", TxType::Schema).await.unwrap();
        let plans = read_fixture();
        let registry = &plans.registry;
        let people = DynamicEntityManager::from_registry(
            &db,
            Arc::clone(registry),
            registry.entity("person").unwrap(),
        );
        let iid = people
            .insert(&vec![(
                "identifier".into(),
                AttributeValue::String("P".into()),
            )])
            .await
            .unwrap();
        let iid = iid.item().expect("one inserted root").iid.clone().unwrap();
        let player = |role: &str| DynamicRolePlayerInput {
            role_name: role.into(),
            player_type_name: "person".into(),
            iid: Some(iid.clone()),
            key: None,
        };
        let base = DynamicRelationManager::from_registry(
            &db,
            Arc::clone(registry),
            registry.relation("membership").unwrap(),
        );
        let child = DynamicRelationManager::from_registry(
            &db,
            Arc::clone(registry),
            registry.relation("employment").unwrap(),
        );
        let membership = base.insert(&vec![], &[player("member")]).await.unwrap();
        let membership = membership
            .item()
            .expect("one inserted root")
            .iid
            .clone()
            .unwrap();
        let employment = child.insert(&vec![], &[player("worker")]).await.unwrap();
        let employment = employment
            .item()
            .expect("one inserted root")
            .iid
            .clone()
            .unwrap();
        let predicate = DynamicExpr::RolePlayer {
            role_name: "member".into(),
            expr: Box::new(DynamicExpr::Iid { iid: iid.clone() }),
        };
        let expected = std::collections::BTreeSet::from([membership.clone(), employment.clone()]);
        let identities = |rows: Vec<crate::_dynamic::DynamicRelationRow>| {
            rows.into_iter()
                .map(|row| row.iid.unwrap())
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(
            identities(
                base.get_exact_with_query(std::slice::from_ref(&predicate), &[], Some(1), None)
                    .await
                    .unwrap()
            ),
            std::collections::BTreeSet::from([membership.clone()])
        );
        assert_eq!(
            identities(
                base.get_with_query(std::slice::from_ref(&predicate), &[], None, None)
                    .await
                    .unwrap()
            ),
            expected
        );
        assert_eq!(
            base.count_exact_with_query(std::slice::from_ref(&predicate))
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            base.count_with_query(std::slice::from_ref(&predicate))
                .await
                .unwrap(),
            2
        );
        let sort = DynamicSort::RolePlayerAttribute {
            role_name: "member".into(),
            attr_name: "identifier".into(),
            direction: SortDir::Asc,
        };
        assert_eq!(
            identities(base.get_with_query(&[], &[sort], None, None).await.unwrap()),
            expected
        );
        assert_eq!(
            identities(
                base.get_with_role_filters(&[], &[player("member")])
                    .await
                    .unwrap()
            ),
            expected
        );
        let note = |value: &str| vec![("note".into(), AttributeValue::String(value.into()))];
        base.update_exact(&membership, &note("exact"), &[player("member")])
            .await
            .unwrap();
        assert!(
            base.get_by_iid_exact(&membership).await.unwrap()[0]
                .attributes
                .contains(&note("exact")[0])
        );
        assert!(
            !child.get_by_iid_exact(&employment).await.unwrap()[0]
                .attributes
                .contains(&note("exact")[0])
        );
        base.update(None, &note("inclusive"), &[player("member")])
            .await
            .unwrap();
        for (manager, iid) in [(&base, &membership), (&child, &employment)] {
            assert!(
                manager.get_by_iid_exact(iid).await.unwrap()[0]
                    .attributes
                    .contains(&note("inclusive")[0])
            );
        }
        base.delete_by_iid_exact(&membership).await.unwrap();
        assert_eq!(base.count_exact().await.unwrap(), 0);
        assert_eq!(child.count_exact().await.unwrap(), 1);
        base.insert(&vec![], &[player("member")]).await.unwrap();
        base.delete_identity(None, &vec![], &[player("member")])
            .await
            .unwrap();
        assert_eq!(base.count_exact().await.unwrap(), 0);
        assert_eq!(child.count_exact().await.unwrap(), 0);
        db.delete_database().await.unwrap();
        db.close().unwrap();
    }

    #[test]
    fn registry_without_authority_refuses_reads_and_mutations() {
        let manager = ManagerPlans::new(Arc::new(DescriptorRegistry::new()));
        let read = manager
            .read(
                "missing",
                false,
                &[],
                &[],
                None,
                None,
                &[],
                ReadTerminal::Fetch,
            )
            .err()
            .expect("missing authority refuses before reading descriptors");
        let insert = manager
            .insert("missing", &vec![], &[], false, false, false)
            .expect_err("missing authority refuses insert");
        let delete = manager
            .delete("missing", "0x1e00000000000000000001", true, false)
            .expect_err("missing authority refuses delete");
        for error in [read, insert, delete] {
            let OrmError::Match(error) = error else {
                panic!("refusal must be typed");
            };
            assert_eq!(error.code().as_str(), "manager_plan_authority_unavailable");
        }
    }
}
