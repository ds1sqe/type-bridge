use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::codec::to_canonical_json;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::projection::{
    FunctionReturnElementProjection, FunctionReturnProjection, ModelProjection, ProjectedContainer,
    ProjectedModelForm, ProjectedModelUse, ProjectedMultiplicity, ProjectedTypeRef,
    RuntimeProjection,
};
use type_bridge_contract::value::ValueTypeTag;

use crate::{
    EmbeddedAuthority, GeneratedPackage, MIGRATION_HISTORY_BUNDLE_RESOURCE,
    documentation_annotation, model_documentation,
};

#[path = "plan.rs"]
mod plan;

use type_bridge_contract::projection::PYTHON_MODEL_RESERVED_NAMES as MODEL_RESERVED_NAMES;
use type_bridge_contract::projection::{
    PYTHON_PUBLIC_QUERY_NAMES as PUBLIC_QUERY_NAMES,
    PYTHON_PUBLIC_RUNTIME_NAMES as PUBLIC_RUNTIME_NAMES,
    PYTHON_PUBLIC_SCHEMA_NAMES as PUBLIC_SCHEMA_NAMES,
};

macro_rules! canonical_text {
    ($value:expr) => {{ String::from_utf8(to_canonical_json($value)?).expect("canonical JSON output is UTF-8") }};
}

#[path = "models.rs"]
mod models;
pub(super) use models::member_escapes;

pub(super) fn render(
    projection: &RuntimeProjection,
    authority: &EmbeddedAuthority,
    runtime_source: &[u8],
    runtime_stub: &[u8],
    query_source: &[u8],
    query_stub: &[u8],
    py_typed: &[u8],
) -> Result<GeneratedPackage, Diagnostic> {
    validate_projection(projection)?;
    let mut files = vec![
        (
            "_authority.py".to_owned(),
            finish(String::from(
                "from importlib.resources import files as _files\nfrom typing import Final as _Final\n\nSCHEMA_AUTHORITY_BYTES: _Final[bytes] = _files(__package__).joinpath(\"typebridge\", \"authority.json\").read_bytes()\n",
            )),
        ),
        (
            "__init__.py".to_owned(),
            finish(render_init(projection, false)),
        ),
        (
            "__init__.pyi".to_owned(),
            finish(render_init(projection, true)),
        ),
        (
            "_models.py".to_owned(),
            finish(render_models(projection, false)?),
        ),
        (
            "_models.pyi".to_owned(),
            finish(render_models(projection, true)?),
        ),
        ("_runtime.py".to_owned(), runtime_source.to_vec()),
        ("_runtime.pyi".to_owned(), runtime_stub.to_vec()),
        ("_query.py".to_owned(), query_source.to_vec()),
        ("_query.pyi".to_owned(), query_stub.to_vec()),
        ("_schema.py".to_owned(), finish(render_schema(projection)?)),
        ("py.typed".to_owned(), py_typed.to_vec()),
        (MIGRATION_HISTORY_BUNDLE_RESOURCE.to_owned(), Vec::new()),
    ];
    // Both entries use the same installed models and schema authority. Keep
    // recorder names separate from schema names (a schema can define Plan).
    let legacy = b"from . import _adapters as _adapters
from .. import *
from .._runtime import (
    decode_archive as decode_archive,
    decode_archive_controlled as decode_archive_controlled,
    encode_archive as encode_archive,
    encode_archive_controlled as encode_archive_controlled,
)
";
    for extension in ["py", "pyi"] {
        files.push((format!("_legacy/__init__.{extension}"), legacy.to_vec()));
    }
    files.push((
        "_legacy/_adapters.py".into(),
        b"from type_bridge.plan import (
    Count as Count,
    Documents as Documents,
    Exists as Exists,
    ExecutionProgramExplanation as ExecutionProgramExplanation,
    Expr as Expr,
    Matched as Matched,
    Pending as Pending,
    Plan as Plan,
    PlanBuilder as PlanBuilder,
    PlanAnswer as PlanAnswer,
    PlanCondition as PlanCondition,
    PlanInput as PlanInput,
    Rows as Rows,
    StagedResultRef as StagedResultRef,
    Transaction as Transaction,
    Value as Value,
)
from type_bridge.session import Database as Database
from type_bridge_core import ProxyConnection as ProxyConnection, blocking as blocking
"
        .to_vec(),
    ));
    let mut bindings = String::new();
    for id in projection.emission().model_shells() {
        if matches!(id.kind(), TypeKind::Entity | TypeKind::Relation) {
            render_binding_stub(&mut bindings, projection, &projection.models()[id])?;
        }
    }
    if !bindings.is_empty() {
        let mut header = String::new();
        if bindings.contains("_BoundRole[Never]") {
            header.push_str("from typing import Never\n");
        }
        render_model_query_imports(&mut header, &bindings);
        header.push_str("from . import _models  # pyright: ignore[reportPrivateUsage]\n\n");
        header.push_str(&bindings);
        files.push(("_binding_types.pyi".into(), finish(header)));
    }
    files.extend(models::emit(projection, authority)?);
    GeneratedPackage::try_new(files)
}

fn finish(mut source: String) -> Vec<u8> {
    while source.ends_with('\n') {
        source.pop();
    }
    source.push('\n');
    source.into_bytes()
}

