//! Binding-target configuration and reproducible projection fingerprints.

use crate::error_code::ErrorCode;
pub mod c_view;

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Serialize, Serializer};

use crate::codec::{FormatVersion, to_canonical_json};
use crate::diagnostic::Diagnostic;
use crate::fingerprint::{CanonicalizationVersion, Fingerprint, FingerprintDomain};
use crate::id::{AttributeId, FunctionId, Label, RoleId, StructId, TypeId, TypeKind};
use crate::limits::MAX_CANONICAL_COLLECTION_LEN;
use crate::schema::{
    AnnotationFact, AnnotationFactId, AnnotationKindId, AnnotationSubjectId, CollectionMode,
    OwnsFactId, PlaysFactId, RelatesFactId, SchemaAnnotationValue, SchemaFactId, SubFactId,
    ValueFactId,
};
use crate::schema_fingerprint::SemanticSchemaFingerprint;
use crate::value::{Cardinality, ValueTypeTag};

const MAX_PROJECTION_COMPONENT_ID_BYTES: usize = 255;
const PYTHON_GENERATOR_HANDLER_ID: &str = "typebridge.generator.python";
const TYPESCRIPT_GENERATOR_HANDLER_ID: &str = "typebridge.generator.typescript";
const RUST_GENERATOR_HANDLER_ID: &str = "typebridge.generator.rust";
const C_GENERATOR_HANDLER_ID: &str = "typebridge.generator.c";
const CODE_RESOURCE_DOMAIN: &str = "typebridge.binding.code-resource";
const RAW_BYTES_CANONICALIZATION: &str = "typebridge.raw-bytes/v1";
const BINDING_PROJECTION_DOMAIN: &str = "typebridge.binding.projection";
const BINDING_PROJECTION_CANONICALIZATION: &str = "typebridge.binding-projection/v1";
const BINDING_PROJECTION_CONTENT_DOMAIN: &str = "typebridge.binding.projection-content";
const MAX_TARGET_IDENTIFIER_BYTES: usize = 255;
const MAX_C_SYMBOL_PREFIX_BYTES: usize = 63;

/// Properties installed on generated TypeScript model tokens or hydrated facets.
///
/// Canonical model-member projection appends `_` when a camel-case field or
/// role name is in this set. The emitter uses the same set to reject invalid
/// descriptors without changing physical schema identities.
pub const TYPESCRIPT_MODEL_RESERVED_NAMES: &[&str] = &[
    "__proto__",
    "byIid",
    "completeRead",
    "constructor",
    "create",
    "declaration",
    "decodeAttribute",
    "decodeCreate",
    "decodeReference",
    "decodeSnapshot",
    "definition",
    "delete",
    "deleteReturning",
    "deleted",
    "encodeAttribute",
    "encodeCreate",
    "encodeReference",
    "encodeSnapshot",
    "exact",
    "field",
    "fields",
    "hasOwnProperty",
    "id",
    "iid",
    "insert",
    "insertMany",
    "isPrototypeOf",
    "kind",
    "length",
    "link",
    "linkPlayers",
    "manager",
    "match",
    "metadata",
    "modelType",
    "models",
    "name",
    "open",
    "plays",
    "propertyIsEnumerable",
    "prototype",
    "put",
    "putMany",
    "recording",
    "reference",
    "roles",
    "set",
    "setFields",
    "subtypes",
    "thing",
    "toJSON",
    "toLocaleString",
    "toString",
    "typeKey",
    "typeToken",
    "unlink",
    "unset",
    "valueOf",
    "valueType",
    "where",
    "select",
    "links",
    "eq",
    "ne",
    "lt",
    "le",
    "gt",
    "ge",
    "collect",
    "role",
    "iidIn",
    // Step model values, bindings and plans (`node/typescript/steps.ts`).
    "all",
    "build",
    "columns",
    "count",
    "decode",
    "exists",
    "expected",
    "explain",
    "get",
    "getExact",
    "groupBy",
    "is",
    "isExact",
    "putExact",
    "typeTest",
    "limit",
    "model",
    "distinct",
    "offset",
    "one",
    "pkg",
    "program",
    "reduce",
    "sort",
    "tuple",
    "windows",
];

/// Generated Python model state and method names, shared with projection.
#[doc(hidden)]
pub const PYTHON_MODEL_RESERVED_NAMES: &[&str] = &[
    "value",
    "self",
    "iid",
    "deleted",
    "__model_form__",
    "__projection__",
    "__runtime_projection__",
    "__type_id__",
    "_attribute_value",
    "_iid",
    "_values",
    "attach_runtime_iid",
    "initialize_runtime_attribute",
    "initialize_runtime_reference",
    "initialize_runtime_values",
    "manager",
    "query",
    "runtime_attribute_value",
    "runtime_values",
    "match",
    "subtypes",
    "by_iid",
    "insert",
    "put",
    "insert_many",
    "put_many",
    "Values",
    "where",
    "set",
    "unset",
    "link",
    "unlink",
    "delete",
    "delete_returning",
    "__plan_roles__",
    "select",
    "links",
    "eq",
    "ne",
    "lt",
    "le",
    "gt",
    "ge",
    "collect",
    "field",
    "role",
    "iid_in",
    "model",
    "selection_handle",
    "native_handle",
    "projection_identity",
    "model_domain_labels",
    "selected_model",
    "is_collection",
];

/// Generated C identifiers that collide with field/role getter suffixes.
#[doc(hidden)]
pub const C_MODEL_MEMBER_RESERVED_NAMES: &[&str] =
    &["iid", "where", "set", "unset", "ref", "type", "subtypes"];

/// Fixed C model-scoped names shared by projection and plan emission.
#[doc(hidden)]
pub const C_PLAN_HANDLE_SUFFIXES: &[&str] = &[
    "handle_t",
    "match_t",
    "set_t",
    "unset_t",
    "plan_handle_init",
    "match",
    "match_by",
    "subtypes",
    "subtypes_by",
    "by_iid",
    "where",
    "set",
    "unset",
];

/// Fixed C model-scoped names shared by projection and plan emission.
#[doc(hidden)]
pub const C_PLAN_TERMINAL_SUFFIXES: &[&str] = &[
    "plan_t",
    "pending_t",
    "result_t",
    "row",
    "column",
    "delete",
    "delete_returning",
    "stage",
    "pending_result",
    "pending_free",
    "result_count",
    "result_free",
];

const C_GENERATED_SYMBOL_DOMAIN: &str = "typebridge.generator.c-symbol";
const C_GENERATED_SYMBOL_CANONICALIZATION: &str = "typebridge.c-generated-symbol/v2";

/// Bound a generated C helper identifier identically in allocation and emission.
#[doc(hidden)]
pub fn c_bounded_helper_name(unbounded: &str) -> Result<String, Diagnostic> {
    if unbounded.len() <= MAX_TARGET_IDENTIFIER_BYTES {
        TargetIdentifier::c(unbounded)?;
        return Ok(unbounded.to_owned());
    }
    let digest = Fingerprint::compute(
        FingerprintDomain::new(C_GENERATED_SYMBOL_DOMAIN)?,
        CanonicalizationVersion::new(C_GENERATED_SYMBOL_CANONICALIZATION)?,
        None,
        unbounded.as_bytes(),
    )
    .digest()
    .to_hex();
    let mut stem_bytes = MAX_TARGET_IDENTIFIER_BYTES - digest.len() - 1;
    while unbounded.as_bytes().get(stem_bytes - 1) == Some(&b'_') {
        stem_bytes -= 1;
    }
    let bounded = format!("{}_{}", &unbounded[..stem_bytes], digest);
    TargetIdentifier::c(bounded.clone())?;
    Ok(bounded)
}

/// Query package functions reserved ahead of schema declarations.
#[doc(hidden)]
pub const C_QUERY_PACKAGE_FUNCTIONS: &[&str] = &[
    "query_session_open",
    "query_session_open_with_limits",
    "query_session_close",
    "query_predicate_and",
    "query_predicate_or",
    "query_predicate_not",
    "query_predicate_close",
    "query_order_close",
    "query_where",
    "query_match",
    "query_allow_cross_join",
    "query_close",
    "query_one",
    "query_first",
    "query_rows",
    "query_page_by",
    "query_count_by",
    "query_exists_by",
    "query_rows_terminal_close",
    "query_first_terminal_close",
    "query_page_terminal_close",
    "query_count_terminal_close",
    "query_exists_terminal_close",
    "database_query_execute_rows",
    "database_query_execute_first",
    "database_query_execute_page",
    "database_query_execute_count",
    "database_query_execute_exists",
    "read_transaction_query_execute_rows",
    "read_transaction_query_execute_first",
    "read_transaction_query_execute_page",
    "read_transaction_query_execute_count",
    "read_transaction_query_execute_exists",
    "proxy_query_execute_rows",
    "proxy_query_execute_first",
    "proxy_query_execute_page",
    "proxy_query_execute_count",
    "proxy_query_execute_exists",
    "database_query_explain_rows",
    "database_query_explain_first",
    "database_query_explain_page",
    "database_query_explain_count",
    "database_query_explain_exists",
    "read_transaction_query_explain_rows",
    "read_transaction_query_explain_first",
    "read_transaction_query_explain_page",
    "read_transaction_query_explain_count",
    "read_transaction_query_explain_exists",
    "proxy_query_explain_rows",
    "proxy_query_explain_first",
    "proxy_query_explain_page",
    "proxy_query_explain_count",
    "proxy_query_explain_exists",
    "query_rows_result_ref",
    "query_page_result_ref",
    "query_result_row_count",
    "query_page_metadata",
    "query_count_result_value",
    "query_exists_result_value",
    "query_rows_result_close",
    "query_page_result_close",
    "query_count_result_close",
    "query_exists_result_close",
    "query_remote_context_open",
    "query_remote_context_close",
];

/// The seven embedded byte resources have package-owned chunk tables and indexed arrays.
#[doc(hidden)]
pub fn c_embedded_resource_suffix(suffix: &str) -> bool {
    [
        "schema_authority_json",
        "declared_schema_json",
        "runtime_projection_json",
        "semantic_fingerprint_json",
        "binding_fingerprint_json",
        "managed_scope",
        "semantic_profile",
    ]
    .iter()
    .any(|base| {
        let Some(rest) = suffix.strip_prefix(base) else {
            return false;
        };
        rest == "_chunks"
            || rest.strip_prefix("_chunk_").is_some_and(|index| {
                index == "0"
                    || (!index.is_empty()
                        && !index.starts_with('0')
                        && index.bytes().all(|b| b.is_ascii_digit()))
            })
    })
}

/// Schema-function helper names derived from its projected root.
#[doc(hidden)]
pub fn c_function_suffixes() -> Vec<String> {
    let mut suffixes = [
        "query_argument_members_v1",
        "query_arguments_v1_t",
        "query_call",
        "query_open",
        "query_close",
        "query_call_open",
        "query_call_ref",
        "query_call_close",
        // The step layer's call (`<function>_plan`).
        "plan",
    ]
    .map(str::to_owned)
    .to_vec();
    for cmp in C_QUERY_COMPARISONS {
        suffixes.extend(
            ["call", "field", "value"].map(|operand| format!("query_call_{cmp}_{operand}")),
        );
    }
    suffixes
}

/// Package-scoped C names independent of model and member labels.
#[doc(hidden)]
pub fn c_package_query_suffixes() -> Vec<String> {
    let mut names = vec![];
    for name in [
        "binding_group_ref_v1_t",
        "binding_ref_v1_t",
        "field_group_ref_v1_t",
        "field_ref_v1_t",
        "role_ref_v1_t",
        "root_v1_t",
        "row_result_ref_v1_t",
        "selection_ref_v1_t",
        "reduce",
        "reduce_field",
        "reduce_fields",
        "reduce_grouped",
        "reducer_count",
        "reducer_ref_v1_t",
        "reduction_group_field_count",
        "reduction_group_kind",
        "reduction_result_ref_v1_t",
        "reduction_result_row_count",
        "remote_context",
    ] {
        names.push(format!("query_{name}"));
    }
    for family in [
        "rows",
        "first",
        "page",
        "count",
        "exists",
        "reduction",
        "field_reduction",
        "field_tuple_reduction",
    ] {
        names.push(format!("query_remote_prepare_{family}"));
        for suffix in [
            "claim",
            "claim_close",
            "claim_decode",
            "pending",
            "pending_claim",
            "pending_close",
            "pending_request_bytes",
            "pending_response_snapshot_limit",
        ] {
            names.push(format!("query_{family}_remote_{suffix}"));
        }
    }
    for family in ["reduction", "field_reduction", "field_tuple_reduction"] {
        for suffix in [
            "terminal",
            "terminal_close",
            "result",
            "result_close",
            "result_ref",
        ] {
            names.push(format!("query_{family}_{suffix}"));
        }
        for scope in ["database", "read_transaction", "proxy"] {
            names.push(format!("{scope}_query_execute_{family}"));
            names.push(format!("{scope}_query_explain_{family}"));
        }
    }
    for kind in ["count", "integer_64", "double_64"] {
        for suffix in [
            "slot",
            "slot_v1_t",
            "metadata",
            if kind == "double_64" { "bits" } else { "value" },
        ] {
            names.push(format!("query_reduced_{kind}_{suffix}"));
        }
    }
    for domain in C_QUERY_SCALAR_SUFFIXES {
        names.push(format!("query_{domain}_field_compare_field"));
        names.push(format!("query_{domain}_field_ref_v1_t"));
        for suffix in [
            "input",
            "input_close",
            "argument_from_call",
            "argument_from_input",
            "argument_v1_t",
            "call_v1_t",
            "field_v1_t",
        ] {
            names.push(format!("query_function_{domain}_{suffix}"));
        }
        for cmp in C_QUERY_COMPARISONS {
            names.push(format!("query_function_{domain}_field_{cmp}_call"));
        }
    }
    for arity in 1..=16 {
        names.push(format!("query_named_{arity}"));
        names.push(format!("query_positional_{arity}"));
    }
    names
}

/// Scalar domain suffixes in the C query facade.
#[doc(hidden)]
pub const C_QUERY_SCALAR_SUFFIXES: &[&str] = &[
    "string",
    "integer",
    "double",
    "boolean",
    "date",
    "datetime",
    "datetime_tz",
    "decimal",
    "duration",
];
/// Comparison suffixes in the C query facade.
#[doc(hidden)]
pub const C_QUERY_COMPARISONS: &[&str] = &["eq", "ne", "lt", "le", "gt", "ge"];

/// Model-owned plan names selected by the schema's writable shape.
#[doc(hidden)]
pub const C_PLAN_INSERT_SUFFIXES: &[&str] = &[
    "insert",
    "put",
    "put_exact",
    "insert_t",
    "plan_create_handle",
    "plan_create_handle_checked",
];
#[doc(hidden)]
pub const C_PLAN_VALUES_SUFFIXES: &[&str] = &[
    "insert_many",
    "put_many",
    "put_exact_many",
    "values_t",
    "plan_bind_rows",
];
#[doc(hidden)]
pub const C_PLAN_ROLE_SUFFIXES: &[&str] = &["link_t", "unlink_t", "link", "unlink"];

/// Ordered C batch function suffixes used by declarations and definitions.
#[doc(hidden)]
pub fn c_batch_function_suffixes(operation: &str, has_thing_result: bool) -> Vec<String> {
    let mut suffixes = vec![
        format!("{operation}_batch_builder_open"),
        format!("{operation}_batch_builder_add"),
        format!("{operation}_batch_builder_finish"),
        format!("{operation}_batch_builder_close"),
        format!("{operation}_batch_close"),
        format!("database_{operation}_batch_execute"),
        format!("write_transaction_{operation}_batch_execute"),
        format!("proxy_connection_{operation}_batch_execute"),
        format!("{operation}_batch_result_count"),
    ];
    if has_thing_result {
        suffixes.push(format!("{operation}_batch_result_thing_at"));
        suffixes.push(format!("{operation}_batch_result_item"));
    }
    suffixes.push(format!("{operation}_batch_result_close"));
    suffixes
}

/// Nominal C types for a single batch operation.
#[doc(hidden)]
pub fn c_batch_type_suffixes(operation: &str) -> [String; 3] {
    [
        format!("{operation}_batch_builder"),
        format!("{operation}_batch"),
        format!("{operation}_batch_result"),
    ]
}

/// C model CRUD helpers, in declaration order.
#[doc(hidden)]
pub fn c_crud_suffixes() -> Vec<String> {
    let mut suffixes = Vec::new();
    for scope in ["database", "read_transaction", "write_transaction"] {
        if scope != "read_transaction" {
            suffixes.extend(["insert", "put"].map(|op| format!("{scope}_{op}")));
        }
        suffixes.push(format!("{scope}_get_by_iid"));
        if scope != "read_transaction" {
            suffixes.extend(["update", "delete_by_iid"].map(|op| format!("{scope}_{op}")));
        }
        suffixes.push(format!("{scope}_count"));
    }
    suffixes
}

/// Accessors emitted for a model's projected query field.
#[doc(hidden)]
pub const C_FIELD_QUERY_ACCESSORS: &[&str] = &[
    "from_exact",
    "from_subtypes",
    "ref",
    "compare_value",
    "presence",
    "order",
    "close",
];

/// Accessors emitted for a model's projected query role.
#[doc(hidden)]
pub const C_ROLE_QUERY_ACCESSORS: &[&str] = &["from_exact", "from_subtypes", "ref", "close"];

/// Query binding, selection and result accessors for a model.
#[doc(hidden)]
pub fn c_query_accessor_suffixes() -> Vec<(String, &'static str)> {
    let mut suffixes = Vec::new();
    for mode in ["exact", "subtypes"] {
        for op in ["open", "ref", "root", "iid", "iid_in", "close"] {
            suffixes.push((format!("query_{mode}_binding"), op));
        }
        for kind in ["one", "collect"] {
            for op in ["open", "ref", "close"] {
                suffixes.push((format!("query_{mode}_{kind}_selection"), op));
            }
            for source in ["rows", "page"] {
                suffixes.push((format!("query_{mode}_{kind}_result_slot_v1_t"), source));
            }
        }
        for op in ["one_at", "collect_count", "collect_at"] {
            suffixes.push((format!("query_{mode}"), op));
        }
    }
    suffixes
}

