//! Shared pure hydration, coalescing, order and predicate validation.

use crate::error::PlanExecutionError;
use crate::match_request::descriptor_plan::adapt_value;

use crate::value::AttributeValue;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value as JsonValue;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind, is_canonical_thing_iid};
use type_bridge_contract::migration_assertion::BindingId;
use type_bridge_contract::query_model_evidence::{
    HydratedRow, HydrationAttributeEvidence, HydrationGraph, HydrationNode, HydrationNodeId,
    HydrationNodeKind, HydrationReference, HydrationRoleEvidence, HydrationSlot,
};
use type_bridge_contract::query_model_limits::ModelReplyDecodeLimits;
use type_bridge_contract::query_plan::{
    HydrationBinding, HydrationDescriptor, HydrationField, HydrationProjection, HydrationRole,
    ModelComparator, ModelField, ModelPredicate, ModelStableOrder, ModelValue,
};
use type_bridge_contract::value::ValueTypeTag;
use unicase::UniCase;

type ExecResult<T> = Result<T, PlanExecutionError>;

#[derive(Clone, Debug)]
pub(crate) struct Solution {
    pub(crate) bindings: BTreeMap<u16, String>,
}

pub(crate) struct HydrationAuthority<'plan> {
    pub(crate) projection: &'plan HydrationProjection,
    pub(crate) bindings: BTreeMap<u16, &'plan HydrationBinding>,
}

impl<'plan> HydrationAuthority<'plan> {
    pub(crate) fn new(projection: &'plan HydrationProjection) -> ExecResult<Self> {
        let bindings = projection
            .bindings()
            .iter()
            .map(|binding| (binding.binding().get(), binding))
            .collect::<BTreeMap<_, _>>();
        let descriptors = projection
            .descriptors()
            .iter()
            .map(|descriptor| (descriptor.descriptor().clone(), descriptor))
            .collect::<BTreeMap<_, _>>();
        if bindings.len() != projection.bindings().len()
            || descriptors.len() != projection.descriptors().len()
        {
            return Err(validation_error(
                ErrorCode::QUERY_MODEL_HYDRATION_AUTHORITY,
                "validated hydration authority contains duplicate identities",
            ));
        }
        Ok(Self {
            projection,
            bindings,
        })
    }

    pub(crate) fn binding(&self, binding: u16) -> ExecResult<&'plan HydrationBinding> {
        self.bindings.get(&binding).copied().ok_or_else(|| {
            validation_error(
                ErrorCode::QUERY_MODEL_HYDRATION_BINDING,
                "provider hydration references an unknown binding",
            )
        })
    }

    pub(crate) fn descriptor_by_label(
        &self,
        label: &str,
    ) -> ExecResult<&'plan HydrationDescriptor> {
        let mut matches = self
            .projection
            .descriptors()
            .iter()
            .filter(|descriptor| descriptor.descriptor().label().as_str() == label);
        let descriptor = matches.next().ok_or_else(|| {
            validation_error(
                ErrorCode::QUERY_MODEL_HYDRATION_DESCRIPTOR,
                "provider hydration returned an unknown concrete type",
            )
        })?;
        if matches.next().is_some() {
            return Err(validation_error(
                ErrorCode::QUERY_MODEL_HYDRATION_DESCRIPTOR,
                "provider hydration label is ambiguous across thing kinds",
            ));
        }
        Ok(descriptor)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlayerDraft {
    pub(crate) declared: TypeId,
    pub(crate) iid: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RoleDraft {
    pub(crate) role: RoleId,
    pub(crate) reference_roles: Vec<RoleId>,
    pub(crate) players: Vec<PlayerDraft>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NodeDraft {
    pub(crate) iid: String,
    pub(crate) concrete: TypeId,
    pub(crate) kind: HydrationNodeKind,
    pub(crate) attributes: Vec<(AttributeId, Vec<ModelValue>)>,
    pub(crate) roles: Vec<RoleDraft>,
    pub(crate) full: bool,
}

pub(crate) struct GraphBuilder {
    pub(crate) nodes: BTreeMap<String, NodeDraft>,
    pub(crate) max_nodes: u64,
    pub(crate) max_attribute_values: u64,
    pub(crate) max_role_players: u64,
    pub(crate) attribute_values: u64,
    pub(crate) role_players: u64,
}

impl GraphBuilder {
    pub(crate) fn new(limits: ModelReplyDecodeLimits) -> Self {
        Self {
            nodes: BTreeMap::new(),
            max_nodes: limits.max_graph_nodes,
            max_attribute_values: limits.max_attribute_values,
            max_role_players: limits.max_role_players,
            attribute_values: 0,
            role_players: 0,
        }
    }

    pub(crate) fn insert(&mut self, node: NodeDraft) -> ExecResult<()> {
        if !is_canonical_thing_iid(&node.iid) {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_IID,
                "hydration returned a malformed provider IID",
            ));
        }
        if let Some(previous) = self.nodes.get(&node.iid) {
            if previous.concrete != node.concrete
                || previous.kind != node.kind
                || previous.attributes != node.attributes
            {
                return Err(evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_CONFLICT,
                    "one provider IID carries contradictory concrete hydration evidence",
                ));
            }
            if previous.full && node.full && previous.roles != node.roles {
                return Err(evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_CONFLICT,
                    "one provider IID carries contradictory relation-role evidence",
                ));
            }
            if !previous.full && node.full {
                self.charge_role_players(&node.roles)?;
                if let Some(previous) = self.nodes.get_mut(&node.iid) {
                    previous.roles = node.roles;
                    previous.full = true;
                } else {
                    return Err(validation_error(
                        ErrorCode::QUERY_MODEL_HYDRATION_STATE,
                        "hydration merge lost an existing provider identity",
                    ));
                }
            }
            return Ok(());
        }
        let next_nodes = u64::try_from(self.nodes.len())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        if next_nodes > self.max_nodes {
            return Err(resource_error(
                ErrorCode::QUERY_MODEL_GRAPH_LIMIT,
                "hydration construction exceeded the caller's graph-node budget",
            ));
        }
        let values = node
            .attributes
            .iter()
            .try_fold(0_u64, |total, (_, values)| {
                total
                    .checked_add(u64::try_from(values.len()).unwrap_or(u64::MAX))
                    .ok_or_else(|| {
                        resource_error(
                            ErrorCode::QUERY_MODEL_ATTRIBUTE_LIMIT,
                            "hydration attribute-value counter overflowed",
                        )
                    })
            })?;
        self.attribute_values = self
            .attribute_values
            .checked_add(values)
            .filter(|total| *total <= self.max_attribute_values)
            .ok_or_else(|| {
                resource_error(
                    ErrorCode::QUERY_MODEL_ATTRIBUTE_LIMIT,
                    "hydration construction exceeded the caller's attribute-value budget",
                )
            })?;
        if node.full {
            self.charge_role_players(&node.roles)?;
        }
        self.nodes.insert(node.iid.clone(), node);
        Ok(())
    }

    pub(crate) fn charge_role_players(&mut self, roles: &[RoleDraft]) -> ExecResult<()> {
        let players = roles.iter().try_fold(0_u64, |total, role| {
            total
                .checked_add(u64::try_from(role.players.len()).unwrap_or(u64::MAX))
                .ok_or_else(|| {
                    resource_error(
                        ErrorCode::QUERY_MODEL_ROLE_PLAYER_LIMIT,
                        "hydration role-player counter overflowed",
                    )
                })
        })?;
        self.role_players = self
            .role_players
            .checked_add(players)
            .filter(|total| *total <= self.max_role_players)
            .ok_or_else(|| {
                resource_error(
                    ErrorCode::QUERY_MODEL_ROLE_PLAYER_LIMIT,
                    "hydration construction exceeded the caller's role-player budget",
                )
            })?;
        Ok(())
    }

    pub(crate) fn node(&self, iid: &str) -> ExecResult<&NodeDraft> {
        self.nodes.get(iid).ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_MISSING,
                "selected provider identity lacks complete hydration evidence",
            )
        })
    }

    pub(crate) fn finish(self, roots: &BTreeSet<String>) -> ExecResult<FinishedGraph> {
        let mut retained = BTreeSet::new();
        let mut pending = roots.iter().cloned().collect::<Vec<_>>();
        while let Some(iid) = pending.pop() {
            if !retained.insert(iid.clone()) {
                continue;
            }
            let node = self.nodes.get(&iid).ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_MISSING,
                    "output references a provider identity absent from hydration evidence",
                )
            })?;
            if node.full {
                for role in &node.roles {
                    pending.extend(role.players.iter().map(|player| player.iid.clone()));
                }
            }
        }
        let ids = retained
            .iter()
            .enumerate()
            .map(|(index, iid)| {
                let index = u32::try_from(index).map_err(|_| {
                    resource_error(
                        ErrorCode::QUERY_MODEL_GRAPH_LIMIT,
                        "hydration graph ordinal exceeds the contract range",
                    )
                })?;
                Ok((iid.clone(), HydrationNodeId::new(index)))
            })
            .collect::<ExecResult<BTreeMap<_, _>>>()?;
        let mut nodes = Vec::with_capacity(retained.len());
        for iid in retained {
            let draft = &self.nodes[&iid];
            let mut attributes = draft
                .attributes
                .iter()
                .map(|(attribute, values)| {
                    HydrationAttributeEvidence::new(attribute.clone(), values.clone())
                })
                .collect::<Vec<_>>();
            // Registry field aliases determine model-member order, while the
            // remote graph contract canonicalizes evidence by provider
            // descriptor identity. Keep those independent order domains from
            // leaking into one another.
            attributes.sort_by(|left, right| left.attribute().cmp(right.attribute()));
            let mut roles = if draft.full {
                draft
                    .roles
                    .iter()
                    .map(|role| {
                        let players = role
                            .players
                            .iter()
                            .map(|player| {
                                ids.get(&player.iid)
                                    .copied()
                                    .map(|node| {
                                        HydrationReference::new(player.declared.clone(), node)
                                    })
                                    .ok_or_else(|| {
                                        evidence_error(
                                            ErrorCode::QUERY_MODEL_HYDRATION_MISSING,
                                            "relation role references missing player hydration",
                                        )
                                    })
                            })
                            .collect::<ExecResult<Vec<_>>>()?;
                        Ok(HydrationRoleEvidence::new(role.role.clone(), players))
                    })
                    .collect::<ExecResult<Vec<_>>>()?
            } else {
                Vec::new()
            };
            roles.sort_by(|left, right| left.role().cmp(right.role()));
            nodes.push(HydrationNode::new(
                ids[&iid],
                iid,
                draft.concrete.clone(),
                draft.kind,
                attributes,
                roles,
            ));
        }
        let graph = HydrationGraph::new(nodes).map_err(PlanExecutionError::Validation)?;
        Ok(FinishedGraph { graph, ids })
    }
}