fn render_init(projection: &RuntimeProjection, stub: bool) -> String {
    let mut output = String::from(
        "from ._runtime import CrudEvent as CrudEvent\n\
         from ._runtime import CrudHook as CrudHook\n\
         from ._runtime import FieldToken as FieldToken\n\
         from ._runtime import FunctionRef as FunctionRef\n\
         from ._runtime import HookCancelled as HookCancelled\n\
         from ._runtime import ProjectedManagerComparison as ProjectedManagerComparison\n\
         from ._runtime import FilterExplain as FilterExplain\n\
         from ._runtime import ManagerExplain as ManagerExplain\n\
         from ._runtime import ProjectedModelFilter as ProjectedModelFilter\n\
         from ._runtime import ProjectedModelManager as ProjectedModelManager\n\
         from ._runtime import ProjectedModelNotFoundError as ProjectedModelNotFoundError\n\
         from ._runtime import RoleToken as RoleToken\n\
         from ._runtime import BatchWriteResult as BatchWriteResult\n\
         from ._runtime import WriteResult as WriteResult\n\
         from ._runtime import decode_archive as decode_archive\n\
         from ._runtime import decode_archive_controlled as decode_archive_controlled\n\
         from ._runtime import encode_archive as encode_archive\n\
         from ._runtime import encode_archive_controlled as encode_archive_controlled\n",
    );
    output.push_str(
        "from ._runtime import DirectConnectionPolicy as DirectConnectionPolicy\n\
             from ._runtime import DirectTlsMode as DirectTlsMode\n\
             from ._runtime import connect as connect\n",
    );
    let query_imports = "from ._query import Aggregate as Aggregate\n\
         from ._query import BoundField as BoundField\n\
         from ._query import BoundRole as BoundRole\n\
         from ._query import BoundVar as BoundVar\n\
         from ._query import Collected as Collected\n\
         from ._query import ExchangeConnection as ExchangeConnection\n\
         from ._query import FunctionCall as FunctionCall\n\
         from ._query import FunctionInput as FunctionInput\n\
         from ._query import GroupedQuery as GroupedQuery\n\
         from ._query import GroupedQueryExplain as GroupedQueryExplain\n\
         from ._query import NamedQuery as NamedQuery\n\
         from ._query import Page as Page\n\
         from ._query import Predicate as Predicate\n\
         from ._query import ProxyConnection as ProxyConnection\n\
         from ._query import Query as Query\n\
         from ._query import QueryExplain as QueryExplain\n\
         from ._query import QueryCancellation as QueryCancellation\n\
         from ._query import QueryConnection as QueryConnection\n\
         from ._query import QueryExecutionResourceLimits as QueryExecutionResourceLimits\n\
         from ._query import QueryLimits as QueryLimits\n\
         from ._query import QueryOrder as QueryOrder\n\
         from ._query import QuerySession as QuerySession\n\
         from ._query import query as query\n\
         from ._query import SubtypeBoundVar as SubtypeBoundVar\n\
         from ._query import connect_proxy as connect_proxy\n\
         from ._query import count as count\n\
         from ._query import max_ as max_\n\
         from ._query import mean as mean\n\
         from ._query import median as median\n\
         from ._query import min_ as min_\n\
         from ._query import std as std\n\
         from ._query import sum_ as sum_\n";
    if stub {
        output.push_str(query_imports);
    }
    if stub {
        output.push_str(
            "from collections.abc import Mapping\nfrom typing import Final\nfrom type_bridge_core import MigrationCatalog as MigrationCatalog\nfrom type_bridge_core import PlanAuthority as _PlanAuthority\n\n\
             MIGRATION_HISTORY_RESOURCE: Final[str]\n\
             SEMANTIC_SCHEMA_FINGERPRINT_JSON: Final[str]\n\
             PROJECTION_FINGERPRINT_JSON: Final[str]\n\
             RUNTIME_PROJECTION_JSON: Final[str]\n\
             PLAYING_FACTS: Final[Mapping[str, object]]\n\n\
             def open_migration_catalog() -> MigrationCatalog: ...\n\
             def schema_authority() -> _PlanAuthority:\n\
             \x20\x20\x20\x20\"\"\"This package's verified schema authority; build plans with `plan.build(schema_authority())`.\"\"\"\n",
        );
    } else {
        output.push_str(
            "from pathlib import Path as _Path\n\
             from type_bridge_core import MigrationCatalog as MigrationCatalog\n\
             from type_bridge_core import PlanAuthority as _PlanAuthority\n\
             from type_bridge_core import open_migration_catalog as _open_migration_catalog\n\
             from type_bridge_core import plan_authority_from_schema_authority as _plan_authority_from_schema_authority\n\
             from ._authority import SCHEMA_AUTHORITY_BYTES as _SCHEMA_AUTHORITY_BYTES\n\
             from ._schema import PLAYING_FACTS as PLAYING_FACTS\n\
             from ._schema import PROJECTION_FINGERPRINT_JSON as PROJECTION_FINGERPRINT_JSON\n\
             from ._schema import RUNTIME_PROJECTION_JSON as RUNTIME_PROJECTION_JSON\n\
             from ._schema import SEMANTIC_SCHEMA_FINGERPRINT_JSON as SEMANTIC_SCHEMA_FINGERPRINT_JSON\n\n\
             MIGRATION_HISTORY_RESOURCE = \"typebridge/migration-history.json\"\n\n\
             def open_migration_catalog() -> MigrationCatalog:\n\
             \x20\x20\x20\x20history = (_Path(__file__).parent / MIGRATION_HISTORY_RESOURCE).read_bytes()\n\
             \x20\x20\x20\x20return _open_migration_catalog(_SCHEMA_AUTHORITY_BYTES, history)\n\n\
             _schema_authority: list[_PlanAuthority] = []\n\n\
             def schema_authority() -> _PlanAuthority:\n\
             \x20\x20\x20\x20\"\"\"This package's verified schema authority; build plans with `plan.build(schema_authority())`.\"\"\"\n\
             \x20\x20\x20\x20if not _schema_authority:\n\
             \x20\x20\x20\x20\x20\x20\x20\x20_schema_authority.append(\n\
             \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20_plan_authority_from_schema_authority(\n\
             \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20_SCHEMA_AUTHORITY_BYTES, SEMANTIC_SCHEMA_FINGERPRINT_JSON.encode(\"utf-8\")\n\
             \x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20\x20)\n\
             \x20\x20\x20\x20\x20\x20\x20\x20)\n\
             \x20\x20\x20\x20return _schema_authority[0]\n",
        );
    }
    let mut exports = PUBLIC_RUNTIME_NAMES
        .iter()
        .chain(PUBLIC_QUERY_NAMES)
        .chain(PUBLIC_SCHEMA_NAMES)
        .map(|name| (*name).to_owned())
        .collect::<Vec<_>>();
    for id in projection.emission().model_shells() {
        let model = &projection.models()[id];
        import(&mut output, model.target_name().as_str());
        exports.push(model.target_name().as_str().to_owned());
        if matches!(model.id().kind(), TypeKind::Entity | TypeKind::Relation) {
            let name = format!("{}Handle", model.target_name().as_str());
            import(&mut output, &name);
            exports.push(name);
        }
        if let Some(reference) = model.reference_read().target_name() {
            import(&mut output, reference.as_str());
            exports.push(reference.as_str().to_owned());
        }
    }
    for id in projection.emission().structs() {
        let name = projection.structs()[id].target_name().as_str();
        import(&mut output, name);
        exports.push(name.to_owned());
    }
    for id in projection.emission().functions() {
        let name = projection.functions()[id].target_name().as_str();
        import(&mut output, name);
        exports.push(name.to_owned());
    }
    let mut generated_function_names = BTreeSet::new();
    for id in projection.emission().functions() {
        let function = &projection.functions()[id];
        let return_domain = match function.returns() {
            FunctionReturnProjection::Scalar(element) if !element.optional() => {
                match element.type_ref() {
                    ProjectedTypeRef::Scalar(domain) => Some(*domain),
                    _ => None,
                }
            }
            _ => None,
        };
        if return_domain.is_none()
            || !function.parameters().iter().all(|parameter| {
                matches!(
                    parameter.type_ref(),
                    ProjectedTypeRef::Model(_) | ProjectedTypeRef::Scalar(_)
                )
            })
        {
            continue;
        }
        generated_function_names.insert(format!(
            "{}Call",
            scalar_domain_name(return_domain.expect("checked scalar return"))
        ));
        for domain in
            function
                .parameters()
                .iter()
                .filter_map(|parameter| match parameter.type_ref() {
                    ProjectedTypeRef::Scalar(domain) => Some(*domain),
                    _ => None,
                })
        {
            generated_function_names.insert(format!("{}Input", scalar_domain_name(domain)));
            generated_function_names
                .insert(format!("{}_input", scalar_domain_function_name(domain)));
        }
    }
    for name in generated_function_names {
        import(&mut output, &name);
        exports.push(name);
    }
    if !stub {
        output.push_str(query_imports);
    }
    exports.sort();
    output.push_str("\n__all__: tuple[str, ...] = (\n");
    for name in exports {
        let _ = writeln!(output, "    \"{name}\",");
    }
    output.push_str(")\n");
    output
}

fn import(output: &mut String, name: &str) {
    let _ = writeln!(output, "from ._models import {name} as {name}");
}

fn render_schema(projection: &RuntimeProjection) -> Result<String, Diagnostic> {
    let semantic = canonical_text!(projection.semantic_fingerprint());
    let fingerprint = canonical_text!(projection.projection_fingerprint());
    let mut output = String::from(
        "from __future__ import annotations\n\n\
         from importlib.resources import files as _files\nfrom types import MappingProxyType as _MappingProxyType\nfrom typing import Final\n\
         from ._runtime import load_mapping as _load_mapping\n\n",
    );
    let _ = writeln!(
        output,
        "SEMANTIC_SCHEMA_FINGERPRINT_JSON: Final[str] = {}",
        python_string(&semantic)?
    );
    let _ = writeln!(
        output,
        "PROJECTION_FINGERPRINT_JSON: Final[str] = {}",
        python_string(&fingerprint)?
    );
    output.push_str("RUNTIME_PROJECTION_JSON: Final[str] = _files(__package__).joinpath(\"typebridge\", \"runtime-projection.json\").read_text(encoding=\"utf-8\")\n");
    output.push_str("\nPLAYING_FACTS = _MappingProxyType({\n");
    for (id, playing) in projection.playing_facts() {
        if let Some(documentation) = documentation_annotation(playing.annotations()) {
            render_python_doc_comment(&mut output, "    ", documentation);
        }
        let id = canonical_text!(id);
        let playing = canonical_text!(playing);
        let _ = writeln!(
            output,
            "    {}: _load_mapping({}),",
            python_string(&id)?,
            python_string(&playing)?
        );
    }
    output.push_str("})\n");
    Ok(output)
}