/// Functions exposed on a C model's manager.
#[doc(hidden)]
pub fn c_manager_suffixes(constructible: bool) -> Vec<String> {
    let mut suffixes = [
        "open",
        "close",
        "filter_root",
        "filter_ref",
        "filter_close",
        "filter_iid",
        "filter_iids",
        "database_all",
        "database_first",
        "database_count",
        "database_exists",
        "read_transaction_all",
        "read_transaction_first",
        "read_transaction_count",
        "read_transaction_exists",
        "write_transaction_all",
        "write_transaction_first",
        "write_transaction_count",
        "write_transaction_exists",
        "proxy_connection_all",
        "proxy_connection_first",
        "proxy_connection_count",
        "proxy_connection_exists",
    ]
    .map(str::to_owned)
    .to_vec();
    for scope in [
        "database",
        "read_transaction",
        "write_transaction",
        "proxy_connection",
    ] {
        for operation in ["all", "first", "count", "exists"] {
            suffixes.push(format!("{scope}_explain_{operation}"));
        }
    }
    if constructible {
        for scope in ["database", "write_transaction", "proxy_connection"] {
            for operation in [
                "insert",
                "put",
                "update",
                "delete",
                "delete_returning",
                "delete_many_returning",
            ] {
                suffixes.push(format!("{scope}_{operation}"));
                suffixes.push(format!("{scope}_explain_{operation}"));
            }
        }
    }
    suffixes
}

/// Projection suffixes for the tags and accessors of one concrete subtype.
#[doc(hidden)]
pub fn c_subtype_result_suffixes(member: &str) -> [String; 2] {
    [
        format!("query_subtypes_result_as_{member}"),
        format!("query_subtypes_result_kind_{member}"),
    ]
}

/// Fixed model families reserved before automatic names are allocated.
/// Conditional plan operations reserve their names across schema revisions.
#[doc(hidden)]
pub fn c_model_suffixes(kind: TypeKind) -> impl Iterator<Item = String> {
    let groups: &[&[&str]] = match kind {
        TypeKind::Attribute => &[&[
            "query_function_input_open",
            "type",
            "create",
            "open",
            "value",
            "close",
            "canonical_encode",
            "canonical_decode",
        ]],
        TypeKind::Entity | TypeKind::Relation => &[
            C_PLAN_HANDLE_SUFFIXES,
            C_PLAN_TERMINAL_SUFFIXES,
            C_PLAN_INSERT_SUFFIXES,
            C_PLAN_VALUES_SUFFIXES,
            &[
                "type",
                "iid",
                "reference",
                "close",
                "ref",
                "ref_from_iid",
                "ref_iid",
                "ref_from_key",
                "query_function_argument_v1_t",
                "query_reachable",
                "ref_canonical_encode",
                "ref_canonical_decode",
                "create_canonical_encode",
                "create_canonical_decode",
                "ref_close",
                "create",
                "create_open",
                "create_close",
                "create_args_v1_t",
                "create_members_v1",
                "canonical_encode",
                "canonical_decode",
                "manager",
                "manager_filter",
                "manager_all_result",
                "manager_filter_ref_v1_t",
                "query_exact_binding",
                "query_subtypes_binding",
                "query_exact_one_selection",
                "query_exact_collect_selection",
                "query_subtypes_one_selection",
                "query_subtypes_collect_selection",
                "query_subtypes_result",
                "query_subtypes_result_kind_t",
                "query_subtypes_result_kind",
                "query_subtypes_result_kind_unknown",
                "query_subtypes_result_close",
                "query_exact_one_result_slot_v1_t",
                "query_exact_collect_result_slot_v1_t",
                "query_subtypes_one_result_slot_v1_t",
                "query_subtypes_collect_result_slot_v1_t",
                "plan_exact_view_t",
                "plan_view_t",
                "plan_player_view_t",
                "plan_player_exact_view_t",
                "result_at",
                "rows_model_at",
                // The step layer.
                "get",
                "get_exact",
                "get_from_view",
                "all",
                "rows",
                "at",
                "collect_at",
                "exact",
                "values_from_json",
                "view_to_json",
            ],
        ],
        _ => &[],
    };
    groups
        .iter()
        .flat_map(|group| group.iter().copied())
        .chain(
            C_PLAN_ROLE_SUFFIXES
                .iter()
                .copied()
                .chain([
                    "query_reachable_endpoint_v1_t",
                    "insert_json",
                    "insert_many_json",
                    "put_json",
                    "put_many_json",
                    "put_exact_json",
                    "put_exact_many_json",
                ])
                .filter(move |_| kind == TypeKind::Relation),
        )
        .map(str::to_owned)
        .chain(
            matches!(kind, TypeKind::Entity | TypeKind::Relation)
                .then(|| {
                    let mut suffixes = c_crud_suffixes();
                    for mode in ["exact", "subtypes"] {
                        let slot = format!("query_{mode}_reduction_group_slot_v1_t");
                        suffixes
                            .extend(["from", "thing", "thing_at"].map(|op| format!("{slot}_{op}")));
                        suffixes.push(slot);
                    }
                    suffixes.extend(
                        c_query_accessor_suffixes()
                            .into_iter()
                            .map(|(parent, child)| format!("{parent}_{child}")),
                    );
                    suffixes.extend(
                        c_manager_suffixes(true)
                            .into_iter()
                            .map(|suffix| format!("manager_{suffix}")),
                    );
                    suffixes.extend(
                        ["count", "at", "close"].map(|op| format!("manager_all_result_{op}")),
                    );
                    suffixes
                })
                .into_iter()
                .flatten(),
        )
        .chain(
            ["insert", "put", "update", "delete", "delete_returning"]
                .into_iter()
                .flat_map(|operation| {
                    c_batch_type_suffixes(operation)
                        .into_iter()
                        .chain(c_batch_function_suffixes(operation, operation != "delete"))
                }),
        )
}

/// Keywords requiring escapes in bare C/C++ authoring struct members.
#[doc(hidden)]
pub const C_AUTHORING_MEMBER_RESERVED_NAMES: &[&str] = &[
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Bool",
    "_Complex",
    "_Generic",
    "_Imaginary",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "auto",
    "bitand",
    "bitor",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "char8_t",
    "char16_t",
    "char32_t",
    "class",
    "compl",
    "const",
    "const_cast",
    "constexpr",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "true",
    "try",
    "typeof",
    "typeof_unqual",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "wchar_t",
    "while",
    "xor",
    "xor_eq",
    "EXIT_FAILURE",
    "EXIT_SUCCESS",
    "MB_CUR_MAX",
    "RAND_MAX",
    "INT16_C",
    "INT16_MAX",
    "INT16_MIN",
    "INT32_C",
    "INT32_MAX",
    "INT32_MIN",
    "INT64_C",
    "INT64_MAX",
    "INT64_MIN",
    "INT8_C",
    "INT8_MAX",
    "INT8_MIN",
    "INTMAX_C",
    "INTMAX_MAX",
    "INTMAX_MIN",
    "INTPTR_MAX",
    "INTPTR_MIN",
    "INT_FAST16_MAX",
    "INT_FAST16_MIN",
    "INT_FAST32_MAX",
    "INT_FAST32_MIN",
    "INT_FAST64_MAX",
    "INT_FAST64_MIN",
    "INT_FAST8_MAX",
    "INT_FAST8_MIN",
    "INT_LEAST16_MAX",
    "INT_LEAST16_MIN",
    "INT_LEAST32_MAX",
    "INT_LEAST32_MIN",
    "INT_LEAST64_MAX",
    "INT_LEAST64_MIN",
    "INT_LEAST8_MAX",
    "INT_LEAST8_MIN",
    "NULL",
    "PTRDIFF_MAX",
    "PTRDIFF_MIN",
    "SIG_ATOMIC_MAX",
    "SIG_ATOMIC_MIN",
    "SIZE_MAX",
    "UINT16_C",
    "UINT16_MAX",
    "UINT32_C",
    "UINT32_MAX",
    "UINT64_C",
    "UINT64_MAX",
    "UINT8_C",
    "UINT8_MAX",
    "UINTMAX_C",
    "UINTMAX_MAX",
    "UINTPTR_MAX",
    "UINT_FAST16_MAX",
    "UINT_FAST32_MAX",
    "UINT_FAST64_MAX",
    "UINT_FAST8_MAX",
    "UINT_LEAST16_MAX",
    "UINT_LEAST32_MAX",
    "UINT_LEAST64_MAX",
    "UINT_LEAST8_MAX",
    "WCHAR_MAX",
    "WCHAR_MIN",
    "WINT_MAX",
    "WINT_MIN",
    "offsetof",
];

/// Generated Rust plan-handle helpers that share a namespace with field getters.
#[doc(hidden)]
pub const RUST_MODEL_RESERVED_NAMES: &[&str] = &[
    "token",
    "type_id_json",
    "new",
    "build",
    "deleted",
    "subtypes",
    "where_",
    "where_iid",
    "models",
    "delete",
    "delete_returning",
    "unset",
    "set",
    "clone",
    "player_reference",
    "matching",
    "matching_by",
    "by_iid",
    "insert",
    "put",
    "insert_many",
    "put_many",
    "handle",
    "link",
    "unlink",
    "into_encoded_create",
    "into",
    "try_into",
    "from",
    "select",
    "links",
    "eq",
    "ne",
    "lt",
    "le",
    "gt",
    "ge",
    "collect",
    "field",
    "role",
    "iid",
    "iid_in",
    // `Selectable::binding_key(self)` would make a member call ambiguous (E0034).
    "binding_key",
    // Step-value class factories and binding, row and plan methods.
    "get",
    "get_exact",
    "is",
    "is_exact",
    "put_exact",
    "put_exact_from",
    "put_exact_many",
    "all",
    "sort",
    "reduce",
    "group_by",
    "first",
    "one",
    "count",
    "exists",
    "limit",
    "distinct",
    "offset",
    "explain",
];

/// Generated Python public namespace reservations shared with projection.
#[doc(hidden)]
pub const PYTHON_PUBLIC_RUNTIME_NAMES: &[&str] = &[
    "DirectConnectionPolicy",
    "DirectTlsMode",
    "FieldToken",
    "FilterExplain",
    "FunctionRef",
    "ManagerExplain",
    "ProjectedManagerComparison",
    "ProjectedModelFilter",
    "ProjectedModelManager",
    "ProjectedModelNotFoundError",
    "RoleToken",
    "BatchWriteResult",
    "WriteResult",
    "connect",
];
/// Generated Python public namespace reservations shared with projection.
#[doc(hidden)]
pub const PYTHON_PUBLIC_QUERY_NAMES: &[&str] = &[
    "query",
    "Aggregate",
    "BoundField",
    "BoundRole",
    "BoundVar",
    "Collected",
    "ExchangeConnection",
    "FunctionCall",
    "FunctionInput",
    "GroupedQuery",
    "GroupedQueryExplain",
    "NamedQuery",
    "Page",
    "Predicate",
    "ProxyConnection",
    "Query",
    "QueryExplain",
    "QueryCancellation",
    "QueryConnection",
    "QueryExecutionResourceLimits",
    "QueryLimits",
    "QueryOrder",
    "QuerySession",
    "SubtypeBoundVar",
    "connect_proxy",
    "count",
    "max_",
    "mean",
    "median",
    "min_",
    "std",
    "sum_",
];
/// Generated Python public namespace reservations shared with projection.
#[doc(hidden)]
pub const PYTHON_PUBLIC_SCHEMA_NAMES: &[&str] = &[
    "MIGRATION_HISTORY_RESOURCE",
    "MigrationCatalog",
    "PLAYING_FACTS",
    "PROJECTION_FINGERPRINT_JSON",
    "RUNTIME_PROJECTION_JSON",
    "SEMANTIC_SCHEMA_FINGERPRINT_JSON",
    "open_migration_catalog",
    "schema_authority",
];
/// The Rust reference union of a create role that two or more player
/// models play: `{model}{Member}Ref`, after the role's member name. The
/// projection reserves it beside the member; the emitter writes it.
#[doc(hidden)]
pub fn rust_create_role_union_name(model: &str, member: &str) -> String {
    let mut name = model.to_owned();
    let mut capitalize = true;
    for ch in member.chars() {
        if ch == '_' || ch == '-' {
            capitalize = true;
        } else if capitalize {
            name.extend(ch.to_uppercase());
            capitalize = false;
        } else {
            name.push(ch);
        }
    }
    name.push_str("Ref");
    name
}

/// Generated Rust public namespace reservations shared with projection.
#[doc(hidden)]
pub const RUST_TYPE_RESERVED_NAMES: &[&str] = &[
    "Plan",
    "plan",
    "runtime",
    "declaration",
    "create",
    "read",
    "reference",
    "tokens",
    "structs",
    "functions",
    "schema",
    "sealed",
    "ValidationPath",
    "ValidationError",
    "Cardinality",
    "Required",
    "Optional",
    "Sequence",
    "Either",
    "Never",
    "CanonicalDouble",
    "Iid",
    "Decimal",
    "Date",
    "DateTime",
    "DateTimeTz",
    "Duration",
    "Model",
    "CompleteModel",
    "SubtypeRootModel",
    "ReferenceModel",
    "StructValue",
    "DecodedStruct",
    "EncodedStruct",
    "IntoEncodedStruct",
    "IntoHydratedSnapshot",
    "MaterializeStruct",
    "MaterializeCreate",
    "MaterializeReference",
    "DecodedCreate",
    "NominalUpcast",
    "RoleUpcast",
    "RoleTokenCompatible",
    "RolePlayer",
    "RolePlayerBinding",
    "QueryValued",
    "GroupedQueryValue",
    "TypeToken",
    "FieldToken",
    "FieldKind",
    "Playing",
    "RoleWritePlayer",
    "Exact",
    "SelectionMode",
    "Subtypes",
    "IntoPlan",
    "RowStage",
    "collect",
    "count",
    "cross",
    "max",
    "mean",
    "median",
    "min",
    "optional",
    "reachable",
    "select",
    "sum",
    "RoleToken",
    "PlaysToken",
    "FunctionToken",
    "Stream",
    "ModelDeclaration",
    "MODEL_DECLARATIONS",
    "SEMANTIC_SCHEMA_FINGERPRINT_JSON",
    "PROJECTION_FINGERPRINT_JSON",
    "RUNTIME_PROJECTION_JSON",
    "MODEL_SHELLS",
    "MODEL_LINK_COMPONENTS",
    "STRUCT_ORDER",
    "FUNCTION_ORDER",
    "PlayingFact",
    "PLAYING_FACTS",
    "ThingKind",
    "ThingModel",
    "EntityModel",
    "RelationModel",
    "AbstractModel",
    "TextValued",
    "OrderedValued",
    "NumericValued",
    "ModelFamily",
    "EncodedScalar",
    "EncodedReference",
    "ReferenceOrigin",
    "EncodedCreate",
    "HydratedRow",
    "HydratedPlayer",
    "HydrationCapability",
    "ConstraintDescriptor",
    "IntoEncodedScalar",
    "IntoEncodedCreate",
    "UnconstructibleCreate",
    "IntoEncodedReference",
    "MaterializeModel",
    "validate_canonical_string",
    "validate_vector_length",
    "prefix_validation_path",
    "materialize_model_for_test",
    "hydrated_player_from_encoded_reference",
    "Schema",
    "SchemaPackage",
    "Unbound",
    "AppSchema",
    "SchemaMarker",
    "SCHEMA",
    "String",
    "str",
    "bool",
    "i64",
    "f64",
    "u64",
    "usize",
    "Option",
    "Result",
    "Vec",
    "Some",
    "None",
    "Ok",
    "Err",
    "From",
    "Clone",
    "Default",
    "Into",
    "ToOwned",
    "core",
    "std",
    "type_bridge",
];

/// Public names exported by the fixed TypeScript runtime resource.
#[doc(hidden)]
pub const TYPESCRIPT_PUBLIC_RUNTIME_NAMES: &[&str] = &[
    "query",
    "Plan",
    "PlanHandle",
    "PlanValue",
    "PlanExpr",
    "PlanInput",
    "planDefinition",
    "planMatch",
    "planModelMatch",
    "planModelInsert",
    "planInsertMany",
    "Cardinality",
    "CanonicalCodecOptions",
    "CompleteFacet",
    "DirectConnectionPolicy",
    "DirectConnectionPolicyOptions",
    "DirectTlsMode",
    "ExchangeConnection",
    "FieldToken",
    "FunctionToken",
    "FunctionInput",
    "FunctionCall",
    "ModelToken",
    "ModelUse",
    "Multiplicity",
    "Aggregate",
    "AggregateOutputs",
    "BoundField",
    "BoundRole",
    "BoundVar",
    "Collected",
    "GroupedQuery",
    "GroupedQueryExplain",
    "Page",
    "PageOptions",
    "Predicate",
    "ProjectedManagerFilterValue",
    "ProjectedModelManager",
    "ProjectedModelManagerExplain",
    "PlaysToken",
    "ProjectedModelForm",
    "ProxyConnection",
    "ProxyConnectionOptions",
    "ProxyTlsMode",
    "ReferenceFacet",
    "Query",
    "QueryExplain",
    "QueryCancellation",
    "QueryConnection",
    "QueryExecutionResourceLimits",
    "QueryLimits",
    "QueryMatchMode",
    "QueryModelToken",
    "QueryOrder",
    "QuerySession",
    "RoleToken",
    "RowsOptions",
    "Selection",
    "StructFactory",
    "StructValue",
    "TypeToken",
    "BatchWriteResult",
    "WriteResult",
    "connect",
    "connectProxy",
    "collect",
    "cross",
    "optional",
    "plan",
    "reachable",
    "select",
    "count",
    "max",
    "mean",
    "median",
    "min",
    "std",
    "sum",
    "defineFieldToken",
    "defineFunctionToken",
    "defineModel",
    "definePlaysToken",
    "defineRoleToken",
    "defineStruct",
    "decodeArchive",
    "decodeArchiveControlled",
    "encodeArchive",
    "encodeArchiveControlled",
    "__installOrderedRuntimeProjectionPackage",
    "__installRuntimeProjectionPackage",
];

