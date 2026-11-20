use std::collections::{BTreeMap, BTreeSet};

use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory};
use type_bridge_contract::fingerprint::{CanonicalizationVersion, Fingerprint, FingerprintDomain};
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::projection::{
    BindingTarget, C_MODEL_MEMBER_RESERVED_NAMES, CNamingPolicy, CodeResourceDigest,
    CompleteReadProjection, CreateFieldProjection, CreateProjection, CreateRoleProjection,
    DeclarationProjection, DeclaredRoleProjection, DirectSubProjection, EmissionPlan,
    FieldTokenProjection, FunctionParameterProjection, FunctionProjection,
    FunctionReturnElementProjection, FunctionReturnProjection, ModelProjection,
    PYTHON_MODEL_RESERVED_NAMES, PYTHON_PUBLIC_QUERY_NAMES, PYTHON_PUBLIC_RUNTIME_NAMES,
    PYTHON_PUBLIC_SCHEMA_NAMES, PlayingProjection, ProjectedAnnotation, ProjectedModelForm,
    ProjectedModelUse, ProjectedMultiplicity, ProjectedTypeRef, ProjectionConfig,
    ProjectionHandler, QueryTokenProjection, RUST_MODEL_RESERVED_NAMES, RUST_TYPE_RESERVED_NAMES,
    ReadFieldProjection, ReadRoleProjection, ReferenceReadProjection, RoleTokenProjection,
    RuntimeProjection, RustCreatePolicy, StructFieldProjection, StructProjection,
    TYPESCRIPT_MODEL_RESERVED_NAMES, TYPESCRIPT_ORDERED_PUBLIC_RUNTIME_NAMES,
    TYPESCRIPT_PUBLIC_RUNTIME_NAMES, TYPESCRIPT_PUBLIC_SCHEMA_NAMES, TargetIdentifier,
};
use type_bridge_contract::schema::{
    AnnotationFactId, AnnotationKindId, AnnotationSubjectId, FunctionReturnMode, OwnsFactId,
    RelatesFactId, SchemaAnnotationValue, SchemaDiagnostic, SchemaDiagnostics, TypeReference,
    ValueFactId,
};

use crate::resolve::{EffectiveRelates, ResolvedSchema, ResolvedType};

const C_MAX_TARGET_IDENTIFIER_BYTES: usize = 255;
const C_IDENTIFIER_DIGEST_DOMAIN: &str = "typebridge.binding.c-identifier";
const C_IDENTIFIER_CANONICALIZATION: &str = "typebridge.c-identifier/v1";

fn no_source(error: Diagnostic) -> SchemaDiagnostics {
    SchemaDiagnostics::one(SchemaDiagnostic::new(error, None))
}

fn projection_error(code: &'static str, message: impl Into<String>) -> SchemaDiagnostics {
    crate::diagnostic::diagnostic(DiagnosticCategory::InvalidContract, code, message, None)
}

fn python_class_name(label: &str) -> String {
    label
        .replace('_', "-")
        .split('-')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut output = first.to_uppercase().collect::<String>();
                    let rest = chars.as_str();
                    let uniform = part.chars().all(char::is_uppercase)
                        || part.chars().all(char::is_lowercase);
                    if uniform {
                        output.push_str(&rest.to_lowercase());
                    } else {
                        output.push_str(rest);
                    }
                    output
                }
                None => String::new(),
            }
        })
        .collect()
}

fn python_member_name(label: &str) -> String {
    label.replace('-', "_")
}

fn typescript_member_name(label: &str) -> String {
    let class_name = python_class_name(label);
    let mut chars = class_name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

fn rust_member_name(label: &str) -> String {
    label.replace('-', "_").to_ascii_lowercase()
}

fn c_label_stem(label: &str) -> String {
    let mut escaped = String::with_capacity(label.len());
    let bytes = label.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => escaped.push(char::from(byte)),
            b'-' | b'_' => {
                // A separator touching a generated prefix, suffix or another separator
                // would produce a reserved double underscore in C++ consumers.
                if index == 0 || index + 1 == bytes.len() || escaped.ends_with('_') {
                    escaped.push_str("zu");
                } else {
                    escaped.push('_');
                }
            }
            _ => escaped.push_str(&format!("zx{byte:02x}")),
        }
    }
    escaped
}

fn c_identifier(value: String) -> Result<TargetIdentifier, SchemaDiagnostics> {
    let bounded = if value.len() <= C_MAX_TARGET_IDENTIFIER_BYTES {
        value
    } else {
        let digest = Fingerprint::compute(
            FingerprintDomain::new(C_IDENTIFIER_DIGEST_DOMAIN)
                .expect("the built-in C identifier fingerprint domain is valid"),
            CanonicalizationVersion::new(C_IDENTIFIER_CANONICALIZATION)
                .expect("the built-in C identifier canonicalization is valid"),
            None,
            value.as_bytes(),
        )
        .digest()
        .to_hex();
        let mut stem_bytes = C_MAX_TARGET_IDENTIFIER_BYTES - digest.len() - 1;
        while value.as_bytes().get(stem_bytes - 1) == Some(&b'_') {
            stem_bytes -= 1;
        }
        format!("{}_{}", &value[..stem_bytes], digest)
    };
    TargetIdentifier::c(bounded).map_err(no_source)
}

fn python_identifier(mut value: String) -> Result<TargetIdentifier, SchemaDiagnostics> {
    if !value.is_empty() && TargetIdentifier::python(&value).is_err() {
        value.push('_');
    }
    if matches!(value.as_str(), "iid" | "model_config" | "model_fields")
        || value.starts_with("__") && value.ends_with("__")
    {
        return Err(projection_error(
            "reserved_python_projection_identifier",
            "projected Python name collides with generated runtime state",
        ));
    }
    TargetIdentifier::python(value).map_err(no_source)
}

fn typescript_identifier(mut value: String) -> Result<TargetIdentifier, SchemaDiagnostics> {
    if !value.is_empty() && TargetIdentifier::typescript(&value).is_err() {
        value.push('_');
    }
    if matches!(
        value.as_str(),
        "iid"
            | "typeToken"
            | "fields"
            | "roles"
            | "plays"
            | "create"
            | "reference"
            | "prototype"
            | "__proto__"
    ) {
        return Err(projection_error(
            "reserved_typescript_projection_identifier",
            "projected TypeScript name collides with generated runtime state",
        ));
    }
    TargetIdentifier::typescript(value).map_err(no_source)
}