fn render_models(projection: &RuntimeProjection, stub: bool) -> Result<String, Diagnostic> {
    let mut body = String::new();
    for id in projection.emission().model_shells() {
        render_model(&mut body, projection, &projection.models()[id], stub)?;
    }
    for id in projection.emission().structs() {
        render_struct(&mut body, &projection.structs()[id], stub)?;
    }
    if !stub {
        body.push_str("# Projection-owned dependency-first SCC link phase.\n");
        for component in projection.emission().model_link_components() {
            body.push_str("# link-component\n");
            for id in component {
                let model = &projection.models()[id];
                let metadata = canonical_text!(model);
                let reference = model
                    .reference_read()
                    .target_name()
                    .map_or("None", |name| name.as_str());
                let _ = writeln!(
                    body,
                    "_install_model({}, {reference}, _load_mapping({}))",
                    model.target_name().as_str(),
                    python_string(&metadata)?
                );
                plan::roles(&mut body, model);
            }
        }
        body.push_str("_install_runtime_projection(\n    _RUNTIME_PROJECTION_JSON,\n    _SEMANTIC_SCHEMA_FINGERPRINT_JSON,\n    _PROJECTION_FINGERPRINT_JSON,\n    [\n");
        for id in projection.emission().model_shells() {
            let model = &projection.models()[id];
            let reference = model
                .reference_read()
                .target_name()
                .map_or("None", |name| name.as_str());
            let _ = writeln!(
                body,
                "        ({}, {reference}),",
                model.target_name().as_str()
            );
        }
        body.push_str("    ],\n    _SCHEMA_AUTHORITY_BYTES,\n    [\n");
        for id in projection.emission().structs() {
            let _ = writeln!(
                body,
                "        {},",
                projection.structs()[id].target_name().as_str()
            );
        }
        body.push_str("    ],\n)\n");
        body.push('\n');
    }
    if !stub {
        body.push_str("from ._query import install_binding_members as _install_binding_members\n");
    }
    for id in projection.emission().model_shells() {
        if matches!(id.kind(), TypeKind::Entity | TypeKind::Relation) {
            let model = &projection.models()[id];
            if stub {
                let name = model.target_name().as_str();
                writeln!(
                    body,
                    "from ._binding_types import Subtypes{name} as _Subtypes{name}"
                )
                .unwrap();
                if !model.declaration().is_abstract() {
                    writeln!(
                        body,
                        "from ._binding_types import Exact{name} as _Exact{name}"
                    )
                    .unwrap();
                }
            } else {
                let field_names = model
                    .query_tokens()
                    .fields()
                    .values()
                    .map(|field| field.target_name().as_str())
                    .collect::<Vec<_>>();
                let role_names = model
                    .query_tokens()
                    .roles()
                    .values()
                    .map(|role| role.target_name().as_str())
                    .collect::<Vec<_>>();
                let _ = writeln!(
                    body,
                    "_install_binding_members({}, {field_names:?}, {role_names:?})",
                    model.target_name().as_str()
                );
            }
        }
    }
    let mut function_body = String::new();
    let mut emitted_inputs = BTreeSet::new();
    let mut emitted_calls = BTreeSet::new();
    for id in projection.emission().functions() {
        render_function(
            &mut function_body,
            projection,
            &projection.functions()[id],
            stub,
            &mut emitted_inputs,
            &mut emitted_calls,
        )?;
    }
    let defer_query_imports = !stub;
    if defer_query_imports {
        render_model_query_imports(&mut body, &function_body);
        body.push('\n');
    }
    body.push_str(&function_body);
    let mut output = render_model_header(&body, stub, defer_query_imports);
    output.push_str(&body);
    Ok(output)
}

fn render_model_header(body: &str, stub: bool, defer_query_imports: bool) -> String {
    let mut output = if stub {
        String::new()
    } else {
        String::from("from __future__ import annotations\n\n")
    };
    let mut collections = Vec::new();
    if body.contains("Iterator[") {
        collections.push("Iterator");
    }
    if body.contains("Iterable[") {
        collections.push("Iterable");
    }
    if body.contains("Sequence[") {
        collections.push("Sequence");
    }
    if !collections.is_empty() {
        let _ = writeln!(
            output,
            "from collections.abc import {}",
            collections.join(", ")
        );
    }
    let mut temporal = Vec::new();
    if body.contains(": date") || body.contains("[date") {
        temporal.push("date");
    }
    if body.contains("datetime") {
        temporal.push("datetime");
    }
    if body.contains("timedelta") {
        temporal.push("timedelta");
    }
    if !temporal.is_empty() {
        let _ = writeln!(output, "from datetime import {}", temporal.join(", "));
    }
    if body.contains("Decimal") {
        output.push_str("from decimal import Decimal\n");
    }
    let mut typing = Vec::new();
    if body.contains("ClassVar[") {
        typing.push("ClassVar");
    }
    if body.contains("TypedDict") {
        typing.push("TypedDict");
    }
    if body.contains("Required[") {
        typing.push("Required");
    }
    if body.contains("@overload") {
        typing.push("overload");
    }
    if body.contains("cast(") {
        typing.push("cast");
    }
    if body.contains("Literal[") {
        typing.push("Literal");
    }
    if body.contains("Final[") {
        typing.push("Final");
    }
    if body.contains("Never") {
        typing.push("Never");
    }
    if !typing.is_empty() {
        let _ = writeln!(output, "from typing import {}", typing.join(", "));
    }
    if body.contains("iid: _Iid") {
        output.push_str("from type_bridge_core import Iid as _Iid\n");
    }
    let mut runtime = Vec::new();
    if body.contains("_PlanHandle[") {
        let plan = [
            ("Plan as _Plan", "_Plan["),
            ("Handle as _PlanHandle", "_PlanHandle["),
            ("Value as _PlanValue", "_PlanValue["),
            ("Expr as _PlanExpr", "_PlanExpr["),
            ("PlanInput as _PlanInput", "_PlanInput["),
        ]
        .into_iter()
        .filter_map(|(import, usage)| body.contains(usage).then_some(import))
        .collect::<Vec<_>>();
        let _ = writeln!(output, "from type_bridge.plan import {}", plan.join(", "));
        if !stub {
            let calls = [
                ("_match as _plan_match", "_plan_match("),
                ("_insert as _plan_insert", "_plan_insert("),
                ("_bulk_insert as _plan_bulk_insert", "_plan_bulk_insert("),
                ("_MISSING as _PLAN_MISSING", "_PLAN_MISSING"),
            ]
            .into_iter()
            .filter_map(|(import, usage)| body.contains(usage).then_some(import))
            .collect::<Vec<_>>();
            let _ = writeln!(
                output,
                "from type_bridge.plan import {}  # pyright: ignore[reportPrivateUsage]",
                calls.join(", ")
            );
            runtime.push("plan_authority as _plan_authority");
        }
    }
    if body.contains("FunctionRef") {
        runtime.push("FunctionRef");
    }
    if body.contains("_function_ref_for_projection(") {
        runtime.push("function_ref_for_projection as _function_ref_for_projection");
    }
    if body.contains("(_Attribute)") || body.contains("value: _Attribute)") {
        runtime.push("AttributeBase as _Attribute");
    }
    if body.contains("_TextAttribute") {
        runtime.push("TextAttributeBase as _TextAttribute");
    }
    if body.contains("_OrderedAttribute") {
        runtime.push("OrderedAttributeBase as _OrderedAttribute");
    }
    if body.contains("(_BooleanAttribute)") {
        runtime.push("BooleanAttributeBase as _BooleanAttribute");
    }
    if body.contains("(_DateAttribute)") {
        runtime.push("DateAttributeBase as _DateAttribute");
    }
    if body.contains("(_DateTimeAttribute)") {
        runtime.push("DateTimeAttributeBase as _DateTimeAttribute");
    }
    if body.contains("(_DateTimeTzAttribute)") {
        runtime.push("DateTimeTzAttributeBase as _DateTimeTzAttribute");
    }
    if body.contains("(_DecimalAttribute)") {
        runtime.push("DecimalAttributeBase as _DecimalAttribute");
    }
    if body.contains("_DurationAttribute") {
        runtime.push("DurationAttributeBase as _DurationAttribute");
    }
    if body.contains("(_LongAttribute)") || body.contains("value: _LongAttribute)") {
        runtime.push("LongAttributeBase as _LongAttribute");
    }
    if body.contains("(_DoubleAttribute)") || body.contains("value: _DoubleAttribute)") {
        runtime.push("DoubleAttributeBase as _DoubleAttribute");
    }
    if body.contains("(_Entity)") {
        runtime.push("EntityBase as _Entity");
    }
    if body.contains("_FieldDescriptor[") {
        runtime.push("FieldDescriptor as _FieldDescriptor");
    }
    if body.contains("(_Reference)") {
        runtime.push("ReferenceBase as _Reference");
    }
    if body.contains("(_Relation)") {
        runtime.push("RelationBase as _Relation");
    }
    if body.contains("_RoleDescriptor[") {
        runtime.push("RoleDescriptor as _RoleDescriptor");
    }
    if body.contains("(_StructValue)") {
        runtime.push("StructValueBase as _StructValue");
    }
    if body.contains("_freeze_struct(") {
        runtime.push("freeze_struct as _freeze_struct");
    }
    if body.contains("_initialize(") {
        runtime.push("initialize_model as _initialize");
    }
    if body.contains("_CREATE_ABSENT") {
        runtime.push("CREATE_ABSENT as _CREATE_ABSENT");
        runtime.push("CreateAbsent as _CreateAbsent");
    }
    if body.contains("_initialize_attribute(") {
        runtime.push("initialize_attribute as _initialize_attribute");
    }
    if body.contains("_initialize_reference(") {
        runtime.push("initialize_reference as _initialize_reference");
    }
    if body.contains("_install_model(") {
        runtime.push("install_model as _install_model");
    }
    if body.contains("_install_runtime_projection(") {
        runtime.push("install_runtime_projection as _install_runtime_projection");
    }
    if body.contains("_load_mapping(") {
        runtime.push("load_mapping as _load_mapping");
    }
    if !runtime.is_empty() {
        let _ = writeln!(output, "from ._runtime import {}", runtime.join(", "));
    }
    if !defer_query_imports {
        render_model_query_imports(&mut output, body);
    }
    if body.contains("_install_runtime_projection(") {
        output.push_str(
            "from ._authority import SCHEMA_AUTHORITY_BYTES as _SCHEMA_AUTHORITY_BYTES\n\
             from ._schema import PROJECTION_FINGERPRINT_JSON as _PROJECTION_FINGERPRINT_JSON\n\
             from ._schema import RUNTIME_PROJECTION_JSON as _RUNTIME_PROJECTION_JSON\n\
             from ._schema import SEMANTIC_SCHEMA_FINGERPRINT_JSON as _SEMANTIC_SCHEMA_FINGERPRINT_JSON\n",
        );
    }
    output.push('\n');
    output
}