pub(crate) struct FinishedGraph {
    pub(crate) graph: HydrationGraph,
    pub(crate) ids: BTreeMap<String, HydrationNodeId>,
}

impl FinishedGraph {
    pub(crate) fn reference(&self, declared: &TypeId, iid: &str) -> ExecResult<HydrationReference> {
        self.ids
            .get(iid)
            .copied()
            .map(|node| HydrationReference::new(declared.clone(), node))
            .ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_MISSING,
                    "output references a provider identity pruned from its hydration graph",
                )
            })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WireThingKind {
    Entity,
    Relation,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HydratedThingWire {
    pub(crate) binding: u16,
    pub(crate) concept_id: String,
    pub(crate) concrete_type: String,
    pub(crate) kind: WireThingKind,
    #[serde(default)]
    pub(crate) attributes: Vec<HydratedAttributeWire>,
    #[serde(default)]
    pub(crate) roles: Vec<HydratedRoleWire>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HydratedAttributeWire {
    pub(crate) field: String,
    pub(crate) value_type: String,
    pub(crate) values: Vec<JsonValue>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HydratedRoleWire {
    pub(crate) role: String,
    pub(crate) players: Vec<HydratedPlayerWire>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HydratedPlayerWire {
    pub(crate) concept_id: String,
    pub(crate) declared_type: String,
    pub(crate) concrete_type: String,
    pub(crate) kind: WireThingKind,
    #[serde(default)]
    pub(crate) attributes: Vec<HydratedAttributeWire>,
}

pub(crate) struct DecodedThing {
    pub(crate) node: NodeDraft,
    pub(crate) nested: Vec<NodeDraft>,
}

pub(crate) fn decode_hydrated_document(
    value: JsonValue,
    expected_binding: Option<u16>,
    authority: &HydrationAuthority<'_>,
) -> ExecResult<DecodedThing> {
    if let Ok(wire) = serde_json::from_value::<HydratedThingWire>(value.clone()) {
        if expected_binding.is_some_and(|expected| expected != wire.binding) {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_BINDING,
                "hydration document contains the wrong binding ordinal",
            ));
        }
        return decode_exact_thing(wire, authority);
    }
    let object = value.as_object().ok_or_else(|| {
        evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_DOCUMENT,
            "TypeDB hydration document is not an object",
        )
    })?;
    let binding = expected_binding
        .or_else(|| object.get("binding").and_then(json_u16))
        .ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_BINDING,
                "TypeDB hydration document omits its binding ordinal",
            )
        })?;
    let iid = object
        .get("concept_id")
        .and_then(json_string)
        .ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_IID,
                "TypeDB hydration document omits its provider IID",
            )
        })?
        .to_owned();
    let concrete_label = object
        .get("concrete_type")
        .and_then(json_string)
        .ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_DESCRIPTOR,
                "TypeDB hydration document omits its concrete type",
            )
        })?;
    let projected = authority.descriptor_by_label(concrete_label)?;
    validate_binding_concrete(binding, projected.descriptor(), authority)?;
    let attributes = decode_wildcard_attributes(projected, object.get("attributes"))?;
    let (roles, nested) = if projected.descriptor().kind() == TypeKind::Relation {
        decode_wildcard_roles(projected, object.get("roles"), authority)?
    } else {
        if object
            .get("roles")
            .is_some_and(|value| value.as_array().is_none_or(|roles| !roles.is_empty()))
        {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
                "hydrated entity unexpectedly carries relation roles",
            ));
        }
        (Vec::new(), Vec::new())
    };
    Ok(DecodedThing {
        node: NodeDraft {
            iid,
            concrete: projected.descriptor().clone(),
            kind: node_kind(projected.descriptor().kind())?,
            attributes,
            roles,
            full: true,
        },
        nested,
    })
}

pub(crate) fn decode_exact_thing(
    wire: HydratedThingWire,
    authority: &HydrationAuthority<'_>,
) -> ExecResult<DecodedThing> {
    let projected = authority.descriptor_by_label(&wire.concrete_type)?;
    validate_binding_concrete(wire.binding, projected.descriptor(), authority)?;
    validate_wire_kind(wire.kind, projected.descriptor().kind())?;
    let attributes = decode_exact_attributes(projected, wire.attributes)?;
    let (roles, nested) = if projected.descriptor().kind() == TypeKind::Relation {
        decode_exact_roles(projected, wire.roles, authority)?
    } else if wire.roles.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        return Err(evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
            "hydrated entity unexpectedly carries relation roles",
        ));
    };
    Ok(DecodedThing {
        node: NodeDraft {
            iid: wire.concept_id,
            concrete: projected.descriptor().clone(),
            kind: node_kind(projected.descriptor().kind())?,
            attributes,
            roles,
            full: true,
        },
        nested,
    })
}

pub(crate) fn validate_binding_concrete(
    binding: u16,
    concrete: &TypeId,
    authority: &HydrationAuthority<'_>,
) -> ExecResult<()> {
    if authority
        .binding(binding)?
        .concrete_descriptors()
        .contains(concrete)
    {
        Ok(())
    } else {
        Err(evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_DESCRIPTOR,
            "hydrated concrete type is outside the binding's validated subtype closure",
        ))
    }
}

pub(crate) fn decode_wildcard_attributes(
    descriptor: &HydrationDescriptor,
    value: Option<&JsonValue>,
) -> ExecResult<Vec<(AttributeId, Vec<ModelValue>)>> {
    let object = match value {
        None => None,
        Some(value) => Some(value.as_object().ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ATTRIBUTES,
                "TypeDB wildcard hydration attributes are not an object",
            )
        })?),
    };
    let mut result = Vec::with_capacity(descriptor.fields().len());
    for field in descriptor.fields() {
        let by_attribute = object.and_then(|object| object.get(field.attribute().label().as_str()));
        let by_alias = object.and_then(|object| object.get(field.alias()));
        if by_attribute.is_some()
            && by_alias.is_some()
            && field.alias() != field.attribute().label().as_str()
        {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ATTRIBUTES,
                "TypeDB wildcard hydration repeats one projected attribute under two names",
            ));
        }
        let raw = by_attribute.or(by_alias);
        result.push((
            field.attribute().clone(),
            decode_attribute_values(field, raw)?,
        ));
    }
    if let Some(object) = object {
        for name in object.keys() {
            let known = descriptor
                .fields()
                .iter()
                .any(|field| field.alias() == name || field.attribute().label().as_str() == name);
            if !known {
                return Err(evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_ATTRIBUTES,
                    "TypeDB wildcard hydration returned an undeclared attribute",
                ));
            }
        }
    }
    Ok(result)
}

pub(crate) fn decode_attribute_values(
    field: &HydrationField,
    raw: Option<&JsonValue>,
) -> ExecResult<Vec<ModelValue>> {
    let mut values = match raw {
        None => Vec::new(),
        Some(raw) if raw.is_null() => Vec::new(),
        Some(raw) => {
            // A vector is itself an array of numbers; its list is an array
            // of arrays.
            let vector = matches!(field.value_type(), ValueTypeTag::Vector { .. });
            let raw_values = raw
                .as_array()
                .filter(|values| !vector || values.iter().all(JsonValue::is_array))
                .map_or_else(|| vec![raw], |values| values.iter().collect());
            raw_values
                .into_iter()
                .filter(|value| !value.is_null())
                .map(|value| compatibility_value_from_json(value, field.value_type()))
                .collect::<ExecResult<Vec<_>>>()?
        }
    };
    canonicalize_field_values(field, &mut values)?;
    Ok(values)
}