fn rust_identifier(mut value: String) -> Result<TargetIdentifier, SchemaDiagnostics> {
    if !value.is_empty() && TargetIdentifier::rust(&value).is_err() {
        value.push('_');
    }
    TargetIdentifier::rust(value).map_err(no_source)
}

struct ProjectionNamer<'a> {
    target: BindingTarget,
    c_symbol_prefix: Option<&'a str>,
}

impl<'a> ProjectionNamer<'a> {
    fn new(target: BindingTarget, config: &'a ProjectionConfig) -> Result<Self, SchemaDiagnostics> {
        let c_symbol_prefix = if target == BindingTarget::C {
            if config.c_naming_policy() != Some(CNamingPolicy::TypeBridgeV2) {
                return Err(projection_error(
                    "unsupported_c_naming_policy",
                    "C projection does not recognize the configured naming policy",
                ));
            }
            Some(
                config
                    .c_symbol_prefix()
                    .ok_or_else(|| {
                        projection_error(
                            "missing_c_symbol_prefix",
                            "C projection configuration omits its symbol prefix",
                        )
                    })?
                    .as_str(),
            )
        } else {
            None
        };
        Ok(Self {
            target,
            c_symbol_prefix,
        })
    }

    fn c_symbol_prefix(&self) -> &str {
        self.c_symbol_prefix
            .expect("C naming is only requested for a validated C configuration")
    }

    fn c_label_identifier(&self, label: &str) -> Result<TargetIdentifier, SchemaDiagnostics> {
        let mut name = c_label_stem(label);
        if type_bridge_contract::projection::C_PUBLIC_QUERY_TYPE_SUFFIXES.contains(&name.as_str()) {
            name.push_str("zk");
        }
        c_identifier(
            type_bridge_contract::projection::c_automatic_root(self.c_symbol_prefix(), &name)
                .map_err(no_source)?,
        )
    }

    fn c_member_identifier(&self, label: &str) -> Result<TargetIdentifier, SchemaDiagnostics> {
        let mut name = c_label_stem(label);
        if C_MODEL_MEMBER_RESERVED_NAMES.contains(&name.as_str()) {
            name.push_str("zk");
        }
        c_identifier(
            type_bridge_contract::projection::c_automatic_root(self.c_symbol_prefix(), &name)
                .map_err(no_source)?,
        )
    }

    fn class_identifier(&self, label: &str) -> Result<TargetIdentifier, SchemaDiagnostics> {
        let mut value = python_class_name(label);
        if self.target == BindingTarget::Python {
            if PYTHON_PUBLIC_RUNTIME_NAMES
                .iter()
                .chain(PYTHON_PUBLIC_QUERY_NAMES)
                .chain(PYTHON_PUBLIC_SCHEMA_NAMES)
                .any(|name| *name == value)
            {
                value.push('_');
            }
            python_identifier(value)
        } else if self.target == BindingTarget::TypeScript {
            if TYPESCRIPT_PUBLIC_RUNTIME_NAMES
                .iter()
                .chain(TYPESCRIPT_ORDERED_PUBLIC_RUNTIME_NAMES)
                .chain(TYPESCRIPT_PUBLIC_SCHEMA_NAMES)
                .any(|name| *name == value)
            {
                value.push('_');
            }
            typescript_identifier(value)
        } else if self.target == BindingTarget::Rust {
            if RUST_TYPE_RESERVED_NAMES.contains(&value.as_str()) {
                value.push('_');
            }
            rust_identifier(value)
        } else if self.target == BindingTarget::C {
            self.c_label_identifier(label)
        } else {
            Err(projection_error(
                "unsupported_binding_projection_target",
                "schema projection does not support this binding target",
            ))
        }
    }

    fn member_identifier(&self, label: &str) -> Result<TargetIdentifier, SchemaDiagnostics> {
        if self.target == BindingTarget::Python {
            python_identifier(python_member_name(label))
        } else if self.target == BindingTarget::TypeScript {
            typescript_identifier(typescript_member_name(label))
        } else if self.target == BindingTarget::Rust {
            rust_identifier(rust_member_name(label))
        } else if self.target == BindingTarget::C {
            self.c_member_identifier(label)
        } else {
            Err(projection_error(
                "unsupported_binding_projection_target",
                "schema projection does not support this binding target",
            ))
        }
    }

    fn model_member_identifier(
        &self,
        owner: &TargetIdentifier,
        label: &str,
        escapes: &mut Vec<MemberEscape>,
    ) -> Result<TargetIdentifier, SchemaDiagnostics> {
        if self.target == BindingTarget::TypeScript {
            let mut name = typescript_member_name(label);
            if TYPESCRIPT_MODEL_RESERVED_NAMES.contains(&name.as_str()) {
                name.push('_');
                escapes.push(MemberEscape {
                    target: BindingTarget::TypeScript,
                    owner: owner.as_str().to_owned(),
                    label: label.to_owned(),
                    projected: name.clone(),
                });
            }
            typescript_identifier(name)
        } else if self.target == BindingTarget::Python {
            let mut name = python_member_name(label);
            if PYTHON_MODEL_RESERVED_NAMES.contains(&name.as_str()) {
                name.push('_');
            }
            python_identifier(name)
        } else if self.target == BindingTarget::Rust {
            let mut name = self.member_identifier(label)?.as_str().to_owned();
            while RUST_MODEL_RESERVED_NAMES.contains(&name.as_str()) {
                name.push('_');
            }
            rust_identifier(name)
        } else {
            self.member_identifier(label)
        }
    }

    fn reference_identifier(
        &self,
        name: &TargetIdentifier,
    ) -> Result<TargetIdentifier, SchemaDiagnostics> {
        if self.target == BindingTarget::Python {
            python_identifier(format!("{}Ref", name.as_str()))
        } else if self.target == BindingTarget::TypeScript {
            typescript_identifier(format!("{}Ref", name.as_str()))
        } else if self.target == BindingTarget::Rust {
            rust_identifier(format!("{}Ref", name.as_str()))
        } else if self.target == BindingTarget::C {
            c_identifier(format!("{}_ref", name.as_str()))
        } else {
            Err(projection_error(
                "unsupported_binding_projection_target",
                "schema projection does not support this binding target",
            ))
        }
    }