fn render_model_query_imports(output: &mut String, body: &str) {
    let mut query = Vec::new();
    if body.contains("_BoundField[") {
        query.push("BoundField as _BoundField");
    }
    if body.contains("_BoundRole[") {
        query.push("BoundRole as _BoundRole");
    }
    if body.contains("_BoundVar[") {
        query.push("BoundVar as _BoundVar");
    }
    if body.contains("_SubtypeBoundVar[") {
        query.push("SubtypeBoundVar as _SubtypeBoundVar");
    }
    if body.contains("_FunctionInput[") {
        query.push("FunctionInput as _FunctionInput");
    }
    if body.contains("_FunctionCall[") {
        query.push("FunctionCall as _FunctionCall");
    }
    if body.contains("_QuerySession") {
        query.push("QuerySession as _QuerySession");
    }
    if !query.is_empty() {
        let _ = writeln!(output, "from ._query import {}", query.join(", "));
    }
}

fn render_model(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    stub: bool,
) -> Result<(), Diagnostic> {
    let name = model.target_name().as_str();
    let documentation = model_documentation(model);
    let base = match model.declaration().parent() {
        Some(parent) => projection.models()[parent].target_name().as_str(),
        None => match model.id().kind() {
            TypeKind::Attribute => model
                .declaration()
                .value_type()
                .map_or("_Attribute", python_query_attribute_base),
            TypeKind::Entity => "_Entity",
            TypeKind::Relation => "_Relation",
            TypeKind::Struct => {
                return Err(facet_error("struct type appeared in the model facet"));
            }
        },
    };
    let _ = writeln!(output, "class {name}({base}):");
    if let Some(documentation) = &documentation {
        let _ = writeln!(output, "    {}", python_string(documentation)?);
    }
    if stub && matches!(model.id().kind(), TypeKind::Entity | TypeKind::Relation) {
        // Binding types carry the exact schema model, including on subclasses.
        let override_note = if model.declaration().parent().is_some() {
            "  # pyright: ignore[reportIncompatibleVariableOverride]"
        } else {
            ""
        };
        let exact = if model.declaration().is_abstract() {
            "None".to_owned()
        } else {
            format!("type[_Exact{name}]")
        };
        let _ = writeln!(
            output,
            "    __query_exact_binding__: ClassVar[{exact}]{override_note}"
        );
        let _ = writeln!(
            output,
            "    __query_subtypes_binding__: ClassVar[type[_Subtypes{name}]]{override_note}"
        );
    }
    if !stub {
        let id = canonical_text!(model.id());
        let _ = writeln!(output, "    __type_id__ = {}", python_string(&id)?);
        output.push_str("    __model_form__ = \"complete\"\n");
        if model.declaration().parent().is_none()
            && matches!(model.id().kind(), TypeKind::Entity | TypeKind::Relation)
        {
            output.push_str("    __slots__ = (\"__weakref__\",)\n");
        } else {
            output.push_str("    __slots__ = ()\n");
        }
    }
    if stub {
        render_descriptors(output, projection, model)?;
    }
    if model.id().kind() == TypeKind::Attribute {
        render_attribute_constructor(output, model, stub)?;
    } else if model.create().enabled() {
        render_constructor(output, projection, model, stub)?;
    } else if !stub {
        output.push_str("    pass\n");
    }
    plan::model(output, projection, model, stub)?;
    output.push('\n');

    if let Some(reference) = model.reference_read().target_name() {
        let reference = reference.as_str();
        let inherited_reference = model
            .declaration()
            .parent()
            .and_then(|parent| projection.models()[parent].reference_read().target_name());
        let base = inherited_reference.map_or("_Reference", |name| name.as_str());
        let _ = writeln!(output, "class {reference}({base}):");
        if let Some(documentation) = &documentation {
            let _ = writeln!(output, "    {}", python_string(documentation)?);
        }
        if !stub {
            let id = canonical_text!(model.id());
            let _ = writeln!(output, "    __type_id__ = {}", python_string(&id)?);
            output.push_str("    __model_form__ = \"reference\"\n");
            if inherited_reference.is_none() {
                output.push_str("    __slots__ = (\"__weakref__\",)\n");
            } else {
                output.push_str("    __slots__ = ()\n");
            }
        }
        render_reference_constructor(output, projection, model, stub)?;
        output.push('\n');
    }
    plan::handle(output, projection, model, stub)?;
    Ok(())
}

