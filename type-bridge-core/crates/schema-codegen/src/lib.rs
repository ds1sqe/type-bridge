//! Deterministic emitters over validated binding-neutral runtime projections.

#![deny(missing_docs)]

use std::collections::{BTreeMap, BTreeSet};

mod c;
mod package;
mod python;
mod rust;
mod typescript;

pub use c::CEmitter;
pub use package::{GeneratedPackage, MIGRATION_HISTORY_BUNDLE_RESOURCE};
pub use python::PythonEmitter;
pub use rust::RustEmitter;
pub use typescript::TypeScriptEmitter;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::TypeId;
use type_bridge_contract::projection::{
    BindingTarget, FunctionReturnProjection, ModelProjection, ProjectedAnnotation,
    ProjectedTypeRef, ProjectionConfig, RuntimeProjection,
};
use type_bridge_contract::schema::{
    AnnotationFactId, AnnotationKindId, SchemaAnnotationValue, encode_declared_schema,
};
use type_bridge_contract::value::ValueTypeTag;
use type_bridge_schema::{
    ResolvedSchema, VerifiedSchemaAuthority, encode_schema_authority, project,
};

/// Verify that a runtime projection carries the exact feature-selected
/// handler and fixed-resource evidence emitted for its binding target.
///
/// This is the shared package-admission boundary for generated runtimes. It
/// derives all evidence from the verified schema authority, recomputes the
/// complete projection, and rejects self-consistent projections forged with a
/// legacy or foreign emitter ledger.
pub fn verify_projection_evidence(
    authority: &VerifiedSchemaAuthority,
    projection: &RuntimeProjection,
) -> Result<(), Diagnostic> {
    let schema = authority.resolved_schema();
    let reproject =
        |target,
         handlers: &[type_bridge_contract::projection::ProjectionHandler],
         resources: &[type_bridge_contract::projection::CodeResourceDigest]| {
            project(schema, target, projection.config(), handlers, resources).map_err(|_| {
            Diagnostic::new(ErrorCode::SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH, "runtime projection cannot be reproduced from the verified schema authority and emitter evidence")
        })
        };
    let expected = match projection.target() {
        BindingTarget::Python => {
            if projection.config().python_naming_policy()
                != ProjectionConfig::python().python_naming_policy()
            {
                return Err(Diagnostic::new(
                    ErrorCode::SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH,
                    "Python runtime projection carries a foreign target configuration",
                ));
            }
            let emitter = PythonEmitter::new();
            reproject(
                BindingTarget::Python,
                &emitter.generator_handlers_for(schema),
                &emitter.code_resources_for(schema)?,
            )?
        }
        BindingTarget::TypeScript => {
            if projection.config().typescript_naming_policy()
                != ProjectionConfig::typescript().typescript_naming_policy()
            {
                return Err(Diagnostic::new(
                    ErrorCode::SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH,
                    "TypeScript runtime projection carries a foreign target configuration",
                ));
            }
            let emitter = TypeScriptEmitter::new();
            reproject(
                BindingTarget::TypeScript,
                &emitter.generator_handlers_for(schema),
                &emitter.code_resources_for(schema)?,
            )?
        }
        BindingTarget::Rust => {
            if projection.config().rust_naming_policy()
                != ProjectionConfig::rust().rust_naming_policy()
                || projection.config().rust_create_policy()
                    != ProjectionConfig::rust().rust_create_policy()
            {
                return Err(Diagnostic::new(
                    ErrorCode::SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH,
                    "Rust runtime projection carries a foreign target configuration",
                ));
            }
            let emitter = RustEmitter::new();
            reproject(
                BindingTarget::Rust,
                &emitter.generator_handlers_for(schema),
                &emitter.code_resources_for(schema)?,
            )?
        }
        BindingTarget::C => {
            if projection.config().c_symbol_prefix().is_none() {
                return Err(Diagnostic::new(
                    ErrorCode::SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH,
                    "C runtime projection omits its generated link-namespace configuration",
                ));
            }
            let emitter = CEmitter::new();
            reproject(
                BindingTarget::C,
                &emitter.generator_handlers_for(schema),
                &emitter.code_resources_for(schema)?,
            )?
        }
        _ => {
            return Err(Diagnostic::new(
                ErrorCode::SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH,
                "runtime projection targets an unsupported generated binding",
            ));
        }
    };
    if &expected != projection {
        return Err(Diagnostic::new(
            ErrorCode::SCHEMA_CODEGEN_PROJECTION_EVIDENCE_MISMATCH,
            "runtime projection differs from the exact feature-selected emitter evidence",
        ));
    }
    Ok(())
}