pub(crate) fn decode_exact_attributes(
    descriptor: &HydrationDescriptor,
    attributes: Vec<HydratedAttributeWire>,
) -> ExecResult<Vec<(AttributeId, Vec<ModelValue>)>> {
    let mut by_attribute = BTreeMap::new();
    for attribute in attributes {
        let field = descriptor
            .fields()
            .iter()
            .find(|field| {
                field.alias() == attribute.field
                    || field.attribute().label().as_str() == attribute.field
            })
            .ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_ATTRIBUTES,
                    "typed hydration returned an undeclared attribute",
                )
            })?;
        if attribute.value_type != value_type_label(field.value_type()) {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_VALUE_TYPE,
                "typed hydration attribute declares the wrong scalar domain",
            ));
        }
        let mut values = attribute
            .values
            .iter()
            .map(|value| compatibility_value_from_json(value, field.value_type()))
            .collect::<ExecResult<Vec<_>>>()?;
        canonicalize_field_values(field, &mut values)?;
        if by_attribute
            .insert(field.attribute().clone(), values)
            .is_some()
        {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ATTRIBUTES,
                "typed hydration returns one attribute more than once",
            ));
        }
    }
    Ok(descriptor
        .fields()
        .iter()
        .map(|field| {
            (
                field.attribute().clone(),
                by_attribute.remove(field.attribute()).unwrap_or_default(),
            )
        })
        .collect())
}

pub(crate) fn canonicalize_field_values(
    field: &HydrationField,
    values: &mut Vec<ModelValue>,
) -> ExecResult<()> {
    if field.ordered() {
        return Ok(());
    }
    // TypeDB orders no vectors: they keep the representation order and
    // compare by equality.
    if matches!(field.value_type(), ValueTypeTag::Vector { .. }) {
        values.sort();
        values.dedup();
        return Ok(());
    }

    // Sort by semantic order, then by representation for a deterministic
    // order among values of the same instant. Only identical values
    // collapse: TypeDB stores two zoned times of the same instant at
    // different offsets as two values.
    for index in 1..values.len() {
        let mut current = index;
        while current > 0 {
            let semantic = values[current - 1]
                .semantic_cmp_same_domain(&values[current])
                .ok_or_else(|| {
                    evidence_error(
                        ErrorCode::QUERY_MODEL_HYDRATION_VALUE_ORDER,
                        "unordered hydration values are not comparable in their validated domain",
                    )
                })?;
            let canonical = semantic.then_with(|| values[current - 1].cmp(&values[current]));
            if canonical != Ordering::Greater {
                break;
            }
            values.swap(current - 1, current);
            current -= 1;
        }
    }
    values.dedup();
    Ok(())
}

pub(crate) fn decode_wildcard_roles(
    descriptor: &HydrationDescriptor,
    value: Option<&JsonValue>,
    authority: &HydrationAuthority<'_>,
) -> ExecResult<(Vec<RoleDraft>, Vec<NodeDraft>)> {
    let documents = match value {
        None => &[][..],
        Some(value) => value.as_array().ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
                "TypeDB nested role hydration is not a list",
            )
        })?,
    };
    let mut players = BTreeMap::<RoleId, Vec<PlayerDraft>>::new();
    let mut nested = Vec::new();
    // Parent-role evidence on a specializing subtype repeats players the
    // specializing role already lists; keep it only where it adds a player.
    let mut specialized = Vec::new();
    for document in documents {
        let document = document.as_object().ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
                "TypeDB nested role hydration member is not an object",
            )
        })?;
        let role_label = document.get("role").and_then(json_string).ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
                "TypeDB nested role hydration omits the role label",
            )
        })?;
        let role = projected_role(descriptor, role_label)?;
        let iid = document
            .get("player_concept_id")
            .and_then(json_string)
            .ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_ROLE_PLAYER,
                    "TypeDB nested role hydration omits the player IID",
                )
            })?
            .to_owned();
        let concrete_label = document
            .get("player_concrete_type")
            .and_then(json_string)
            .ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_ROLE_PLAYER,
                    "TypeDB nested role hydration omits the player concrete type",
                )
            })?;
        let projected = authority.descriptor_by_label(concrete_label)?;
        let declared = declared_player_type(role, projected.descriptor())?;
        let attributes = decode_wildcard_attributes(projected, document.get("attributes"))?;
        let node = NodeDraft {
            iid: iid.clone(),
            concrete: projected.descriptor().clone(),
            kind: node_kind(projected.descriptor().kind())?,
            attributes,
            roles: Vec::new(),
            full: false,
        };
        let player = PlayerDraft { declared, iid };
        if is_specialized_evidence(role, role_label) {
            specialized.push((role.role().clone(), player, node));
            continue;
        }
        nested.push(node);
        players.entry(role.role().clone()).or_default().push(player);
    }
    merge_specialized_evidence(&mut players, &mut nested, specialized);
    complete_roles(descriptor, players, nested)
}

/// Add parent-label evidence unless the specializing label already returned
/// that player. Compare against a snapshot of specializing-label players only,
/// so a player that fills a non-distinct role twice keeps both parent copies.
fn merge_specialized_evidence(
    players: &mut BTreeMap<RoleId, Vec<PlayerDraft>>,
    nested: &mut Vec<NodeDraft>,
    specialized: Vec<(RoleId, PlayerDraft, NodeDraft)>,
) {
    let direct: BTreeMap<RoleId, BTreeSet<String>> = players
        .iter()
        .map(|(role, listed)| {
            (
                role.clone(),
                listed.iter().map(|player| player.iid.clone()).collect(),
            )
        })
        .collect();
    for (role, player, node) in specialized {
        if direct
            .get(&role)
            .is_some_and(|iids| iids.contains(&player.iid))
        {
            continue;
        }
        nested.push(node);
        players.entry(role).or_default().push(player);
    }
}

pub(crate) fn decode_exact_roles(
    descriptor: &HydrationDescriptor,
    roles: Vec<HydratedRoleWire>,
    authority: &HydrationAuthority<'_>,
) -> ExecResult<(Vec<RoleDraft>, Vec<NodeDraft>)> {
    let mut grouped = BTreeMap::<RoleId, Vec<PlayerDraft>>::new();
    let mut nested = Vec::new();
    for wire_role in roles {
        let role = projected_role(descriptor, &wire_role.role)?;
        if grouped.contains_key(role.role()) {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
                "typed hydration returns one relation role more than once",
            ));
        }
        let mut role_players = Vec::new();
        for player in wire_role.players {
            let projected = authority.descriptor_by_label(&player.concrete_type)?;
            validate_wire_kind(player.kind, projected.descriptor().kind())?;
            let declared = TypeId::new(projected.descriptor().kind(), player.declared_type)
                .map_err(PlanExecutionError::Validation)?;
            let compatible = role.players().iter().any(|authority| {
                authority.declared_descriptor() == &declared
                    && authority
                        .concrete_descriptors()
                        .contains(projected.descriptor())
            });
            if !compatible {
                return Err(evidence_error(
                    ErrorCode::QUERY_MODEL_HYDRATION_ROLE_PLAYER,
                    "typed hydration role player violates its declared-to-concrete authority",
                ));
            }
            let attributes = decode_exact_attributes(projected, player.attributes)?;
            nested.push(NodeDraft {
                iid: player.concept_id.clone(),
                concrete: projected.descriptor().clone(),
                kind: node_kind(projected.descriptor().kind())?,
                attributes,
                roles: Vec::new(),
                full: false,
            });
            role_players.push(PlayerDraft {
                declared,
                iid: player.concept_id,
            });
        }
        grouped.insert(role.role().clone(), role_players);
    }
    complete_roles(descriptor, grouped, nested)
}

pub(crate) fn complete_roles(
    descriptor: &HydrationDescriptor,
    mut grouped: BTreeMap<RoleId, Vec<PlayerDraft>>,
    nested: Vec<NodeDraft>,
) -> ExecResult<(Vec<RoleDraft>, Vec<NodeDraft>)> {
    let mut roles = Vec::with_capacity(descriptor.roles().len());
    for projection in descriptor.roles() {
        let mut players = grouped.remove(projection.role()).unwrap_or_default();
        if !projection.ordered() {
            players.sort_by(|left, right| {
                (&left.iid, &left.declared).cmp(&(&right.iid, &right.declared))
            });
        }
        roles.push(RoleDraft {
            role: projection.role().clone(),
            reference_roles: projection.reference_roles().to_vec(),
            players,
        });
    }
    if !grouped.is_empty() {
        return Err(evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
            "hydration returned a role outside the concrete projection",
        ));
    }
    Ok((roles, nested))
}

pub(crate) fn projected_role<'a>(
    descriptor: &'a HydrationDescriptor,
    label: &str,
) -> ExecResult<&'a HydrationRole> {
    let (owner, role_label) = label
        .rsplit_once(':')
        .map_or((None, label), |(owner, role)| (Some(owner), role));
    let mut matches = descriptor.roles().iter().filter(|role| {
        role.role().label().as_str() == role_label
            && owner.is_none_or(|owner| {
                role.role().declaring_relation().as_str() == owner
                    || role.reference_roles().iter().any(|reference| {
                        reference.declaring_relation().as_str() == owner
                            && reference.label().as_str() == role_label
                    })
            })
    });
    let Some(role) = matches.next() else {
        return specializing_role(descriptor, owner, role_label);
    };
    if matches.next().is_some() {
        return Err(evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
            "hydration role label is ambiguous under the concrete relation",
        ));
    }
    Ok(role)
}