    fn query_token_identifier(
        &self,
        model_name: &TargetIdentifier,
    ) -> Result<Option<TargetIdentifier>, SchemaDiagnostics> {
        if self.target == BindingTarget::Rust {
            rust_identifier(format!("{}Type", model_name.as_str())).map(Some)
        } else if self.target == BindingTarget::C {
            c_identifier(format!("{}_type", model_name.as_str())).map(Some)
        } else {
            Ok(None)
        }
    }

    fn player_union_identifier(
        &self,
        model_name: &TargetIdentifier,
        role_label: &str,
    ) -> Result<Option<TargetIdentifier>, SchemaDiagnostics> {
        if self.target == BindingTarget::Rust {
            rust_identifier(format!(
                "{}{}Player",
                model_name.as_str(),
                python_class_name(role_label),
            ))
            .map(Some)
        } else if self.target == BindingTarget::C {
            c_identifier(format!(
                "{}_{}_player",
                model_name.as_str(),
                c_label_stem(role_label),
            ))
            .map(Some)
        } else {
            Ok(None)
        }
    }

    fn create_identifier(
        &self,
        model_name: &TargetIdentifier,
    ) -> Result<Option<TargetIdentifier>, SchemaDiagnostics> {
        if self.target == BindingTarget::Rust {
            rust_identifier(format!("{}Create", model_name.as_str())).map(Some)
        } else if self.target == BindingTarget::C {
            c_identifier(format!("{}_create", model_name.as_str())).map(Some)
        } else {
            Ok(None)
        }
    }

    fn playing_identifier(
        &self,
        player_label: &str,
        relation_label: &str,
        role_label: &str,
    ) -> Result<TargetIdentifier, SchemaDiagnostics> {
        if self.target == BindingTarget::C {
            c_identifier(format!(
                "{}_plays_{}_relation_{}_role_{}",
                self.c_symbol_prefix(),
                c_label_stem(player_label),
                c_label_stem(relation_label),
                c_label_stem(role_label),
            ))
        } else {
            self.member_identifier(&format!(
                "plays-{player_label}-{relation_label}-{role_label}"
            ))
        }
    }

    fn c_schema_package_identifier(&self) -> Result<Option<TargetIdentifier>, SchemaDiagnostics> {
        if self.target == BindingTarget::C {
            c_identifier(format!("{}_schema_package_open", self.c_symbol_prefix())).map(Some)
        } else {
            Ok(None)
        }
    }
}

#[derive(Default)]
struct NameRegistry {
    c_escapes: Option<Vec<MemberEscape>>,
    c_surface_symbols: BTreeSet<String>,
    names: BTreeMap<(String, String), String>,
}