/// Additional public names exported only by ordered successor runtime resources.
#[doc(hidden)]
pub const TYPESCRIPT_ORDERED_PUBLIC_RUNTIME_NAMES: &[&str] = &[
    "OrderedModelToken",
    "OrderedProjectedModelManager",
    "OrderedProjectedModelManagerExplain",
    "ProjectedBatchUpdate",
    "ProjectedManagerComparison",
    "ProjectedModelFilter",
    "ProjectedModelFilterExplain",
    "defineOrderedModel",
];

/// Fixed public schema/evidence names re-exported from the package root.
#[doc(hidden)]
pub const TYPESCRIPT_PUBLIC_SCHEMA_NAMES: &[&str] = &[
    "PLAYING_FACTS",
    "PROJECTION_FINGERPRINT",
    "PROJECTION_FINGERPRINT_JSON",
    "RUNTIME_PROJECTION_JSON",
    "SEMANTIC_SCHEMA_FINGERPRINT",
    "SEMANTIC_SCHEMA_FINGERPRINT_JSON",
    "schemaAuthority",
    "openMigrationCatalog",
];

/// Fixed C query type suffixes sharing the package's nominal namespace.
#[doc(hidden)]
pub const C_PUBLIC_QUERY_TYPE_SUFFIXES: [&str; 13] = [
    "query_session",
    "query_predicate",
    "query_order",
    "query",
    "query_rows_terminal",
    "query_first_terminal",
    "query_page_terminal",
    "query_count_terminal",
    "query_exists_terminal",
    "query_rows_result",
    "query_page_result",
    "query_count_result",
    "query_exists_result",
];

/// ABI major required by C packages emitted under the C-v1 projection contract.
pub const TYPE_BRIDGE_C_ABI_MAJOR: u32 = 3;
/// Current aggregate ABI minor supported by the native C runtime.
pub const TYPE_BRIDGE_C_ABI_MINOR: u32 = 0;
/// Generated-only projection-token layout version consumed by native SDK facades.
pub const TYPE_BRIDGE_PROJECTED_TOKEN_VERSION: u32 = 1;
/// Maximum generated C create fields on one projected model.
///
/// C11 guarantees 1,023 members in one structure. The versioned generated
/// args structure reserves three members for `struct_size`, `version`, and
/// `reserved`, leaving 1,020 semantic members.
pub const TYPE_BRIDGE_C_CREATE_FIELD_MAX: usize = 1_020;
/// Maximum generated C create roles on one projected model under the same
/// 1,023-member translation minimum.
pub const TYPE_BRIDGE_C_CREATE_ROLE_MAX: usize = 1_020;
/// Maximum combined generated C create fields and roles on one model after
/// reserving the three version/layout members.
pub const TYPE_BRIDGE_C_CREATE_MEMBER_MAX: usize = 1_020;

/// The closed semantic kind carried by one generated projection token.
///
/// Numeric spellings are frozen independently from Rust enum layout and are
/// copied explicitly into each native ABI. New native facades must reject an
/// unknown kind before attempting ordinal resolution.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub enum ProjectedTokenKind {
    /// One projected model identity.
    Model,
    /// One owner-branded projected owned-field identity.
    Field,
    /// One owner-branded projected relation-role identity.
    Role,
    /// One exact projected schema-function identity.
    Function,
    /// One exact projected generated-struct identity.
    Struct,
    /// One exact projected attribute-value identity.
    Attribute,
}

impl ProjectedTokenKind {
    /// Return the frozen positive native-ABI spelling.
    #[must_use]
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Model => 1,
            Self::Field => 2,
            Self::Role => 3,
            Self::Function => 4,
            Self::Struct => 5,
            Self::Attribute => 6,
        }
    }

    /// Decode one frozen native-ABI spelling, rejecting future kinds.
    #[must_use]
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::Model),
            2 => Some(Self::Field),
            3 => Some(Self::Role),
            4 => Some(Self::Function),
            5 => Some(Self::Struct),
            6 => Some(Self::Attribute),
            _ => None,
        }
    }
}

/// One binding-neutral semantic identity resolved from a generated token.
///
/// Role and field values retain the effective model owner explicitly because
/// inherited roles and ownership declarations may share a declaring identity
/// while remaining distinct generated members on different concrete models.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ProjectedTokenIdentity {
    /// One exact projected model.
    Model(TypeId),
    /// One field as exposed by an exact projected model.
    Field {
        /// Effective projected model owner.
        owner: TypeId,
        /// Canonical ownership-fact identity.
        field: OwnsFactId,
    },
    /// One role as exposed by an exact projected relation model.
    Role {
        /// Effective projected relation owner.
        owner: TypeId,
        /// Canonical relation-qualified role identity.
        role: RoleId,
    },
    /// One exact projected schema function.
    Function(FunctionId),
    /// One exact projected generated struct.
    Struct(StructId),
    /// One exact projected attribute value.
    Attribute(AttributeId),
}

impl ProjectedTokenIdentity {
    /// Return this identity's frozen token kind.
    #[must_use]
    pub const fn kind(&self) -> ProjectedTokenKind {
        match self {
            Self::Model(_) => ProjectedTokenKind::Model,
            Self::Field { .. } => ProjectedTokenKind::Field,
            Self::Role { .. } => ProjectedTokenKind::Role,
            Self::Function(_) => ProjectedTokenKind::Function,
            Self::Struct(_) => ProjectedTokenKind::Struct,
            Self::Attribute(_) => ProjectedTokenKind::Attribute,
        }
    }
}

/// A binding target with a consumed Phase 3 projection contract.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BindingTarget {
    /// Generated Python source and typing artifacts.
    Python,
    /// Generated TypeScript source and declarations.
    #[serde(rename = "typescript")]
    TypeScript,
    /// Generated native Rust types and schema tokens.
    Rust,
    /// Generated C source, headers, and schema-package metadata.
    C,
}

impl BindingTarget {
    /// Return the stable canonical wire spelling for this target.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::TypeScript => "typescript",
            Self::Rust => "rust",
            Self::C => "c",
        }
    }

    const fn required_generator_handler_id(self) -> &'static str {
        match self {
            Self::Python => PYTHON_GENERATOR_HANDLER_ID,
            Self::TypeScript => TYPESCRIPT_GENERATOR_HANDLER_ID,
            Self::Rust => RUST_GENERATOR_HANDLER_ID,
            Self::C => C_GENERATOR_HANDLER_ID,
        }
    }
}

/// The exact label-to-Python-name transformation consumed by the emitter.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum PythonNamingPolicy {
    /// The Python naming policy with generated API names reserved.
    #[serde(rename = "typebridge.python/v2")]
    TypeBridgeV2,
}

/// The exact label-to-TypeScript-name transformation consumed by the emitter.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum TypeScriptNamingPolicy {
    /// The TypeScript naming policy with generated API names reserved.
    #[serde(rename = "typebridge.typescript/v2")]
    TypeBridgeV2,
}

/// The exact label-to-Rust-name transformation consumed by native projection.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum RustNamingPolicy {
    /// Model-associated uppercase field and role constants with reported reserved-name escapes.
    #[serde(rename = "typebridge.rust/v2")]
    TypeBridgeV2,
}

/// The generated Rust construction surface committed by the projection fingerprint.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum RustCreatePolicy {
    /// Generate one mode-typed write input for each constructible model.
    #[serde(rename = "typebridge.rust.validated-create-input/v2")]
    ModelNewV2,
}

/// The exact label-to-C-name transformation consumed by the C emitter.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum CNamingPolicy {
    /// Readable C identifiers with deterministic collision allocation.
    #[serde(rename = "typebridge.c/v2")]
    TypeBridgeV2,
}

/// A validated prefix for generated symbols in C's global link namespace.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct CSymbolPrefix(String);

impl CSymbolPrefix {
    /// Validate and construct a bounded, non-reserved ASCII C symbol prefix.
    pub fn new(value: impl Into<String>) -> Result<Self, Diagnostic> {
        let value = value.into();
        let uses_runtime_namespace = value == "type_bridge" || value.starts_with("type_bridge_");
        let portable_path_component = value
            .bytes()
            .all(|byte| byte == b'_' || byte.is_ascii_lowercase() || byte.is_ascii_digit())
            && !value.ends_with('_')
            && !is_windows_device_name(&value);
        if !is_valid_c_identifier(&value, MAX_C_SYMBOL_PREFIX_BYTES)
            || !portable_path_component
            || uses_runtime_namespace
        {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::INVALID_C_SYMBOL_PREFIX,
                "C symbol prefix must be a bounded lowercase portable path outside the reserved TypeBridge runtime namespace",
            ));
        }
        Ok(Self(value))
    }

    /// Return the exact prefix spelling committed by the projection config.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CSymbolPrefix {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One exact canonical model identity and its language-facing type name.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TypeNameOverride {
    type_id: TypeId,
    name: TargetIdentifier,
}

impl TypeNameOverride {
    /// Return the unchanged database type identity.
    #[must_use]
    pub const fn type_id(&self) -> &TypeId {
        &self.type_id
    }

    /// Return the validated language-facing name.
    #[must_use]
    pub const fn name(&self) -> &TargetIdentifier {
        &self.name
    }
}

/// Target-specific options that are consumed by a shipped emitter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "binding")]
#[non_exhaustive]
pub enum ProjectionConfig {
    /// Python projection options.
    #[serde(rename = "python")]
    #[non_exhaustive]
    Python {
        /// Versioned Python naming behavior used for every generated symbol.
        naming_policy: PythonNamingPolicy,
        /// Explicit model names, sorted by canonical type identity.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        type_name_overrides: Vec<TypeNameOverride>,
    },
    /// TypeScript projection options.
    #[serde(rename = "typescript")]
    #[non_exhaustive]
    TypeScript {
        /// Versioned TypeScript naming behavior used for every generated symbol.
        naming_policy: TypeScriptNamingPolicy,
        /// Explicit model names, sorted by canonical type identity.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        type_name_overrides: Vec<TypeNameOverride>,
    },
    /// Native Rust projection options.
    #[serde(rename = "rust")]
    #[non_exhaustive]
    Rust {
        /// Versioned Rust naming behavior used for every generated symbol.
        naming_policy: RustNamingPolicy,
        /// Explicit model names, sorted by canonical type identity.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        type_name_overrides: Vec<TypeNameOverride>,
        /// Versioned checked construction surface generated for constructible models.
        create_policy: RustCreatePolicy,
    },
    /// C projection options.
    #[serde(rename = "c")]
    #[non_exhaustive]
    C {
        /// Versioned C naming behavior used for every generated symbol.
        naming_policy: CNamingPolicy,
        /// Explicit model names, sorted by canonical type identity.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        type_name_overrides: Vec<TypeNameOverride>,
        /// Application-specific prefix for C's global link namespace.
        symbol_prefix: CSymbolPrefix,
    },
}

impl ProjectionConfig {
    /// Construct the initial Python projection configuration.
    #[must_use]
    pub const fn python() -> Self {
        Self::Python {
            naming_policy: PythonNamingPolicy::TypeBridgeV2,
            type_name_overrides: Vec::new(),
        }
    }

    /// Construct the initial TypeScript projection configuration.
    #[must_use]
    pub const fn typescript() -> Self {
        Self::TypeScript {
            naming_policy: TypeScriptNamingPolicy::TypeBridgeV2,
            type_name_overrides: Vec::new(),
        }
    }

    /// Construct the initial native Rust projection configuration.
    #[must_use]
    pub const fn rust() -> Self {
        Self::Rust {
            naming_policy: RustNamingPolicy::TypeBridgeV2,
            type_name_overrides: Vec::new(),
            create_policy: RustCreatePolicy::ModelNewV2,
        }
    }

    /// Construct the initial C projection configuration.
    #[must_use]
    pub fn c(symbol_prefix: CSymbolPrefix) -> Self {
        Self::C {
            naming_policy: CNamingPolicy::TypeBridgeV2,
            type_name_overrides: Vec::new(),
            symbol_prefix,
        }
    }

    /// Add an exact model type-name override without changing database names.
    ///
    /// Duplicate identities are rejected. Projection validates schema membership
    /// and collisions with other model names and generated helper names.
    pub fn with_type_name_override(
        mut self,
        type_id: TypeId,
        name: impl Into<String>,
    ) -> Result<Self, Diagnostic> {
        let name = match self.target() {
            BindingTarget::Python => TargetIdentifier::python(name)?,
            BindingTarget::TypeScript => TargetIdentifier::typescript(name)?,
            BindingTarget::Rust => TargetIdentifier::rust(name)?,
            BindingTarget::C => TargetIdentifier::c(name)?,
        };
        let overrides = match &mut self {
            Self::Python {
                type_name_overrides,
                ..
            }
            | Self::TypeScript {
                type_name_overrides,
                ..
            }
            | Self::Rust {
                type_name_overrides,
                ..
            }
            | Self::C {
                type_name_overrides,
                ..
            } => type_name_overrides,
        };
        ensure_collection_limit(overrides.len() + 1, ErrorCode::TOO_MANY_TYPE_NAME_OVERRIDES)?;
        match overrides.binary_search_by(|item| item.type_id.cmp(&type_id)) {
            Ok(_) => {
                return Err(Diagnostic::new(
                    crate::error_code::ErrorCode::DUPLICATE_TYPE_NAME_OVERRIDE,
                    "a canonical type identity has more than one type-name override",
                ));
            }
            Err(index) => overrides.insert(index, TypeNameOverride { type_id, name }),
        }
        Ok(self)
    }

    /// Validate overrides after configuration assembly or external mutation.
    pub fn validate_type_name_overrides(&self) -> Result<(), Diagnostic> {
        let mut validated = match self {
            Self::Python { .. } => Self::python(),
            Self::TypeScript { .. } => Self::typescript(),
            Self::Rust { .. } => Self::rust(),
            Self::C { symbol_prefix, .. } => Self::c(symbol_prefix.clone()),
        };
        for item in self.type_name_overrides() {
            validated =
                validated.with_type_name_override(item.type_id.clone(), item.name.as_str())?;
        }
        if validated.type_name_overrides() != self.type_name_overrides() {
            return Err(Diagnostic::new(
                ErrorCode::UNORDERED_TYPE_NAME_OVERRIDES,
                "type-name overrides must be sorted by canonical type identity",
            ));
        }
        Ok(())
    }

    /// Return explicit model names in canonical identity order.
    #[must_use]
    pub fn type_name_overrides(&self) -> &[TypeNameOverride] {
        match self {
            Self::Python {
                type_name_overrides,
                ..
            }
            | Self::TypeScript {
                type_name_overrides,
                ..
            }
            | Self::Rust {
                type_name_overrides,
                ..
            }
            | Self::C {
                type_name_overrides,
                ..
            } => type_name_overrides,
        }
    }

    /// Return the binding target that consumes this configuration.
    #[must_use]
    pub const fn target(&self) -> BindingTarget {
        match self {
            Self::Python { .. } => BindingTarget::Python,
            Self::TypeScript { .. } => BindingTarget::TypeScript,
            Self::Rust { .. } => BindingTarget::Rust,
            Self::C { .. } => BindingTarget::C,
        }
    }

    /// Return the Python naming policy when this is a Python config.
    #[must_use]
    pub const fn python_naming_policy(&self) -> Option<PythonNamingPolicy> {
        match self {
            Self::Python { naming_policy, .. } => Some(*naming_policy),
            Self::TypeScript { .. } | Self::Rust { .. } | Self::C { .. } => None,
        }
    }

    /// Return the TypeScript naming policy when this is a TypeScript config.
    #[must_use]
    pub const fn typescript_naming_policy(&self) -> Option<TypeScriptNamingPolicy> {
        match self {
            Self::TypeScript { naming_policy, .. } => Some(*naming_policy),
            Self::Python { .. } | Self::Rust { .. } | Self::C { .. } => None,
        }
    }

    /// Return the Rust naming policy when this is a Rust config.
    #[must_use]
    pub const fn rust_naming_policy(&self) -> Option<RustNamingPolicy> {
        match self {
            Self::Rust { naming_policy, .. } => Some(*naming_policy),
            Self::Python { .. } | Self::TypeScript { .. } | Self::C { .. } => None,
        }
    }

    /// Return the checked Rust create policy when this is a Rust config.
    #[must_use]
    pub const fn rust_create_policy(&self) -> Option<RustCreatePolicy> {
        match self {
            Self::Rust { create_policy, .. } => Some(*create_policy),
            Self::Python { .. } | Self::TypeScript { .. } | Self::C { .. } => None,
        }
    }

    /// Return the C naming policy when this is a C config.
    #[must_use]
    pub const fn c_naming_policy(&self) -> Option<CNamingPolicy> {
        match self {
            Self::C { naming_policy, .. } => Some(*naming_policy),
            Self::Python { .. } | Self::TypeScript { .. } | Self::Rust { .. } => None,
        }
    }

    /// Return the symbol prefix when this is a C config.
    #[must_use]
    pub const fn c_symbol_prefix(&self) -> Option<&CSymbolPrefix> {
        match self {
            Self::C { symbol_prefix, .. } => Some(symbol_prefix),
            Self::Python { .. } | Self::TypeScript { .. } | Self::Rust { .. } => None,
        }
    }
}