/// TypeDB answers a parent role on a relation subtype that specializes it
/// (`relates worker as member`) with the specializing role's players. Map
/// that evidence to the specializing role; any other role stays undeclared.
fn specializing_role<'a>(
    descriptor: &'a HydrationDescriptor,
    owner: Option<&str>,
    role_label: &str,
) -> ExecResult<&'a HydrationRole> {
    let undeclared = || {
        evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
            "hydration returned an undeclared relation role",
        )
    };
    let owner = owner.ok_or_else(undeclared)?;
    let mut matches = descriptor.roles().iter().filter(|role| {
        role.specialized_roles().iter().any(|replaced| {
            replaced.declaring_relation().as_str() == owner
                && replaced.label().as_str() == role_label
        })
    });
    let role = matches.next().ok_or_else(undeclared)?;
    if matches.next().is_some() {
        return Err(evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_ROLES,
            "hydration role label is ambiguous under the concrete relation",
        ));
    }
    Ok(role)
}

/// Whether a fetch of the `listed` role answers `role`'s players: the role
/// itself, a role it inherits, or a parent role it specializes (TypeDB
/// answers `member` on a relation that `relates employee as member` with
/// the employee).
pub(crate) fn answers_role(role: &HydrationRole, listed: &RoleId) -> bool {
    listed == role.role()
        || role.reference_roles().contains(listed)
        || role.specialized_roles().contains(listed)
}

/// Whether a role label reached its projected role through specialization.
fn is_specialized_evidence(role: &HydrationRole, label: &str) -> bool {
    label.rsplit_once(':').is_some_and(|(owner, role_label)| {
        role.specialized_roles().iter().any(|replaced| {
            replaced.declaring_relation().as_str() == owner
                && replaced.label().as_str() == role_label
        })
    })
}

pub(crate) fn declared_player_type(role: &HydrationRole, concrete: &TypeId) -> ExecResult<TypeId> {
    role.players()
        .iter()
        .find(|player| player.concrete_descriptors().contains(concrete))
        .map(|player| player.declared_descriptor().clone())
        .ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_HYDRATION_ROLE_PLAYER,
                "hydrated role player is outside the role's concrete player closure",
            )
        })
}

pub(crate) fn compatibility_value_from_json(
    value: &JsonValue,
    expected: ValueTypeTag,
) -> ExecResult<ModelValue> {
    let value = AttributeValue::from_json(value, &value_type_label(expected)).ok_or_else(|| {
        evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_VALUE_TYPE,
            "hydration attribute value does not match its validated scalar domain",
        )
    })?;
    adapt_value(&value).map_err(PlanExecutionError::Validation)
}

pub(crate) fn value_type_label(value_type: ValueTypeTag) -> std::borrow::Cow<'static, str> {
    crate::_attribute::ValueType::from(value_type).as_str()
}

pub(crate) fn validate_wire_kind(kind: WireThingKind, expected: TypeKind) -> ExecResult<()> {
    if matches!(
        (kind, expected),
        (WireThingKind::Entity, TypeKind::Entity) | (WireThingKind::Relation, TypeKind::Relation)
    ) {
        Ok(())
    } else {
        Err(evidence_error(
            ErrorCode::QUERY_MODEL_HYDRATION_KIND,
            "hydration thing kind contradicts its concrete descriptor",
        ))
    }
}

pub(crate) fn node_kind(kind: TypeKind) -> ExecResult<HydrationNodeKind> {
    match kind {
        TypeKind::Entity => Ok(HydrationNodeKind::Entity),
        TypeKind::Relation => Ok(HydrationNodeKind::Relation),
        TypeKind::Attribute | TypeKind::Struct => Err(validation_error(
            ErrorCode::QUERY_MODEL_HYDRATION_KIND,
            "model hydration projection contains a non-thing descriptor",
        )),
    }
}

pub(crate) fn json_string(value: &JsonValue) -> Option<&str> {
    bounded_unwrap_value(value)?.as_str()
}

pub(crate) fn json_u16(value: &JsonValue) -> Option<u16> {
    let value = bounded_unwrap_value(value)?;
    value
        .as_u64()
        .and_then(|value| u16::try_from(value).ok())
        .or_else(|| {
            value.as_f64().and_then(|value| {
                (value.is_finite()
                    && value.fract() == 0.0
                    && value >= 0.0
                    && value <= f64::from(u16::MAX))
                .then_some(value as u16)
            })
        })
}

pub(crate) fn bounded_unwrap_value(mut value: &JsonValue) -> Option<&JsonValue> {
    const MAX_WRAPPER_DEPTH: usize = 16;
    for _ in 0..=MAX_WRAPPER_DEPTH {
        let Some(next) = value.as_object().and_then(|object| object.get("value")) else {
            return Some(value);
        };
        value = next;
    }
    None
}

#[derive(Clone)]
pub(crate) enum SlotDraft {
    Singular { declared: TypeId, iid: String },
    Collection { declared: TypeId, iids: Vec<String> },
}

pub(crate) fn finish_hydrated_rows(
    graph: GraphBuilder,
    drafts: Vec<Vec<SlotDraft>>,
) -> ExecResult<(HydrationGraph, Vec<HydratedRow>)> {
    let roots = drafts
        .iter()
        .flat_map(|row| row.iter())
        .flat_map(|slot| match slot {
            SlotDraft::Singular { iid, .. } => std::slice::from_ref(iid).iter(),
            SlotDraft::Collection { iids, .. } => iids.iter(),
        })
        .cloned()
        .collect::<BTreeSet<_>>();
    let finished = graph.finish(&roots)?;
    let rows = drafts
        .into_iter()
        .map(|row| {
            let slots = row
                .into_iter()
                .map(|slot| match slot {
                    SlotDraft::Singular { declared, iid } => Ok(HydrationSlot::Singular {
                        value: finished.reference(&declared, &iid)?,
                    }),
                    SlotDraft::Collection { declared, iids } => Ok(HydrationSlot::Collection {
                        values: iids
                            .into_iter()
                            .map(|iid| finished.reference(&declared, &iid))
                            .collect::<ExecResult<Vec<_>>>()?,
                    }),
                })
                .collect::<ExecResult<Vec<_>>>()?;
            Ok(HydratedRow::new(slots))
        })
        .collect::<ExecResult<Vec<_>>>()?;
    Ok((finished.graph, rows))
}

pub(crate) fn try_sort_iids(
    values: &mut [String],
    order: &ModelStableOrder,
    graph: &GraphBuilder,
) -> ExecResult<()> {
    for index in 1..values.len() {
        let mut current = index;
        while current > 0
            && compare_iids_by_order(&values[current - 1], &values[current], order, graph)?
                == Ordering::Greater
        {
            values.swap(current - 1, current);
            current -= 1;
        }
    }
    Ok(())
}

pub(crate) fn compare_iids_by_order(
    left: &str,
    right: &str,
    order: &ModelStableOrder,
    graph: &GraphBuilder,
) -> ExecResult<Ordering> {
    for term in order.terms() {
        let left = order_field_value(graph.node(left)?, term.field())?;
        let right = order_field_value(graph.node(right)?, term.field())?;
        let ordering = compare_optional_field_values(left, right, term.missing(), term.field())?;
        let ordering = if term.direction()
            == type_bridge_contract::query_plan::ModelOrderDirection::Descending
        {
            ordering.reverse()
        } else {
            ordering
        };
        if ordering != Ordering::Equal {
            return Ok(ordering);
        }
    }
    Ok(left.cmp(right))
}

pub(crate) fn order_field_value<'a>(
    node: &'a NodeDraft,
    field: &ModelField,
) -> ExecResult<Option<&'a ModelValue>> {
    let values = node
        .attributes
        .iter()
        .find(|(attribute, _)| attribute == field.attribute())
        .map(|(_, values)| values.as_slice())
        .unwrap_or_default();
    if values.len() > 1 {
        return Err(field_evidence_error(
            ErrorCode::QUERY_MODEL_ORDER_NON_SCALAR,
            "stable order field carries more than one hydrated scalar value",
            field,
        ));
    }
    Ok(values.first())
}

pub(crate) fn compare_optional_values(
    left: Option<&ModelValue>,
    right: Option<&ModelValue>,
    missing: type_bridge_contract::query_plan::ModelMissingOrder,
) -> ExecResult<Ordering> {
    match (left, right) {
        (None, None) => Ok(Ordering::Equal),
        (None, Some(_)) => match missing {
            type_bridge_contract::query_plan::ModelMissingOrder::First => Ok(Ordering::Less),
            type_bridge_contract::query_plan::ModelMissingOrder::Last => Ok(Ordering::Greater),
            type_bridge_contract::query_plan::ModelMissingOrder::Reject => Err(evidence_error(
                ErrorCode::QUERY_MODEL_ORDER_MISSING,
                "stable order rejects missing hydrated values",
            )),
        },
        (Some(_), None) => match missing {
            type_bridge_contract::query_plan::ModelMissingOrder::First => Ok(Ordering::Greater),
            type_bridge_contract::query_plan::ModelMissingOrder::Last => Ok(Ordering::Less),
            type_bridge_contract::query_plan::ModelMissingOrder::Reject => Err(evidence_error(
                ErrorCode::QUERY_MODEL_ORDER_MISSING,
                "stable order rejects missing hydrated values",
            )),
        },
        (Some(left), Some(right)) => left.semantic_cmp_same_domain(right).ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_ORDER_VALUE_TYPE,
                "stable order values are not comparable in their validated domain",
            )
        }),
    }
}

pub(crate) fn validate_solution_order(
    solutions: &[Solution],
    order: &ModelStableOrder,
    graph: &GraphBuilder,
) -> ExecResult<()> {
    for adjacent in solutions.windows(2) {
        if compare_solutions_by_order(&adjacent[0], &adjacent[1], order, graph)?
            == Ordering::Greater
        {
            return Err(evidence_error(
                ErrorCode::QUERY_MODEL_UNSTABLE_PROVIDER_ORDER,
                "provider solutions violate the validator-derived stable total order",
            ));
        }
    }
    Ok(())
}