impl NameRegistry {
    // Schema signatures and constructor fields retain declaration order. Allocate
    // their public names in canonical label order before assembling those shapes.
    fn members<'a>(
        &mut self,
        namespace: &str,
        labels: impl Iterator<Item = &'a str>,
        mut spelling: impl FnMut(&str) -> Result<TargetIdentifier, SchemaDiagnostics>,
    ) -> Result<BTreeMap<&'a str, TargetIdentifier>, SchemaDiagnostics> {
        labels
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|label| {
                let name = self.insert(namespace, spelling(label)?, label)?;
                Ok((label, name))
            })
            .collect()
    }

    fn root_declaration(
        &mut self,
        name: TargetIdentifier,
        label: &str,
        kind: &str,
    ) -> Result<TargetIdentifier, SchemaDiagnostics> {
        let identity = format!("{kind}:{label}");
        if self.c_escapes.is_none() {
            return self.insert("root", name, identity);
        }
        let mut candidate = name.clone();
        for index in 2_u32.. {
            if !self.c_surface_symbols.contains(candidate.as_str())
                && !self
                    .names
                    .contains_key(&("root".to_owned(), candidate.as_str().to_owned()))
            {
                break;
            }
            candidate = c_identifier(format!("{}_{index}", name.as_str()))?;
        }
        if candidate != name {
            self.c_escapes.as_mut().unwrap().push(MemberEscape {
                target: BindingTarget::C,
                owner: "root".to_owned(),
                label: label.to_owned(),
                projected: candidate.as_str().to_owned(),
            });
        }
        self.insert("root", candidate, identity)
    }

    fn c_model(
        &mut self,
        id: &TypeId,
        prefix: &str,
        base: TargetIdentifier,
    ) -> Result<TargetIdentifier, SchemaDiagnostics> {
        let mut name = base.clone();
        for index in 2_u32.. {
            let mut family = vec![name.as_str().to_owned()];
            let stem = name
                .as_str()
                .strip_prefix(prefix)
                .and_then(|suffix| suffix.strip_prefix('_'))
                .unwrap_or(name.as_str());
            let subtypes = type_bridge_contract::projection::c_subtype_result_suffixes(stem);
            for suffix in type_bridge_contract::projection::c_model_suffixes(id.kind()).chain(
                subtypes
                    .into_iter()
                    .filter(|_| matches!(id.kind(), TypeKind::Entity | TypeKind::Relation)),
            ) {
                family.push(
                    type_bridge_contract::projection::c_bounded_helper_name(&format!(
                        "{}_{suffix}",
                        name.as_str()
                    ))
                    .map_err(no_source)?,
                );
            }
            if family.iter().all(|symbol| {
                !self.c_surface_symbols.contains(symbol)
                    && !self
                        .names
                        .contains_key(&("root".to_owned(), symbol.clone()))
            }) {
                self.c_surface_symbols.extend(family);
                break;
            }
            name = c_identifier(format!("{}_{index}", base.as_str()))?;
        }
        if name != base {
            self.c_escapes
                .as_mut()
                .expect("C naming reports enabled")
                .push(MemberEscape {
                    target: BindingTarget::C,
                    owner: "root".to_owned(),
                    label: id.label().as_str().to_owned(),
                    projected: name.as_str().to_owned(),
                });
        }
        Ok(name)
    }

    fn c_members<'a>(
        &mut self,
        namer: &ProjectionNamer<'_>,
        owner: &TargetIdentifier,
        namespace: &str,
        role: bool,
        fields: impl Iterator<Item = (&'a str, bool, bool)>,
    ) -> Result<BTreeMap<&'a str, TargetIdentifier>, SchemaDiagnostics> {
        let mut fields: Vec<_> = fields.collect();
        // Allocate shorter labels first so physical has-stock cannot take
        // the presence flag or the plan getter belonging to stock.
        fields.sort_by_key(|(label, _, _)| (label.len(), *label));
        let prefix = format!("{}_", namer.c_symbol_prefix());
        let mut names = BTreeMap::new();
        for (label, optional, sequence) in fields {
            let base = namer.c_member_identifier(label)?;
            let mut name = base.clone();
            for index in 2_u32.. {
                let raw = name
                    .as_str()
                    .strip_prefix(&prefix)
                    .expect("prefixed C member");
                let bare = if type_bridge_contract::projection::C_AUTHORING_MEMBER_RESERVED_NAMES
                    .contains(&raw)
                {
                    format!("{raw}zk")
                } else {
                    raw.to_owned()
                };
                let mut family = vec![
                    format!("{}_{raw}", owner.as_str()),
                    format!("{}_plan_{raw}", owner.as_str()),
                ];
                let (query_kind, accessors) = if role {
                    (
                        "role",
                        type_bridge_contract::projection::C_ROLE_QUERY_ACCESSORS,
                    )
                } else {
                    (
                        "field",
                        type_bridge_contract::projection::C_FIELD_QUERY_ACCESSORS,
                    )
                };
                let query = format!("{}_{raw}_query_{query_kind}", owner.as_str());
                family.extend(accessors.iter().map(|suffix| format!("{query}_{suffix}")));
                family.push(query);
                if matches!(raw, "kind" | "deleted") {
                    family.push(format!("{}_{raw}zk", owner.as_str()));
                }
                if bare != raw {
                    family.push(format!("{}_{bare}", owner.as_str()));
                }
                if sequence {
                    family.push(format!("{}_{bare}_count", owner.as_str()));
                    family.push(format!("{}_{raw}_at", owner.as_str()));
                }
                if optional {
                    family.push(format!("{}_has_{bare}", owner.as_str()));
                }
                if family
                    .iter()
                    .all(|symbol| !self.c_surface_symbols.contains(symbol))
                {
                    self.c_surface_symbols.extend(family);
                    break;
                }
                name = c_identifier(format!("{}_{index}", base.as_str()))?;
            }
            if name != base {
                self.c_escapes
                    .as_mut()
                    .expect("C naming reports enabled")
                    .push(MemberEscape {
                        target: BindingTarget::C,
                        owner: owner.as_str().to_owned(),
                        label: label.to_owned(),
                        projected: name.as_str().to_owned(),
                    });
            }
            names.insert(label, self.insert(namespace, name, label)?);
        }
        Ok(names)
    }

    fn insert(
        &mut self,
        namespace: impl Into<String>,
        name: TargetIdentifier,
        identity: impl Into<String>,
    ) -> Result<TargetIdentifier, SchemaDiagnostics> {
        let key = (namespace.into(), name.as_str().to_owned());
        let identity = identity.into();
        if let Some(previous) = self.names.get(&key).cloned() {
            if previous != identity {
                if let Some(escapes) = &mut self.c_escapes {
                    for index in 2_u32.. {
                        let candidate = c_identifier(format!("{}_{index}", name.as_str()))?;
                        let candidate_key = (key.0.clone(), candidate.as_str().to_owned());
                        if let std::collections::btree_map::Entry::Vacant(slot) =
                            self.names.entry(candidate_key)
                        {
                            escapes.push(MemberEscape {
                                target: BindingTarget::C,
                                owner: key.0,
                                label: identity.clone(),
                                projected: candidate.as_str().to_owned(),
                            });
                            slot.insert(identity);
                            return Ok(candidate);
                        }
                    }
                }
                return Err(projection_error(
                    "projection_name_collision",
                    format!(
                        "projected name `{}` in namespace `{}` collides between `{}` and `{}`",
                        key.1, key.0, previous, identity
                    ),
                ));
            }
        } else {
            self.names.insert(key, identity);
        }
        Ok(name)
    }
}

fn annotations(
    subject: AnnotationSubjectId,
    values: &BTreeMap<AnnotationKindId, SchemaAnnotationValue>,
) -> Result<BTreeMap<AnnotationFactId, ProjectedAnnotation>, SchemaDiagnostics> {
    values
        .iter()
        .map(|(kind, value)| {
            let id = AnnotationFactId::new(subject.clone(), kind.clone());
            ProjectedAnnotation::new(id.clone(), value.clone())
                .map(|annotation| (id, annotation))
                .map_err(no_source)
        })
        .collect()
}

fn effective_relates_annotation_subject(
    relates: &EffectiveRelates,
) -> Result<AnnotationSubjectId, SchemaDiagnostics> {
    let role = RoleId::new(
        relates.id().relation().label().as_str(),
        relates.id().role().label().as_str(),
    )
    .map_err(no_source)?;
    RelatesFactId::new(relates.id().relation().clone(), role)
        .map(AnnotationSubjectId::Relates)
        .map_err(no_source)
}

fn ordered_owns(resolved: &ResolvedType) -> Vec<OwnsFactId> {
    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();
    for attribute in resolved.owned_attribute_order() {
        if let Some(owns) = resolved.owns().get(attribute) {
            seen.insert(attribute.clone());
            ordered.push(owns.id().clone());
        }
    }
    ordered.extend(
        resolved
            .owns()
            .iter()
            .filter(|(attribute, _)| !seen.contains(*attribute))
            .map(|(_, owns)| owns.id().clone()),
    );
    ordered
}

fn read_model_use(id: &TypeId) -> Result<ProjectedModelUse, SchemaDiagnostics> {
    let form = match id.kind() {
        TypeKind::Entity => ProjectedModelForm::Complete,
        TypeKind::Relation => ProjectedModelForm::Reference,
        TypeKind::Attribute | TypeKind::Struct => {
            return Err(projection_error(
                "invalid_projection_reference",
                "only entity and relation types can be projected as role players",
            ));
        }
    };
    Ok(ProjectedModelUse::new(id.clone(), form))
}