fn validate_component_id(value: String) -> Result<String, Diagnostic> {
    let segments = value.split('.').collect::<Vec<_>>();
    let valid_segment = |segment: &str| {
        let mut bytes = segment.bytes();
        bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
            && bytes.all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
    };
    if value.len() <= MAX_PROJECTION_COMPONENT_ID_BYTES
        && segments.len() >= 2
        && segments.iter().all(|segment| valid_segment(segment))
    {
        Ok(value)
    } else {
        Err(Diagnostic::new(
            crate::error_code::ErrorCode::MALFORMED_PROJECTION_COMPONENT_ID,
            "projection component ID must be a bounded lowercase namespaced identifier",
        ))
    }
}

macro_rules! projection_component_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(String);

        impl $name {
            /// Validate and construct a namespaced component identity.
            pub fn new(value: impl Into<String>) -> Result<Self, Diagnostic> {
                Ok(Self(validate_component_id(value.into())?))
            }

            /// Return the canonical identity spelling.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(self.as_str())
            }
        }
    };
}

projection_component_id!(
    ProjectionHandlerId,
    "A stable identity for one generator or projection handler."
);
projection_component_id!(
    CodeResourceId,
    "A stable identity for exact code-resource bytes referenced during emission."
);

/// A nonzero behavior version for one projection handler.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ProjectionHandlerVersion(u16);

impl ProjectionHandlerVersion {
    /// The initial handler behavior version.
    pub const V1: Self = Self(1);
    /// The second handler behavior version.
    pub const V2: Self = Self(2);
    /// The third handler behavior version.
    pub const V3: Self = Self(3);

    /// Validate and construct a handler behavior version.
    pub fn new(value: u16) -> Result<Self, Diagnostic> {
        if value == 0 {
            Err(Diagnostic::new(
                crate::error_code::ErrorCode::INVALID_PROJECTION_HANDLER_VERSION,
                "projection handler version must be nonzero",
            ))
        } else {
            Ok(Self(value))
        }
    }

    /// Return the numeric behavior version.
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// The identity and behavior version of a handler that participated in emission.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ProjectionHandler {
    id: ProjectionHandlerId,
    version: ProjectionHandlerVersion,
}

impl ProjectionHandler {
    /// Construct one executed projection-handler identity.
    pub fn new(id: impl Into<String>, version: u16) -> Result<Self, Diagnostic> {
        Ok(Self {
            id: ProjectionHandlerId::new(id)?,
            version: ProjectionHandlerVersion::new(version)?,
        })
    }

    /// Construct the initial built-in Python generator identity.
    #[must_use]
    pub fn python_v1() -> Self {
        Self {
            id: ProjectionHandlerId::new(PYTHON_GENERATOR_HANDLER_ID)
                .expect("the built-in Python generator ID is valid"),
            version: ProjectionHandlerVersion::V1,
        }
    }

    /// Construct the ordered-collection-aware built-in Python generator identity.
    #[must_use]
    pub fn python_v2() -> Self {
        Self {
            id: ProjectionHandlerId::new(PYTHON_GENERATOR_HANDLER_ID)
                .expect("the built-in Python generator ID is valid"),
            version: ProjectionHandlerVersion::V2,
        }
    }

    /// Construct the initial built-in TypeScript generator identity.
    #[must_use]
    pub fn typescript_v1() -> Self {
        Self {
            id: ProjectionHandlerId::new(TYPESCRIPT_GENERATOR_HANDLER_ID)
                .expect("built-in TypeScript projection handler ID is valid"),
            version: ProjectionHandlerVersion::V1,
        }
    }

    /// Construct the ordered-collection-aware built-in TypeScript generator identity.
    #[must_use]
    pub fn typescript_v2() -> Self {
        Self {
            id: ProjectionHandlerId::new(TYPESCRIPT_GENERATOR_HANDLER_ID)
                .expect("built-in TypeScript projection handler ID is valid"),
            version: ProjectionHandlerVersion::V2,
        }
    }

    /// Construct the initial built-in native Rust generator identity.
    #[must_use]
    pub fn rust_v1() -> Self {
        Self {
            id: ProjectionHandlerId::new(RUST_GENERATOR_HANDLER_ID)
                .expect("built-in Rust projection handler ID is valid"),
            version: ProjectionHandlerVersion::V1,
        }
    }

    /// Construct the ordered-collection-aware built-in native Rust generator identity.
    #[must_use]
    pub fn rust_v2() -> Self {
        Self {
            id: ProjectionHandlerId::new(RUST_GENERATOR_HANDLER_ID)
                .expect("built-in Rust projection handler ID is valid"),
            version: ProjectionHandlerVersion::V2,
        }
    }

    /// Construct the initial built-in C generator identity.
    #[must_use]
    pub fn c_v1() -> Self {
        Self {
            id: ProjectionHandlerId::new(C_GENERATOR_HANDLER_ID)
                .expect("the built-in C generator ID is valid"),
            version: ProjectionHandlerVersion::V1,
        }
    }

    /// Construct the projected-token-aware built-in C generator identity.
    #[must_use]
    pub fn c_v2() -> Self {
        Self {
            id: ProjectionHandlerId::new(C_GENERATOR_HANDLER_ID)
                .expect("the built-in C generator ID is valid"),
            version: ProjectionHandlerVersion::V2,
        }
    }

    /// Construct the ordered-collection-aware built-in C generator identity.
    #[must_use]
    pub fn c_v3() -> Self {
        Self {
            id: ProjectionHandlerId::new(C_GENERATOR_HANDLER_ID)
                .expect("the built-in C generator ID is valid"),
            version: ProjectionHandlerVersion::V3,
        }
    }

    /// Return the handler identity.
    #[must_use]
    pub const fn id(&self) -> &ProjectionHandlerId {
        &self.id
    }

    /// Return the handler behavior version.
    #[must_use]
    pub const fn version(&self) -> ProjectionHandlerVersion {
        self.version
    }
}

/// A domain-separated digest of exact code-resource bytes used by an emitter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CodeResourceDigest {
    id: CodeResourceId,
    content_fingerprint: Fingerprint,
}

impl CodeResourceDigest {
    /// Hash the exact bytes of one referenced code resource.
    pub fn from_bytes(id: impl Into<String>, bytes: &[u8]) -> Result<Self, Diagnostic> {
        Ok(Self {
            id: CodeResourceId::new(id)?,
            content_fingerprint: Fingerprint::compute(
                FingerprintDomain::new(CODE_RESOURCE_DOMAIN)?,
                CanonicalizationVersion::new(RAW_BYTES_CANONICALIZATION)?,
                None,
                bytes,
            ),
        })
    }

    /// Return the resource identity.
    #[must_use]
    pub const fn id(&self) -> &CodeResourceId {
        &self.id
    }

    /// Return the domain-separated exact-content fingerprint.
    #[must_use]
    pub const fn content_fingerprint(&self) -> &Fingerprint {
        &self.content_fingerprint
    }
}

#[derive(Serialize)]
struct BindingProjectionView<'a> {
    format_version: FormatVersion,
    target: BindingTarget,
    semantic_schema_fingerprint: &'a SemanticSchemaFingerprint,
    config: &'a ProjectionConfig,
    generator_handlers: Vec<&'a ProjectionHandler>,
    referenced_code_resources: Vec<&'a CodeResourceDigest>,
}

fn ordered_handlers(
    target: BindingTarget,
    handlers: &[ProjectionHandler],
) -> Result<Vec<&ProjectionHandler>, Diagnostic> {
    let mut ordered = handlers.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| match left.id().cmp(right.id()) {
        Ordering::Equal => left.version().cmp(&right.version()),
        ordering => ordering,
    });
    if ordered.windows(2).any(|pair| pair[0].id() == pair[1].id()) {
        return Err(Diagnostic::new(
            crate::error_code::ErrorCode::DUPLICATE_PROJECTION_HANDLER_ID,
            "a projection handler identity may appear only once",
        ));
    }
    if !ordered
        .iter()
        .any(|handler| handler.id().as_str() == target.required_generator_handler_id())
    {
        return Err(Diagnostic::new(
            crate::error_code::ErrorCode::MISSING_TARGET_PROJECTION_HANDLER,
            "projection fingerprint inputs omit the target's generator handler",
        ));
    }
    Ok(ordered)
}

fn ordered_resources(
    resources: &[CodeResourceDigest],
) -> Result<Vec<&CodeResourceDigest>, Diagnostic> {
    let mut ordered = resources.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| left.id().cmp(right.id()));
    if ordered.windows(2).any(|pair| pair[0].id() == pair[1].id()) {
        return Err(Diagnostic::new(
            crate::error_code::ErrorCode::DUPLICATE_PROJECTION_RESOURCE_ID,
            "a referenced code-resource identity may appear only once",
        ));
    }
    Ok(ordered)
}

/// Produce the exact canonical preimage for a binding-projection fingerprint.
pub fn canonical_binding_projection_bytes(
    target: BindingTarget,
    semantic_schema: &SemanticSchemaFingerprint,
    config: &ProjectionConfig,
    handlers: &[ProjectionHandler],
    resources: &[CodeResourceDigest],
) -> Result<Vec<u8>, Diagnostic> {
    if config.target() != target {
        return Err(Diagnostic::new(
            crate::error_code::ErrorCode::PROJECTION_CONFIG_TARGET_MISMATCH,
            "projection configuration belongs to a different binding target",
        ));
    }
    let view = BindingProjectionView {
        format_version: FormatVersion::V1,
        target,
        semantic_schema_fingerprint: semantic_schema,
        config,
        generator_handlers: ordered_handlers(target, handlers)?,
        referenced_code_resources: ordered_resources(resources)?,
    };
    to_canonical_json(&view)
}

/// Fingerprint of one binding projection and every input that can alter it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct BindingProjectionFingerprint(Fingerprint);

impl BindingProjectionFingerprint {
    /// Compute a target-specific projection fingerprint from trusted inputs.
    pub fn compute(
        target: BindingTarget,
        semantic_schema: &SemanticSchemaFingerprint,
        config: &ProjectionConfig,
        handlers: &[ProjectionHandler],
        resources: &[CodeResourceDigest],
    ) -> Result<Self, Diagnostic> {
        let canonical = canonical_binding_projection_bytes(
            target,
            semantic_schema,
            config,
            handlers,
            resources,
        )?;
        let semantic_profile = semantic_schema
            .as_fingerprint()
            .semantic_profile()
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(
                    crate::error_code::ErrorCode::PROJECTION_SEMANTIC_PROFILE_MISSING,
                    "semantic schema fingerprint does not carry its semantic profile",
                )
            })?;
        Ok(Self(Fingerprint::compute(
            FingerprintDomain::new(BINDING_PROJECTION_DOMAIN)?,
            CanonicalizationVersion::new(BINDING_PROJECTION_CANONICALIZATION)?,
            Some(semantic_profile),
            &canonical,
        )))
    }

    /// Return the generic fingerprint metadata and digest.
    #[must_use]
    pub const fn as_fingerprint(&self) -> &Fingerprint {
        &self.0
    }

    /// Compute a fingerprint that additionally commits to canonical projection content.
    pub fn compute_with_projection(
        target: BindingTarget,
        semantic_schema: &SemanticSchemaFingerprint,
        config: &ProjectionConfig,
        handlers: &[ProjectionHandler],
        resources: &[CodeResourceDigest],
        canonical_projection: &[u8],
    ) -> Result<Self, Diagnostic> {
        #[derive(Serialize)]
        struct CompleteProjectionView<'a> {
            inputs: BindingProjectionView<'a>,
            projection_content: Fingerprint,
        }

        if config.target() != target {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::PROJECTION_CONFIG_TARGET_MISMATCH,
                "projection configuration belongs to a different binding target",
            ));
        }
        let inputs = BindingProjectionView {
            format_version: FormatVersion::V1,
            target,
            semantic_schema_fingerprint: semantic_schema,
            config,
            generator_handlers: ordered_handlers(target, handlers)?,
            referenced_code_resources: ordered_resources(resources)?,
        };
        let projection_content = Fingerprint::compute(
            FingerprintDomain::new(BINDING_PROJECTION_CONTENT_DOMAIN)?,
            CanonicalizationVersion::new(BINDING_PROJECTION_CANONICALIZATION)?,
            semantic_schema.as_fingerprint().semantic_profile().cloned(),
            canonical_projection,
        );
        let canonical = to_canonical_json(&CompleteProjectionView {
            inputs,
            projection_content,
        })?;
        let semantic_profile = semantic_schema
            .as_fingerprint()
            .semantic_profile()
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(
                    crate::error_code::ErrorCode::PROJECTION_SEMANTIC_PROFILE_MISSING,
                    "semantic schema fingerprint does not carry its semantic profile",
                )
            })?;
        Ok(Self(Fingerprint::compute(
            FingerprintDomain::new(BINDING_PROJECTION_DOMAIN)?,
            CanonicalizationVersion::new(BINDING_PROJECTION_CANONICALIZATION)?,
            Some(semantic_profile),
            &canonical,
        )))
    }
}

fn serialize_map_values<S, K, V>(map: &BTreeMap<K, V>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
    V: Serialize,
{
    map.values().collect::<Vec<_>>().serialize(serializer)
}

#[derive(Serialize)]
struct RoleUpcastEntry<'a> {
    role: &'a RoleId,
    ancestors: &'a [RoleId],
}

fn serialize_role_upcasts<S>(
    map: &BTreeMap<RoleId, Vec<RoleId>>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    map.iter()
        .map(|(role, ancestors)| RoleUpcastEntry { role, ancestors })
        .collect::<Vec<_>>()
        .serialize(serializer)
}

fn ensure_collection_limit(length: usize, code: ErrorCode) -> Result<(), Diagnostic> {
    if length > MAX_CANONICAL_COLLECTION_LEN {
        Err(Diagnostic::new(
            code,
            "projection collection exceeds the canonical collection limit",
        ))
    } else {
        Ok(())
    }
}

fn validate_c_create_limits(models: &BTreeMap<TypeId, ModelProjection>) -> Result<(), Diagnostic> {
    for model in models.values() {
        if model.create().target_name().is_none() {
            continue;
        }
        let field_count = model.create().fields().len();
        let role_count = model.create().roles().len();
        if field_count > TYPE_BRIDGE_C_CREATE_FIELD_MAX {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::C_PROJECTION_CREATE_FIELD_LIMIT_EXCEEDED,
                "C create fields exceed the 1020-member translation ceiling",
            ));
        }
        if role_count > TYPE_BRIDGE_C_CREATE_ROLE_MAX {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::C_PROJECTION_CREATE_ROLE_LIMIT_EXCEEDED,
                "C create roles exceed the 1020-member translation ceiling",
            ));
        }
        if field_count
            .checked_add(role_count)
            .is_none_or(|count| count > TYPE_BRIDGE_C_CREATE_MEMBER_MAX)
        {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::C_PROJECTION_CREATE_MEMBER_LIMIT_EXCEEDED,
                "combined C create fields and roles exceed the 1020-member translation ceiling",
            ));
        }
    }
    Ok(())
}

/// A validated target-language identifier emitted verbatim by a generator.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct TargetIdentifier(String);

impl TargetIdentifier {
    /// Validate one ASCII Python identifier under the frozen Python-v1 policy.
    pub fn python(value: impl Into<String>) -> Result<Self, Diagnostic> {
        let value = value.into();
        let mut bytes = value.bytes();
        let valid = value.len() <= MAX_TARGET_IDENTIFIER_BYTES
            && bytes
                .next()
                .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
            && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
        if !valid || is_python_keyword(&value) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PYTHON_PROJECTION_IDENTIFIER,
                "projected Python name is not a bounded non-keyword identifier",
            ));
        }
        Ok(Self(value))
    }

    /// Validate one ASCII TypeScript identifier under the frozen TypeScript-v1 policy.
    pub fn typescript(value: impl Into<String>) -> Result<Self, Diagnostic> {
        let value = value.into();
        let mut bytes = value.bytes();
        let valid = value.len() <= MAX_TARGET_IDENTIFIER_BYTES
            && bytes
                .next()
                .is_some_and(|byte| byte == b'_' || byte == b'$' || byte.is_ascii_alphabetic())
            && bytes.all(|byte| byte == b'_' || byte == b'$' || byte.is_ascii_alphanumeric());
        if !valid || is_typescript_keyword(&value) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_TYPESCRIPT_PROJECTION_IDENTIFIER,
                "projected TypeScript name is not a bounded non-keyword identifier",
            ));
        }
        Ok(Self(value))
    }

    /// Validate one ASCII Rust identifier under the frozen Rust-v1 policy.
    pub fn rust(value: impl Into<String>) -> Result<Self, Diagnostic> {
        let value = value.into();
        let mut bytes = value.bytes();
        let valid = value != "_"
            && value.len() <= MAX_TARGET_IDENTIFIER_BYTES
            && bytes
                .next()
                .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
            && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
        if !valid || is_rust_keyword(&value) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_RUST_PROJECTION_IDENTIFIER,
                "projected Rust name is not a bounded non-keyword ASCII identifier",
            ));
        }
        Ok(Self(value))
    }

    /// Validate one ASCII C identifier under the frozen C-v1 policy.
    pub fn c(value: impl Into<String>) -> Result<Self, Diagnostic> {
        let value = value.into();
        if !is_valid_c_identifier(&value, MAX_TARGET_IDENTIFIER_BYTES) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_C_PROJECTION_IDENTIFIER,
                "projected C name is not a bounded, non-keyword, non-reserved ASCII identifier",
            ));
        }
        Ok(Self(value))
    }

    /// Return the exact target spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_python_keyword(value: &str) -> bool {
    matches!(
        value,
        "False"
            | "None"
            | "True"
            | "and"
            | "as"
            | "assert"
            | "async"
            | "await"
            | "break"
            | "case"
            | "class"
            | "continue"
            | "def"
            | "del"
            | "elif"
            | "else"
            | "except"
            | "finally"
            | "for"
            | "from"
            | "global"
            | "if"
            | "import"
            | "in"
            | "is"
            | "lambda"
            | "match"
            | "nonlocal"
            | "not"
            | "or"
            | "pass"
            | "raise"
            | "return"
            | "try"
            | "while"
            | "with"
            | "yield"
    )
}