pub(crate) fn try_sort_solutions(
    values: &mut [Solution],
    order: &ModelStableOrder,
    graph: &GraphBuilder,
) -> ExecResult<()> {
    for value in values.iter() {
        compare_solutions_by_order(value, value, order, graph)?;
    }
    let mut failure = None;
    values.sort_by(
        |left, right| match compare_solutions_by_order(left, right, order, graph) {
            Ok(ordering) => ordering,
            Err(error) => {
                failure.get_or_insert(error);
                Ordering::Equal
            }
        },
    );
    if let Some(error) = failure {
        return Err(error);
    }
    Ok(())
}

pub(crate) fn compare_solutions_by_order(
    left: &Solution,
    right: &Solution,
    order: &ModelStableOrder,
    graph: &GraphBuilder,
) -> ExecResult<Ordering> {
    for term in order.terms() {
        let left = solution_field_values(left, graph, term.field())?;
        let right = solution_field_values(right, graph, term.field())?;
        if left.len() > 1 || right.len() > 1 {
            return Err(field_evidence_error(
                ErrorCode::QUERY_MODEL_ORDER_NON_SCALAR,
                "stable order field carries more than one hydrated scalar value",
                term.field(),
            ));
        }
        let ordering = compare_optional_field_values(
            left.first(),
            right.first(),
            term.missing(),
            term.field(),
        )?;
        let ordering = if term.direction()
            == type_bridge_contract::query_plan::ModelOrderDirection::Descending
        {
            ordering.reverse()
        } else {
            ordering
        };
        if ordering != Ordering::Equal {
            return Ok(ordering);
        }
    }
    for binding in order.identity_tiebreakers() {
        let left = left.bindings.get(&binding.get()).ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_SOLUTION_BINDING,
                "stable-order identity tie breaker references a missing binding",
            )
        })?;
        let right = right.bindings.get(&binding.get()).ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_SOLUTION_BINDING,
                "stable-order identity tie breaker references a missing binding",
            )
        })?;
        let ordering = left.cmp(right);
        if ordering != Ordering::Equal {
            return Ok(ordering);
        }
    }
    Ok(Ordering::Equal)
}

pub(crate) fn charge_selected_solution_semantics(
    solutions: &[Solution],
    graph: &GraphBuilder,
    limits: ModelReplyDecodeLimits,
    selected: Option<&BTreeSet<u16>>,
) -> ExecResult<()> {
    let mut hydrated_things = 0_u64;
    let mut attribute_values = 0_u64;
    for solution in solutions {
        for (binding, iid) in &solution.bindings {
            if selected.is_some_and(|selected| !selected.contains(binding)) {
                continue;
            }
            let node = graph.node(iid)?;
            hydrated_things = hydrated_things.checked_add(1).ok_or_else(|| {
                resource_error(
                    ErrorCode::QUERY_MODEL_GRAPH_LIMIT,
                    "hydrated thing multiplicity counter overflowed",
                )
            })?;
            attribute_values = attribute_values
                .checked_add(node_attribute_value_count(node)?)
                .ok_or_else(|| {
                    resource_error(
                        ErrorCode::QUERY_MODEL_ATTRIBUTE_LIMIT,
                        "hydrated attribute-value multiplicity counter overflowed",
                    )
                })?;
            for role in &node.roles {
                for player in &role.players {
                    hydrated_things = hydrated_things.checked_add(1).ok_or_else(|| {
                        resource_error(
                            ErrorCode::QUERY_MODEL_GRAPH_LIMIT,
                            "hydrated thing multiplicity counter overflowed",
                        )
                    })?;
                    attribute_values = attribute_values
                        .checked_add(node_attribute_value_count(graph.node(&player.iid)?)?)
                        .ok_or_else(|| {
                            resource_error(
                                ErrorCode::QUERY_MODEL_ATTRIBUTE_LIMIT,
                                "hydrated attribute-value multiplicity counter overflowed",
                            )
                        })?;
                }
            }
        }
    }
    if hydrated_things > limits.max_graph_nodes {
        return Err(resource_error(
            ErrorCode::QUERY_MODEL_GRAPH_LIMIT,
            "provider hydration exceeded the hydrated-thing ceiling",
        ));
    }
    if attribute_values > limits.max_attribute_values {
        return Err(resource_error(
            ErrorCode::QUERY_MODEL_ATTRIBUTE_LIMIT,
            "provider hydration exceeded the attribute-value ceiling",
        ));
    }
    Ok(())
}

pub(crate) fn node_attribute_value_count(node: &NodeDraft) -> ExecResult<u64> {
    node.attributes
        .iter()
        .try_fold(0_u64, |count, (_, values)| {
            count
                .checked_add(u64::try_from(values.len()).unwrap_or(u64::MAX))
                .ok_or_else(|| {
                    resource_error(
                        ErrorCode::QUERY_MODEL_ATTRIBUTE_LIMIT,
                        "hydrated attribute-value counter overflowed",
                    )
                })
        })
}

pub(crate) type PredicateWitnesses = BTreeMap<(u16, String, AttributeId), Vec<ModelValue>>;

fn predicate_field_values<'a>(
    solution: &Solution,
    graph: &'a GraphBuilder,
    field: &ModelField,
    native: Option<(&'a PredicateWitnesses, &BTreeSet<u16>)>,
) -> ExecResult<&'a [ModelValue]> {
    if let Some((witnesses, selected)) = native
        && !selected.contains(&field.binding().get())
    {
        let iid = solution
            .bindings
            .get(&field.binding().get())
            .ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_SOLUTION_BINDING,
                    "predicate witness omits its binding",
                )
            })?;
        return witnesses
            .get(&(
                field.binding().get(),
                iid.clone(),
                field.attribute().clone(),
            ))
            .map(Vec::as_slice)
            .ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_PREDICATE_EVIDENCE,
                    "predicate witness column is missing",
                )
            });
    }
    solution_field_values(solution, graph, field)
}

pub(crate) fn evaluate_pattern_with_witnesses(
    pattern: &ModelPredicate,
    solution: &Solution,
    graph: &GraphBuilder,
    native: Option<(&PredicateWitnesses, &BTreeSet<u16>)>,
) -> ExecResult<bool> {
    Ok(recheck_pattern(pattern, solution, graph, native)? != Some(false))
}

// None is native-only evidence: negation must not turn an unchecked edge into a refusal.
fn recheck_pattern(
    pattern: &ModelPredicate,
    solution: &Solution,
    graph: &GraphBuilder,
    native: Option<(&PredicateWitnesses, &BTreeSet<u16>)>,
) -> ExecResult<Option<bool>> {
    match pattern {
        ModelPredicate::FieldValue {
            field,
            comparator,
            value,
        } => {
            for candidate in predicate_field_values(solution, graph, field, native)? {
                if compare_predicate_values(*comparator, candidate, value)? {
                    return Ok(Some(true));
                }
            }
            Ok(Some(false))
        }
        ModelPredicate::FieldComparison {
            left,
            comparator,
            right,
        } => {
            let left = predicate_field_values(solution, graph, left, native)?;
            let right = predicate_field_values(solution, graph, right, native)?;
            for left in left {
                for right in right {
                    if compare_predicate_values(*comparator, left, right)? {
                        return Ok(Some(true));
                    }
                }
            }
            Ok(Some(false))
        }
        ModelPredicate::FieldPresence { field, present } => Ok(Some(
            predicate_field_values(solution, graph, field, native)?.is_empty() != *present,
        )),
        ModelPredicate::BindingIid { binding, iid } => {
            Ok(Some(solution.bindings.get(&binding.get()).is_some_and(
                |candidate| candidate.eq_ignore_ascii_case(iid),
            )))
        }
        ModelPredicate::RoleEdge {
            relation,
            role,
            player,
            ..
        } => {
            if native.is_some_and(|(_, selected)| !selected.contains(&relation.get())) {
                return Ok(None);
            }
            let relation_iid = solution.bindings.get(&relation.get()).ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_SOLUTION_BINDING,
                    "role edge references a missing relation binding",
                )
            })?;
            let player_iid = solution.bindings.get(&player.get()).ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_SOLUTION_BINDING,
                    "role edge references a missing player binding",
                )
            })?;
            let relation = graph.node(relation_iid)?;
            Ok(Some(relation.roles.iter().any(|candidate| {
                (&candidate.role == role || candidate.reference_roles.contains(role))
                    && candidate
                        .players
                        .iter()
                        .any(|candidate| candidate.iid == *player_iid)
            })))
        }
        ModelPredicate::Reachable {
            source,
            target,
            max_depth,
            ..
        } => {
            if *max_depth == 0 {
                Ok(Some(
                    solution.bindings.get(&source.get()) == solution.bindings.get(&target.get()),
                ))
            } else {
                // Positive path witnesses are intentionally existential and
                // projected away by the typed compiler. The provider boundary
                // is trusted only for that path proof; both public endpoints
                // and every materialized node remain independently checked.
                Ok(None)
            }
        }
        ModelPredicate::And { patterns } => {
            let mut unchecked = false;
            for child in patterns {
                match recheck_pattern(child, solution, graph, native)? {
                    Some(false) => return Ok(Some(false)),
                    None => unchecked = true,
                    Some(true) => {}
                }
            }
            Ok((!unchecked).then_some(true))
        }
        ModelPredicate::Or { patterns } => {
            let mut unchecked = false;
            for child in patterns {
                match recheck_pattern(child, solution, graph, native)? {
                    Some(true) => return Ok(Some(true)),
                    None => unchecked = true,
                    Some(false) => {}
                }
            }
            Ok((!unchecked).then_some(false))
        }
        ModelPredicate::Not { pattern } => {
            Ok(recheck_pattern(pattern, solution, graph, native)?.map(|value| !value))
        }
    }
}