/// Refuse a projection with a vector attribute: this generator has no
/// vector field yet.
fn refuse_vector_attributes(projection: &RuntimeProjection) -> Result<(), Diagnostic> {
    let attribute = projection.models().iter().find_map(|(id, model)| {
        matches!(
            model.declaration().value_type(),
            Some(ValueTypeTag::Vector { .. })
        )
        .then(|| id.label().as_str().to_owned())
    });
    vector_refusal(
        attribute,
        "this generator has no field for a vector value type yet",
    )
}

/// Refuse a projection whose schema functions or structs carry a vector
/// value: no generator spells a vector there yet.
fn refuse_vector_signatures(projection: &RuntimeProjection) -> Result<(), Diagnostic> {
    let scalar = |type_ref: &ProjectedTypeRef| {
        matches!(
            type_ref,
            ProjectedTypeRef::Scalar(ValueTypeTag::Vector { .. })
        )
    };
    let function = projection.functions().values().find_map(|function| {
        let elements = match function.returns() {
            FunctionReturnProjection::Scalar(element) => std::slice::from_ref(element),
            FunctionReturnProjection::Tuple(elements)
            | FunctionReturnProjection::Stream(elements) => elements.as_slice(),
        };
        (function
            .parameters()
            .iter()
            .any(|parameter| scalar(parameter.type_ref()))
            || elements.iter().any(|element| scalar(element.type_ref())))
        .then(|| function.id().label().as_str().to_owned())
    });
    let structure = projection.structs().values().find_map(|structure| {
        structure
            .fields()
            .iter()
            .any(|field| matches!(field.value_type(), ValueTypeTag::Vector { .. }))
            .then(|| structure.id().label().as_str().to_owned())
    });
    vector_refusal(
        function.or(structure),
        "a vector value in a schema function or struct has no generated form yet",
    )
}