fn is_typescript_keyword(value: &str) -> bool {
    matches!(
        value,
        "abstract"
            | "any"
            | "as"
            | "asserts"
            | "async"
            | "await"
            | "bigint"
            | "boolean"
            | "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "constructor"
            | "continue"
            | "debugger"
            | "declare"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "from"
            | "function"
            | "get"
            | "if"
            | "implements"
            | "import"
            | "in"
            | "infer"
            | "instanceof"
            | "interface"
            | "is"
            | "keyof"
            | "let"
            | "module"
            | "namespace"
            | "never"
            | "new"
            | "null"
            | "number"
            | "object"
            | "of"
            | "out"
            | "override"
            | "package"
            | "private"
            | "protected"
            | "public"
            | "readonly"
            | "require"
            | "return"
            | "satisfies"
            | "set"
            | "static"
            | "string"
            | "super"
            | "switch"
            | "symbol"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "type"
            | "typeof"
            | "undefined"
            | "unique"
            | "unknown"
            | "using"
            | "var"
            | "void"
            | "while"
            | "with"
            | "yield"
    )
}

fn is_rust_keyword(value: &str) -> bool {
    matches!(
        value,
        "Self"
            | "abstract"
            | "as"
            | "async"
            | "await"
            | "become"
            | "box"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "do"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "final"
            | "fn"
            | "for"
            | "gen"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "macro"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "override"
            | "priv"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "try"
            | "type"
            | "typeof"
            | "unsafe"
            | "unsized"
            | "use"
            | "virtual"
            | "where"
            | "while"
            | "yield"
    )
}

fn is_valid_c_identifier(value: &str, max_bytes: usize) -> bool {
    let mut bytes = value.bytes();
    value.len() <= max_bytes
        && bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
        && !value.contains("__")
        && !is_c_keyword(value)
}

fn is_windows_device_name(value: &str) -> bool {
    matches!(
        value,
        "aux"
            | "clock$"
            | "con"
            | "nul"
            | "prn"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

fn is_c_keyword(value: &str) -> bool {
    matches!(
        value,
        "_Alignas"
            | "_Alignof"
            | "_Atomic"
            | "_BitInt"
            | "_Bool"
            | "_Complex"
            | "_Decimal128"
            | "_Decimal32"
            | "_Decimal64"
            | "_Generic"
            | "_Imaginary"
            | "_Noreturn"
            | "_Static_assert"
            | "_Thread_local"
            | "alignas"
            | "alignof"
            | "auto"
            | "bool"
            | "break"
            | "case"
            | "char"
            | "const"
            | "constexpr"
            | "continue"
            | "default"
            | "do"
            | "double"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "float"
            | "for"
            | "goto"
            | "if"
            | "inline"
            | "int"
            | "long"
            | "nullptr"
            | "register"
            | "restrict"
            | "return"
            | "short"
            | "signed"
            | "sizeof"
            | "static"
            | "static_assert"
            | "struct"
            | "switch"
            | "thread_local"
            | "true"
            | "typedef"
            | "typeof"
            | "typeof_unqual"
            | "union"
            | "unsigned"
            | "void"
            | "volatile"
            | "while"
    )
}

/// Whether a projected model use is complete or a nonrecursive reference.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectedModelForm {
    /// A complete materialized model.
    Complete,
    /// An identity/reference-only model.
    Reference,
}

/// One typed use of a projected model.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ProjectedModelUse {
    id: TypeId,
    form: ProjectedModelForm,
}

impl ProjectedModelUse {
    /// Construct one typed model use.
    #[must_use]
    pub const fn new(id: TypeId, form: ProjectedModelForm) -> Self {
        Self { id, form }
    }
    /// Return the model identity.
    #[must_use]
    pub const fn id(&self) -> &TypeId {
        &self.id
    }
    /// Return the requested materialization form.
    #[must_use]
    pub const fn form(&self) -> ProjectedModelForm {
        self.form
    }
}

/// A fully resolved type position used by projected signatures.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ProjectedTypeRef {
    /// A built-in scalar domain.
    Scalar(ValueTypeTag),
    /// A model identity and materialization form.
    Model(ProjectedModelUse),
    /// A schema struct value.
    Struct(StructId),
}

/// Scalar versus collection container shape derived from cardinality.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectedContainer {
    /// At most one value.
    Scalar,
    /// Multiple values in a generated sequence container.
    Sequence,
}

/// Requiredness and container form derived from one resolved cardinality.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct ProjectedMultiplicity {
    cardinality: Cardinality,
    required: bool,
    container: ProjectedContainer,
    #[serde(skip_serializing_if = "CollectionMode::is_unordered")]
    collection_mode: CollectionMode,
}

impl ProjectedMultiplicity {
    /// Derive the compatibility-default unordered shape from resolved cardinality.
    #[must_use]
    pub const fn from_cardinality(cardinality: Cardinality) -> Self {
        Self::new(cardinality, CollectionMode::Unordered)
    }
    /// Derive an honest input/read shape from cardinality and collection semantics.
    #[must_use]
    pub const fn new(cardinality: Cardinality, collection_mode: CollectionMode) -> Self {
        let container = match collection_mode {
            CollectionMode::OrderedList => ProjectedContainer::Sequence,
            CollectionMode::Unordered => match cardinality.max() {
                Some(0 | 1) => ProjectedContainer::Scalar,
                Some(_) | None => ProjectedContainer::Sequence,
            },
        };
        Self {
            cardinality,
            required: cardinality.min() > 0,
            container,
            collection_mode,
        }
    }
    /// Return the exact resolved cardinality.
    #[must_use]
    pub const fn cardinality(&self) -> Cardinality {
        self.cardinality
    }
    /// Report whether the generated field is required.
    #[must_use]
    pub const fn required(&self) -> bool {
        self.required
    }
    /// Return the generated container category.
    #[must_use]
    pub const fn container(&self) -> ProjectedContainer {
        self.container
    }
    /// Return the canonical collection semantics.
    #[must_use]
    pub const fn collection_mode(&self) -> CollectionMode {
        self.collection_mode
    }
}

/// One effective annotation retained in runtime projection metadata.
///
/// The ID names the effective projected subject, not the direct declaration
/// from which an inherited value originated. Type, ownership, related-role,
/// and playing annotations therefore use the actual projected owner or player.
/// For an inherited related role, the annotation-only subject remints the role
/// label under the effective relation while [`RoleTokenProjection::role`]
/// retains the canonical declaring-role identity.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ProjectedAnnotation {
    id: AnnotationFactId,
    value: SchemaAnnotationValue,
}

impl ProjectedAnnotation {
    /// Construct one projected annotation through the authoritative annotation contract.
    pub fn new(id: AnnotationFactId, value: SchemaAnnotationValue) -> Result<Self, Diagnostic> {
        AnnotationFact::new(id.clone(), value.clone())?;
        Ok(Self { id, value })
    }
    /// Return the effective-subject annotation identity.
    #[must_use]
    pub const fn id(&self) -> &AnnotationFactId {
        &self.id
    }
    /// Return the effective annotation value.
    #[must_use]
    pub const fn value(&self) -> &SchemaAnnotationValue {
        &self.value
    }
}

/// One owner-branded owned-attribute query token.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FieldTokenProjection {
    id: OwnsFactId,
    declaring_id: OwnsFactId,
    target_name: TargetIdentifier,
    multiplicity: ProjectedMultiplicity,
    key: bool,
    unique: bool,
    #[serde(serialize_with = "serialize_map_values")]
    annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
}

impl FieldTokenProjection {
    /// Construct a projected owned-attribute token.
    pub fn new(
        id: OwnsFactId,
        declaring_id: OwnsFactId,
        target_name: TargetIdentifier,
        multiplicity: ProjectedMultiplicity,
        key: bool,
        unique: bool,
        annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    ) -> Result<Self, Diagnostic> {
        if id.attribute() != declaring_id.attribute() {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTION_REFERENCE,
                "effective owns fact attribute does not match declaring owns fact attribute",
            ));
        }
        if annotations.iter().any(|(key, value)| {
            key != value.id()
                || !matches!(
                    value.id().subject(),
                    AnnotationSubjectId::Owns(subject) if subject == &id
                )
        }) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_OWNS_ANNOTATION,
                "owns annotations require matching exact effective owns subjects",
            ));
        }
        if multiplicity.collection_mode().is_unordered()
            && annotations
                .keys()
                .any(|id| id.kind() == &AnnotationKindId::Distinct)
        {
            return Err(Diagnostic::new(
                ErrorCode::DISTINCT_REQUIRES_ORDERED_COLLECTION,
                "distinct applies only to an ordered ownership collection",
            ));
        }
        ensure_collection_limit(annotations.len(), ErrorCode::TOO_MANY_PROJECTED_ANNOTATIONS)?;
        Ok(Self {
            id,
            declaring_id,
            target_name,
            multiplicity,
            key,
            unique,
            annotations,
        })
    }
    /// Return the effective ownership identity.
    #[must_use]
    pub const fn id(&self) -> &OwnsFactId {
        &self.id
    }
    /// Return the declaring ownership identity.
    #[must_use]
    pub const fn declaring_id(&self) -> &OwnsFactId {
        &self.declaring_id
    }
    /// Return the emitted member name.
    #[must_use]
    pub const fn target_name(&self) -> &TargetIdentifier {
        &self.target_name
    }
    /// Return resolved requiredness and container shape.
    #[must_use]
    pub const fn multiplicity(&self) -> ProjectedMultiplicity {
        self.multiplicity
    }
    /// Report key semantics.
    #[must_use]
    pub const fn is_key(&self) -> bool {
        self.key
    }
    /// Report independent uniqueness semantics.
    #[must_use]
    pub const fn is_unique(&self) -> bool {
        self.unique
    }
    /// Return effective annotations.
    #[must_use]
    pub const fn annotations(&self) -> &BTreeMap<AnnotationFactId, ProjectedAnnotation> {
        &self.annotations
    }
}

/// One owner-branded related-role query token.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RoleTokenProjection {
    owner: TypeId,
    role: RoleId,
    target_name: TargetIdentifier,
    #[serde(skip_serializing_if = "Option::is_none")]
    player_union_target_name: Option<TargetIdentifier>,
    accepted_players: BTreeSet<TypeId>,
    specializes: Option<RoleId>,
    multiplicity: ProjectedMultiplicity,
    is_abstract: bool,
    #[serde(serialize_with = "serialize_map_values")]
    annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
}

impl RoleTokenProjection {
    /// Construct an effective role token for one actual relation owner.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        owner: TypeId,
        role: RoleId,
        target_name: TargetIdentifier,
        accepted_players: BTreeSet<TypeId>,
        specializes: Option<RoleId>,
        multiplicity: ProjectedMultiplicity,
        is_abstract: bool,
        annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    ) -> Result<Self, Diagnostic> {
        if owner.kind() != TypeKind::Relation
            || accepted_players
                .iter()
                .any(|id| !matches!(id.kind(), TypeKind::Entity | TypeKind::Relation))
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_ROLE_TOKEN,
                "role tokens require a relation owner and entity/relation players",
            ));
        }
        let effective_role = RoleId::new(
            owner.label().as_str().to_owned(),
            role.label().as_str().to_owned(),
        )?;
        let effective_subject =
            AnnotationSubjectId::Relates(RelatesFactId::new(owner.clone(), effective_role)?);
        if annotations
            .iter()
            .any(|(key, value)| key != value.id() || value.id().subject() != &effective_subject)
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_RELATES_ANNOTATION,
                "relates annotations require matching exact effective relates subjects",
            ));
        }
        if multiplicity.collection_mode().is_unordered()
            && annotations
                .keys()
                .any(|id| id.kind() == &AnnotationKindId::Distinct)
        {
            return Err(Diagnostic::new(
                ErrorCode::DISTINCT_REQUIRES_ORDERED_COLLECTION,
                "distinct applies only to an ordered related-role collection",
            ));
        }
        ensure_collection_limit(
            accepted_players.len(),
            ErrorCode::TOO_MANY_PROJECTED_ROLE_PLAYERS,
        )?;
        ensure_collection_limit(annotations.len(), ErrorCode::TOO_MANY_PROJECTED_ANNOTATIONS)?;
        Ok(Self {
            owner,
            role,
            target_name,
            player_union_target_name: None,
            accepted_players,
            specializes,
            multiplicity,
            is_abstract,
            annotations,
        })
    }
    /// Attach the explicit native player-union type name.
    #[must_use]
    pub fn with_player_union_target_name(mut self, target_name: TargetIdentifier) -> Self {
        self.player_union_target_name = Some(target_name);
        self
    }
    /// Return the actual relation model that owns the token.
    #[must_use]
    pub const fn owner(&self) -> &TypeId {
        &self.owner
    }
    /// Return the canonical declaring-role identity.
    #[must_use]
    pub const fn role(&self) -> &RoleId {
        &self.role
    }
    /// Return the emitted member name.
    #[must_use]
    pub const fn target_name(&self) -> &TargetIdentifier {
        &self.target_name
    }
    /// Return the explicit native player-union type name, when the target uses one.
    #[must_use]
    pub const fn player_union_target_name(&self) -> Option<&TargetIdentifier> {
        self.player_union_target_name.as_ref()
    }
    /// Return exact logical player identities.
    #[must_use]
    pub const fn accepted_players(&self) -> &BTreeSet<TypeId> {
        &self.accepted_players
    }
    /// Return the immediate specialized role, if any.
    #[must_use]
    pub const fn specializes(&self) -> Option<&RoleId> {
        self.specializes.as_ref()
    }
    /// Return resolved role cardinality shape.
    #[must_use]
    pub const fn multiplicity(&self) -> ProjectedMultiplicity {
        self.multiplicity
    }
    /// Report whether the role is abstract.
    #[must_use]
    pub const fn is_abstract(&self) -> bool {
        self.is_abstract
    }
    /// Return effective relates annotations.
    #[must_use]
    pub const fn annotations(&self) -> &BTreeMap<AnnotationFactId, ProjectedAnnotation> {
        &self.annotations
    }
}

/// One direct role declaration and its immediate specialization target.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DeclaredRoleProjection {
    role: RoleId,
    specializes: Option<RoleId>,
}

impl DeclaredRoleProjection {
    /// Construct one direct projected role declaration.
    #[must_use]
    pub const fn new(role: RoleId, specializes: Option<RoleId>) -> Self {
        Self { role, specializes }
    }
    /// Return the declared role.
    #[must_use]
    pub const fn role(&self) -> &RoleId {
        &self.role
    }
    /// Return its immediate specialization target.
    #[must_use]
    pub const fn specializes(&self) -> Option<&RoleId> {
        self.specializes.as_ref()
    }
}

/// The exact direct subtype declaration retained by every runtime projection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DirectSubProjection {
    id: SubFactId,
    origin: SchemaFactId,
    #[serde(serialize_with = "serialize_map_values")]
    annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
}

impl DirectSubProjection {
    /// Construct one direct subtype declaration from resolved schema values.
    pub fn new(
        id: SubFactId,
        origin: SchemaFactId,
        annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    ) -> Result<Self, Diagnostic> {
        if origin != SchemaFactId::Sub(id.clone()) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_SUB_ORIGIN,
                "projected subtype origin must identify its exact direct edge",
            ));
        }
        if annotations.iter().any(|(key, value)| {
            key != value.id()
                || !matches!(key.subject(), AnnotationSubjectId::Sub(subject) if subject == &id)
        }) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_SUB_ANNOTATION,
                "subtype annotations require matching exact edge subjects",
            ));
        }
        ensure_collection_limit(annotations.len(), ErrorCode::TOO_MANY_PROJECTED_ANNOTATIONS)?;
        Ok(Self {
            id,
            origin,
            annotations,
        })
    }

    /// Return the exact direct subtype-edge identity.
    #[must_use]
    pub const fn id(&self) -> &SubFactId {
        &self.id
    }

    /// Return the direct declaration origin.
    #[must_use]
    pub const fn origin(&self) -> &SchemaFactId {
        &self.origin
    }

    /// Return annotations attached to this exact subtype edge.
    #[must_use]
    pub const fn annotations(&self) -> &BTreeMap<AnnotationFactId, ProjectedAnnotation> {
        &self.annotations
    }
}

/// The nominal declaration facet of one model.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DeclarationProjection {
    parent: Option<TypeId>,
    // Pre-release wire ledger: before any 2.0.0 artifact shipped,
    // binding-projection/v1 gained the exact direct subtype declaration.
    direct_sub: Option<DirectSubProjection>,
    value_type: Option<ValueTypeTag>,
    is_abstract: bool,
    is_constructible: bool,
    #[serde(serialize_with = "serialize_map_values")]
    annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    #[serde(serialize_with = "serialize_map_values")]
    value_annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    direct_fields: Vec<OwnsFactId>,
    #[serde(serialize_with = "serialize_map_values")]
    direct_roles: BTreeMap<RoleId, DeclaredRoleProjection>,
    direct_plays: BTreeSet<PlaysFactId>,
}