pub(crate) fn solution_field_values<'a>(
    solution: &Solution,
    graph: &'a GraphBuilder,
    field: &ModelField,
) -> ExecResult<&'a [ModelValue]> {
    let iid = solution
        .bindings
        .get(&field.binding().get())
        .ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_MODEL_SOLUTION_BINDING,
                "field predicate references a missing binding",
            )
        })?;
    Ok(graph
        .node(iid)?
        .attributes
        .iter()
        .find(|(attribute, _)| attribute == field.attribute())
        .map(|(_, values)| values.as_slice())
        .unwrap_or_default())
}

pub(crate) fn compare_predicate_values(
    comparator: ModelComparator,
    left: &ModelValue,
    right: &ModelValue,
) -> ExecResult<bool> {
    match comparator {
        ModelComparator::Equal | ModelComparator::NotEqual => {
            let equal = left
                .semantic_cmp_same_domain(right)
                .map(|ordering| ordering == Ordering::Equal)
                .ok_or_else(|| {
                    evidence_error(
                        ErrorCode::QUERY_MODEL_PREDICATE_EQUAL_TYPE,
                        "predicate values do not share their validated scalar domain",
                    )
                })?;
            Ok(if comparator == ModelComparator::Equal {
                equal
            } else {
                !equal
            })
        }
        ModelComparator::Less
        | ModelComparator::LessOrEqual
        | ModelComparator::Greater
        | ModelComparator::GreaterOrEqual => {
            let ordering = left.semantic_cmp_same_domain(right).ok_or_else(|| {
                evidence_error(
                    ErrorCode::QUERY_MODEL_PREDICATE_ORDER_TYPE,
                    "predicate values are not order-compatible",
                )
            })?;
            Ok(match comparator {
                ModelComparator::Less => ordering == Ordering::Less,
                ModelComparator::LessOrEqual => ordering != Ordering::Greater,
                ModelComparator::Greater => ordering == Ordering::Greater,
                ModelComparator::GreaterOrEqual => ordering != Ordering::Less,
                _ => false,
            })
        }
        ModelComparator::Contains
        | ModelComparator::StartsWith
        | ModelComparator::EndsWith
        | ModelComparator::Regex => {
            let left = compatibility_string(left)?;
            let right = compatibility_string(right)?;
            match comparator {
                ModelComparator::Contains => Ok(UniCase::new(left.as_str())
                    .to_folded_case()
                    .contains(&UniCase::new(right.as_str()).to_folded_case())),
                ModelComparator::StartsWith => Ok(left.starts_with(&right)),
                ModelComparator::EndsWith => Ok(left.ends_with(&right)),
                ModelComparator::Regex => Regex::new(&right)
                    .map(|regex| regex.is_match(&left))
                    .map_err(|_| {
                        validation_error(
                            ErrorCode::QUERY_MODEL_REGEX,
                            "validated compatibility predicate contains an invalid regular expression",
                        )
                    }),
                _ => Ok(false),
            }
        }
    }
}

pub(crate) fn compatibility_string(value: &ModelValue) -> ExecResult<String> {
    if value.value_type() != ValueTypeTag::String {
        return Err(evidence_error(
            ErrorCode::QUERY_MODEL_PREDICATE_STRING_TYPE,
            "string predicate operator received a non-string value",
        ));
    }
    if let Some(type_bridge_contract::value::CanonicalValue::String(value)) =
        value.canonical_value()
    {
        return Ok(value.as_str().to_owned());
    }
    value.released_text().ok_or_else(|| {
        evidence_error(
            ErrorCode::QUERY_MODEL_PREDICATE_STRING_TYPE,
            "string predicate value has no canonical or released representation",
        )
    })
}

pub(crate) fn validation_error(code: ErrorCode, message: &'static str) -> PlanExecutionError {
    PlanExecutionError::Validation(Diagnostic::new(code, message))
}

pub(crate) fn evidence_error(code: ErrorCode, message: &'static str) -> PlanExecutionError {
    PlanExecutionError::Validation(Diagnostic::new(code, message))
}

pub(crate) fn field_evidence_error(
    code: ErrorCode,
    message: &'static str,
    field: &ModelField,
) -> PlanExecutionError {
    let owner_kind = match field.descriptor().kind() {
        type_bridge_contract::id::TypeKind::Entity => "entity",
        type_bridge_contract::id::TypeKind::Relation => "relation",
        type_bridge_contract::id::TypeKind::Attribute => "attribute",
        type_bridge_contract::id::TypeKind::Struct => "struct",
    };
    PlanExecutionError::Validation(
        Diagnostic::new(code, message)
            .with_detail(
                "field_owner",
                format!("{owner_kind}:{}", field.descriptor().label().as_str()),
            )
            .with_detail("field_name", field.attribute().label().as_str().to_owned()),
    )
}

pub(crate) fn compare_optional_field_values(
    left: Option<&ModelValue>,
    right: Option<&ModelValue>,
    missing: type_bridge_contract::query_plan::ModelMissingOrder,
    field: &ModelField,
) -> ExecResult<Ordering> {
    compare_optional_values(left, right, missing).map_err(|error| match error {
        PlanExecutionError::Validation(diagnostic)
            if diagnostic.code().as_str() == "query_model_order_missing" =>
        {
            field_evidence_error(
                ErrorCode::QUERY_MODEL_ORDER_MISSING,
                "stable order rejects missing hydrated values",
                field,
            )
        }
        PlanExecutionError::Validation(diagnostic)
            if diagnostic.code().as_str() == "query_model_order_value_type" =>
        {
            field_evidence_error(
                ErrorCode::QUERY_MODEL_ORDER_VALUE_TYPE,
                "stable order values are not comparable in their validated domain",
                field,
            )
        }
        error => error,
    })
}

pub(crate) fn resource_error(code: ErrorCode, message: &'static str) -> PlanExecutionError {
    PlanExecutionError::Validation(Diagnostic::new(code, message))
}

/// Issue graph references from documents already validated against the plan.
pub(crate) fn graph_from_verified_plan_documents(
    registry: &crate::_registry::DescriptorRegistry,
    request: &super::ValidatedMatchRequest,
    plan: &type_bridge_contract::query_plan::QueryPlan,
    documents: &[JsonValue],
    limits: crate::QueryExecutionResourceLimits,
) -> ExecResult<(HydrationGraph, Vec<HydrationReference>)> {
    use super::descriptor_plan::{MatchRequestAdapterAuthority, build_hydration};
    let metadata = MatchRequestAdapterAuthority::from_registry(registry)
        .map_err(PlanExecutionError::Validation)?;
    let projection = build_hydration(
        request.request(),
        registry,
        metadata.context().resolved_schema(),
    )
    .map_err(PlanExecutionError::Validation)?;
    let authority = HydrationAuthority::new(&projection)?;
    let declared = authority.binding(0)?.declared_descriptor().clone();
    let mut graph = GraphBuilder::new(ModelReplyDecodeLimits {
        max_bytes: limits.bytes,
        max_items: limits.items,
        max_graph_nodes: limits.graph_nodes,
        max_attribute_values: limits.attribute_values,
        max_collection_members: limits.collection_members,
        max_role_players: limits.role_players,
    });
    let order = insert_plan_documents(&mut graph, &authority, 0, plan, documents)?;
    let finished = graph.finish(&order.iter().cloned().collect())?;
    let references = order
        .iter()
        .map(|iid| finished.reference(&declared, iid))
        .collect::<ExecResult<Vec<_>>>()?;
    Ok((finished.graph, references))
}

pub(crate) fn validate_plan_documents(
    plan: &type_bridge_contract::query_plan::QueryPlan,
    documents: &[JsonValue],
    limits: crate::QueryExecutionResourceLimits,
) -> ExecResult<()> {
    if documents.len() as u64 > limits.items {
        return Err(PlanExecutionError::Validation(
            type_bridge_contract::execution_limits::diagnostic(
                type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT,
                type_bridge_contract::execution_limits::scope::FETCH_DOCUMENTS,
                documents.len() as u64,
                limits.items,
            ),
        ));
    }
    let bytes = serde_json::to_vec(documents)
        .map_err(|_| {
            evidence_error(
                ErrorCode::QUERY_PLAN_HYDRATION_DOCUMENT,
                "fetch documents cannot encode",
            )
        })?
        .len();
    if bytes as u64 > limits.bytes {
        return Err(PlanExecutionError::Validation(
            type_bridge_contract::execution_limits::diagnostic(
                type_bridge_contract::error_code::ErrorCode::RESPONSE_BYTE_LIMIT,
                type_bridge_contract::execution_limits::scope::FETCH_DOCUMENTS,
                bytes as u64,
                limits.bytes,
            ),
        ));
    }
    let answer = crate::query_plan_exec::PlanAnswer::Documents(documents.to_vec())
        .to_staged(plan)
        .map_err(PlanExecutionError::Validation)?;
    answer
        .validate_for(plan)
        .map_err(PlanExecutionError::Validation)?;
    if answer.item_count() > limits.items {
        return Err(PlanExecutionError::Validation(
            type_bridge_contract::execution_limits::diagnostic(
                type_bridge_contract::error_code::ErrorCode::PROCESSED_ITEM_LIMIT,
                type_bridge_contract::execution_limits::scope::FETCH_DOCUMENTS,
                answer.item_count(),
                limits.items,
            ),
        ));
    }
    let counts = answer.resource_counts();
    for (actual, maximum, code) in [
        (
            counts[0],
            limits.graph_nodes,
            ErrorCode::QUERY_MODEL_GRAPH_LIMIT,
        ),
        (
            counts[1],
            limits.attribute_values,
            ErrorCode::QUERY_MODEL_ATTRIBUTE_LIMIT,
        ),
        (
            counts[2],
            limits.collection_members,
            ErrorCode::QUERY_MODEL_COLLECTION_LIMIT,
        ),
        (
            counts[3],
            limits.role_players,
            ErrorCode::QUERY_MODEL_ROLE_PLAYER_LIMIT,
        ),
    ] {
        if actual > maximum {
            return Err(resource_error(
                code,
                "fetch documents exceed the semantic answer budget",
            ));
        }
    }

    Ok(())
}