fn vector_refusal(label: Option<String>, message: &'static str) -> Result<(), Diagnostic> {
    match label {
        None => Ok(()),
        Some(label) => Err(
            Diagnostic::new(ErrorCode::VECTOR_VALUE_UNSUPPORTED, message)
                .with_detail("label", label),
        ),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EmbeddedAuthority {
    canonical_envelope_json: String,
    declared_schema_json: String,
    managed_scope_id: String,
    semantic_profile_id: String,
}

fn embedded_authority(
    projection: &type_bridge_contract::projection::RuntimeProjection,
    authority: &VerifiedSchemaAuthority,
) -> Result<EmbeddedAuthority, Diagnostic> {
    if projection.semantic_fingerprint() != authority.resolved_schema().semantic_fingerprint() {
        return Err(Diagnostic::new(
            ErrorCode::SCHEMA_CODEGEN_AUTHORITY_MISMATCH,
            "runtime projection and verified schema authority have different semantic fingerprints",
        ));
    }

    let canonical_envelope_json =
        String::from_utf8(encode_schema_authority(authority)).map_err(|_| {
            Diagnostic::new(
                ErrorCode::SCHEMA_CODEGEN_NON_UTF8_AUTHORITY,
                "canonical schema-authority JSON must be UTF-8",
            )
        })?;
    let declared_schema_json =
        String::from_utf8(encode_declared_schema(authority.declared_schema())?).map_err(|_| {
            Diagnostic::new(
                ErrorCode::SCHEMA_CODEGEN_NON_UTF8_DECLARED_SCHEMA,
                "canonical declared-schema JSON must be UTF-8",
            )
        })?;

    Ok(EmbeddedAuthority {
        canonical_envelope_json,
        declared_schema_json,
        managed_scope_id: authority.managed_scope().id().as_str().to_owned(),
        semantic_profile_id: authority.semantic_profile().id().as_str().to_owned(),
    })
}

fn resolved_schema_uses_ordered_collections(schema: &ResolvedSchema) -> bool {
    schema.types().values().any(|model| {
        model
            .owns()
            .values()
            .any(|owns| !owns.collection_mode().is_unordered())
            || model
                .relates()
                .values()
                .any(|relates| !relates.collection_mode().is_unordered())
    })
}

fn projection_uses_ordered_collections(projection: &RuntimeProjection) -> bool {
    projection.models().values().any(|model| {
        model
            .query_tokens()
            .fields()
            .values()
            .any(|field| !field.multiplicity().collection_mode().is_unordered())
            || model
                .query_tokens()
                .roles()
                .values()
                .any(|role| !role.multiplicity().collection_mode().is_unordered())
    })
}

/// Where a binding stands for a role's player.
#[derive(Clone, Copy)]
enum RoleUse {
    /// A condition: TypeDB narrows an abstract binding to the descendants
    /// that play the role, so any abstract ancestor of a player stands.
    Condition,
    /// An insert, link or unlink: TypeDB refuses an abstract binding when
    /// one of its concrete descendants plays no such role (INF4).
    Write,
}

/// The abstract models a role admits as players besides its concrete
/// `accepted_players`, as TypeDB matches an abstract type's binding against
/// its concrete descendants: in a condition, every abstract ancestor of a
/// player; in a write, those whose concrete descendants all play it. Errs
/// when a player or an ancestor is absent.
fn abstract_role_players(
    projection: &RuntimeProjection,
    accepted_players: &BTreeSet<TypeId>,
    role_use: RoleUse,
) -> Result<BTreeSet<TypeId>, &'static str> {
    let incompatible_ancestors: BTreeSet<_> = match role_use {
        RoleUse::Condition => BTreeSet::new(),
        RoleUse::Write => projection
            .models()
            .values()
            .filter(|model| {
                !model.declaration().is_abstract() && !accepted_players.contains(model.id())
            })
            .flat_map(|model| model.complete_read().nominal_upcasts())
            .collect(),
    };
    let mut players = BTreeSet::new();
    for player in accepted_players {
        let projected = projection
            .models()
            .get(player)
            .ok_or("role token references an absent player model")?;
        for ancestor in projected.complete_read().nominal_upcasts() {
            let ancestor = projection
                .models()
                .get(ancestor)
                .ok_or("role token references an absent nominal ancestor")?;
            if ancestor.declaration().is_abstract()
                && !incompatible_ancestors.contains(ancestor.id())
            {
                players.insert(ancestor.id().clone());
            }
        }
    }
    Ok(players)
}

fn supports_scalar_plan_writes(model: &ModelProjection) -> bool {
    model.create().enabled()
        && model.create().fields().iter().all(|field| {
            field.multiplicity().container()
                == type_bridge_contract::projection::ProjectedContainer::Scalar
                && field.multiplicity().collection_mode().is_unordered()
        })
        && model
            .create()
            .roles()
            .values()
            .all(|role| role.multiplicity().collection_mode().is_unordered())
}

fn model_documentation(model: &ModelProjection) -> Option<String> {
    let type_doc = documentation_annotation(model.declaration().annotations());
    let direct_sub_doc = model
        .declaration()
        .direct_sub()
        .and_then(|sub| documentation_annotation(sub.annotations()).map(|doc| (sub, doc)));

    match (type_doc, direct_sub_doc) {
        (None, None) => None,
        (Some(type_doc), None) => Some(type_doc.to_owned()),
        (type_doc, Some((sub, sub_doc))) => {
            let edge_doc = format!(
                "Direct subtype of `{}`:\n{sub_doc}",
                sub.id().supertype().label()
            );
            Some(match type_doc {
                Some(type_doc) => format!("{type_doc}\n\n{edge_doc}"),
                None => edge_doc,
            })
        }
    }
}

fn documentation_annotation(
    annotations: &BTreeMap<AnnotationFactId, ProjectedAnnotation>,
) -> Option<&str> {
    annotations.values().find_map(|annotation| {
        if annotation.id().kind() != &AnnotationKindId::Doc {
            return None;
        }
        match annotation.value() {
            SchemaAnnotationValue::Doc(doc) => Some(doc.as_str()),
            _ => None,
        }
    })
}