impl DeclarationProjection {
    /// Construct one declaration facet from direct attachment identities.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        parent: Option<TypeId>,
        value_type: Option<ValueTypeTag>,
        is_abstract: bool,
        is_constructible: bool,
        annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
        direct_fields: Vec<OwnsFactId>,
        direct_roles: BTreeMap<RoleId, DeclaredRoleProjection>,
        direct_plays: BTreeSet<PlaysFactId>,
    ) -> Result<Self, Diagnostic> {
        for length in [
            annotations.len(),
            direct_fields.len(),
            direct_roles.len(),
            direct_plays.len(),
        ] {
            ensure_collection_limit(length, ErrorCode::PROJECTION_DECLARATION_LIMIT_EXCEEDED)?;
        }
        Ok(Self {
            parent,
            direct_sub: None,
            value_type,
            is_abstract,
            is_constructible,
            annotations,
            value_annotations: BTreeMap::new(),
            direct_fields,
            direct_roles,
            direct_plays,
        })
    }
    /// Attach the direct subtype identity, origin, and annotations.
    pub fn with_direct_sub(
        mut self,
        direct_sub: Option<DirectSubProjection>,
    ) -> Result<Self, Diagnostic> {
        if direct_sub
            .as_ref()
            .is_some_and(|sub| self.parent.as_ref() != Some(sub.id().supertype()))
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_SUB_PARENT,
                "projected direct subtype edge must match the nominal parent",
            ));
        }
        self.direct_sub = direct_sub;
        Ok(self)
    }
    /// Attach effective attribute-value constraints without changing legacy construction.
    pub fn with_value_annotations(
        mut self,
        annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    ) -> Result<Self, Diagnostic> {
        if annotations.iter().any(|(key, value)| {
            key != value.id() || !matches!(key.subject(), AnnotationSubjectId::Value(_))
        }) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_VALUE_ANNOTATION,
                "attribute value annotations require matching effective value subjects",
            ));
        }
        ensure_collection_limit(annotations.len(), ErrorCode::TOO_MANY_PROJECTED_ANNOTATIONS)?;
        self.value_annotations = annotations;
        Ok(self)
    }
    /// Return the direct nominal parent.
    #[must_use]
    pub const fn parent(&self) -> Option<&TypeId> {
        self.parent.as_ref()
    }
    /// Return the exact direct subtype declaration, if this model has a parent.
    #[must_use]
    pub const fn direct_sub(&self) -> Option<&DirectSubProjection> {
        self.direct_sub.as_ref()
    }
    /// Return an attribute's effective scalar domain.
    #[must_use]
    pub const fn value_type(&self) -> Option<ValueTypeTag> {
        self.value_type
    }
    /// Report abstractness.
    #[must_use]
    pub const fn is_abstract(&self) -> bool {
        self.is_abstract
    }
    /// Report constructibility.
    #[must_use]
    pub const fn is_constructible(&self) -> bool {
        self.is_constructible
    }
    /// Return effective type annotations.
    #[must_use]
    pub const fn annotations(&self) -> &BTreeMap<AnnotationFactId, ProjectedAnnotation> {
        &self.annotations
    }
    /// Return effective attribute-value constraints.
    #[must_use]
    pub const fn value_annotations(&self) -> &BTreeMap<AnnotationFactId, ProjectedAnnotation> {
        &self.value_annotations
    }
    /// Return direct ownership attachment identities in semantic order.
    #[must_use]
    pub fn direct_fields(&self) -> &[OwnsFactId] {
        &self.direct_fields
    }
    /// Return direct role declarations.
    #[must_use]
    pub const fn direct_roles(&self) -> &BTreeMap<RoleId, DeclaredRoleProjection> {
        &self.direct_roles
    }
    /// Return direct role-playing attachments.
    #[must_use]
    pub const fn direct_plays(&self) -> &BTreeSet<PlaysFactId> {
        &self.direct_plays
    }
}

/// One owned-attribute input in a create facet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CreateFieldProjection {
    token: OwnsFactId,
    value: ProjectedTypeRef,
    multiplicity: ProjectedMultiplicity,
}

impl CreateFieldProjection {
    /// Construct one create input.
    #[must_use]
    pub const fn new(
        token: OwnsFactId,
        value: ProjectedTypeRef,
        multiplicity: ProjectedMultiplicity,
    ) -> Self {
        Self {
            token,
            value,
            multiplicity,
        }
    }
    /// Return the field token identity.
    #[must_use]
    pub const fn token(&self) -> &OwnsFactId {
        &self.token
    }
    /// Return the accepted input value type.
    #[must_use]
    pub const fn value(&self) -> &ProjectedTypeRef {
        &self.value
    }
    /// Return input requiredness/container shape.
    #[must_use]
    pub const fn multiplicity(&self) -> ProjectedMultiplicity {
        self.multiplicity
    }
}

/// One active related-role input in a create facet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CreateRoleProjection {
    role: RoleId,
    players: BTreeSet<ProjectedModelUse>,
    multiplicity: ProjectedMultiplicity,
}

impl CreateRoleProjection {
    /// Construct one role input from its exact accepted player uses.
    pub fn new(
        role: RoleId,
        players: BTreeSet<ProjectedModelUse>,
        multiplicity: ProjectedMultiplicity,
    ) -> Result<Self, Diagnostic> {
        ensure_collection_limit(players.len(), ErrorCode::TOO_MANY_PROJECTED_ROLE_PLAYERS)?;
        Ok(Self {
            role,
            players,
            multiplicity,
        })
    }
    /// Return the canonical role identity.
    #[must_use]
    pub const fn role(&self) -> &RoleId {
        &self.role
    }
    /// Return exact accepted player forms.
    #[must_use]
    pub const fn players(&self) -> &BTreeSet<ProjectedModelUse> {
        &self.players
    }
    /// Return input requiredness/container shape.
    #[must_use]
    pub const fn multiplicity(&self) -> ProjectedMultiplicity {
        self.multiplicity
    }
}

/// The exact generated constructor facet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CreateProjection {
    #[serde(skip_serializing_if = "Option::is_none")]
    target_name: Option<TargetIdentifier>,
    enabled: bool,
    fields: Vec<CreateFieldProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    roles: BTreeMap<RoleId, CreateRoleProjection>,
}

impl CreateProjection {
    /// Construct one exact constructor shape.
    pub fn new(
        enabled: bool,
        fields: Vec<CreateFieldProjection>,
        roles: BTreeMap<RoleId, CreateRoleProjection>,
    ) -> Result<Self, Diagnostic> {
        ensure_collection_limit(fields.len(), ErrorCode::TOO_MANY_PROJECTED_CREATE_FIELDS)?;
        ensure_collection_limit(roles.len(), ErrorCode::TOO_MANY_PROJECTED_CREATE_ROLES)?;
        Ok(Self {
            target_name: None,
            enabled,
            fields,
            roles,
        })
    }
    /// Attach the explicit generated create-input type name.
    #[must_use]
    pub fn with_target_name(mut self, target_name: TargetIdentifier) -> Self {
        self.target_name = Some(target_name);
        self
    }
    /// Return the generated create-input type name, when construction is exposed.
    #[must_use]
    pub const fn target_name(&self) -> Option<&TargetIdentifier> {
        self.target_name.as_ref()
    }
    /// Report whether generated construction is available.
    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.enabled
    }
    /// Return owned-attribute inputs in semantic order.
    #[must_use]
    pub fn fields(&self) -> &[CreateFieldProjection] {
        &self.fields
    }
    /// Return active role inputs.
    #[must_use]
    pub const fn roles(&self) -> &BTreeMap<RoleId, CreateRoleProjection> {
        &self.roles
    }
}

/// One owned-attribute field in a complete read facet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ReadFieldProjection {
    token: OwnsFactId,
    value: ProjectedTypeRef,
    multiplicity: ProjectedMultiplicity,
}

impl ReadFieldProjection {
    /// Construct one complete-read field.
    #[must_use]
    pub const fn new(
        token: OwnsFactId,
        value: ProjectedTypeRef,
        multiplicity: ProjectedMultiplicity,
    ) -> Self {
        Self {
            token,
            value,
            multiplicity,
        }
    }
    /// Return the field token identity.
    #[must_use]
    pub const fn token(&self) -> &OwnsFactId {
        &self.token
    }
    /// Return the read value type.
    #[must_use]
    pub const fn value(&self) -> &ProjectedTypeRef {
        &self.value
    }
    /// Return read container shape.
    #[must_use]
    pub const fn multiplicity(&self) -> ProjectedMultiplicity {
        self.multiplicity
    }
}

/// One active role field in a complete read facet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ReadRoleProjection {
    role: RoleId,
    players: BTreeSet<ProjectedModelUse>,
    multiplicity: ProjectedMultiplicity,
}

impl ReadRoleProjection {
    /// Construct one complete-read role field.
    pub fn new(
        role: RoleId,
        players: BTreeSet<ProjectedModelUse>,
        multiplicity: ProjectedMultiplicity,
    ) -> Result<Self, Diagnostic> {
        ensure_collection_limit(players.len(), ErrorCode::TOO_MANY_PROJECTED_ROLE_PLAYERS)?;
        Ok(Self {
            role,
            players,
            multiplicity,
        })
    }
    /// Return the canonical role identity.
    #[must_use]
    pub const fn role(&self) -> &RoleId {
        &self.role
    }
    /// Return exact read player forms.
    #[must_use]
    pub const fn players(&self) -> &BTreeSet<ProjectedModelUse> {
        &self.players
    }
    /// Return read container shape.
    #[must_use]
    pub const fn multiplicity(&self) -> ProjectedMultiplicity {
        self.multiplicity
    }
}

/// The complete materialized read facet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CompleteReadProjection {
    fields: Vec<ReadFieldProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    roles: BTreeMap<RoleId, ReadRoleProjection>,
    nominal_upcasts: Vec<TypeId>,
    #[serde(serialize_with = "serialize_role_upcasts")]
    role_upcasts: BTreeMap<RoleId, Vec<RoleId>>,
}

impl CompleteReadProjection {
    /// Construct one complete-read shape.
    pub fn new(
        fields: Vec<ReadFieldProjection>,
        roles: BTreeMap<RoleId, ReadRoleProjection>,
        nominal_upcasts: Vec<TypeId>,
    ) -> Result<Self, Diagnostic> {
        for length in [fields.len(), roles.len(), nominal_upcasts.len()] {
            ensure_collection_limit(length, ErrorCode::PROJECTION_READ_LIMIT_EXCEEDED)?;
        }
        Ok(Self {
            fields,
            roles,
            nominal_upcasts,
            role_upcasts: BTreeMap::new(),
        })
    }
    /// Attach active-child-role to ordered ancestor-role read mappings.
    pub fn with_role_upcasts(
        mut self,
        role_upcasts: BTreeMap<RoleId, Vec<RoleId>>,
    ) -> Result<Self, Diagnostic> {
        if role_upcasts.iter().any(|(role, ancestors)| {
            !self.roles.contains_key(role)
                || ancestors.is_empty()
                || ancestors.iter().collect::<BTreeSet<_>>().len() != ancestors.len()
        }) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_ROLE_UPCAST,
                "role upcasts require an active role and unique non-empty ancestor roles",
            ));
        }
        ensure_collection_limit(
            role_upcasts.len(),
            ErrorCode::PROJECTION_READ_LIMIT_EXCEEDED,
        )?;
        self.role_upcasts = role_upcasts;
        Ok(self)
    }
    /// Return owned-attribute fields in semantic order.
    #[must_use]
    pub fn fields(&self) -> &[ReadFieldProjection] {
        &self.fields
    }
    /// Return active role fields.
    #[must_use]
    pub const fn roles(&self) -> &BTreeMap<RoleId, ReadRoleProjection> {
        &self.roles
    }
    /// Return legal nominal upcast model identities, nearest first.
    #[must_use]
    pub fn nominal_upcasts(&self) -> &[TypeId] {
        &self.nominal_upcasts
    }
    /// Return specialized child-role to nearest-first ancestor-role mappings.
    #[must_use]
    pub const fn role_upcasts(&self) -> &BTreeMap<RoleId, Vec<RoleId>> {
        &self.role_upcasts
    }
}

/// How a binding may construct a nonrecursive reference value.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceConstructionPolicy {
    /// Only an engine IID may construct a reference in the initial runtime contract.
    IidOnly,
    /// Reference construction admits typed key fallback.
    KeyFallback,
}

/// The nonrecursive identity/reference read facet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ReferenceReadProjection {
    target_name: Option<TargetIdentifier>,
    key_fields: Vec<OwnsFactId>,
    construction_policy: ReferenceConstructionPolicy,
}

impl ReferenceReadProjection {
    /// Construct a reference shape; attributes deliberately have no reference class.
    pub fn new(
        target_name: Option<TargetIdentifier>,
        key_fields: Vec<OwnsFactId>,
    ) -> Result<Self, Diagnostic> {
        ensure_collection_limit(
            key_fields.len(),
            ErrorCode::TOO_MANY_PROJECTED_REFERENCE_KEYS,
        )?;
        let mut unique = BTreeSet::new();
        if key_fields.iter().any(|id| !unique.insert(id)) {
            return Err(Diagnostic::new(
                ErrorCode::DUPLICATE_PROJECTED_REFERENCE_KEY,
                "reference key identities must be unique",
            ));
        }
        let construction_policy = if key_fields.is_empty() {
            ReferenceConstructionPolicy::IidOnly
        } else {
            ReferenceConstructionPolicy::KeyFallback
        };
        Ok(Self {
            target_name,
            key_fields,
            construction_policy,
        })
    }
    /// Return the generated reference type name, if supported.
    #[must_use]
    pub const fn target_name(&self) -> Option<&TargetIdentifier> {
        self.target_name.as_ref()
    }
    /// Return effective key fields in semantic order.
    #[must_use]
    pub fn key_fields(&self) -> &[OwnsFactId] {
        &self.key_fields
    }
    /// Return the explicit checked reference-construction policy.
    #[must_use]
    pub const fn construction_policy(&self) -> ReferenceConstructionPolicy {
        self.construction_policy
    }
}

/// Schema-only query tokens for one projected model.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct QueryTokenProjection {
    type_id: TypeId,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_name: Option<TargetIdentifier>,
    #[serde(serialize_with = "serialize_map_values")]
    fields: BTreeMap<OwnsFactId, FieldTokenProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    roles: BTreeMap<RoleId, RoleTokenProjection>,
}

impl QueryTokenProjection {
    /// Construct schema-only tokens without query-plan or invocation state.
    pub fn new(
        type_id: TypeId,
        fields: BTreeMap<OwnsFactId, FieldTokenProjection>,
        roles: BTreeMap<RoleId, RoleTokenProjection>,
    ) -> Result<Self, Diagnostic> {
        ensure_collection_limit(fields.len(), ErrorCode::TOO_MANY_PROJECTED_FIELD_TOKENS)?;
        ensure_collection_limit(roles.len(), ErrorCode::TOO_MANY_PROJECTED_ROLE_TOKENS)?;
        Ok(Self {
            type_id,
            target_name: None,
            fields,
            roles,
        })
    }
    /// Attach the explicit nominal type/query-token name.
    #[must_use]
    pub fn with_target_name(mut self, target_name: TargetIdentifier) -> Self {
        self.target_name = Some(target_name);
        self
    }
    /// Return the model type token.
    #[must_use]
    pub const fn type_id(&self) -> &TypeId {
        &self.type_id
    }
    /// Return the explicit nominal type/query-token name, when the target uses one.
    #[must_use]
    pub const fn target_name(&self) -> Option<&TargetIdentifier> {
        self.target_name.as_ref()
    }
    /// Return owner-branded owned-attribute tokens.
    #[must_use]
    pub const fn fields(&self) -> &BTreeMap<OwnsFactId, FieldTokenProjection> {
        &self.fields
    }
    /// Return owner-branded role tokens.
    #[must_use]
    pub const fn roles(&self) -> &BTreeMap<RoleId, RoleTokenProjection> {
        &self.roles
    }
}

/// All five runtime facets for one resolved schema type.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ModelProjection {
    id: TypeId,
    target_name: TargetIdentifier,
    declaration: DeclarationProjection,
    create: CreateProjection,
    complete_read: CompleteReadProjection,
    reference_read: ReferenceReadProjection,
    query_tokens: QueryTokenProjection,
}