type HydratedPartition<'a> = (BindingId, &'a [TypeId], Vec<String>);

/// Assemble wire-validated role subsets before the complete-model hydration checks.
pub(crate) fn insert_hydration_partitions<'a>(
    graph: &mut GraphBuilder,
    authority: &HydrationAuthority<'_>,
    partitions: &'a [(usize, BindingId, Vec<TypeId>)],
    plans: &[type_bridge_contract::query_plan::QueryPlan],
    answers: &[&crate::query_plan_exec::PlanAnswer],
) -> ExecResult<Vec<HydratedPartition<'a>>> {
    let mut hydrated = Vec::new();
    for group in partitions.chunk_by(|left, right| left.1 == right.1 && left.2 == right.2) {
        let (_, binding, concrete) = &group[0];
        let pieces = group
            .iter()
            .map(|(index, _, _)| {
                let Some(crate::query_plan_exec::PlanAnswer::Documents(documents)) =
                    answers.get(*index)
                else {
                    return Err(evidence_error(
                        ErrorCode::QUERY_PLAN_RESULT_DOCUMENTS,
                        "hydration plan did not return documents",
                    ));
                };
                let plan = &plans[*index];
                if documents.iter().any(|document| {
                    !concrete.iter().any(|type_id| {
                        document.get("_type").and_then(JsonValue::as_str)
                            == Some(type_id.label().as_str())
                    })
                }) {
                    return Err(evidence_error(
                        ErrorCode::QUERY_PLAN_RESULT_TYPE,
                        "concrete hydration partition returned another type",
                    ));
                }
                Ok((plan, documents.as_slice()))
            })
            .collect::<ExecResult<Vec<_>>>()?;
        let iids = if let [(plan, documents)] = pieces.as_slice() {
            insert_plan_documents(graph, authority, binding.get(), plan, documents)?
        } else {
            insert_partitioned_plan_documents(graph, authority, binding.get(), &pieces)?
        };
        hydrated.push((*binding, concrete.as_slice(), iids));
    }
    Ok(hydrated)
}

fn insert_partitioned_plan_documents(
    graph: &mut GraphBuilder,
    authority: &HydrationAuthority<'_>,
    binding: u16,
    partitions: &[(&type_bridge_contract::query_plan::QueryPlan, &[JsonValue])],
) -> ExecResult<Vec<String>> {
    use type_bridge_contract::query_plan::{DocumentRole, Stage, ThingDocument};
    let conflict = || {
        evidence_error(
            ErrorCode::QUERY_PLAN_HYDRATION_CONFLICT,
            "split model fetch carries contradictory or incomplete evidence",
        )
    };
    let mut roles = Vec::new();
    let mut seen_roles = BTreeSet::new();
    let mut roots: BTreeMap<String, JsonValue> = BTreeMap::new();
    let mut players: BTreeMap<(String, usize), BTreeMap<String, JsonValue>> = BTreeMap::new();
    let mut expected = None;
    for (plan, documents) in partitions {
        let document = plan
            .pipeline()
            .iter()
            .find_map(|stage| match stage {
                Stage::Fetch(document) => Some(document),
                _ => None,
            })
            .ok_or_else(conflict)?;
        let offset = roles.len();
        for role in &document.roles {
            if !seen_roles.insert(role.role.clone()) {
                return Err(conflict());
            }
            roles.push(DocumentRole::collected(role.role.clone()));
        }
        let mut actual = BTreeSet::new();
        for value in *documents {
            let iid = value
                .get("_iid")
                .and_then(json_string)
                .ok_or_else(conflict)?;
            actual.insert(iid.to_owned());
            // The unchanged thing-document wire format repeats root attributes in every subset.
            let root = serde_json::json!({"_iid": iid, "_type": value["_type"], "attributes": value["attributes"]});
            if let Some(previous) = roots.get(iid) {
                if previous != &root {
                    return Err(conflict());
                }
            } else {
                roots.insert(iid.to_owned(), root);
            }
            for (index, role) in document.roles.iter().enumerate() {
                let listed = if role.collect {
                    value
                        .get(format!("_role_{index}_players"))
                        .and_then(JsonValue::as_array)
                        .ok_or_else(conflict)?
                        .clone()
                } else if let Some(player) = value
                    .get(format!("_role_{index}_iid"))
                    .and_then(json_string)
                {
                    vec![
                        serde_json::json!({"_iid": player, "_type": value[format!("_role_{index}_type")], "attributes": value[format!("_role_{index}_attributes")]}),
                    ]
                } else {
                    vec![]
                };
                for player in listed {
                    let player_iid = player
                        .get("_iid")
                        .and_then(json_string)
                        .ok_or_else(conflict)?
                        .to_owned();
                    let role_players = players.entry((iid.to_owned(), offset + index)).or_default();
                    if let Some(previous) = role_players.get(&player_iid) {
                        if previous != &player {
                            return Err(conflict());
                        }
                    } else {
                        role_players.insert(player_iid, player);
                    }
                }
            }
        }
        if expected
            .as_ref()
            .is_some_and(|expected| expected != &actual)
        {
            return Err(conflict());
        }
        expected = Some(actual);
    }
    let mut documents = Vec::with_capacity(roots.len());
    for (iid, mut root) in roots {
        for index in 0..roles.len() {
            root[format!("_role_{index}_players")] = JsonValue::Array(
                players
                    .remove(&(iid.clone(), index))
                    .unwrap_or_default()
                    .into_values()
                    .collect(),
            );
        }
        documents.push(root);
    }
    insert_thing_documents(
        graph,
        authority,
        binding,
        &ThingDocument::new(BindingId::new(binding).map_err(|_| conflict())?, roles),
        &documents,
    )
}

pub(crate) fn insert_plan_documents(
    graph: &mut GraphBuilder,
    authority: &HydrationAuthority<'_>,
    binding: u16,
    plan: &type_bridge_contract::query_plan::QueryPlan,
    documents: &[JsonValue],
) -> ExecResult<Vec<String>> {
    use type_bridge_contract::query_plan::Stage;
    let document = plan
        .pipeline()
        .iter()
        .find_map(|stage| match stage {
            Stage::Fetch(document) => Some(document),
            _ => None,
        })
        .ok_or_else(|| {
            validation_error(
                ErrorCode::QUERY_PLAN_HYDRATION_FETCH,
                "model materialization requires a thing fetch",
            )
        })?;
    insert_thing_documents(graph, authority, binding, document, documents)
}