fn create_model_uses(id: &TypeId) -> Result<BTreeSet<ProjectedModelUse>, SchemaDiagnostics> {
    match id.kind() {
        TypeKind::Entity => Ok(BTreeSet::from([ProjectedModelUse::new(
            id.clone(),
            ProjectedModelForm::Complete,
        )])),
        TypeKind::Relation => Ok(BTreeSet::from([
            ProjectedModelUse::new(id.clone(), ProjectedModelForm::Complete),
            ProjectedModelUse::new(id.clone(), ProjectedModelForm::Reference),
        ])),
        TypeKind::Attribute | TypeKind::Struct => Err(projection_error(
            "invalid_projection_reference",
            "only entity and relation types can be projected as role players",
        )),
    }
}

fn immediate_specialization(
    resolved: &ResolvedType,
    relates: &EffectiveRelates,
) -> Result<Option<RoleId>, SchemaDiagnostics> {
    if relates.replaced_roles().is_empty() {
        return Ok(None);
    }
    let mut ranked = relates
        .replaced_roles()
        .iter()
        .filter_map(|role| {
            resolved
                .supertypes()
                .iter()
                .position(|parent| parent.label() == role.declaring_relation())
                .map(|distance| (distance, role.clone()))
        })
        .collect::<Vec<_>>();
    ranked.sort();
    let Some((distance, role)) = ranked.first().cloned() else {
        return Err(projection_error(
            "invalid_projection_reference",
            "specialized role has no declaring relation in the resolved ancestor chain",
        ));
    };
    if ranked.get(1).is_some_and(|next| next.0 == distance) {
        return Err(projection_error(
            "ambiguous_role_specialization_projection",
            "more than one replaced role is nearest to the specializing relation",
        ));
    }
    Ok(Some(role))
}

fn resolve_type_reference(
    reference: &TypeReference,
    resolved: &ResolvedSchema,
) -> Result<ProjectedTypeRef, SchemaDiagnostics> {
    match reference {
        TypeReference::Value(value) => Ok(ProjectedTypeRef::Scalar(*value)),
        TypeReference::Schema(label) => {
            let models = resolved
                .types()
                .keys()
                .filter(|id| id.label() == label)
                .cloned()
                .collect::<Vec<_>>();
            let structures = resolved
                .structs()
                .keys()
                .filter(|id| id.label() == label)
                .cloned()
                .collect::<Vec<_>>();
            match (models.as_slice(), structures.as_slice()) {
                ([model], []) => Ok(ProjectedTypeRef::Model(ProjectedModelUse::new(
                    model.clone(),
                    ProjectedModelForm::Complete,
                ))),
                ([], [structure]) => Ok(ProjectedTypeRef::Struct(structure.clone())),
                ([], []) => Err(projection_error(
                    "unknown_projection_type_reference",
                    "function signature references an unknown projected type",
                )),
                _ => Err(projection_error(
                    "ambiguous_projection_type_reference",
                    "function signature label resolves to more than one projected type",
                )),
            }
        }
    }
}

fn function_return(
    returns: &FunctionReturnMode,
    resolved: &ResolvedSchema,
) -> Result<FunctionReturnProjection, SchemaDiagnostics> {
    let project = |element: &type_bridge_contract::schema::FunctionReturnElement| {
        Ok(FunctionReturnElementProjection::new(
            resolve_type_reference(element.type_ref(), resolved)?,
            element.optional(),
        ))
    };
    match returns {
        FunctionReturnMode::Scalar(element) => {
            Ok(FunctionReturnProjection::Scalar(project(element)?))
        }
        FunctionReturnMode::Tuple(elements) => elements
            .iter()
            .map(project)
            .collect::<Result<Vec<_>, _>>()
            .map(FunctionReturnProjection::Tuple),
        FunctionReturnMode::Stream(elements) => elements
            .iter()
            .map(project)
            .collect::<Result<Vec<_>, _>>()
            .map(FunctionReturnProjection::Stream),
    }
}

fn link_components(resolved: &ResolvedSchema) -> Result<Vec<BTreeSet<TypeId>>, SchemaDiagnostics> {
    let components = resolved.dependency_graph().strongly_connected_components();
    let mut membership = BTreeMap::new();
    for (index, component) in components.iter().enumerate() {
        for member in component {
            if membership.insert(member.clone(), index).is_some() {
                return Err(projection_error(
                    "invalid_projection_emission_plan",
                    "resolver SCC partition repeats a model identity",
                ));
            }
        }
    }
    if membership.len() != resolved.types().len()
        || resolved
            .types()
            .keys()
            .any(|id| !membership.contains_key(id))
    {
        return Err(projection_error(
            "invalid_projection_emission_plan",
            "resolver SCC partition does not cover every model",
        ));
    }
    let mut dependents = vec![BTreeSet::<usize>::new(); components.len()];
    let mut indegree = vec![0usize; components.len()];
    for id in resolved.types().keys() {
        let source = membership[id];
        for dependency in resolved
            .dependency_graph()
            .dependencies(id)
            .into_iter()
            .flatten()
        {
            let target = membership[dependency];
            if source != target && dependents[target].insert(source) {
                indegree[source] += 1;
            }
        }
    }
    let minimum = components
        .iter()
        .map(|component| {
            component
                .first()
                .cloned()
                .expect("resolver SCCs are non-empty")
        })
        .collect::<Vec<_>>();
    let mut ready = indegree
        .iter()
        .enumerate()
        .filter(|(_, degree)| **degree == 0)
        .map(|(index, _)| (minimum[index].clone(), index))
        .collect::<BTreeSet<_>>();
    let mut ordered = Vec::with_capacity(components.len());
    while let Some((_, index)) = ready.pop_first() {
        ordered.push(components[index].clone());
        for dependent in &dependents[index] {
            indegree[*dependent] -= 1;
            if indegree[*dependent] == 0 {
                ready.insert((minimum[*dependent].clone(), *dependent));
            }
        }
    }
    if ordered.len() != components.len() {
        return Err(projection_error(
            "invalid_projection_emission_plan",
            "resolver SCC condensation graph is cyclic",
        ));
    }
    Ok(ordered)
}