impl ModelProjection {
    /// Construct and cross-check all five facets for one model.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: TypeId,
        target_name: TargetIdentifier,
        declaration: DeclarationProjection,
        create: CreateProjection,
        complete_read: CompleteReadProjection,
        reference_read: ReferenceReadProjection,
        query_tokens: QueryTokenProjection,
    ) -> Result<Self, Diagnostic> {
        let exact_required_scalar = |multiplicity: ProjectedMultiplicity| {
            multiplicity.required()
                && multiplicity.container() == ProjectedContainer::Scalar
                && multiplicity.cardinality().min() == 1
                && multiplicity.cardinality().max() == Some(1)
        };
        let reference_keys_valid = reference_read.key_fields().iter().all(|key| {
            let Some(token) = query_tokens.fields().get(key) else {
                return false;
            };
            if !token.is_key() || !exact_required_scalar(token.multiplicity()) {
                return false;
            }
            let mut complete = complete_read
                .fields()
                .iter()
                .filter(|field| field.token() == key);
            let Some(field) = complete.next() else {
                return false;
            };
            if complete.next().is_some() || !exact_required_scalar(field.multiplicity()) {
                return false;
            }
            matches!(
                field.value(),
                ProjectedTypeRef::Model(value)
                    if value.form() == ProjectedModelForm::Complete
                        && value.id().kind() == TypeKind::Attribute
                        && value.id().label() == key.attribute().label()
            )
        });
        if (!reference_read.key_fields().is_empty() && reference_read.target_name().is_none())
            || !reference_keys_valid
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_REFERENCE_KEY,
                "reference keys require exact required-scalar complete/query key facets",
            ));
        }
        let field_multiplicities_match = create.fields().iter().all(|field| {
            query_tokens
                .fields()
                .get(field.token())
                .is_some_and(|token| token.multiplicity() == field.multiplicity())
        }) && complete_read.fields().iter().all(|field| {
            query_tokens
                .fields()
                .get(field.token())
                .is_some_and(|token| token.multiplicity() == field.multiplicity())
        });
        let role_multiplicities_match = create.roles().iter().all(|(id, role)| {
            query_tokens
                .roles()
                .get(id)
                .is_some_and(|token| token.multiplicity() == role.multiplicity())
        }) && complete_read.roles().iter().all(|(id, role)| {
            query_tokens
                .roles()
                .get(id)
                .is_some_and(|token| token.multiplicity() == role.multiplicity())
        });
        if !field_multiplicities_match || !role_multiplicities_match {
            return Err(Diagnostic::new(
                ErrorCode::PROJECTED_MULTIPLICITY_MISMATCH,
                "create, complete-read, and query-token facets require exact multiplicity equality",
            ));
        }
        if query_tokens.type_id() != &id
            || match (declaration.parent(), declaration.direct_sub()) {
                (None, None) => false,
                (Some(parent), Some(sub)) => {
                    sub.id().subtype() != &id || sub.id().supertype() != parent
                }
                (None, Some(_)) | (Some(_), None) => true,
            }
            || query_tokens
                .fields()
                .values()
                .any(|field| field.id().owner() != &id)
            || query_tokens
                .roles()
                .values()
                .any(|role| role.owner() != &id)
            || create
                .fields()
                .iter()
                .any(|field| !query_tokens.fields().contains_key(field.token()))
            || complete_read
                .fields()
                .iter()
                .any(|field| !query_tokens.fields().contains_key(field.token()))
            || create
                .roles()
                .iter()
                .any(|(id, role)| id != role.role() || !query_tokens.roles().contains_key(id))
            || complete_read
                .roles()
                .iter()
                .any(|(id, role)| id != role.role() || !query_tokens.roles().contains_key(id))
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_MODEL_PROJECTION_REFERENCE,
                "model facets contain a mismatched owner or token reference",
            ));
        }
        Ok(Self {
            id,
            target_name,
            declaration,
            create,
            complete_read,
            reference_read,
            query_tokens,
        })
    }
    /// Return the schema model identity.
    #[must_use]
    pub const fn id(&self) -> &TypeId {
        &self.id
    }
    /// Return the emitted nominal name.
    #[must_use]
    pub const fn target_name(&self) -> &TargetIdentifier {
        &self.target_name
    }
    /// Return the nominal declaration facet.
    #[must_use]
    pub const fn declaration(&self) -> &DeclarationProjection {
        &self.declaration
    }
    /// Return the create facet.
    #[must_use]
    pub const fn create(&self) -> &CreateProjection {
        &self.create
    }
    /// Return the complete-read facet.
    #[must_use]
    pub const fn complete_read(&self) -> &CompleteReadProjection {
        &self.complete_read
    }
    /// Return the reference-read facet.
    #[must_use]
    pub const fn reference_read(&self) -> &ReferenceReadProjection {
        &self.reference_read
    }
    /// Return schema-only query tokens.
    #[must_use]
    pub const fn query_tokens(&self) -> &QueryTokenProjection {
        &self.query_tokens
    }
}

/// One ordered struct field and its emitted identifier.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StructFieldProjection {
    name: Label,
    target_name: TargetIdentifier,
    value_type: ValueTypeTag,
    optional: bool,
}

impl StructFieldProjection {
    /// Construct one struct value field.
    #[must_use]
    pub const fn new(
        name: Label,
        target_name: TargetIdentifier,
        value_type: ValueTypeTag,
        optional: bool,
    ) -> Self {
        Self {
            name,
            target_name,
            value_type,
            optional,
        }
    }
    /// Return the schema field name.
    #[must_use]
    pub const fn name(&self) -> &Label {
        &self.name
    }
    /// Return the emitted field name.
    #[must_use]
    pub const fn target_name(&self) -> &TargetIdentifier {
        &self.target_name
    }
    /// Return the scalar value domain.
    #[must_use]
    pub const fn value_type(&self) -> ValueTypeTag {
        self.value_type
    }
    /// Report optionality.
    #[must_use]
    pub const fn optional(&self) -> bool {
        self.optional
    }
}

/// One projected schema struct value type.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StructProjection {
    id: StructId,
    target_name: TargetIdentifier,
    fields: Vec<StructFieldProjection>,
}

impl StructProjection {
    /// Construct one ordered struct projection.
    pub fn new(
        id: StructId,
        target_name: TargetIdentifier,
        fields: Vec<StructFieldProjection>,
    ) -> Result<Self, Diagnostic> {
        ensure_collection_limit(fields.len(), ErrorCode::TOO_MANY_PROJECTED_STRUCT_FIELDS)?;
        Ok(Self {
            id,
            target_name,
            fields,
        })
    }
    /// Return the struct identity.
    #[must_use]
    pub const fn id(&self) -> &StructId {
        &self.id
    }
    /// Return the emitted value-type name.
    #[must_use]
    pub const fn target_name(&self) -> &TargetIdentifier {
        &self.target_name
    }
    /// Return fields in semantic declaration order.
    #[must_use]
    pub fn fields(&self) -> &[StructFieldProjection] {
        &self.fields
    }
}

/// One ordered projected function parameter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FunctionParameterProjection {
    name: Label,
    target_name: TargetIdentifier,
    type_ref: ProjectedTypeRef,
}

impl FunctionParameterProjection {
    /// Construct one typed function parameter.
    #[must_use]
    pub const fn new(
        name: Label,
        target_name: TargetIdentifier,
        type_ref: ProjectedTypeRef,
    ) -> Self {
        Self {
            name,
            target_name,
            type_ref,
        }
    }
    /// Return the schema parameter name.
    #[must_use]
    pub const fn name(&self) -> &Label {
        &self.name
    }
    /// Return the emitted parameter name.
    #[must_use]
    pub const fn target_name(&self) -> &TargetIdentifier {
        &self.target_name
    }
    /// Return the exact resolved parameter type.
    #[must_use]
    pub const fn type_ref(&self) -> &ProjectedTypeRef {
        &self.type_ref
    }
}

/// One projected function return element.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FunctionReturnElementProjection {
    type_ref: ProjectedTypeRef,
    optional: bool,
}

impl FunctionReturnElementProjection {
    /// Construct one return element.
    #[must_use]
    pub const fn new(type_ref: ProjectedTypeRef, optional: bool) -> Self {
        Self { type_ref, optional }
    }
    /// Return the exact resolved result type.
    #[must_use]
    pub const fn type_ref(&self) -> &ProjectedTypeRef {
        &self.type_ref
    }
    /// Report optionality.
    #[must_use]
    pub const fn optional(&self) -> bool {
        self.optional
    }
}

/// Projected scalar, tuple, or stream function return shape.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "elements", rename_all = "snake_case")]
pub enum FunctionReturnProjection {
    /// One scalar result element.
    Scalar(FunctionReturnElementProjection),
    /// Two or more ordered tuple elements.
    Tuple(Vec<FunctionReturnElementProjection>),
    /// One or more ordered stream-row elements.
    Stream(Vec<FunctionReturnElementProjection>),
}

/// A schema-only typed function token/reference.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FunctionProjection {
    id: FunctionId,
    target_name: TargetIdentifier,
    parameters: Vec<FunctionParameterProjection>,
    returns: FunctionReturnProjection,
    #[serde(serialize_with = "serialize_map_values")]
    annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
}

impl FunctionProjection {
    /// Construct a function token without translating its body.
    pub fn new(
        id: FunctionId,
        target_name: TargetIdentifier,
        parameters: Vec<FunctionParameterProjection>,
        returns: FunctionReturnProjection,
    ) -> Result<Self, Diagnostic> {
        ensure_collection_limit(
            parameters.len(),
            ErrorCode::TOO_MANY_PROJECTED_FUNCTION_PARAMETERS,
        )?;
        Ok(Self {
            id,
            target_name,
            parameters,
            returns,
            annotations: BTreeMap::new(),
        })
    }
    /// Attach effective function documentation and metadata.
    pub fn with_annotations(
        mut self,
        annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    ) -> Result<Self, Diagnostic> {
        if annotations.iter().any(|(key, value)| {
            key != value.id() || key.subject() != &AnnotationSubjectId::Function(self.id.clone())
        }) {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTED_FUNCTION_ANNOTATION,
                "function annotations require the projected function subject",
            ));
        }
        ensure_collection_limit(annotations.len(), ErrorCode::TOO_MANY_PROJECTED_ANNOTATIONS)?;
        self.annotations = annotations;
        Ok(self)
    }
    /// Return the function identity.
    #[must_use]
    pub const fn id(&self) -> &FunctionId {
        &self.id
    }
    /// Return the emitted function-token name.
    #[must_use]
    pub const fn target_name(&self) -> &TargetIdentifier {
        &self.target_name
    }
    /// Return parameters in signature order.
    #[must_use]
    pub fn parameters(&self) -> &[FunctionParameterProjection] {
        &self.parameters
    }
    /// Return the native return shape.
    #[must_use]
    pub const fn returns(&self) -> &FunctionReturnProjection {
        &self.returns
    }
    /// Return function documentation and metadata.
    #[must_use]
    pub const fn annotations(&self) -> &BTreeMap<AnnotationFactId, ProjectedAnnotation> {
        &self.annotations
    }
}

/// Effective per-player metadata keyed independently from shared role tokens.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PlayingProjection {
    id: PlaysFactId,
    role: RoleId,
    target_name: Option<TargetIdentifier>,
    multiplicity: ProjectedMultiplicity,
    #[serde(serialize_with = "serialize_map_values")]
    annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
}

impl PlayingProjection {
    /// Construct metadata for one exact effective playing edge.
    pub fn new(
        id: PlaysFactId,
        role: RoleId,
        multiplicity: ProjectedMultiplicity,
        annotations: BTreeMap<AnnotationFactId, ProjectedAnnotation>,
    ) -> Result<Self, Diagnostic> {
        if !multiplicity.collection_mode().is_unordered() {
            return Err(Diagnostic::new(
                ErrorCode::ORDERED_PLAYING_PROJECTION,
                "playing multiplicity must remain unordered",
            ));
        }
        if id.role() != &role
            || annotations.iter().any(|(key, value)| {
                key != value.id() || key.subject() != &AnnotationSubjectId::Plays(id.clone())
            })
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PLAYING_PROJECTION_REFERENCE,
                "playing metadata has a mismatched role or annotation subject",
            ));
        }
        ensure_collection_limit(annotations.len(), ErrorCode::TOO_MANY_PROJECTED_ANNOTATIONS)?;
        Ok(Self {
            id,
            role,
            target_name: None,
            multiplicity,
            annotations,
        })
    }
    /// Attach the owner-branded emitted plays-token name.
    #[must_use]
    pub fn with_target_name(mut self, target_name: TargetIdentifier) -> Self {
        self.target_name = Some(target_name);
        self
    }
    /// Return the exact playing identity.
    #[must_use]
    pub const fn id(&self) -> &PlaysFactId {
        &self.id
    }
    /// Return the shared canonical role identity.
    #[must_use]
    pub const fn role(&self) -> &RoleId {
        &self.role
    }
    /// Return the emitted owner-branded plays-token name when projected.
    #[must_use]
    pub const fn target_name(&self) -> Option<&TargetIdentifier> {
        self.target_name.as_ref()
    }
    /// Return the player-edge cardinality metadata.
    #[must_use]
    pub const fn multiplicity(&self) -> ProjectedMultiplicity {
        self.multiplicity
    }
    /// Return effective per-edge annotations.
    #[must_use]
    pub const fn annotations(&self) -> &BTreeMap<AnnotationFactId, ProjectedAnnotation> {
        &self.annotations
    }
}

/// Deterministic shells-first and SCC-link emission schedule.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct EmissionPlan {
    model_shells: Vec<TypeId>,
    model_link_components: Vec<BTreeSet<TypeId>>,
    structs: Vec<StructId>,
    functions: Vec<FunctionId>,
}

impl EmissionPlan {
    /// Construct a deterministic two-phase emission schedule.
    pub fn new(
        model_shells: Vec<TypeId>,
        model_link_components: Vec<BTreeSet<TypeId>>,
        structs: Vec<StructId>,
        functions: Vec<FunctionId>,
    ) -> Result<Self, Diagnostic> {
        for length in [
            model_shells.len(),
            model_link_components.len(),
            structs.len(),
            functions.len(),
        ] {
            ensure_collection_limit(length, ErrorCode::PROJECTION_EMISSION_LIMIT_EXCEEDED)?;
        }
        Ok(Self {
            model_shells,
            model_link_components,
            structs,
            functions,
        })
    }
    /// Return parent-first nominal model shell order.
    #[must_use]
    pub fn model_shells(&self) -> &[TypeId] {
        &self.model_shells
    }
    /// Return dependency-first SCC link components.
    #[must_use]
    pub fn model_link_components(&self) -> &[BTreeSet<TypeId>] {
        &self.model_link_components
    }
    /// Return stable struct emission order.
    #[must_use]
    pub fn structs(&self) -> &[StructId] {
        &self.structs
    }
    /// Return stable function-token emission order.
    #[must_use]
    pub fn functions(&self) -> &[FunctionId] {
        &self.functions
    }
}

/// A validated target-specific runtime projection derived from resolved semantics.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RuntimeProjection {
    target: BindingTarget,
    config: ProjectionConfig,
    semantic_fingerprint: SemanticSchemaFingerprint,
    projection_fingerprint: BindingProjectionFingerprint,
    generator_handlers: Vec<ProjectionHandler>,
    code_resources: Vec<CodeResourceDigest>,
    #[serde(serialize_with = "serialize_map_values")]
    models: BTreeMap<TypeId, ModelProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    structs: BTreeMap<StructId, StructProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    functions: BTreeMap<FunctionId, FunctionProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    playing_facts: BTreeMap<PlaysFactId, PlayingProjection>,
    emission: EmissionPlan,
}

#[derive(Serialize)]
struct RuntimeProjectionContentView<'a> {
    #[serde(serialize_with = "serialize_map_values")]
    models: &'a BTreeMap<TypeId, ModelProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    structs: &'a BTreeMap<StructId, StructProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    functions: &'a BTreeMap<FunctionId, FunctionProjection>,
    #[serde(serialize_with = "serialize_map_values")]
    playing_facts: &'a BTreeMap<PlaysFactId, PlayingProjection>,
    emission: &'a EmissionPlan,
}