fn insert_thing_documents(
    graph: &mut GraphBuilder,
    authority: &HydrationAuthority<'_>,
    binding: u16,
    document: &type_bridge_contract::query_plan::ThingDocument,
    documents: &[JsonValue],
) -> ExecResult<Vec<String>> {
    // TypeDB 3 unordered roles are sets of player IIDs: repeated links add no occurrence.
    // Coalesce Cartesian fan-out across other roles, keeping each role index separate.
    type PlayerDocuments = BTreeMap<(usize, String), JsonValue>;
    let mut grouped: BTreeMap<String, (JsonValue, PlayerDocuments)> = BTreeMap::new();
    let mut order = Vec::new();
    for value in documents {
        let iid = value.get("_iid").and_then(json_string).ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_PLAN_HYDRATION_IID,
                "fetch document omits its IID",
            )
        })?;
        let concrete = value.get("_type").and_then(json_string).ok_or_else(|| {
            evidence_error(
                ErrorCode::QUERY_PLAN_HYDRATION_TYPE,
                "fetch document omits its concrete type",
            )
        })?;
        let descriptor = authority.descriptor_by_label(concrete)?;
        if descriptor.roles().iter().any(|role| {
            !document
                .roles
                .iter()
                .any(|listed| answers_role(role, &listed.role))
        }) {
            return Err(evidence_error(
                ErrorCode::QUERY_PLAN_HYDRATION_ROLES,
                "model fetch omits an effective relation role",
            ));
        }
        let root = serde_json::json!({"binding":binding,"concept_id":iid,"concrete_type":concrete,"attributes":value["attributes"]});
        if !grouped.contains_key(iid) {
            order.push(iid.to_owned());
        }
        let (stored, players) = grouped
            .entry(iid.to_owned())
            .or_insert_with(|| (root.clone(), BTreeMap::new()));
        if *stored != root {
            return Err(evidence_error(
                ErrorCode::QUERY_PLAN_HYDRATION_CONFLICT,
                "one IID has contradictory fetch evidence",
            ));
        }
        for (index, listed) in document.roles.iter().enumerate() {
            let role_name = format!(
                "{}:{}",
                listed.role.declaring_relation(),
                listed.role.label()
            );
            let collected;
            let triples;
            let player_documents = if listed.collect {
                collected = value
                    .get(format!("_role_{index}_players"))
                    .and_then(JsonValue::as_array)
                    .ok_or_else(|| {
                        evidence_error(
                            ErrorCode::QUERY_PLAN_HYDRATION_ROLES,
                            "collected role list is missing",
                        )
                    })?;
                collected.as_slice()
            } else {
                let Some(player) = value
                    .get(format!("_role_{index}_iid"))
                    .and_then(json_string)
                else {
                    continue;
                };
                triples = [
                    serde_json::json!({"_iid": player, "_type": value[format!("_role_{index}_type")], "attributes": value[format!("_role_{index}_attributes")]}),
                ];
                triples.as_slice()
            };
            if !player_documents.is_empty() && projected_role(descriptor, &role_name)?.ordered() {
                return Err(evidence_error(
                    ErrorCode::QUERY_PLAN_HYDRATION_ORDERED_ROLE,
                    "populated ordered roles require provider fetch ordinals",
                ));
            }
            for player in player_documents {
                let iid = player.get("_iid").and_then(json_string).ok_or_else(|| {
                    evidence_error(
                        ErrorCode::QUERY_PLAN_HYDRATION_IID,
                        "player document omits its IID",
                    )
                })?;
                let key = (index, iid.to_owned());
                let player = serde_json::json!({ "role": role_name, "player_concept_id": iid, "player_concrete_type": player["_type"], "attributes": player["attributes"] });
                if let Some(previous) = players.insert(key, player.clone())
                    && previous != player
                {
                    return Err(evidence_error(
                        ErrorCode::QUERY_PLAN_HYDRATION_CONFLICT,
                        "one player IID has contradictory fetch evidence",
                    ));
                }
            }
        }
    }
    for (_, (mut value, players)) in grouped {
        value["roles"] = JsonValue::Array(players.into_values().collect());
        let decoded = decode_hydrated_document(value, Some(binding), authority)?;
        for nested in decoded.nested {
            graph.insert(nested)?;
        }
        graph.insert(decoded.node)?;
    }
    Ok(order)
}

#[cfg(test)]
mod predicate_recheck_tests {
    use super::*;
    use type_bridge_contract::migration_assertion::BindingId;
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};

    #[test]
    fn native_only_predicates_stay_unchecked_under_negation_and_boolean_trees() {
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let employment = TypeId::new(TypeKind::Relation, "employment").unwrap();
        let field = AttributeId::new("name").unwrap();
        let value = |text| {
            ModelValue::canonical(CanonicalValue::String(CanonicalString::new(text).unwrap()))
        };
        let mut graph = GraphBuilder::new(ModelReplyDecodeLimits::DEFAULT_CEILING);
        graph
            .insert(NodeDraft {
                iid: "0x01".into(),
                concrete: person.clone(),
                kind: HydrationNodeKind::Entity,
                attributes: vec![(field.clone(), vec![value("Ada")])],
                roles: vec![],
                full: true,
            })
            .unwrap();
        let solution = Solution {
            bindings: BTreeMap::from([(0, "0x01".into()), (1, "0x02".into())]),
        };
        let witnesses = PredicateWitnesses::new();
        let selected = BTreeSet::from([0]);
        let native = Some((&witnesses, &selected));
        let role = |label| ModelPredicate::RoleEdge {
            relation: BindingId::new(1).unwrap(),
            player: BindingId::new(0).unwrap(),
            relation_type: employment.clone(),
            role: RoleId::new("employment", label).unwrap(),
            include_relation_subtypes: false,
        };
        let not = |pattern| ModelPredicate::Not {
            pattern: Box::new(pattern),
        };
        let predicate = ModelPredicate::And {
            patterns: vec![role("employee"), not(role("manager"))],
        };
        assert!(evaluate_pattern_with_witnesses(&predicate, &solution, &graph, native).unwrap());
        let reachable = ModelPredicate::Reachable {
            min_depth: 1,
            max_depth: 2,
            relation: employment.clone(),
            role_from: RoleId::new("employment", "employee").unwrap(),
            role_to: RoleId::new("employment", "manager").unwrap(),
            source: BindingId::new(0).unwrap(),
            target: BindingId::new(1).unwrap(),
        };
        assert!(
            evaluate_pattern_with_witnesses(&not(reachable), &solution, &graph, native).unwrap()
        );
        let hydrated = |text| ModelPredicate::FieldValue {
            field: ModelField::new(
                BindingId::new(0).unwrap(),
                person.clone(),
                field.clone(),
                ValueTypeTag::String,
            ),
            comparator: ModelComparator::Equal,
            value: value(text),
        };
        let cases = [
            (hydrated("Ada"), Some(true)),
            (hydrated("Grace"), Some(false)),
            (role("employee"), None),
        ];
        for (left, lhs) in &cases {
            assert_eq!(
                recheck_pattern(&not(left.clone()), &solution, &graph, native).unwrap(),
                lhs.map(|value| !value)
            );
            for (right, rhs) in &cases {
                let and = if *lhs == Some(false) || *rhs == Some(false) {
                    Some(false)
                } else if lhs.is_none() || rhs.is_none() {
                    None
                } else {
                    Some(true)
                };
                let or = if *lhs == Some(true) || *rhs == Some(true) {
                    Some(true)
                } else if lhs.is_none() || rhs.is_none() {
                    None
                } else {
                    Some(false)
                };
                for (pattern, expected) in [
                    (
                        ModelPredicate::And {
                            patterns: vec![left.clone(), right.clone()],
                        },
                        and,
                    ),
                    (
                        ModelPredicate::Or {
                            patterns: vec![left.clone(), right.clone()],
                        },
                        or,
                    ),
                ] {
                    assert_eq!(
                        recheck_pattern(&pattern, &solution, &graph, native).unwrap(),
                        expected
                    );
                    assert_eq!(
                        evaluate_pattern_with_witnesses(&pattern, &solution, &graph, native)
                            .unwrap(),
                        expected != Some(false)
                    );
                }
            }
        }
        assert!(
            !evaluate_pattern_with_witnesses(&hydrated("Grace"), &solution, &graph, native)
                .unwrap()
        );
    }
}

#[cfg(test)]
mod specialized_role_tests {
    use super::*;
    use type_bridge_contract::query_plan::HydrationPlayer;
    use type_bridge_contract::value::Cardinality;

    fn employment() -> HydrationDescriptor {
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        HydrationDescriptor::new(
            TypeId::new(TypeKind::Relation, "employment").unwrap(),
            vec![],
            vec![
                HydrationRole::new(
                    RoleId::new("employment", "worker").unwrap(),
                    vec![RoleId::new("employment", "worker").unwrap()],
                    vec![HydrationPlayer::new(person.clone(), vec![person])],
                    Cardinality::new(1, Some(1)).unwrap(),
                    false,
                    false,
                )
                .with_specialized_roles(vec![RoleId::new("membership", "member").unwrap()]),
            ],
        )
    }

    #[test]
    fn a_specialized_parent_role_maps_to_its_specializing_role() {
        let descriptor = employment();
        for label in ["employment:worker", "membership:member"] {
            assert_eq!(
                projected_role(&descriptor, label).unwrap().role(),
                &RoleId::new("employment", "worker").unwrap(),
                "{label}"
            );
        }
        assert!(is_specialized_evidence(
            projected_role(&descriptor, "membership:member").unwrap(),
            "membership:member"
        ));
    }

    #[test]
    fn parent_evidence_merges_against_specializing_label_players_only() {
        let worker = RoleId::new("employment", "worker").unwrap();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let draft = |iid: &str| PlayerDraft {
            declared: person.clone(),
            iid: iid.into(),
        };
        let node = |iid: &str| NodeDraft {
            iid: iid.into(),
            concrete: person.clone(),
            kind: HydrationNodeKind::Entity,
            attributes: vec![],
            roles: vec![],
            full: false,
        };
        // 0x01 came back under the specializing label; its parent copy merges.
        // 0x02 came back twice under the parent label only; both copies stay.
        let mut players = BTreeMap::from([(worker.clone(), vec![draft("0x01")])]);
        let mut nested = vec![node("0x01")];
        merge_specialized_evidence(
            &mut players,
            &mut nested,
            vec![
                (worker.clone(), draft("0x01"), node("0x01")),
                (worker.clone(), draft("0x02"), node("0x02")),
                (worker.clone(), draft("0x02"), node("0x02")),
            ],
        );
        let iids: Vec<_> = players[&worker].iter().map(|p| p.iid.as_str()).collect();
        assert_eq!(iids, ["0x01", "0x02", "0x02"]);
        assert_eq!(nested.len(), 3);
    }

    #[test]
    fn a_parent_role_the_subtype_does_not_specialize_stays_undeclared() {
        let descriptor = employment();
        for label in ["membership:sponsor", "other:member", "member"] {
            let Err(PlanExecutionError::Validation(error)) = projected_role(&descriptor, label)
            else {
                panic!("{label} must be refused");
            };
            assert_eq!(
                error.code().as_str(),
                "query_model_hydration_roles",
                "{label}"
            );
        }
    }
}