fn render_attribute_constructor(
    output: &mut String,
    model: &ModelProjection,
    stub: bool,
) -> Result<(), Diagnostic> {
    let value_type = model
        .declaration()
        .value_type()
        .ok_or_else(|| facet_error("attribute projection has no scalar value type"))?;
    let scalar = scalar_type(value_type);
    let input = scalar_input_type(value_type);
    if stub {
        let _ = writeln!(
            output,
            "    @property\n    def value(self) -> {scalar}: ..."
        );
        if matches!(
            value_type,
            ValueTypeTag::Date
                | ValueTypeTag::DateTime
                | ValueTypeTag::DateTimeTz
                | ValueTypeTag::Duration
        ) {
            output.push_str("    @property\n    def canonical(self) -> str: ...\n");
        }
        let _ = writeln!(
            output,
            "    def __init__(self, value: {input}) -> None: ..."
        );
    } else {
        let _ = writeln!(
            output,
            "    def __init__(self, value: {input}) -> None:\n        _initialize_attribute(self, value, \"{}\")",
            scalar_tag(value_type)
        );
    }
    Ok(())
}

fn scalar_input_type(tag: ValueTypeTag) -> String {
    let scalar = scalar_type(tag);
    match tag {
        ValueTypeTag::Date
        | ValueTypeTag::DateTime
        | ValueTypeTag::DateTimeTz
        | ValueTypeTag::Duration => format!("{scalar} | str"),
        _ => scalar.to_owned(),
    }
}

fn field_input_type(
    projection: &RuntimeProjection,
    value: &ProjectedTypeRef,
) -> Result<String, Diagnostic> {
    let base = projected_type(projection, value)?;
    if let ProjectedTypeRef::Model(model) = value
        && let Some(tag) = projection.models()[model.id()].declaration().value_type()
    {
        return Ok(format!("{base} | {}", scalar_input_type(tag)));
    }
    Ok(base)
}

fn scalar_tag(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::String => "string",
        ValueTypeTag::Long => "long",
        ValueTypeTag::Double => "double",
        ValueTypeTag::Boolean => "boolean",
        ValueTypeTag::Date => "date",
        ValueTypeTag::DateTime => "datetime",
        ValueTypeTag::DateTimeTz => "datetime_tz",
        ValueTypeTag::Decimal => "decimal",
        ValueTypeTag::Duration => "duration",
    }
}