/// Derive a target-specific runtime projection without provider I/O or mutation.
pub fn project(
    resolved: &ResolvedSchema,
    target: BindingTarget,
    config: &ProjectionConfig,
    handlers: &[ProjectionHandler],
    resources: &[CodeResourceDigest],
) -> Result<RuntimeProjection, SchemaDiagnostics> {
    project_with_member_escapes(resolved, target, config, handlers, resources)
        .map(|(projection, _)| projection)
}

/// A generated identifier changed to avoid a collision or reserved name.
#[derive(Debug)]
pub struct MemberEscape {
    /// Binding that chose the emitted spelling.
    pub target: BindingTarget,
    /// Generated model name, including any configured type override.
    pub owner: String,
    /// Original schema label.
    pub label: String,
    /// Escaped member name in the generated package.
    pub projected: String,
}

/// Project a schema and return the member escapes used to generate it.
pub fn project_with_member_escapes(
    resolved: &ResolvedSchema,
    target: BindingTarget,
    config: &ProjectionConfig,
    handlers: &[ProjectionHandler],
    resources: &[CodeResourceDigest],
) -> Result<(RuntimeProjection, Vec<MemberEscape>), SchemaDiagnostics> {
    let mut escapes = Vec::new();
    if config.target() != target {
        return Err(projection_error(
            "projection_config_target_mismatch",
            "projection configuration belongs to a different target",
        ));
    }
    for (owner, model) in resolved.types() {
        for (attribute, owns) in model.owns() {
            let attribute_type =
                TypeId::new(TypeKind::Attribute, attribute.label().as_str()).map_err(no_source)?;
            if owns.origin().is_direct()
                && resolved
                    .types()
                    .get(&attribute_type)
                    .is_some_and(ResolvedType::is_abstract)
            {
                return Err(crate::diagnostic::diagnostic(
                    DiagnosticCategory::UnsupportedCapability,
                    "projection_abstract_attribute_ownership",
                    format!(
                        "{} owns abstract attribute {}; generated models must own its concrete subtypes instead",
                        owner.label().as_str(),
                        attribute.label().as_str()
                    ),
                    resolved.ownership_source(owns.id()).cloned(),
                ));
            }
        }
    }
    config.validate_type_name_overrides().map_err(no_source)?;
    for item in config.type_name_overrides() {
        if !resolved.types().contains_key(item.type_id()) {
            return Err(projection_error(
                "unknown_type_name_override",
                format!(
                    "type-name override refers to unknown type {:?}",
                    item.type_id()
                ),
            ));
        }
    }
    let namer = ProjectionNamer::new(target, config)?;
    let mut names = NameRegistry {
        c_escapes: (target == BindingTarget::C).then(Vec::new),
        ..Default::default()
    };
    if let Some(descriptor_name) = namer.c_schema_package_identifier()? {
        names.insert("root", descriptor_name, "runtime:c-schema-package-open")?;
    }
    if target == BindingTarget::C {
        let package_roots = type_bridge_contract::projection::C_PUBLIC_QUERY_TYPE_SUFFIXES
            .into_iter()
            .chain(
                type_bridge_contract::projection::C_QUERY_PACKAGE_FUNCTIONS
                    .iter()
                    .copied(),
            )
            .chain([
                "plan_open",
                "plan_view_layout_digest",
                "migration_catalog_open",
                "generated_alias_input_v1",
                "generated_alias_preflight_v1",
            ]);
        for root in package_roots {
            names.c_surface_symbols.insert(
                type_bridge_contract::projection::c_automatic_root(namer.c_symbol_prefix(), root)
                    .map_err(no_source)?,
            );
        }
        for item in config.type_name_overrides() {
            let chosen =
                names.c_model(item.type_id(), namer.c_symbol_prefix(), item.name().clone())?;
            if chosen != *item.name() {
                return Err(projection_error(
                    "projection_name_collision",
                    format!(
                        "explicit C name `{}` for `{}` conflicts with a reserved C symbol",
                        item.name().as_str(),
                        item.type_id().label().as_str()
                    ),
                ));
            }
        }
    }
    let mut models = BTreeMap::new();
    let mut playing_facts = BTreeMap::new();

    for (id, resolved_type) in resolved.types() {
        let target_name = match config
            .type_name_overrides()
            .iter()
            .find(|item| item.type_id() == id)
        {
            Some(item) => item.name().clone(),
            None if target == BindingTarget::C => names.c_model(
                id,
                namer.c_symbol_prefix(),
                namer.class_identifier(id.label().as_str())?,
            )?,
            None => namer.class_identifier(id.label().as_str())?,
        };
        let target_name = names.insert("root", target_name, format!("model:{id:?}"))?;
        let reference_name = if matches!(id.kind(), TypeKind::Entity | TypeKind::Relation) {
            let reference = namer.reference_identifier(&target_name)?;
            let reference = names.insert("root", reference, format!("reference:{id:?}"))?;
            Some(reference)
        } else {
            None
        };
        let query_token_name = if let Some(name) = namer.query_token_identifier(&target_name)? {
            let name = names.insert("root", name, format!("query-token:{id:?}"))?;
            Some(name)
        } else {
            None
        };
        let type_annotations = annotations(
            AnnotationSubjectId::Type(id.clone()),
            resolved_type.annotations(),
        )?;
        let ordered_field_ids = ordered_owns(resolved_type);
        let mut field_tokens = BTreeMap::new();
        let mut direct_fields = Vec::new();
        let mut create_fields = Vec::new();
        let mut read_fields = Vec::new();
        let field_names = if target == BindingTarget::C {
            names.c_members(
                &namer,
                &target_name,
                &format!("model:{id:?}"),
                false,
                resolved_type.owns().values().map(|owns| {
                    (
                        owns.id().attribute().label().as_str(),
                        owns.cardinality().min() == 0,
                        owns.cardinality().max() != Some(1),
                    )
                }),
            )?
        } else {
            names.members(
                &format!("model:{id:?}"),
                ordered_field_ids
                    .iter()
                    .map(|field| field.attribute().label().as_str()),
                |label| namer.model_member_identifier(&target_name, label, &mut escapes),
            )?
        };
        for owns_id in &ordered_field_ids {
            let owns = resolved_type
                .owns()
                .get(owns_id.attribute())
                .ok_or_else(|| {
                    projection_error(
                        "invalid_projection_reference",
                        "ordered ownership is absent from the effective ownership map",
                    )
                })?;
            let name = field_names[owns_id.attribute().label().as_str()].clone();
            let declaring_id = match owns.origin().declared() {
                type_bridge_contract::schema::SchemaFactId::Owns(fact_id) => fact_id.clone(),
                _ => {
                    return Err(projection_error(
                        "invalid_projection_reference",
                        "declared resolution origin for owns fact is not an Owns fact ID",
                    ));
                }
            };
            let multiplicity =
                ProjectedMultiplicity::new(owns.cardinality(), owns.collection_mode());
            let token = FieldTokenProjection::new(
                owns.id().clone(),
                declaring_id,
                name,
                multiplicity,
                owns.is_key(),
                owns.is_unique(),
                annotations(
                    AnnotationSubjectId::Owns(owns.id().clone()),
                    owns.annotations(),
                )?,
            )
            .map_err(no_source)?;
            let attribute_model =
                TypeId::new(TypeKind::Attribute, owns.id().attribute().label().as_str())
                    .map_err(no_source)?;
            let value = ProjectedTypeRef::Model(ProjectedModelUse::new(
                attribute_model,
                ProjectedModelForm::Complete,
            ));
            if owns.origin().is_direct() {
                direct_fields.push(owns.id().clone());
            }
            create_fields.push(CreateFieldProjection::new(
                owns.id().clone(),
                value.clone(),
                multiplicity,
            ));
            read_fields.push(ReadFieldProjection::new(
                owns.id().clone(),
                value,
                multiplicity,
            ));
            field_tokens.insert(owns.id().clone(), token);
        }

        let replaced = resolved_type
            .relates()
            .values()
            .flat_map(|relates| relates.replaced_roles().iter().cloned())
            .collect::<BTreeSet<_>>();
        let mut role_tokens = BTreeMap::new();
        let mut direct_roles = BTreeMap::new();
        let mut create_roles = BTreeMap::new();
        let mut read_roles = BTreeMap::new();
        let mut create_enabled = resolved_type.is_constructible() && !resolved_type.is_abstract();
        let c_role_names = if target == BindingTarget::C {
            names.c_members(
                &namer,
                &target_name,
                &format!("model:{id:?}"),
                true,
                resolved_type
                    .relates()
                    .iter()
                    .filter(|(role, _)| !replaced.contains(*role))
                    .map(|(role, relates)| {
                        (
                            role.label().as_str(),
                            false,
                            relates.cardinality().max() != Some(1),
                        )
                    }),
            )?
        } else {
            BTreeMap::new()
        };
        for (role_id, relates) in resolved_type.relates() {
            if replaced.contains(role_id) {
                continue;
            }
            let name = if target == BindingTarget::C {
                c_role_names[role_id.label().as_str()].clone()
            } else {
                let name = namer.model_member_identifier(
                    &target_name,
                    role_id.label().as_str(),
                    &mut escapes,
                )?;
                names.insert(format!("model:{id:?}"), name, format!("role:{role_id:?}"))?
            };
            let resolved_role = resolved.roles().get(role_id).ok_or_else(|| {
                projection_error(
                    "invalid_projection_reference",
                    "effective relates role is absent from the resolved role index",
                )
            })?;
            let specializes = immediate_specialization(resolved_type, relates)?;
            let multiplicity =
                ProjectedMultiplicity::new(relates.cardinality(), relates.collection_mode());
            let player_union_name = if let Some(name) =
                namer.player_union_identifier(&target_name, role_id.label().as_str())?
            {
                let name =
                    names.insert("root", name, format!("player-union:{id:?}:{role_id:?}"))?;
                Some(name)
            } else {
                None
            };
            let mut token = RoleTokenProjection::new(
                id.clone(),
                role_id.clone(),
                name,
                resolved_role.accepted_players().clone(),
                specializes.clone(),
                multiplicity,
                relates.is_abstract(),
                annotations(
                    effective_relates_annotation_subject(relates)?,
                    relates.annotations(),
                )?,
            )
            .map_err(no_source)?;
            if let Some(name) = player_union_name {
                token = token.with_player_union_target_name(name);
            }
            let read_players = resolved_role
                .accepted_players()
                .iter()
                .map(read_model_use)
                .collect::<Result<BTreeSet<_>, _>>()?;
            let mut create_players = BTreeSet::new();
            for player in resolved_role.accepted_players() {
                create_players.extend(create_model_uses(player)?);
            }
            if relates.origin().is_direct() {
                direct_roles.insert(
                    role_id.clone(),
                    DeclaredRoleProjection::new(role_id.clone(), specializes),
                );
            }
            if relates.accepts_players_at_effective_scope() {
                if create_players.is_empty() && multiplicity.required() {
                    create_enabled = false;
                } else if !create_players.is_empty() {
                    create_roles.insert(
                        role_id.clone(),
                        CreateRoleProjection::new(role_id.clone(), create_players, multiplicity)
                            .map_err(no_source)?,
                    );
                }
            }
            read_roles.insert(
                role_id.clone(),
                ReadRoleProjection::new(role_id.clone(), read_players, multiplicity)
                    .map_err(no_source)?,
            );
            role_tokens.insert(role_id.clone(), token);
        }

        let mut direct_plays = BTreeSet::new();
        for plays in resolved_type.plays().values() {
            if plays.origin().is_direct() {
                direct_plays.insert(plays.id().clone());
            }
            let plays_name = namer.playing_identifier(
                id.label().as_str(),
                plays.id().role().declaring_relation().as_str(),
                plays.id().role().label().as_str(),
            )?;
            let plays_name = names.insert("root", plays_name, format!("plays:{:?}", plays.id()))?;
            let projected = PlayingProjection::new(
                plays.id().clone(),
                plays.id().role().clone(),
                ProjectedMultiplicity::from_cardinality(plays.cardinality()),
                annotations(
                    AnnotationSubjectId::Plays(plays.id().clone()),
                    plays.annotations(),
                )?,
            )
            .map_err(no_source)?
            .with_target_name(plays_name);
            if playing_facts
                .insert(plays.id().clone(), projected)
                .is_some()
            {
                return Err(projection_error(
                    "invalid_runtime_projection_map",
                    "an effective playing identity appears more than once",
                ));
            }
        }

        let key_fields = ordered_field_ids
            .iter()
            .filter(|owns| resolved_type.key_attributes().contains(owns.attribute()))
            .cloned()
            .collect();
        let value_annotations = if let Some(value) = resolved_type.value_type() {
            let attribute = AttributeId::new(id.label().as_str()).map_err(no_source)?;
            annotations(
                AnnotationSubjectId::Value(ValueFactId::new(attribute)),
                value.annotations(),
            )?
        } else {
            BTreeMap::new()
        };
        let direct_sub = resolved_type
            .direct_sub()
            .map(|sub| {
                let annotations = annotations(
                    AnnotationSubjectId::Sub(sub.id().clone()),
                    sub.annotations(),
                )?;
                DirectSubProjection::new(
                    sub.id().clone(),
                    sub.origin().declared().clone(),
                    annotations,
                )
                .map_err(no_source)
            })
            .transpose()?;
        let declaration = DeclarationProjection::new(
            resolved_type.supertypes().first().cloned(),
            resolved_type.value_type().map(|value| value.value_type()),
            resolved_type.is_abstract(),
            resolved_type.is_constructible(),
            type_annotations,
            direct_fields,
            direct_roles,
            direct_plays,
        )
        .map_err(no_source)?
        .with_direct_sub(direct_sub)
        .map_err(no_source)?
        .with_value_annotations(value_annotations)
        .map_err(no_source)?;
        let create_target_name = if create_enabled {
            if target == BindingTarget::Rust
                && config.rust_create_policy() != Some(RustCreatePolicy::ValidatedInputV1)
            {
                return Err(projection_error(
                    "unsupported_rust_create_policy",
                    "Rust projection does not recognize the configured create policy",
                ));
            }
            if let Some(name) = namer.create_identifier(&target_name)? {
                let name = names.insert("root", name, format!("create:{id:?}"))?;
                Some(name)
            } else {
                None
            }
        } else {
            None
        };
        let mut create = CreateProjection::new(create_enabled, create_fields, create_roles)
            .map_err(no_source)?;
        if let Some(name) = create_target_name {
            create = create.with_target_name(name);
        }
        let role_upcasts = resolved_type
            .relates()
            .iter()
            .filter_map(|(role, relates)| {
                if relates.replaced_roles().is_empty() {
                    return None;
                }
                let mut ancestors = relates.replaced_roles().iter().cloned().collect::<Vec<_>>();
                ancestors.sort_by_key(|ancestor| {
                    resolved_type
                        .supertypes()
                        .iter()
                        .position(|parent| parent.label() == ancestor.declaring_relation())
                        .unwrap_or(usize::MAX)
                });
                Some((role.clone(), ancestors))
            })
            .collect();
        let complete_read = CompleteReadProjection::new(
            read_fields,
            read_roles,
            resolved_type.supertypes().to_vec(),
        )
        .map_err(no_source)?
        .with_role_upcasts(role_upcasts)
        .map_err(no_source)?;
        let reference_read =
            ReferenceReadProjection::new(reference_name, key_fields).map_err(no_source)?;
        let mut query_tokens =
            QueryTokenProjection::new(id.clone(), field_tokens, role_tokens).map_err(no_source)?;
        if let Some(name) = query_token_name {
            query_tokens = query_tokens.with_target_name(name);
        }
        let model = ModelProjection::new(
            id.clone(),
            target_name,
            declaration,
            create,
            complete_read,
            reference_read,
            query_tokens,
        )
        .map_err(no_source)?;
        models.insert(id.clone(), model);
    }

    let mut structs = BTreeMap::new();
    for (id, structure) in resolved.structs() {
        let target_name = namer.class_identifier(id.label().as_str())?;
        let target_name = names.root_declaration(target_name, id.label().as_str(), "struct")?;
        let mut fields = Vec::new();
        let member_names = names.members(
            &format!("struct:{id:?}"),
            structure
                .fields()
                .iter()
                .map(|member| member.name().as_str()),
            |label| namer.member_identifier(label),
        )?;
        for field in structure.fields() {
            let target_field = member_names[field.name().as_str()].clone();
            fields.push(StructFieldProjection::new(
                field.name().clone(),
                target_field,
                field.value_type(),
                field.optional(),
            ));
        }
        structs.insert(
            id.clone(),
            StructProjection::new(id.clone(), target_name, fields).map_err(no_source)?,
        );
    }

    let mut functions = BTreeMap::new();
    for (id, function) in resolved.functions() {
        let target_name = namer.member_identifier(id.label().as_str())?;
        let target_name = names.root_declaration(target_name, id.label().as_str(), "function")?;
        let mut parameters = Vec::new();
        let member_names = names.members(
            &format!("function:{id:?}"),
            function
                .declaration()
                .signature()
                .parameters()
                .iter()
                .map(|member| member.name().as_str()),
            |label| namer.member_identifier(label),
        )?;
        for parameter in function.declaration().signature().parameters() {
            let target_parameter = member_names[parameter.name().as_str()].clone();
            parameters.push(FunctionParameterProjection::new(
                parameter.name().clone(),
                target_parameter,
                resolve_type_reference(parameter.type_ref(), resolved)?,
            ));
        }
        functions.insert(
            id.clone(),
            FunctionProjection::new(
                id.clone(),
                target_name,
                parameters,
                function_return(function.declaration().signature().returns(), resolved)?,
            )
            .map_err(no_source)?
            .with_annotations(annotations(
                AnnotationSubjectId::Function(id.clone()),
                function.annotations(),
            )?)
            .map_err(no_source)?,
        );
    }

    let mut shells = resolved.types().values().collect::<Vec<_>>();
    shells.sort_by_key(|model| (model.supertypes().len(), model.id().clone()));
    let emission = EmissionPlan::new(
        shells.into_iter().map(|model| model.id().clone()).collect(),
        link_components(resolved)?,
        structs.keys().cloned().collect(),
        functions.keys().cloned().collect(),
    )
    .map_err(no_source)?;
    RuntimeProjection::try_new(
        target,
        config.clone(),
        resolved.semantic_fingerprint().clone(),
        handlers,
        resources,
        models,
        structs,
        functions,
        playing_facts,
        emission,
    )
    .map(|projection| {
        escapes.extend(names.c_escapes.into_iter().flatten());
        (projection, escapes)
    })
    .map_err(no_source)
}