impl RuntimeProjection {
    /// Validate a complete projection graph and compute its content-bound fingerprint.
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        target: BindingTarget,
        config: ProjectionConfig,
        semantic_fingerprint: SemanticSchemaFingerprint,
        handlers: &[ProjectionHandler],
        resources: &[CodeResourceDigest],
        models: BTreeMap<TypeId, ModelProjection>,
        structs: BTreeMap<StructId, StructProjection>,
        functions: BTreeMap<FunctionId, FunctionProjection>,
        playing_facts: BTreeMap<PlaysFactId, PlayingProjection>,
        emission: EmissionPlan,
    ) -> Result<Self, Diagnostic> {
        if config.target() != target
            || models.iter().any(|(key, value)| key != value.id())
            || structs.iter().any(|(key, value)| key != value.id())
            || functions.iter().any(|(key, value)| key != value.id())
            || playing_facts.iter().any(|(key, value)| key != value.id())
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_RUNTIME_PROJECTION_MAP,
                "runtime projection map keys or target configuration are inconsistent",
            ));
        }
        for length in [
            models.len(),
            structs.len(),
            functions.len(),
            playing_facts.len(),
        ] {
            ensure_collection_limit(length, ErrorCode::RUNTIME_PROJECTION_LIMIT_EXCEEDED)?;
        }
        if target == BindingTarget::C {
            validate_c_create_limits(&models)?;
        }
        if matches!(target, BindingTarget::Rust | BindingTarget::C) {
            let native_names_complete = models.values().all(|model| {
                model.create().enabled() == model.create().target_name().is_some()
                    && model.query_tokens().target_name().is_some()
                    && model
                        .query_tokens()
                        .roles()
                        .values()
                        .all(|role| role.player_union_target_name().is_some())
                    && matches!(model.id().kind(), TypeKind::Entity | TypeKind::Relation)
                        == model.reference_read().target_name().is_some()
            }) && playing_facts
                .values()
                .all(|playing| playing.target_name().is_some());
            if !native_names_complete {
                let (code, message) = match target {
                    BindingTarget::Rust => (
                        crate::error_code::ErrorCode::MISSING_RUST_PROJECTION_IDENTIFIER,
                        "Rust projection omits a required create, reference, query-token, player-union, or plays identifier",
                    ),
                    BindingTarget::C => (
                        crate::error_code::ErrorCode::MISSING_C_PROJECTION_IDENTIFIER,
                        "C projection omits a required create, reference, query-token, player-union, or plays identifier",
                    ),
                    BindingTarget::Python | BindingTarget::TypeScript => unreachable!(),
                };
                return Err(Diagnostic::new(code, message));
            }
        }
        let model_ids = models.keys().cloned().collect::<BTreeSet<_>>();
        if emission
            .model_shells()
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            != model_ids
            || emission.model_shells().len() != model_ids.len()
            || emission
                .model_link_components()
                .iter()
                .flat_map(BTreeSet::iter)
                .cloned()
                .collect::<BTreeSet<_>>()
                != model_ids
            || emission
                .model_link_components()
                .iter()
                .map(BTreeSet::len)
                .sum::<usize>()
                != model_ids.len()
            || emission.structs() != structs.keys().cloned().collect::<Vec<_>>()
            || emission.functions() != functions.keys().cloned().collect::<Vec<_>>()
        {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTION_EMISSION_PLAN,
                "emission plan does not cover each projected value exactly once",
            ));
        }
        let all_model_refs_valid = models.values().all(|model| {
            model.query_tokens().roles().values().all(|role| {
                role.accepted_players()
                    .iter()
                    .all(|id| models.contains_key(id))
            }) && model.create().roles().values().all(|role| {
                role.players()
                    .iter()
                    .all(|value| models.contains_key(value.id()))
            }) && model.complete_read().roles().values().all(|role| {
                role.players()
                    .iter()
                    .all(|value| models.contains_key(value.id()))
            })
        });
        if !all_model_refs_valid {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTION_REFERENCE,
                "projection references a model that is not present",
            ));
        }
        let declaring_owners_valid = models.values().all(|model| {
            model.query_tokens().fields().values().all(|token| {
                let declaring_owner = token.declaring_id().owner();
                let mut curr = Some(model.id());
                let mut found = false;
                let mut visited = BTreeSet::new();
                while let Some(curr_id) = curr {
                    if !visited.insert(curr_id) {
                        return false;
                    }
                    if curr_id == declaring_owner {
                        found = true;
                        break;
                    }
                    curr = models.get(curr_id).and_then(|m| m.declaration().parent());
                }
                found
            })
        });
        if !declaring_owners_valid {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTION_REFERENCE,
                "field token declaring owner is not the effective owner or a valid ancestor",
            ));
        }
        let model_use_is_valid = |value: &ProjectedModelUse| {
            models.get(value.id()).is_some_and(|model| {
                value.form() != ProjectedModelForm::Reference
                    || model.reference_read().target_name().is_some()
            })
        };
        let read_model_use_is_valid = |value: &ProjectedModelUse| {
            model_use_is_valid(value)
                && (value.form() != ProjectedModelForm::Complete
                    || value.id().kind() != TypeKind::Relation)
        };
        let type_ref_is_valid = |value: &ProjectedTypeRef| match value {
            ProjectedTypeRef::Scalar(_) => true,
            ProjectedTypeRef::Model(value) => model_use_is_valid(value),
            ProjectedTypeRef::Struct(id) => structs.contains_key(id),
        };
        let role_exists = |role: &RoleId| {
            models.values().any(|model| {
                model.id().kind() == TypeKind::Relation
                    && model.id().label() == role.declaring_relation()
                    && model.query_tokens().roles().contains_key(role)
            })
        };
        let shell_positions = emission
            .model_shells()
            .iter()
            .enumerate()
            .map(|(index, id)| (id.clone(), index))
            .collect::<BTreeMap<_, _>>();
        let closed_models = models.values().all(|model| {
            let declaration = model.declaration();
            let parent_is_valid = declaration.parent().is_none_or(|parent| {
                models.contains_key(parent) && shell_positions[parent] < shell_positions[model.id()]
            });
            let direct_sub_is_valid = match (declaration.parent(), declaration.direct_sub()) {
                (None, None) => true,
                (Some(parent), Some(sub)) => {
                    sub.id().subtype() == model.id() && sub.id().supertype() == parent
                }
                (None, Some(_)) | (Some(_), None) => false,
            };
            let direct_fields_are_valid = declaration
                .direct_fields()
                .iter()
                .all(|id| model.query_tokens().fields().contains_key(id));
            let direct_roles_are_valid = declaration.direct_roles().iter().all(|(id, role)| {
                id == role.role()
                    && model.query_tokens().roles().contains_key(id)
                    && role.specializes().is_none_or(&role_exists)
            });
            let direct_plays_are_valid = declaration
                .direct_plays()
                .iter()
                .all(|id| id.player() == model.id() && playing_facts.contains_key(id));
            let fields_are_valid = model.query_tokens().fields().values().all(|field| {
                models.keys().any(|id| {
                    id.kind() == TypeKind::Attribute && id.label() == field.id().attribute().label()
                })
            }) && model
                .create()
                .fields()
                .iter()
                .all(|field| type_ref_is_valid(field.value()))
                && model
                    .complete_read()
                    .fields()
                    .iter()
                    .all(|field| type_ref_is_valid(field.value()));
            let roles_are_valid = model
                .query_tokens()
                .roles()
                .values()
                .all(|role| role.specializes().is_none_or(&role_exists))
                && model
                    .create()
                    .roles()
                    .values()
                    .all(|role| role.players().iter().all(&model_use_is_valid))
                && model
                    .complete_read()
                    .roles()
                    .values()
                    .all(|role| role.players().iter().all(&read_model_use_is_valid));
            let role_upcasts_are_valid =
                model
                    .complete_read()
                    .role_upcasts()
                    .iter()
                    .all(|(active, ancestors)| {
                        model.complete_read().roles().contains_key(active)
                            && ancestors.iter().all(&role_exists)
                    });
            let references_are_valid = model.reference_read().key_fields().iter().all(|id| {
                model
                    .query_tokens()
                    .fields()
                    .get(id)
                    .is_some_and(FieldTokenProjection::is_key)
            });
            let value_subject = model.id().kind() != TypeKind::Attribute
                || model.declaration().value_annotations().keys().all(|id| {
                    id.subject()
                        == &AnnotationSubjectId::Value(ValueFactId::new(
                            AttributeId::new(model.id().label().as_str())
                                .expect("projected attribute label is valid"),
                        ))
                });
            parent_is_valid
                && direct_sub_is_valid
                && direct_fields_are_valid
                && direct_roles_are_valid
                && direct_plays_are_valid
                && fields_are_valid
                && roles_are_valid
                && role_upcasts_are_valid
                && references_are_valid
                && value_subject
        });
        let closed_playing = playing_facts.values().all(|playing| {
            models.contains_key(playing.id().player())
                && role_exists(playing.role())
                && (!matches!(
                    target,
                    BindingTarget::TypeScript | BindingTarget::Rust | BindingTarget::C
                ) || playing.target_name().is_some())
        });
        let closed_functions = functions.values().all(|function| {
            function
                .parameters()
                .iter()
                .all(|parameter| type_ref_is_valid(parameter.type_ref()))
                && match function.returns() {
                    FunctionReturnProjection::Scalar(element) => {
                        type_ref_is_valid(element.type_ref())
                    }
                    FunctionReturnProjection::Tuple(elements)
                    | FunctionReturnProjection::Stream(elements) => elements
                        .iter()
                        .all(|element| type_ref_is_valid(element.type_ref())),
                }
        });
        if !closed_models || !closed_playing || !closed_functions {
            return Err(Diagnostic::new(
                ErrorCode::INVALID_PROJECTION_REFERENCE,
                "projection graph contains an unavailable type, field, role, specialization, reference, or function dependency",
            ));
        }
        let content = to_canonical_json(&RuntimeProjectionContentView {
            models: &models,
            structs: &structs,
            functions: &functions,
            playing_facts: &playing_facts,
            emission: &emission,
        })?;
        let projection_fingerprint = BindingProjectionFingerprint::compute_with_projection(
            target,
            &semantic_fingerprint,
            &config,
            handlers,
            resources,
            &content,
        )?;
        let mut generator_handlers = handlers.to_vec();
        generator_handlers.sort_by(|left, right| left.id().cmp(right.id()));
        let mut code_resources = resources.to_vec();
        code_resources.sort_by(|left, right| left.id().cmp(right.id()));
        Ok(Self {
            target,
            config,
            semantic_fingerprint,
            projection_fingerprint,
            generator_handlers,
            code_resources,
            models,
            structs,
            functions,
            playing_facts,
            emission,
        })
    }
    /// Return the binding target.
    #[must_use]
    pub const fn target(&self) -> BindingTarget {
        self.target
    }
    /// Return the exact projection configuration.
    #[must_use]
    pub const fn config(&self) -> &ProjectionConfig {
        &self.config
    }
    /// Return the source semantic schema fingerprint.
    #[must_use]
    pub const fn semantic_fingerprint(&self) -> &SemanticSchemaFingerprint {
        &self.semantic_fingerprint
    }
    /// Return the content-bound target projection fingerprint.
    #[must_use]
    pub const fn projection_fingerprint(&self) -> &BindingProjectionFingerprint {
        &self.projection_fingerprint
    }
    /// Resolve one generated-only token ordinal through canonical projection order.
    ///
    /// Ordinals are zero-based within their kind. Models and functions follow
    /// their canonical identity-map order. Fields and roles follow model order
    /// and then the canonical order of that model's token map. This method is the sole
    /// semantic owner of the ordinal algorithm used by native generated SDKs.
    #[must_use]
    pub fn projected_token_identity(
        &self,
        kind: ProjectedTokenKind,
        ordinal: u32,
    ) -> Option<ProjectedTokenIdentity> {
        let index = usize::try_from(ordinal).ok()?;
        match kind {
            ProjectedTokenKind::Model => self
                .models
                .keys()
                .nth(index)
                .cloned()
                .map(ProjectedTokenIdentity::Model),
            ProjectedTokenKind::Field => self
                .models
                .iter()
                .flat_map(|(owner, model)| {
                    model.query_tokens().fields().keys().map(move |field| {
                        ProjectedTokenIdentity::Field {
                            owner: owner.clone(),
                            field: field.clone(),
                        }
                    })
                })
                .nth(index),
            ProjectedTokenKind::Role => self
                .models
                .iter()
                .flat_map(|(owner, model)| {
                    model.query_tokens().roles().keys().map(move |role| {
                        ProjectedTokenIdentity::Role {
                            owner: owner.clone(),
                            role: role.clone(),
                        }
                    })
                })
                .nth(index),
            ProjectedTokenKind::Function => self
                .functions
                .keys()
                .nth(index)
                .cloned()
                .map(ProjectedTokenIdentity::Function),
            ProjectedTokenKind::Struct => self
                .structs
                .keys()
                .nth(index)
                .cloned()
                .map(ProjectedTokenIdentity::Struct),
            ProjectedTokenKind::Attribute => self
                .models
                .keys()
                .filter(|model| model.kind() == TypeKind::Attribute)
                .nth(index)
                .and_then(|model| AttributeId::new(model.label().as_str()).ok())
                .map(ProjectedTokenIdentity::Attribute),
        }
    }

    /// Resolve one semantic identity to its generated-only zero-based ordinal.
    ///
    /// Returns `None` when the identity does not belong to this exact
    /// projection or its owner branding is inconsistent.
    #[must_use]
    pub fn projected_token_ordinal(&self, identity: &ProjectedTokenIdentity) -> Option<u32> {
        let index = match identity {
            ProjectedTokenIdentity::Model(expected) => self
                .models
                .keys()
                .position(|candidate| candidate == expected),
            ProjectedTokenIdentity::Field {
                owner: expected_owner,
                field: expected_field,
            } => self
                .models
                .iter()
                .flat_map(|(owner, model)| {
                    model
                        .query_tokens()
                        .fields()
                        .keys()
                        .map(move |field| (owner, field))
                })
                .position(|(owner, field)| owner == expected_owner && field == expected_field),
            ProjectedTokenIdentity::Role {
                owner: expected_owner,
                role: expected_role,
            } => self
                .models
                .iter()
                .flat_map(|(owner, model)| {
                    model
                        .query_tokens()
                        .roles()
                        .keys()
                        .map(move |role| (owner, role))
                })
                .position(|(owner, role)| owner == expected_owner && role == expected_role),
            ProjectedTokenIdentity::Function(expected) => self
                .functions
                .keys()
                .position(|candidate| candidate == expected),
            ProjectedTokenIdentity::Struct(expected) => self
                .structs
                .keys()
                .position(|candidate| candidate == expected),
            ProjectedTokenIdentity::Attribute(expected) => self
                .models
                .keys()
                .filter(|model| model.kind() == TypeKind::Attribute)
                .position(|candidate| candidate.label() == expected.label()),
        }?;
        u32::try_from(index).ok()
    }
    /// Return the ordered handler evidence committed by the projection fingerprint.
    #[must_use]
    pub fn generator_handlers(&self) -> &[ProjectionHandler] {
        &self.generator_handlers
    }
    /// Return the ordered code-resource evidence committed by the projection fingerprint.
    #[must_use]
    pub fn code_resources(&self) -> &[CodeResourceDigest] {
        &self.code_resources
    }
    /// Return projected models in canonical identity order.
    #[must_use]
    pub const fn models(&self) -> &BTreeMap<TypeId, ModelProjection> {
        &self.models
    }
    /// Single key available for a step lookup. A zoned equality compares
    /// instants, so matching the instant may select several stored keys.
    #[must_use]
    pub fn step_key(&self, player: &TypeId) -> Option<&OwnsFactId> {
        let [field] = self.models.get(player)?.reference_read().key_fields() else {
            return None;
        };
        let attribute =
            TypeId::new(TypeKind::Attribute, field.attribute().label().as_str()).ok()?;
        let tag = self.models.get(&attribute)?.declaration().value_type()?;
        (tag != ValueTypeTag::DateTimeTz).then_some(field)
    }

    /// Return projected structs in canonical identity order.
    #[must_use]
    pub const fn structs(&self) -> &BTreeMap<StructId, StructProjection> {
        &self.structs
    }
    /// Return projected schema functions in canonical identity order.
    #[must_use]
    pub const fn functions(&self) -> &BTreeMap<FunctionId, FunctionProjection> {
        &self.functions
    }
    /// Return effective per-player metadata keyed by exact playing identity.
    #[must_use]
    pub const fn playing_facts(&self) -> &BTreeMap<PlaysFactId, PlayingProjection> {
        &self.playing_facts
    }
    /// Return the shells-first generation schedule.
    #[must_use]
    pub const fn emission(&self) -> &EmissionPlan {
        &self.emission
    }
}

impl CodeResourceDigest {
    /// Adopt decoded resource evidence only after checking its exact fingerprint domain.
    pub(crate) fn from_wire(
        id: impl Into<String>,
        content_fingerprint: Fingerprint,
    ) -> Result<Self, Diagnostic> {
        if content_fingerprint.domain().as_str() != CODE_RESOURCE_DOMAIN
            || content_fingerprint.canonicalization().as_str() != RAW_BYTES_CANONICALIZATION
            || content_fingerprint.semantic_profile().is_some()
        {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::INVALID_CODE_RESOURCE_FINGERPRINT,
                "code resource fingerprint wire metadata is inconsistent",
            ));
        }
        Ok(Self {
            id: CodeResourceId::new(id)?,
            content_fingerprint,
        })
    }
}
/// One generated-manager filter lookup (`field__lookup=value`).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ManagerLookup {
    /// Equality; also spelled `exact`.
    Eq,
    /// Inequality.
    Ne,
    /// Strictly greater than.
    Gt,
    /// Greater than or equal.
    Gte,
    /// Strictly less than.
    Lt,
    /// Less than or equal.
    Lte,
    /// String containment.
    Contains,
    /// String prefix.
    StartsWith,
    /// String suffix.
    EndsWith,
    /// Regular-expression match; also spelled `like`.
    Regex,
    /// Equality with any listed value.
    In,
    /// Presence (`false`) or absence (`true`) of the field.
    IsNull,
}

crate::enum_spellings!(ManagerLookup, "manager_lookup", canonical {
    "eq" => Eq,
    "ne" => Ne,
    "gt" => Gt,
    "gte" => Gte,
    "lt" => Lt,
    "lte" => Lte,
    "contains" => Contains,
    "startswith" => StartsWith,
    "endswith" => EndsWith,
    "regex" => Regex,
    "in" => In,
    "isnull" => IsNull,
}, aliases {
    "exact" => Eq,
    "like" => Regex,
});

impl ManagerLookup {
    /// Whether this lookup applies only to string fields.
    #[must_use]
    pub const fn requires_text(self) -> bool {
        matches!(
            self,
            Self::Contains | Self::StartsWith | Self::EndsWith | Self::Regex
        )
    }
}

/// One generated owner lookup (`Model.has(attribute, value, lookup=...)`).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum OwnerLookup {
    /// Equality; also spelled `exact`.
    Eq,
    /// Inequality.
    Ne,
    /// Strictly greater than.
    Gt,
    /// Greater than or equal.
    Gte,
    /// Strictly less than.
    Lt,
    /// Less than or equal.
    Lte,
    /// String containment.
    Contains,
    /// String prefix.
    StartsWith,
    /// String suffix.
    EndsWith,
    /// Regular-expression match.
    Regex,
    /// Equality with any listed value.
    In,
    /// The owner has the attribute; takes no value.
    Present,
}

crate::enum_spellings!(OwnerLookup, "owner_lookup", canonical {
    "eq" => Eq,
    "ne" => Ne,
    "gt" => Gt,
    "gte" => Gte,
    "lt" => Lt,
    "lte" => Lte,
    "contains" => Contains,
    "startswith" => StartsWith,
    "endswith" => EndsWith,
    "regex" => Regex,
    "in" => In,
    "present" => Present,
}, aliases {
    "exact" => Eq,
});

/// One compatibility lookup resolved against generated field names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GeneratedManagerLookup<'a> {
    field_name: &'a str,
    lookup: &'a str,
}

impl<'a> GeneratedManagerLookup<'a> {
    /// Return the exact generated field selected by the compatibility spelling.
    #[must_use]
    pub const fn field_name(self) -> &'a str {
        self.field_name
    }

    /// Return the lookup spelling as written (`eq` when none was written).
    #[must_use]
    pub const fn lookup(self) -> &'a str {
        self.lookup
    }

    /// Parse the lookup spelling with the one [`ManagerLookup`] parser.
    pub fn operator(self) -> Result<ManagerLookup, crate::enum_spelling::UnknownEnumValue> {
        self.lookup.parse()
    }
}

/// Resolve a generated-manager compatibility spelling without losing literal
/// field names that contain `__`.
///
/// A recognized trailing lookup wins only when its prefix is itself a field.
/// Otherwise an exact full-field match wins and defaults to equality.
#[must_use]
pub fn resolve_generated_manager_lookup<'a>(
    key: &'a str,
    has_field: impl Fn(&str) -> bool,
) -> GeneratedManagerLookup<'a> {
    let parsed = key.rsplit_once("__");
    match parsed {
        Some((field_name, lookup))
            if lookup.parse::<ManagerLookup>().is_ok() && has_field(field_name) =>
        {
            GeneratedManagerLookup { field_name, lookup }
        }
        _ if has_field(key) => GeneratedManagerLookup {
            field_name: key,
            lookup: "eq",
        },
        Some((field_name, lookup)) => GeneratedManagerLookup { field_name, lookup },
        None => GeneratedManagerLookup {
            field_name: key,
            lookup: "eq",
        },
    }
}