fn render_binding_stub(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<(), Diagnostic> {
    let owner = model.target_name().as_str();
    let _ = writeln!(output, "class _Members{owner}:");
    for (id, field) in model.query_tokens().fields() {
        let attribute = TypeId::new(TypeKind::Attribute, id.attribute().label().as_str())?;
        let attr = projection.models()[&attribute].target_name();
        let _ = writeln!(
            output,
            "    @property\n    def {}(self) -> _BoundField[_models.{}, _models.{owner}]: ...",
            field.target_name().as_str(),
            attr.as_str()
        );
    }
    for role in model.query_tokens().roles().values() {
        let bindings = compatible_role_bindings(projection, role.accepted_players(), "_models.")?;
        let _ = writeln!(
            output,
            "    @property\n    def {}(self) -> _BoundRole[{bindings}]: ...",
            role.target_name().as_str()
        );
    }
    if model.query_tokens().fields().is_empty() && model.query_tokens().roles().is_empty() {
        output.push_str("    ...\n");
    }
    if !model.declaration().is_abstract() {
        let _ = writeln!(
            output,
            "class Exact{owner}(_Members{owner}, _BoundVar[_models.{owner}]): ..."
        );
    }
    let _ = writeln!(
        output,
        "class Subtypes{owner}(_Members{owner}, _SubtypeBoundVar[_models.{owner}]): ...\n"
    );
    Ok(())
}

fn render_descriptors(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<(), Diagnostic> {
    let owner = model.target_name().as_str();
    for (id, token) in model
        .query_tokens()
        .fields()
        .iter()
        .filter(|(id, _)| model.declaration().direct_fields().contains(id))
    {
        let read = model
            .complete_read()
            .fields()
            .iter()
            .find(|field| field.token() == id)
            .map(|field| {
                projected_type(projection, field.value())
                    .map(|base| apply_multiplicity(base, field.multiplicity(), Position::Read))
            })
            .transpose()?
            .unwrap_or_else(|| "Never".to_owned());
        let assign = model
            .create()
            .fields()
            .iter()
            .find(|field| field.token() == id)
            .map(|field| {
                field_input_type(projection, field.value())
                    .map(|base| apply_multiplicity(base, field.multiplicity(), Position::Create))
            })
            .transpose()?
            .unwrap_or_else(|| "Never".to_owned());
        if let Some(documentation) = documentation_annotation(token.annotations()) {
            render_python_doc_comment(output, "    ", documentation);
        }
        let attribute = TypeId::new(TypeKind::Attribute, id.attribute().label().as_str())?;
        let tag = projection.models()[&attribute]
            .declaration()
            .value_type()
            .ok_or_else(|| facet_error("plan field has no scalar domain"))?;
        let _ = writeln!(
            output,
            "    {}: _FieldDescriptor[{owner}, {}, {read}, {assign}, {}, {}]",
            token.target_name().as_str(),
            projection.models()[&attribute].target_name().as_str(),
            scalar_type(tag),
            plan::domain(tag),
        );
    }
    for (id, token) in model
        .query_tokens()
        .roles()
        .iter()
        .filter(|(id, _)| model.declaration().direct_roles().contains_key(id))
    {
        let read = model
            .complete_read()
            .roles()
            .get(id)
            .map(|role| {
                projected_union(projection, role.players())
                    .map(|base| apply_multiplicity(base, role.multiplicity(), Position::Read))
            })
            .transpose()?
            .unwrap_or_else(|| "Never".to_owned());
        let assign = model
            .create()
            .roles()
            .get(id)
            .map(|role| {
                projected_union(projection, role.players())
                    .map(|base| apply_multiplicity(base, role.multiplicity(), Position::Create))
            })
            .transpose()?
            .unwrap_or_else(|| "Never".to_owned());
        let logical = token
            .accepted_players()
            .iter()
            .map(|id| projection.models()[id].target_name().as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        let logical = if logical.is_empty() {
            "Never"
        } else {
            &logical
        };
        let compatible = compatible_role_bindings(projection, token.accepted_players(), "")?;
        if let Some(documentation) = documentation_annotation(token.annotations()) {
            render_python_doc_comment(output, "    ", documentation);
        }
        let _ = writeln!(
            output,
            "    {}: _RoleDescriptor[{owner}, {logical}, {compatible}, {read}, {assign}]",
            token.target_name().as_str()
        );
    }
    Ok(())
}

fn render_constructor(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    stub: bool,
) -> Result<(), Diagnostic> {
    let mut parameters = Vec::new();
    let mut names = Vec::new();
    for field in model.create().fields() {
        let name = model.query_tokens().fields()[field.token()]
            .target_name()
            .as_str();
        let annotation = apply_multiplicity(
            field_input_type(projection, field.value())?,
            field.multiplicity(),
            Position::Create,
        );
        let default = if !stub
            && !field.multiplicity().required()
            && field.multiplicity().container() == ProjectedContainer::Sequence
        {
            " = _CREATE_ABSENT"
        } else {
            default_value(field.multiplicity())
        };
        let absent = if default == " = _CREATE_ABSENT" {
            " | _CreateAbsent"
        } else {
            ""
        };
        parameters.push(format!("{name}: {annotation}{absent}{default}"));
        names.push((name, default == " = _CREATE_ABSENT"));
    }
    for (id, role) in model.create().roles() {
        let name = model.query_tokens().roles()[id].target_name().as_str();
        let annotation = apply_multiplicity(
            projected_union(projection, role.players())?,
            role.multiplicity(),
            Position::Create,
        );
        let default = if !stub
            && !role.multiplicity().required()
            && role.multiplicity().container() == ProjectedContainer::Sequence
        {
            " = _CREATE_ABSENT"
        } else {
            default_value(role.multiplicity())
        };
        let absent = if default == " = _CREATE_ABSENT" {
            " | _CreateAbsent"
        } else {
            ""
        };
        parameters.push(format!("{name}: {annotation}{absent}{default}"));
        names.push((name, default == " = _CREATE_ABSENT"));
    }
    let signature = if parameters.is_empty() {
        "self".to_owned()
    } else {
        format!("self, *, {}", parameters.join(", "))
    };
    let _ = writeln!(output, "    def __init__({signature}) -> None:");
    if stub {
        output.push_str("        ...\n");
    } else {
        output.push_str("        _initialize(self, {\n");
        for (name, absent_sentinel) in names {
            if absent_sentinel {
                let _ = writeln!(
                    output,
                    "            **({{}} if {name} is _CREATE_ABSENT else {{\"{name}\": {name}}}),"
                );
            } else {
                let _ = writeln!(output, "            \"{name}\": {name},");
            }
        }
        output.push_str("        })\n");
    }
    Ok(())
}

fn render_reference_constructor(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    stub: bool,
) -> Result<(), Diagnostic> {
    let mut parameters = Vec::new();
    let mut names = Vec::new();
    for id in model.reference_read().key_fields() {
        let token = &model.query_tokens().fields()[id];
        let read = model
            .complete_read()
            .fields()
            .iter()
            .find(|field| field.token() == id)
            .ok_or_else(|| facet_error("reference key has no complete-read field"))?;
        let name = token.target_name().as_str();
        let annotation = apply_multiplicity(
            projected_type(projection, read.value())?,
            read.multiplicity(),
            Position::Read,
        );
        parameters.push(format!("{name}: {annotation}"));
        names.push(name);
        if stub {
            let _ = writeln!(
                output,
                "    @property\n    def {name}(self) -> {annotation}: ..."
            );
        }
    }
    let signature = if parameters.is_empty() {
        "self, iid: _Iid".to_owned()
    } else {
        format!("self, iid: _Iid, *, {}", parameters.join(", "))
    };
    let _ = writeln!(output, "    def __init__({signature}) -> None:");
    if stub {
        output.push_str("        ...\n");
    } else {
        output.push_str("        _initialize_reference(self, iid, {\n");
        for name in names {
            let _ = writeln!(output, "            \"{name}\": {name},");
        }
        output.push_str("        })\n");
    }
    Ok(())
}

fn render_struct(
    output: &mut String,
    structure: &type_bridge_contract::projection::StructProjection,
    stub: bool,
) -> Result<(), Diagnostic> {
    let name = structure.target_name().as_str();
    let _ = writeln!(output, "class {name}(_StructValue):");
    if !stub {
        let id = TypeId::new(TypeKind::Struct, structure.id().label().as_str())?;
        let id = canonical_text!(&id);
        let _ = writeln!(output, "    __struct_id__ = {}", python_string(&id)?);
        let slots = structure
            .fields()
            .iter()
            .map(|field| format!("\"{}\"", field.target_name().as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(output, "    __slots__ = ({slots},)");
    }
    if stub {
        for field in structure.fields() {
            let base = scalar_type(field.value_type());
            let annotation = if field.optional() {
                format!("{base} | None")
            } else {
                base.to_owned()
            };
            let _ = writeln!(
                output,
                "    @property\n    def {}(self) -> {annotation}: ...",
                field.target_name().as_str()
            );
        }
    }
    let parameters = structure
        .fields()
        .iter()
        .map(|field| {
            let name = field.target_name().as_str();
            let base = scalar_type(field.value_type());
            if field.optional() {
                format!("{name}: {base} | None = None")
            } else {
                format!("{name}: {base}")
            }
        })
        .collect::<Vec<_>>();
    let signature = if parameters.is_empty() {
        "self".to_owned()
    } else {
        format!("self, *, {}", parameters.join(", "))
    };
    let _ = writeln!(output, "    def __init__({signature}) -> None:");
    if stub {
        output.push_str("        ...\n\n");
    } else {
        output.push_str("        _freeze_struct(self, {\n");
        for field in structure.fields() {
            let name = field.target_name().as_str();
            let _ = writeln!(output, "            \"{name}\": {name},");
        }
        output.push_str("        })\n\n");
    }
    Ok(())
}

fn render_function(
    output: &mut String,
    projection: &RuntimeProjection,
    function: &type_bridge_contract::projection::FunctionProjection,
    stub: bool,
    emitted_inputs: &mut BTreeSet<String>,
    emitted_calls: &mut BTreeSet<String>,
) -> Result<(), Diagnostic> {
    let name = function.target_name().as_str();
    let parameters = function
        .parameters()
        .iter()
        .map(|parameter| projected_type(projection, parameter.type_ref()))
        .collect::<Result<Vec<_>, _>>()?
        .join(", ");
    let returns = function_return(projection, function.returns())?;
    let supported_return = match function.returns() {
        FunctionReturnProjection::Scalar(element) if !element.optional() => {
            if let ProjectedTypeRef::Scalar(domain) = element.type_ref() {
                Some(*domain)
            } else {
                None
            }
        }
        _ => None,
    };
    let supported = supported_return.is_some()
        && function.parameters().iter().all(|parameter| {
            matches!(
                parameter.type_ref(),
                ProjectedTypeRef::Model(_) | ProjectedTypeRef::Scalar(_)
            )
        });
    if let Some(documentation) = documentation_annotation(function.annotations()) {
        render_python_doc_comment(output, "", documentation);
    }
    if !supported && stub {
        let _ = writeln!(
            output,
            "{name}: Final[FunctionRef[[{parameters}], {returns}]]"
        );
    } else if !supported {
        let metadata = canonical_text!(function);
        let _ = writeln!(
            output,
            "{name} = _function_ref_for_projection({}, _load_mapping({}))",
            python_string(function.id().label().as_str())?,
            python_string(&metadata)?
        );
    } else {
        let return_domain = supported_return.expect("supported scalar function has a domain");
        let token_name = format!("__tb_{name}_token");
        let metadata = canonical_text!(function);
        if stub {
            let _ = writeln!(
                output,
                "{token_name}: Final[FunctionRef[[{parameters}], {returns}]]"
            );
        } else {
            let _ = writeln!(
                output,
                "{token_name} = _function_ref_for_projection({}, _load_mapping({}))",
                python_string(function.id().label().as_str())?,
                python_string(&metadata)?
            );
        }

        let call_alias = format!("{}Call", scalar_domain_name(return_domain));
        if emitted_calls.insert(call_alias.clone()) {
            if stub {
                let _ = writeln!(
                    output,
                    "type {call_alias} = _FunctionCall[{}]",
                    scalar_type(return_domain)
                );
            } else {
                let _ = writeln!(
                    output,
                    "{call_alias} = _FunctionCall[{}]",
                    scalar_type(return_domain)
                );
            }
        }
        for domain in
            function
                .parameters()
                .iter()
                .filter_map(|parameter| match parameter.type_ref() {
                    ProjectedTypeRef::Scalar(domain) => Some(*domain),
                    _ => None,
                })
        {
            let alias = format!("{}Input", scalar_domain_name(domain));
            if emitted_inputs.insert(alias.clone()) {
                let constructor = format!("{}_input", scalar_domain_function_name(domain));
                if stub {
                    let _ = writeln!(
                        output,
                        "type {alias} = _FunctionInput[{}]\ndef {constructor}(session: _QuerySession[bool], value: {}) -> {alias}: ...",
                        scalar_type(domain),
                        python_attribute_base(domain)
                    );
                } else {
                    let _ = writeln!(
                        output,
                        "{alias} = _FunctionInput[{}]\ndef {constructor}(session: _QuerySession[bool], value: {}) -> {alias}:\n    return session._function_input(value, {})",
                        scalar_type(domain),
                        python_attribute_base(domain),
                        scalar_type(domain)
                    );
                }
            }
        }

        let function_parameters = function
            .parameters()
            .iter()
            .map(|parameter| {
                let value = match parameter.type_ref() {
                    ProjectedTypeRef::Model(model_use) => {
                        let model_name = projection
                            .models()
                            .get(model_use.id())
                            .ok_or_else(|| {
                                facet_error("function parameter references an absent model")
                            })?
                            .target_name()
                            .as_str();
                        format!("_BoundVar[{model_name}] | _SubtypeBoundVar[{model_name}]")
                    }
                    ProjectedTypeRef::Scalar(domain) => {
                        format!(
                            "{}Input | _FunctionCall[{}]",
                            scalar_domain_name(*domain),
                            scalar_type(*domain)
                        )
                    }
                    ProjectedTypeRef::Struct(_) => {
                        unreachable!("struct parameters were filtered")
                    }
                };
                Ok(format!("{}: {value}", parameter.target_name().as_str()))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let arguments = function
            .parameters()
            .iter()
            .map(|parameter| parameter.target_name().as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let signature = std::iter::once("session: _QuerySession[bool]".to_owned())
            .chain(function_parameters)
            .collect::<Vec<_>>()
            .join(", ");
        if stub {
            let _ = writeln!(output, "def {name}({signature}) -> {call_alias}: ...");
        } else {
            let tuple = if function.parameters().len() == 1 {
                format!("({arguments},)")
            } else {
                format!("({arguments})")
            };
            let _ = writeln!(
                output,
                "def {name}({signature}) -> {call_alias}:\n    return session._call_function({token_name}, {tuple}, {})",
                scalar_type(return_domain)
            );
        }
    }
    Ok(())
}

fn scalar_domain_name(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::String => "String",
        ValueTypeTag::Long => "Integer",
        ValueTypeTag::Double => "Double",
        ValueTypeTag::Boolean => "Boolean",
        ValueTypeTag::Date => "Date",
        ValueTypeTag::DateTime => "DateTime",
        ValueTypeTag::DateTimeTz => "DateTimeTz",
        ValueTypeTag::Decimal => "Decimal",
        ValueTypeTag::Duration => "Duration",
    }
}

fn scalar_domain_function_name(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::String => "string",
        ValueTypeTag::Long => "integer",
        ValueTypeTag::Double => "double",
        ValueTypeTag::Boolean => "boolean",
        ValueTypeTag::Date => "date",
        ValueTypeTag::DateTime => "date_time",
        ValueTypeTag::DateTimeTz => "date_time_tz",
        ValueTypeTag::Decimal => "decimal",
        ValueTypeTag::Duration => "duration",
    }
}

fn python_query_attribute_base(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::Boolean => "_BooleanAttribute",
        ValueTypeTag::Date => "_DateAttribute",
        ValueTypeTag::DateTime => "_DateTimeAttribute",
        ValueTypeTag::DateTimeTz => "_DateTimeTzAttribute",
        ValueTypeTag::Decimal => "_DecimalAttribute",
        ValueTypeTag::Duration => "_DurationAttribute",
        other => python_attribute_base(other),
    }
}

fn python_attribute_base(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::Long => "_LongAttribute",
        ValueTypeTag::Double => "_DoubleAttribute",
        ValueTypeTag::String => "_TextAttribute",
        ValueTypeTag::Boolean => "_Attribute",
        ValueTypeTag::Date
        | ValueTypeTag::DateTime
        | ValueTypeTag::DateTimeTz
        | ValueTypeTag::Decimal => "_OrderedAttribute",
        ValueTypeTag::Duration => "_DurationAttribute",
    }
}

fn function_return(
    projection: &RuntimeProjection,
    returns: &FunctionReturnProjection,
) -> Result<String, Diagnostic> {
    match returns {
        FunctionReturnProjection::Scalar(element) => return_element(projection, element),
        FunctionReturnProjection::Tuple(elements) => Ok(format!(
            "tuple[{}]",
            elements
                .iter()
                .map(|element| return_element(projection, element))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        )),
        FunctionReturnProjection::Stream(elements) => {
            let elements = elements
                .iter()
                .map(|element| return_element(projection, element))
                .collect::<Result<Vec<_>, _>>()?;
            let row = if elements.len() == 1 {
                elements[0].clone()
            } else {
                format!("tuple[{}]", elements.join(", "))
            };
            Ok(format!("Iterator[{row}]"))
        }
    }
}

fn return_element(
    projection: &RuntimeProjection,
    element: &FunctionReturnElementProjection,
) -> Result<String, Diagnostic> {
    let value = projected_type(projection, element.type_ref())?;
    Ok(if element.optional() {
        format!("{value} | None")
    } else {
        value
    })
}

fn projected_type(
    projection: &RuntimeProjection,
    value: &ProjectedTypeRef,
) -> Result<String, Diagnostic> {
    match value {
        ProjectedTypeRef::Scalar(tag) => Ok(scalar_type(*tag).to_owned()),
        ProjectedTypeRef::Model(model) => projected_model_use(projection, model),
        ProjectedTypeRef::Struct(id) => projection
            .structs()
            .get(id)
            .map(|structure| structure.target_name().as_str().to_owned())
            .ok_or_else(|| facet_error("projected type references an absent struct")),
    }
}

fn projected_model_use(
    projection: &RuntimeProjection,
    value: &ProjectedModelUse,
) -> Result<String, Diagnostic> {
    let model = projection
        .models()
        .get(value.id())
        .ok_or_else(|| facet_error("projected type references an absent model"))?;
    match value.form() {
        ProjectedModelForm::Complete => Ok(model.target_name().as_str().to_owned()),
        ProjectedModelForm::Reference => model
            .reference_read()
            .target_name()
            .map(|name| name.as_str().to_owned())
            .ok_or_else(|| facet_error("reference use targets a model without a reference facet")),
    }
}

fn projected_union(
    projection: &RuntimeProjection,
    values: &BTreeSet<ProjectedModelUse>,
) -> Result<String, Diagnostic> {
    if values.is_empty() {
        return Ok("Never".to_owned());
    }
    Ok(values
        .iter()
        .map(|value| projected_model_use(projection, value))
        .collect::<Result<Vec<_>, _>>()?
        .join(" | "))
}

fn compatible_role_bindings(
    projection: &RuntimeProjection,
    accepted_players: &BTreeSet<TypeId>,
    prefix: &str,
) -> Result<String, Diagnostic> {
    // An exact abstract binding can hydrate any concrete descendant.
    let incompatible_ancestors: BTreeSet<_> = projection
        .models()
        .values()
        .filter(|model| {
            !model.declaration().is_abstract() && !accepted_players.contains(model.id())
        })
        .flat_map(|model| model.complete_read().nominal_upcasts())
        .collect();
    let mut bindings = BTreeSet::new();
    for player in accepted_players {
        let projected = projection
            .models()
            .get(player)
            .ok_or_else(|| facet_error("role token references an absent player model"))?;
        bindings.insert(format!(
            "_BoundVar[{prefix}{}]",
            projected.target_name().as_str()
        ));
        bindings.insert(format!(
            "_SubtypeBoundVar[{prefix}{}]",
            projected.target_name().as_str()
        ));
        for ancestor in projected.complete_read().nominal_upcasts() {
            let ancestor = projection
                .models()
                .get(ancestor)
                .ok_or_else(|| facet_error("role token references an absent nominal ancestor"))?;
            if ancestor.declaration().is_abstract()
                && !incompatible_ancestors.contains(ancestor.id())
            {
                bindings.insert(format!(
                    "_BoundVar[{prefix}{}]",
                    ancestor.target_name().as_str()
                ));
            }
            bindings.insert(format!(
                "_SubtypeBoundVar[{prefix}{}]",
                ancestor.target_name().as_str()
            ));
        }
    }
    if bindings.is_empty() {
        Ok("Never".to_owned())
    } else {
        Ok(bindings.into_iter().collect::<Vec<_>>().join(" | "))
    }
}

#[derive(Clone, Copy)]
enum Position {
    Create,
    Read,
}

fn apply_multiplicity(
    base: String,
    multiplicity: ProjectedMultiplicity,
    position: Position,
) -> String {
    match (multiplicity.container(), position, multiplicity.required()) {
        (ProjectedContainer::Scalar, _, true) => base,
        (ProjectedContainer::Scalar, _, false) => format!("{base} | None"),
        (ProjectedContainer::Sequence, Position::Create, _)
            if base.split(" | ").any(|ty| ty == "str") =>
        {
            format!("list[{base}] | tuple[{base}, ...]")
        }
        (ProjectedContainer::Sequence, Position::Create, _) => format!("Sequence[{base}]"),
        (ProjectedContainer::Sequence, Position::Read, _) => format!("tuple[{base}, ...]"),
    }
}

fn default_value(multiplicity: ProjectedMultiplicity) -> &'static str {
    if multiplicity.required() {
        ""
    } else if multiplicity.container() == ProjectedContainer::Scalar {
        " = None"
    } else {
        " = ()"
    }
}

fn scalar_type(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::String => "str",
        ValueTypeTag::Long => "int",
        ValueTypeTag::Double => "float",
        ValueTypeTag::Boolean => "bool",
        ValueTypeTag::Date => "date",
        ValueTypeTag::DateTime | ValueTypeTag::DateTimeTz => "datetime",
        ValueTypeTag::Decimal => "Decimal",
        ValueTypeTag::Duration => "timedelta",
    }
}

fn python_string(value: &str) -> Result<String, Diagnostic> {
    Ok(String::from_utf8(to_canonical_json(&value)?).expect("canonical JSON output is UTF-8"))
}

fn render_python_doc_comment(output: &mut String, indentation: &str, documentation: &str) {
    for line in documentation.split('\n') {
        let _ = writeln!(output, "{indentation}#: {}", safe_python_doc_line(line));
    }
}

fn safe_python_doc_line(line: &str) -> String {
    let mut escaped = String::new();
    for character in line.chars() {
        match character {
            '\r' => escaped.push_str("\\r"),
            character if character.is_control() && character != '\t' => {
                let _ = write!(escaped, "\\u{{{:x}}}", u32::from(character));
            }
            character => escaped.push(character),
        }
    }
    escaped
}

fn validate_projection(projection: &RuntimeProjection) -> Result<(), Diagnostic> {
    let mut public = BTreeMap::<String, String>::new();
    for name in PUBLIC_RUNTIME_NAMES
        .iter()
        .chain(PUBLIC_QUERY_NAMES)
        .chain(PUBLIC_SCHEMA_NAMES)
    {
        public.insert((*name).to_owned(), "generated runtime".to_owned());
    }
    let mut emitted = BTreeSet::<TypeId>::new();
    for id in projection.emission().model_shells() {
        let model = projection
            .models()
            .get(id)
            .ok_or_else(|| facet_error("emission plan references an absent model"))?;
        if model
            .declaration()
            .parent()
            .is_some_and(|parent| !emitted.contains(parent))
        {
            return Err(facet_error(
                "model shell order does not place the nominal parent first",
            ));
        }
        emitted.insert(id.clone());
        register_name(&mut public, model.target_name().as_str(), "model")?;
        if matches!(model.id().kind(), TypeKind::Entity | TypeKind::Relation) {
            register_name(
                &mut public,
                &format!("{}Handle", model.target_name().as_str()),
                "plan handle",
            )?;
        }
        if let Some(reference) = model.reference_read().target_name() {
            register_name(&mut public, reference.as_str(), "reference model")?;
        }
        validate_model(projection, model)?;
    }
    for id in projection.emission().structs() {
        let structure = projection
            .structs()
            .get(id)
            .ok_or_else(|| facet_error("emission plan references an absent struct"))?;
        register_name(&mut public, structure.target_name().as_str(), "struct")?;
        let mut fields = BTreeSet::new();
        if structure
            .fields()
            .iter()
            .any(|field| !fields.insert(field.target_name().as_str()))
        {
            return Err(name_error("projected struct field names collide"));
        }
    }
    for id in projection.emission().functions() {
        let function = projection
            .functions()
            .get(id)
            .ok_or_else(|| facet_error("emission plan references an absent function"))?;
        register_name(&mut public, function.target_name().as_str(), "function")?;
        let mut parameters = BTreeSet::new();
        for parameter in function.parameters() {
            if !parameters.insert(parameter.target_name().as_str()) {
                return Err(name_error("projected function parameter names collide"));
            }
            projected_type(projection, parameter.type_ref())?;
        }
        function_return(projection, function.returns())?;
    }
    Ok(())
}

fn validate_model(
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<(), Diagnostic> {
    let mut members = MODEL_RESERVED_NAMES
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    for (id, token) in model.query_tokens().fields() {
        if !members.insert(token.target_name().as_str()) {
            return Err(name_error(
                "projected model member collides with a reserved name",
            ));
        }
        if let Some(create) = model
            .create()
            .fields()
            .iter()
            .find(|field| field.token() == id)
        {
            if create.multiplicity() != token.multiplicity() {
                return Err(facet_error("create field disagrees with its query token"));
            }
            projected_type(projection, create.value())?;
        }
        if let Some(read) = model
            .complete_read()
            .fields()
            .iter()
            .find(|field| field.token() == id)
        {
            if read.multiplicity() != token.multiplicity() {
                return Err(facet_error("read field disagrees with its query token"));
            }
            projected_type(projection, read.value())?;
        }
    }
    for (id, token) in model.query_tokens().roles() {
        if !members.insert(token.target_name().as_str()) {
            return Err(name_error("projected model member names collide"));
        }
        if let Some(create) = model.create().roles().get(id) {
            validate_role_use(projection, token, create.players(), create.multiplicity())?;
        }
        if let Some(read) = model.complete_read().roles().get(id) {
            validate_role_use(projection, token, read.players(), read.multiplicity())?;
        }
    }
    for key in model.reference_read().key_fields() {
        if !model.query_tokens().fields().contains_key(key)
            || !model
                .complete_read()
                .fields()
                .iter()
                .any(|field| field.token() == key)
        {
            return Err(facet_error(
                "reference key is absent from query or complete-read facets",
            ));
        }
    }
    for playing in model.declaration().direct_plays() {
        if !projection.playing_facts().contains_key(playing) {
            return Err(facet_error(
                "declared playing fact is absent from projection metadata",
            ));
        }
    }
    Ok(())
}

fn validate_role_use(
    projection: &RuntimeProjection,
    token: &type_bridge_contract::projection::RoleTokenProjection,
    players: &BTreeSet<ProjectedModelUse>,
    multiplicity: ProjectedMultiplicity,
) -> Result<(), Diagnostic> {
    if multiplicity != token.multiplicity()
        || players
            .iter()
            .any(|player| !token.accepted_players().contains(player.id()))
    {
        return Err(facet_error("role facet disagrees with its query token"));
    }
    for player in players {
        projected_model_use(projection, player)?;
    }
    Ok(())
}

fn register_name(
    names: &mut BTreeMap<String, String>,
    name: &str,
    kind: &str,
) -> Result<(), Diagnostic> {
    if let Some(previous) = names.insert(name.to_owned(), kind.to_owned()) {
        return Err(name_error(format!(
            "public name {name} collides between {previous} and {kind}"
        )));
    }
    Ok(())
}

fn facet_error(message: &'static str) -> Diagnostic {
    Diagnostic::new(ErrorCode::PYTHON_EMITTER_FACET_MISMATCH, message)
}

fn name_error(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(ErrorCode::PYTHON_EMITTER_NAME_COLLISION, message)
}
