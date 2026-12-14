use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::projection::{
    BindingTarget, CSymbolPrefix, CodeResourceDigest, ProjectionConfig, ProjectionHandler,
    RuntimeProjection,
};
use type_bridge_contract::schema::DocumentId;
use type_bridge_schema::{
    ResolvedSchema, SchemaDocumentSet, VerifiedSchemaAuthority, normalize_documents, project,
    resolve,
};
use type_bridge_schema_codegen::{
    CEmitter, PythonEmitter, RustEmitter, TypeScriptEmitter, verify_projection_evidence,
};

mod support;
use support::{
    Stage, c_abi_version, c_descriptor_abi, c_pkg_config_requires, test_build_target,
    workspace_target, write_package,
};

const UNORDERED_SOURCE: &str = r#"format: typebridge.schema/v2
attributes:
  tag: { value: string }
entities:
  person:
    owns:
      tag: { card: 1 }
relations:
  membership:
    relates:
      member: { card: 1 }
plays:
  person:
    membership:
      member: { card: 1 }
"#;

const ORDERED_SOURCE: &str = r#"format: typebridge.schema/v2
attributes:
  tag: { value: string }
entities:
  person:
    owns:
      tag:
        card: 1
        ordered: true
        distinct: true
relations:
  membership:
    relates:
      member:
        card: 1
        ordered: true
        distinct: true
plays:
  person:
    membership:
      member: { card: 1 }
"#;

fn resolved(source: &str) -> (ResolvedSchema, VerifiedSchemaAuthority) {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("ordered-codegen.yaml").unwrap(), source)])
            .unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
    (
        resolve(&declared, &profile).unwrap(),
        support::authority(source),
    )
}

fn resource_ids(resources: &[CodeResourceDigest]) -> BTreeSet<&str> {
    resources
        .iter()
        .map(|resource| resource.id().as_str())
        .collect()
}

fn changed_resource_ids(
    legacy: &[CodeResourceDigest],
    successor: &[CodeResourceDigest],
) -> BTreeSet<String> {
    successor
        .iter()
        .filter(|resource| {
            legacy
                .iter()
                .find(|candidate| candidate.id() == resource.id())
                != Some(*resource)
        })
        .map(|resource| resource.id().as_str().to_owned())
        .collect()
}

fn handler_version(handlers: &[ProjectionHandler]) -> u16 {
    assert_eq!(handlers.len(), 1);
    handlers[0].version().get()
}

fn contains_hex_bytes(source: &str, needle: &[u8]) -> bool {
    let encoded = needle
        .iter()
        .map(|byte| format!("0x{byte:02x}u, "))
        .collect::<String>();
    source.contains(&encoded)
}

fn projection(
    schema: &ResolvedSchema,
    target: BindingTarget,
    config: &ProjectionConfig,
    handlers: &[ProjectionHandler],
    resources: &[CodeResourceDigest],
) -> RuntimeProjection {
    project(schema, target, config, handlers, resources).unwrap()
}

fn checked_command(command: &mut Command, description: &str) -> Output {
    let output = command.output().unwrap_or_else(|error| {
        panic!("{description} did not launch: {error}");
    });
    assert!(
        output.status.success(),
        "{description} failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    output
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn assert_exact_and_legacy_evidence(
    schema: &ResolvedSchema,
    authority: &VerifiedSchemaAuthority,
    target: BindingTarget,
    config: ProjectionConfig,
    exact: (Vec<ProjectionHandler>, Vec<CodeResourceDigest>),
    legacy: (Vec<ProjectionHandler>, Vec<CodeResourceDigest>),
) {
    let (exact_handlers, exact_resources) = exact;
    let (legacy_handlers, legacy_resources) = legacy;
    let exact = projection(schema, target, &config, &exact_handlers, &exact_resources);
    verify_projection_evidence(authority, &exact).unwrap();

    let legacy = projection(schema, target, &config, &legacy_handlers, &legacy_resources);
    assert_eq!(
        verify_projection_evidence(authority, &legacy)
            .unwrap_err()
            .code()
            .as_str(),
        "schema_codegen_projection_evidence_mismatch",
    );

    let mut forged_resources = exact_resources;
    let forged_id = forged_resources[0].id().as_str().to_owned();
    forged_resources[0] = CodeResourceDigest::from_bytes(forged_id, b"forged resource").unwrap();
    let forged = projection(schema, target, &config, &exact_handlers, &forged_resources);
    assert_eq!(
        verify_projection_evidence(authority, &forged)
            .unwrap_err()
            .code()
            .as_str(),
        "schema_codegen_projection_evidence_mismatch",
    );
}

#[test]
fn ordered_roles_omit_plan_factories_and_link_helpers_but_keep_scalar_setters() {
    let (schema, authority) = resolved(include_str!("acceptance/schema-plan-ordered-roles.yaml"));
    let python = PythonEmitter::new();
    let python_projection = projection(
        &schema,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &python.generator_handlers_for(&schema),
        &python.code_resources_for(&schema).unwrap(),
    );
    let package = python.emit(&python_projection, &authority).unwrap();
    for path in ["_models.py", "_models.pyi"] {
        let source = std::str::from_utf8(package.get(path).unwrap()).unwrap();
        let model = source
            .split("class Team(")
            .nth(1)
            .unwrap()
            .split("\nclass ")
            .next()
            .unwrap();
        assert!(model.contains("def match("));
        assert!(model.contains("def by_iid("));
        assert!(!model.contains("def insert("));
        assert!(!model.contains("def put("));
        let handle = source
            .split("class TeamHandle(")
            .nth(1)
            .unwrap()
            .split("\nclass ")
            .next()
            .unwrap();
        assert!(handle.contains("def set(self, *, count:"));
        assert!(!handle.contains("def link("));
        assert!(!handle.contains("def unlink("));
    }
    let typescript = TypeScriptEmitter::new();
    let typescript_projection = projection(
        &schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &typescript.generator_handlers_for(&schema),
        &typescript.code_resources_for(&schema).unwrap(),
    );
    let package = typescript.emit(&typescript_projection, &authority).unwrap();
    let source = std::str::from_utf8(package.get("src/models.ts").unwrap()).unwrap();
    let model = source
        .split("interface TeamPlanMethods {")
        .nth(1)
        .unwrap()
        .split("\n}")
        .next()
        .unwrap();
    assert!(model.contains("match("));
    assert!(model.contains("byIid("));
    assert!(!model.contains("insert("));
    assert!(!model.contains("put("));
    let handle = source
        .split("class TeamHandle ")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    assert!(handle.contains("set(values: { readonly count_?:"));
    assert!(!handle.contains("link("));
    assert!(!handle.contains("unlink("));
}

#[test]
fn ordered_projection_selects_successor_evidence_and_descriptors_in_all_bindings() {
    let (schema, authority) = resolved(ORDERED_SOURCE);

    let python = PythonEmitter::new();
    let python_handlers = python.generator_handlers_for(&schema);
    let python_resources = python.code_resources_for(&schema).unwrap();
    let python_legacy_resources = python.code_resources().unwrap();
    assert_eq!(handler_version(&python_handlers), 2);
    assert_eq!(
        resource_ids(&python_resources),
        resource_ids(&python_legacy_resources)
    );
    assert_eq!(
        changed_resource_ids(&python_legacy_resources, &python_resources),
        BTreeSet::new()
    );
    let python_projection = projection(
        &schema,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &python_handlers,
        &python_resources,
    );
    let python_package = python.emit(&python_projection, &authority).unwrap();
    let python_models = std::str::from_utf8(python_package.get("_models.py").unwrap()).unwrap();
    let python_stub = std::str::from_utf8(python_package.get("_models.pyi").unwrap()).unwrap();
    let python_runtime = std::str::from_utf8(python_package.get("_runtime.py").unwrap()).unwrap();
    assert!(python_models.contains("\\\"collection_mode\\\":\\\"ordered_list\\\""));
    assert!(python_models.contains("\\\"kind\\\":\\\"distinct\\\""));
    assert!(python_stub.contains("list[Tag | str] | tuple[Tag | str, ...]"));
    assert!(python_stub.contains("tuple[Tag, ...]"));
    assert!(python_runtime.contains("class _ProjectedField:"));
    assert_eq!(
        python_runtime
            .matches("class ProjectedModelManager[")
            .count(),
        1
    );
    assert!(!python_runtime.contains("class _WholeCreateProjectedField"));
    assert!(!python_runtime.contains("class _WholeCreateProjectedModelManager"));
    assert!(python_runtime.contains("type(instance).__runtime_projection__.validate_create"));
    assert!(python_models.contains("_install_runtime_projection("));
    assert_eq!(
        python_runtime
            .matches("def install_runtime_projection(")
            .count(),
        1
    );
    assert!(python_runtime.contains("from ._authority import SCHEMA_AUTHORITY_BYTES"));
    assert!(python_runtime.contains("schema_authority != SCHEMA_AUTHORITY_BYTES"));
    assert!(python_runtime.contains("install_runtime_projection_with_authority as install_native"));

    let typescript = TypeScriptEmitter::new();
    let typescript_handlers = typescript.generator_handlers_for(&schema);
    let typescript_resources = typescript.code_resources_for(&schema).unwrap();
    let typescript_legacy_resources = typescript.code_resources().unwrap();
    assert_eq!(handler_version(&typescript_handlers), 2);
    assert_eq!(
        resource_ids(&typescript_resources),
        resource_ids(&typescript_legacy_resources)
    );
    assert_eq!(
        changed_resource_ids(&typescript_legacy_resources, &typescript_resources),
        BTreeSet::new()
    );
    let typescript_projection = projection(
        &schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &typescript_handlers,
        &typescript_resources,
    );
    let typescript_package = typescript.emit(&typescript_projection, &authority).unwrap();
    let typescript_models =
        std::str::from_utf8(typescript_package.get("src/models.ts").unwrap()).unwrap();
    let typescript_runtime =
        std::str::from_utf8(typescript_package.get("src/runtime.ts").unwrap()).unwrap();
    assert!(typescript_models.contains("\"collection_mode\":\"ordered_list\""));
    assert!(typescript_models.contains("defineOrderedModel as defineModel"));
    assert!(typescript_models.contains("type OrderedModelToken as ModelToken"));
    assert!(typescript_models.contains("\"kind\":\"distinct\""));
    assert!(typescript_models.contains("readonly (Tag)[]"));
    assert!(typescript_runtime.contains("readonly collection_mode?: \"ordered_list\""));
    assert!(typescript_runtime.contains("TYPE_BRIDGE_ORDERED_COLLECTION_RESOURCE_VERSION = 4"));
    assert!(typescript_runtime.contains("export type ProjectedBatchUpdate<Complete>"));
    assert!(typescript_runtime.contains("export interface OrderedProjectedModelManager<"));
    assert!(typescript_runtime.contains("export interface ProjectedModelFilter<"));
    assert!(typescript_runtime.contains("export type ProjectedManagerComparison ="));
    assert!(typescript_runtime.contains("export type OrderedModelToken<"));
    assert!(typescript_runtime.contains("native.insertManyProjected<Complete>"));
    assert!(typescript_runtime.contains("native.putManyProjected<Complete>"));
    assert!(typescript_runtime.contains("native.updateManyProjected<Complete>"));
    assert!(typescript_runtime.contains("native.deleteManyProjected("));
    assert!(typescript_runtime.contains("projectedBatchMaterializer: materializeProjectedBatch"));
    assert!(typescript_runtime.contains("descriptors[HYDRATE_COMPLETE_BRAND]"));
    assert!(typescript_runtime.contains("requireProjection().validateThingJson("));
    let typescript_index =
        std::str::from_utf8(typescript_package.get("src/index.ts").unwrap()).unwrap();
    assert!(typescript_index.contains("__installOrderedRuntimeProjectionPackage("));
    let projection_install = typescript_runtime
        .rfind("const projection = installRuntimeProjection({")
        .unwrap();
    let authority_install = typescript_runtime
        .rfind("const authority = installGeneratedSchemaAuthority({")
        .unwrap();
    assert!(projection_install < authority_install);

    let rust = RustEmitter::new();
    let rust_handlers = rust.generator_handlers_for(&schema);
    let rust_resources = rust.code_resources_for(&schema).unwrap();
    let rust_legacy_resources = rust.code_resources().unwrap();
    assert_eq!(handler_version(&rust_handlers), 2);
    assert_eq!(
        resource_ids(&rust_resources),
        resource_ids(&rust_legacy_resources)
    );
    assert_eq!(
        changed_resource_ids(&rust_legacy_resources, &rust_resources),
        BTreeSet::from(["typebridge.generator.rust.runtime-source".to_owned()])
    );
    let rust_projection = projection(
        &schema,
        BindingTarget::Rust,
        &ProjectionConfig::rust(),
        &rust_handlers,
        &rust_resources,
    );
    let rust_package = rust.emit(&rust_projection, &authority).unwrap();
    let rust_tokens = std::str::from_utf8(rust_package.get("src/tokens.rs").unwrap()).unwrap();
    let rust_create = std::str::from_utf8(rust_package.get("src/create.rs").unwrap()).unwrap();
    let rust_runtime = std::str::from_utf8(rust_package.get("src/runtime.rs").unwrap()).unwrap();
    assert!(rust_tokens.contains("\\\"collection_mode\\\":\\\"ordered_list\\\""));
    assert!(rust_tokens.contains("\\\"kind\\\":\\\"distinct\\\""));
    assert!(rust_create.contains("Vec<Tag>"));
    assert!(rust_runtime.contains("Successor resource for ordered collection projections"));
    assert!(rust_runtime.contains("const _: u16 = 3;"));
    assert!(rust_create.contains("__tb_validate_generated_create"));
    let rust_read = std::str::from_utf8(rust_package.get("src/read.rs").unwrap()).unwrap();
    assert!(rust_read.contains("__tb_validate_generated_hydration"));

    let c = CEmitter::new();
    let c_handlers = c.generator_handlers_for(&schema);
    let c_resources = c.code_resources_for(&schema).unwrap();
    assert_eq!(handler_version(&c_handlers), 3);
    assert_eq!(c_resources, c.code_resources().unwrap());
    let c_projection = projection(
        &schema,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new("ordered_codegen").unwrap()),
        &c_handlers,
        &c_resources,
    );
    let c_package = c.emit(&c_projection, &authority).unwrap();
    let c_header =
        std::str::from_utf8(c_package.get("include/ordered_codegen/models.h").unwrap()).unwrap();
    let c_source = std::str::from_utf8(c_package.get("src/models.c").unwrap()).unwrap();
    let c_cmake = std::str::from_utf8(c_package.get("CMakeLists.txt").unwrap()).unwrap();
    let c_package_config =
        std::str::from_utf8(c_package.get("ordered_codegenConfig.cmake.in").unwrap()).unwrap();
    let c_pkg_config =
        std::str::from_utf8(c_package.get("ordered_codegen.pc.in").unwrap()).unwrap();
    assert!(c_header.contains("ordered_codegen_person_tag_count"));
    assert!(c_header.contains("ordered_codegen_membership_member_count"));
    assert!(c_header.contains("#include <typebridge/type_bridge.h>"));
    assert!(c_header.contains("ordered_codegen_schema_package_open("));
    assert!(contains_hex_bytes(c_source, b"ordered_list"));
    assert!(contains_hex_bytes(c_source, b"distinct"));
    assert!(c_source.contains(&c_descriptor_abi()));
    assert!(c_source.contains("type_bridge_schema_package_open_chunked("));
    assert!(c_cmake.contains(&format!(
        "find_package(TypeBridge {} EXACT CONFIG REQUIRED)",
        c_abi_version()
    )));
    assert!(c_package_config.contains(&format!(
        "find_dependency(TypeBridge {} EXACT CONFIG)",
        c_abi_version()
    )));
    assert!(c_pkg_config.contains(&c_pkg_config_requires()));
}

#[test]
fn shared_package_gate_rejects_legacy_and_forged_ordered_evidence_in_all_bindings() {
    let (schema, authority) = resolved(ORDERED_SOURCE);

    let python = PythonEmitter::new();
    assert_exact_and_legacy_evidence(
        &schema,
        &authority,
        BindingTarget::Python,
        ProjectionConfig::python(),
        (
            python.generator_handlers_for(&schema),
            python.code_resources_for(&schema).unwrap(),
        ),
        (
            vec![ProjectionHandler::python_v1()],
            python.code_resources().unwrap(),
        ),
    );

    let typescript = TypeScriptEmitter::new();
    assert_exact_and_legacy_evidence(
        &schema,
        &authority,
        BindingTarget::TypeScript,
        ProjectionConfig::typescript(),
        (
            typescript.generator_handlers_for(&schema),
            typescript.code_resources_for(&schema).unwrap(),
        ),
        (
            vec![ProjectionHandler::typescript_v1()],
            typescript.code_resources().unwrap(),
        ),
    );

    let rust = RustEmitter::new();
    assert_exact_and_legacy_evidence(
        &schema,
        &authority,
        BindingTarget::Rust,
        ProjectionConfig::rust(),
        (
            rust.generator_handlers_for(&schema),
            rust.code_resources_for(&schema).unwrap(),
        ),
        (rust.generator_handlers(), rust.code_resources().unwrap()),
    );

    let c = CEmitter::new();
    assert_exact_and_legacy_evidence(
        &schema,
        &authority,
        BindingTarget::C,
        ProjectionConfig::c(CSymbolPrefix::new("ordered_evidence").unwrap()),
        (
            c.generator_handlers_for(&schema),
            c.code_resources_for(&schema).unwrap(),
        ),
        (c.generator_handlers(), c.code_resources().unwrap()),
    );
}

#[test]
#[ignore = "requires the combined Python, TypeScript, Rust, and C compiler toolchain"]
fn ordered_generated_packages_pass_all_four_language_compilers() {
    assert_generated_packages_compile_for_all_targets(ORDERED_SOURCE);
}

#[test]
#[ignore = "requires the combined Python, TypeScript, Rust, and C compiler toolchain"]
fn reserved_member_names_pass_all_four_language_compilers() {
    assert_generated_packages_compile_for_all_targets(include_str!(
        "fixtures/reserved-member-names.yaml"
    ));
}

fn assert_generated_packages_compile_for_all_targets(source: &str) {
    let (schema, authority) = resolved(source);
    let stage = Stage::new();

    let python = PythonEmitter::new();
    let python_projection = projection(
        &schema,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &python.generator_handlers_for(&schema),
        &python.code_resources_for(&schema).unwrap(),
    );
    let python_root = stage.path().join("python");
    write_package(
        &python.emit(&python_projection, &authority).unwrap(),
        &python_root,
    );
    let mut python_command = Command::new("python3");
    python_command.arg("-m").arg("py_compile");
    for path in [
        "__init__.py",
        "_authority.py",
        "_models.py",
        "_query.py",
        "_runtime.py",
    ] {
        python_command.arg(python_root.join(path));
    }
    checked_command(
        &mut python_command,
        "ordered generated Python syntax compile",
    );

    let typescript = TypeScriptEmitter::new();
    let typescript_projection = projection(
        &schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &typescript.generator_handlers_for(&schema),
        &typescript.code_resources_for(&schema).unwrap(),
    );
    let typescript_root = stage.path().join("typescript");
    write_package(
        &typescript.emit(&typescript_projection, &authority).unwrap(),
        &typescript_root,
    );
    let node_package = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("node");
    let installed_node = stage
        .path()
        .join("node_modules")
        .join("@type-bridge")
        .join("node");
    fs::create_dir_all(&installed_node).unwrap();
    fs::copy(
        node_package.join("package.json"),
        installed_node.join("package.json"),
    )
    .unwrap();
    copy_tree(&node_package.join("dist"), &installed_node.join("dist"));
    copy_tree(
        &node_package.join("node_modules"),
        &installed_node.join("node_modules"),
    );
    checked_command(
        Command::new(node_package.join("node_modules/.bin/tsc"))
            .arg("--project")
            .arg(typescript_root.join("tsconfig.json")),
        "ordered generated TypeScript compile",
    );

    let rust = RustEmitter::new();
    let rust_projection = projection(
        &schema,
        BindingTarget::Rust,
        &ProjectionConfig::rust(),
        &rust.generator_handlers_for(&schema),
        &rust.code_resources_for(&schema).unwrap(),
    );
    let rust_root = stage.path().join("rust");
    write_package(
        &rust.emit(&rust_projection, &authority).unwrap(),
        &rust_root,
    );
    let rust_sdk = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("rust");
    let patch = format!(
        "patch.crates-io.type-bridge.path=\"{}\"",
        rust_sdk.to_string_lossy().replace('\\', "\\\\"),
    );
    checked_command(
        Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .arg("check")
            .arg("--quiet")
            .arg("--offline")
            .arg("--manifest-path")
            .arg(rust_root.join("Cargo.toml"))
            .arg("--config")
            .arg(patch)
            .env(
                "CARGO_TARGET_DIR",
                test_build_target("ordered-four-target", &workspace_target()),
            ),
        "ordered generated Rust compile",
    );

    let c = CEmitter::new();
    let c_projection = projection(
        &schema,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new("ordered_codegen").unwrap()),
        &c.generator_handlers_for(&schema),
        &c.code_resources_for(&schema).unwrap(),
    );
    let c_root = stage.path().join("c");
    write_package(&c.emit(&c_projection, &authority).unwrap(), &c_root);
    let c_runtime_include = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("c/include");
    checked_command(
        Command::new("cc")
            .args(["-std=c17", "-Wall", "-Wextra", "-Werror", "-pedantic"])
            .arg("-I")
            .arg(c_root.join("include"))
            .arg("-I")
            .arg(c_runtime_include)
            .arg("-c")
            .arg(c_root.join("src/models.c"))
            .arg("-o")
            .arg(c_root.join("models.o")),
        "ordered generated C17 compile",
    );
}

#[test]
fn native_typescript_runtime_names_are_reserved_for_every_package() {
    let emitter = TypeScriptEmitter::new();
    for (label, target_name) in [
        ("ordered-model-token", "OrderedModelToken"),
        ("batch-write-result", "BatchWriteResult"),
        (
            "ordered-projected-model-manager",
            "OrderedProjectedModelManager",
        ),
        ("projected-batch-update", "ProjectedBatchUpdate"),
        ("projected-manager-comparison", "ProjectedManagerComparison"),
        ("projected-model-filter", "ProjectedModelFilter"),
    ] {
        for source in [
            ORDERED_SOURCE.replace("  person:", &format!("  {label}:")),
            UNORDERED_SOURCE.replace("  person:", &format!("  {label}:")),
        ] {
            let (schema, authority) = resolved(&source);
            let projected = projection(
                &schema,
                BindingTarget::TypeScript,
                &ProjectionConfig::typescript(),
                &emitter.generator_handlers_for(&schema),
                &emitter.code_resources_for(&schema).unwrap(),
            );
            let id = type_bridge_contract::id::TypeId::new(
                type_bridge_contract::id::TypeKind::Entity,
                label,
            )
            .unwrap();
            assert_eq!(
                projected.models()[&id].target_name().as_str(),
                format!("{target_name}_")
            );
            emitter.emit(&projected, &authority).unwrap();

            // Explicit overrides still cannot shadow the runtime namespace.
            let forced = ProjectionConfig::typescript()
                .with_type_name_override(id, target_name)
                .unwrap();
            let projected = projection(
                &schema,
                BindingTarget::TypeScript,
                &forced,
                &emitter.generator_handlers_for(&schema),
                &emitter.code_resources_for(&schema).unwrap(),
            );
            let error = emitter.emit(&projected, &authority).unwrap_err();
            assert_eq!(error.code().as_str(), "typescript_emitter_name_collision");
            assert!(error.to_string().contains(target_name));
        }
    }

    const COLLIDING_FUNCTION: &str = r#"
functions:
  define-ordered-model:
    parameters:
      - { name: person, type: person }
    returns: { scalar: string }
    body:
      typeql: |-
        match
          $person has tag $tag-attribute;
          let $tag = $tag-attribute;
        return first $tag;
"#;
    let ordered_source = format!("{ORDERED_SOURCE}{COLLIDING_FUNCTION}");
    let (ordered_schema, ordered_authority) = resolved(&ordered_source);
    let ordered_projection = projection(
        &ordered_schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &emitter.generator_handlers_for(&ordered_schema),
        &emitter.code_resources_for(&ordered_schema).unwrap(),
    );
    // A schema function named like a runtime export is escaped, not refused.
    assert_eq!(
        ordered_projection
            .functions()
            .values()
            .map(|function| function.target_name().as_str())
            .collect::<Vec<_>>(),
        ["defineOrderedModel_"]
    );
    emitter
        .emit(&ordered_projection, &ordered_authority)
        .unwrap();

    let unordered_source = format!("{UNORDERED_SOURCE}{COLLIDING_FUNCTION}");
    let (unordered_schema, unordered_authority) = resolved(&unordered_source);
    let unordered_projection = projection(
        &unordered_schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &emitter.generator_handlers_for(&unordered_schema),
        &emitter.code_resources_for(&unordered_schema).unwrap(),
    );
    // A schema function named like a runtime export is escaped, not refused.
    assert_eq!(
        unordered_projection
            .functions()
            .values()
            .map(|function| function.target_name().as_str())
            .collect::<Vec<_>>(),
        ["defineOrderedModel_"]
    );
    emitter
        .emit(&unordered_projection, &unordered_authority)
        .unwrap();
}

#[test]
fn unordered_schema_aware_evidence_uses_the_same_native_fixed_resources() {
    let (schema, authority) = resolved(UNORDERED_SOURCE);

    let python = PythonEmitter::new();
    assert_eq!(
        python.generator_handlers_for(&schema),
        python.generator_handlers()
    );
    assert_eq!(
        python.code_resources_for(&schema).unwrap(),
        python.code_resources().unwrap()
    );
    let python_projection = projection(
        &schema,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &python.generator_handlers_for(&schema),
        &python.code_resources_for(&schema).unwrap(),
    );
    let python_package = python.emit(&python_projection, &authority).unwrap();
    assert_eq!(
        python_package.get("_runtime.py").unwrap(),
        include_bytes!("../src/python/runtime.py")
    );
    assert_eq!(
        python_package.get("_runtime.pyi").unwrap(),
        include_bytes!("../src/python/runtime.pyi")
    );
    let python_models = std::str::from_utf8(python_package.get("_models.py").unwrap()).unwrap();
    assert!(python_models.contains("_install_runtime_projection("));
    assert!(
        python_models
            .contains("from ._authority import SCHEMA_AUTHORITY_BYTES as _SCHEMA_AUTHORITY_BYTES")
    );
    let python_init = std::str::from_utf8(python_package.get("__init__.py").unwrap()).unwrap();
    assert!(
        python_init
            .contains("_open_migration_catalog(_SCHEMA_AUTHORITY_BYTES, history, _registry)")
    );

    let typescript = TypeScriptEmitter::new();
    assert_eq!(
        typescript.generator_handlers_for(&schema),
        typescript.generator_handlers()
    );
    assert_eq!(
        typescript.code_resources_for(&schema).unwrap(),
        typescript.code_resources().unwrap()
    );
    let typescript_projection = projection(
        &schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &typescript.generator_handlers_for(&schema),
        &typescript.code_resources_for(&schema).unwrap(),
    );
    let typescript_package = typescript.emit(&typescript_projection, &authority).unwrap();
    assert_eq!(
        typescript_package.get("src/runtime.ts").unwrap(),
        include_bytes!("../src/typescript/runtime.ts")
    );
    let typescript_models =
        std::str::from_utf8(typescript_package.get("src/models.ts").unwrap()).unwrap();
    assert!(typescript_models.contains("\n  defineOrderedModel as defineModel,\n"));
    assert!(typescript_models.contains("\n  type OrderedModelToken as ModelToken,\n"));
    let typescript_runtime =
        std::str::from_utf8(typescript_package.get("src/runtime.ts").unwrap()).unwrap();
    assert!(typescript_runtime.contains("ProjectedBatchUpdate"));
    assert!(typescript_runtime.contains("OrderedProjectedModelManager"));
    assert!(typescript_runtime.contains("ProjectedManagerComparison"));
    assert!(typescript_runtime.contains("ProjectedModelFilter"));
    assert!(typescript_runtime.contains("OrderedModelToken"));
    assert!(typescript_runtime.contains("insertManyProjected"));
    assert!(typescript_runtime.contains("putManyProjected"));
    assert!(typescript_runtime.contains("updateManyProjected"));
    assert!(typescript_runtime.contains("deleteManyProjected"));
    assert!(typescript_runtime.contains("projectedBatchMaterializer: materializeProjectedBatch"));
    assert!(typescript_runtime.contains("native.insertProjected<Complete>"));
    let typescript_index =
        std::str::from_utf8(typescript_package.get("src/index.ts").unwrap()).unwrap();
    assert!(typescript_index.contains("__installOrderedRuntimeProjectionPackage("));

    let rust = RustEmitter::new();
    assert_eq!(
        rust.generator_handlers_for(&schema),
        rust.generator_handlers()
    );
    assert_eq!(
        rust.code_resources_for(&schema).unwrap(),
        rust.code_resources().unwrap()
    );
    let rust_projection = projection(
        &schema,
        BindingTarget::Rust,
        &ProjectionConfig::rust(),
        &rust.generator_handlers_for(&schema),
        &rust.code_resources_for(&schema).unwrap(),
    );
    let rust_package = rust.emit(&rust_projection, &authority).unwrap();
    assert_eq!(
        rust_package.get("src/runtime.rs").unwrap(),
        include_bytes!("../src/rust/runtime.rs")
    );

    let c = CEmitter::new();
    assert_eq!(c.generator_handlers_for(&schema), c.generator_handlers());
    assert_eq!(
        c.code_resources_for(&schema).unwrap(),
        c.code_resources().unwrap()
    );
    let c_projection = projection(
        &schema,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new("legacy_codegen").unwrap()),
        &c.generator_handlers_for(&schema),
        &c.code_resources_for(&schema).unwrap(),
    );
    let c_package = c.emit(&c_projection, &authority).unwrap();
    let expected_cmake = std::str::from_utf8(include_bytes!("../src/c/CMakeLists.txt.in"))
        .unwrap()
        .replace("@TYPE_BRIDGE_C_SYMBOL_PREFIX@", "legacy_codegen");
    assert_eq!(
        c_package.get("CMakeLists.txt").unwrap(),
        expected_cmake.as_bytes()
    );
}

#[test]
#[ignore = "requires a built Node native addon and the TypeScript toolchain"]
fn ordered_typescript_hydration_uses_common_projected_validation() {
    const SOURCE: &str = r#"format: typebridge.schema/v2
attributes:
  tag:
    value:
      type: string
      regex: "^[a-z]+$"
entities:
  actor:
    abstract: true
    owns:
      tag:
        card: { min: 0, max: 4 }
        ordered: true
        distinct: true
  person:
    sub: actor
  group:
    sub: actor
relations:
  membership-base:
    abstract: true
    relates:
      participant:
        card: { min: 0, max: 4 }
        ordered: true
        distinct: true
  membership:
    sub: membership-base
  activity-link:
    relates:
      subject:
        card: { min: 0, max: 4 }
        ordered: true
        distinct: true
plays:
  person:
    membership-base:
      participant: { card: { min: 0, max: 4 } }
  group:
    membership-base:
      participant: { card: { min: 0, max: 4 } }
  membership:
    activity-link:
      subject: { card: { min: 0, max: 4 } }
"#;
    let (schema, authority) = resolved(SOURCE);
    let emitter = TypeScriptEmitter::new();
    let runtime_projection = projection(
        &schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &emitter.generator_handlers_for(&schema),
        &emitter.code_resources_for(&schema).unwrap(),
    );
    let package = emitter.emit(&runtime_projection, &authority).unwrap();
    let foreign_source = SOURCE.replace("relations:\n", "  foreign-marker: {}\nrelations:\n");
    let (foreign_schema, foreign_authority) = resolved(&foreign_source);
    let foreign_projection = projection(
        &foreign_schema,
        BindingTarget::TypeScript,
        &ProjectionConfig::typescript(),
        &emitter.generator_handlers_for(&foreign_schema),
        &emitter.code_resources_for(&foreign_schema).unwrap(),
    );
    let foreign_package = emitter
        .emit(&foreign_projection, &foreign_authority)
        .unwrap();
    let stage = Stage::new();
    let generated = stage.path().join("generated");
    let foreign = stage.path().join("foreign");
    write_package(&package, &generated);
    write_package(&foreign_package, &foreign);
    let node_package = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("node");
    let installed_node = stage
        .path()
        .join("node_modules")
        .join("@type-bridge")
        .join("node");
    fs::create_dir_all(&installed_node).unwrap();
    fs::copy(
        node_package.join("package.json"),
        installed_node.join("package.json"),
    )
    .unwrap();
    copy_tree(&node_package.join("dist"), &installed_node.join("dist"));
    copy_tree(
        &node_package.join("node_modules"),
        &installed_node.join("node_modules"),
    );
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            node_package
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("target")
        });
    let native_library = if cfg!(target_os = "windows") {
        "type_bridge_node.dll"
    } else if cfg!(target_os = "macos") {
        "libtype_bridge_node.dylib"
    } else {
        "libtype_bridge_node.so"
    };
    let adapter_artifact = target.join("debug").join(native_library);
    assert!(
        adapter_artifact.is_file(),
        "ordered Node hydration acceptance requires the debug contract-test-adapter artifact"
    );
    fs::copy(
        adapter_artifact,
        installed_node.join("type_bridge_node.node"),
    )
    .unwrap();

    for root in [&generated, &foreign] {
        checked_command(
            Command::new(node_package.join("node_modules/.bin/tsc"))
                .arg("--project")
                .arg(root.join("tsconfig.json")),
            "ordered generated TypeScript hydration package compile",
        );
    }

    fs::write(
        stage.path().join("hydrate.mjs"),
        r#"import assert from "node:assert/strict";
import crypto from "node:crypto";
import { createRequire } from "node:module";
import * as Local from "./generated/dist/index.js";
import * as Foreign from "./foreign/dist/index.js";

const require = createRequire(import.meta.url);
const { Iid, TypeBridgeError } = require("@type-bridge/node");
const Native = require("./node_modules/@type-bridge/node/type_bridge_node.node");

assert.equal("NodeProjectedFacadeProof" in Native, false);
assert.equal(
  Object.keys(Native).some((name) => name.includes("FacadeProof")),
  false,
);

const iidValue = (value) => {
  assert.ok(value instanceof Iid);
  return value.toString();
};
const diagnostic = (error) => {
  assert.ok(error instanceof TypeBridgeError, String(error));
  return { code: error.code, category: error.category, path: error.path, details: error.details };
};
// A stored value that breaks an input rule names the rule; other refusals of
// a stored value keep their own integrity code.
const rejects = (operation, code, memberKind) => {
  assert.throws(operation, (error) => {
    const value = diagnostic(error);
    assert.equal(value.category, "integrity");
    if (value.code === "stored_value_constraint_violation") {
      assert.equal(value.details.rule.value, code);
    } else {
      assert.equal(value.code, code);
    }
    assert.equal(value.path[0].kind, "type");
    if (memberKind !== undefined) assert.equal(value.path[1].kind, memberKind);
    return true;
  });
};

const canonical = (value) => {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value !== null && typeof value === "object") {
    return `{${Object.keys(value).sort()
      .map((key) => `${JSON.stringify(key)}:${canonical(value[key])}`).join(",")}}`;
  }
  return JSON.stringify(value);
};
// Seal `record` as a store keeps it, under the schema and profile of `like`.
const stored = (like, record) => {
  const { fingerprint: seal, ...envelope } = JSON.parse(Buffer.from(like).toString());
  envelope.record = record;
  const field = (text) => {
    const bytes = Buffer.from(text);
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(bytes.length));
    return Buffer.concat([length, bytes]);
  };
  const digest = crypto.createHash("sha256")
    .update("typebridge.fingerprint/v1\0")
    .update(field(seal.domain))
    .update(field(seal.canonicalization))
    .update("\x01") // a semantic profile follows
    .update(field(seal.semantic_profile))
    .update(field(canonical(envelope)))
    .digest("hex");
  return Buffer.from(canonical({ ...envelope, fingerprint: { ...seal, digest } }));
};
// Read back what a store keeps for `value` at `iid`, after `edit` changes the
// record. A stored relation embeds its stored entity players whole; a relation
// player stays a reference.
const kept = new Map();
const read = (model, value, iid, edit = () => {}) => {
  const like = model.encodeCreate(value);
  const { record } = JSON.parse(Buffer.from(like).toString());
  record.kind = record.kind.replace("_create", "_snapshot");
  record.iid = iid;
  for (const role of record.roles ?? []) {
    for (const player of role.member.values ?? []) {
      const known = kept.get(player.reference.iid);
      if (known !== undefined && player.reference.type.kind === "entity") {
        player.form = "complete";
        player.fields = known.fields;
      }
    }
  }
  edit(record);
  const decoded = model.decodeSnapshot(stored(like, record));
  kept.set(iid, record);
  return decoded;
};
const tags = (...values) => (record) => {
  record.fields[0].member.values = values.map((value) => ({ kind: "string", value }));
};

const person = read(Local.Person, Local.Person.create({ tag: [] }), "0xa1", tags("first", "second"));
assert.deepEqual(person.tag.map((value) => value.value), ["first", "second"]);
rejects(
  () => read(Local.Person, Local.Person.create({ tag: [] }), "0xa2", tags("first", "first")),
  "ordered_distinct_duplicate",
  "field",
);
rejects(
  () => read(Local.Person, Local.Person.create({ tag: [] }), "0xa4", tags("first", "INVALID")),
  "regex_constraint_violation",
  "field",
);

const group = read(Local.Group, Local.Group.create({ tag: [Local.Tag.create("group")] }), "0xa3");
const membership = read(
  Local.Membership,
  Local.Membership.create({ participant: [person, group] }),
  "0xb1",
);
assert.deepEqual(membership.participant.map((value) => iidValue(value.iid)), ["0xa1", "0xa3"]);
rejects(
  () => read(
    Local.Membership,
    Local.Membership.create({ participant: [person] }),
    "0xb2",
    (record) => {
      const { values } = record.roles[0].member;
      values.push(values[0]);
    },
  ),
  "ordered_distinct_duplicate",
  "role",
);
assert.throws(
  () => read(Local.Person, Local.Person.create({ tag: [] }), "person-a5"),
  (error) => {
    assert.ok(error instanceof TypeBridgeError);
    assert.equal(error.code, "projected_record_noncanonical_iid");
    assert.deepEqual(error.path, []);
    return true;
  },
);

const link = read(
  Local.ActivityLink,
  Local.ActivityLink.create({ subject: [Local.Membership.reference(new Iid("0xb1"), {})] }),
  "0xc1",
);
assert.equal(iidValue(link.subject[0].iid), "0xb1");
assert.throws(
  () => Local.Membership.reference("membership-bad", {}),
  { name: "TypeError", message: "Membership.reference iid must be an Iid" },
);

const foreignPerson = read(
  Foreign.Person,
  Foreign.Person.create({ tag: [Foreign.Tag.create("foreign")] }),
  "0xf1",
);
rejects(
  () => Local.Membership.create({ participant: [foreignPerson] }),
  "generated_token_package_mismatch",
  "role",
);
"#,
    )
    .unwrap();
    checked_command(
        Command::new("node").arg(stage.path().join("hydrate.mjs")),
        "ordered generated TypeScript common-validation hydration",
    );
}

#[test]
fn ordered_rust_construction_and_hydration_use_common_projected_validation() {
    const SOURCE: &str = r#"format: typebridge.schema/v2
attributes:
  tag: { value: string }
entities:
  actor:
    abstract: true
    owns:
      tag:
        card: { min: 0, max: 4 }
        ordered: true
        distinct: true
  person:
    sub: actor
relations:
  membership-base:
    abstract: true
    relates:
      participant:
        card: { min: 0, max: 4 }
        ordered: true
        distinct: true
  membership:
    sub: membership-base
plays:
  person:
    membership-base:
      participant: { card: { min: 0, max: 4 } }
"#;

    let (schema, authority) = resolved(SOURCE);
    let emitter = RustEmitter::new();
    let runtime_projection = projection(
        &schema,
        BindingTarget::Rust,
        &ProjectionConfig::rust(),
        &emitter.generator_handlers_for(&schema),
        &emitter.code_resources_for(&schema).unwrap(),
    );
    let package = emitter.emit(&runtime_projection, &authority).unwrap();
    let stage = Stage::new();
    let generated = stage.path().join("generated");
    let consumer = stage.path().join("consumer");
    write_package(&package, &generated);
    fs::create_dir_all(consumer.join("src")).unwrap();

    let rust_sdk = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("rust");
    let rust_path = rust_sdk.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        consumer.join("Cargo.toml"),
        format!(
            "[package]\nname=\"ordered-rust-validation\"\nversion=\"0.0.0\"\nedition=\"2024\"\npublish=false\n[dependencies]\ngenerated={{package=\"type-bridge-generated-schema\",path=\"../generated\",features=[\"test-harness\"]}}\ntype-bridge={{path=\"{rust_path}\",default-features=false,features=[\"test-harness\"]}}\n[patch.crates-io]\ntype-bridge={{path=\"{rust_path}\"}}\n[workspace]\n"
        ),
    )
    .unwrap();
    fs::write(
        consumer.join("src/main.rs"),
        r#"use generated::*;
use type_bridge::__codegen::{
    CanonicalDouble, HydratedPlayer, HydratedRow, IntoEncodedScalar,
    materialize_model_for_test,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let first = Tag::new("first")?;
    let second = Tag::new("second")?;
    use type_bridge::__codegen::IntoEncodedCreate;
    let person = Person::new().tag(vec![first.clone(), second.clone()]).into_encoded_create()?;
    assert_eq!(
        person.fields()[0].1.iter().map(|value| value.as_string().unwrap()).collect::<Vec<_>>(),
        ["first", "second"],
    );

    let error = Person::new().tag(vec![first.clone(), first.clone()]).build().unwrap_err();
    assert_eq!(error.code(), "ordered_distinct_duplicate");
    assert_eq!(error.field(), "entity:person.person:tag[1]");

    let first_player = PersonRef::from_iid(type_bridge::Iid::new("0xa")?)?;
    let second_player = PersonRef::from_iid(type_bridge::Iid::new("0xb")?)?;
    let membership = Membership::new().participant(vec![first_player.clone(), second_player]).into_encoded_create()?;
    assert_eq!(
        membership.roles()[0].1
            .iter()
            .map(|reference| reference.iid())
            .collect::<Vec<_>>(),
        [Some("0xa"), Some("0xb")],
    );
    let error =
        Membership::new().participant(vec![first_player.clone(), first_player]).build().unwrap_err();
    assert_eq!(error.code(), "ordered_distinct_duplicate");
    assert_eq!(
        error.field(),
        "relation:membership.membership-base:participant[1].entity:person"
    );

    // TypeDB has no ordered list write: a step write that sets an ordered
    // member is refused before IO, and one that leaves it unset is planned.
    use type_bridge::step::IntoPlan as _;
    Person::insert().explain()?;
    let refused = Person::insert().tag(["first"]).explain().unwrap_err();
    assert_eq!(refused.code().as_str(), "query_plan_ordered_collection_unsupported");

    let error = CanonicalDouble::try_new(f64::INFINITY).unwrap_err();
    assert_eq!((error.code().as_str(), error.field()), ("wrong_scalar_domain", ""));

    let duplicate_field_row = HydratedRow::new(
        Person::TYPE_ID_JSON,
        "0x1".to_owned(),
        vec![(
            Person::TAG.owns_id_json(),
            vec![
                first.value().into_encoded_scalar(),
                first.value().into_encoded_scalar(),
            ],
        )],
        vec![],
    );
    let error = materialize_model_for_test::<Person>(&duplicate_field_row).unwrap_err();
    assert_eq!(error.code(), "stored_value_constraint_violation");
    assert_eq!(error.field(), "entity:person.person:tag[1]");

    let duplicate_shape_row = HydratedRow::new(
        Person::TYPE_ID_JSON,
        "0x1".to_owned(),
        vec![
            (Person::TAG.owns_id_json(), vec![]),
            (Person::TAG.owns_id_json(), vec![]),
        ],
        vec![],
    );
    let error = materialize_model_for_test::<Person>(&duplicate_shape_row).unwrap_err();
    assert_eq!(error.code(), "duplicate_scalar_evidence");
    assert_eq!(error.field(), "");

    let wrong_domain_row = HydratedRow::new(
        Person::TYPE_ID_JSON,
        "0x1".to_owned(),
        vec![(Person::TAG.owns_id_json(), vec![1_i64.into_encoded_scalar()])],
        vec![],
    );
    let error = materialize_model_for_test::<Person>(&wrong_domain_row).unwrap_err();
    assert_eq!(error.code(), "wrong_scalar_domain");
    assert_eq!(error.field(), "tag[0]");

    let hydrated_player = HydratedPlayer::from_complete_row(HydratedRow::new(
        Person::TYPE_ID_JSON,
        "0xa".to_owned(),
        vec![],
        vec![],
    ));
    let duplicate_role_row = HydratedRow::new(
        Membership::TYPE_ID_JSON,
        "0x2".to_owned(),
        vec![],
        vec![(
            Membership::PARTICIPANT.role_id_json(),
            vec![hydrated_player.clone(), hydrated_player],
        )],
    );
    let error = materialize_model_for_test::<Membership>(&duplicate_role_row).unwrap_err();
    assert_eq!(error.code(), "stored_value_constraint_violation");
    assert_eq!(
        error.field(),
        "relation:membership.membership-base:participant[1].entity:person"
    );

    let accepted_role_row = HydratedRow::new(
        Membership::TYPE_ID_JSON,
        "0x2".to_owned(),
        vec![],
        vec![(
            Membership::PARTICIPANT.role_id_json(),
            vec![
                HydratedPlayer::from_complete_row(HydratedRow::new(
                    Person::TYPE_ID_JSON,
                    "0xa".to_owned(),
                    vec![],
                    vec![],
                )),
                HydratedPlayer::from_complete_row(HydratedRow::new(
                    Person::TYPE_ID_JSON,
                    "0xb".to_owned(),
                    vec![],
                    vec![],
                )),
            ],
        )],
    );
    let accepted_membership: Membership = materialize_model_for_test(&accepted_role_row)?;
    assert_eq!(
        accepted_membership.participant()
            .iter()
            .map(|person| person.iid().as_str())
            .collect::<Vec<_>>(),
        ["0xa", "0xb"],
    );

    let invalid_player_iid_row = HydratedRow::new(
        Membership::TYPE_ID_JSON,
        "0x2".to_owned(),
        vec![],
        vec![(
            Membership::PARTICIPANT.role_id_json(),
            vec![HydratedPlayer::from_complete_row(HydratedRow::new(
                Person::TYPE_ID_JSON,
                "person-a".to_owned(),
                vec![],
                vec![],
            ))],
        )],
    );
    let error = materialize_model_for_test::<Membership>(&invalid_player_iid_row).unwrap_err();
    assert_eq!(error.code(), "invalid_iid");
    assert_eq!(error.field(), "participant[0].iid");

    let accepted_row = HydratedRow::new(
        Person::TYPE_ID_JSON,
        "0x3".to_owned(),
        vec![(
            Person::TAG.owns_id_json(),
            vec![
                first.value().into_encoded_scalar(),
                second.value().into_encoded_scalar(),
            ],
        )],
        vec![],
    );
    let accepted: Person = materialize_model_for_test(&accepted_row)?;
    assert_eq!(accepted.iid().as_str(), "0x3");
    assert_eq!(
        accepted.tag().iter().map(|value| value.value().as_str()).collect::<Vec<_>>(),
        ["first", "second"],
    );

    let noncanonical_iid_row = HydratedRow::new(
        Person::TYPE_ID_JSON,
        "person-3".to_owned(),
        vec![(
            Person::TAG.owns_id_json(),
            vec![first.value().into_encoded_scalar()],
        )],
        vec![],
    );
    let error = materialize_model_for_test::<Person>(&noncanonical_iid_row).unwrap_err();
    assert_eq!(error.code(), "invalid_iid");
    assert_eq!(error.field(), "iid");
    Ok(())
}
"#,
    )
    .unwrap();

    checked_command(
        Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .arg("run")
            .arg("--quiet")
            .arg("--offline")
            .arg("--manifest-path")
            .arg(consumer.join("Cargo.toml"))
            .env(
                "CARGO_TARGET_DIR",
                test_build_target("ordered-rust-projected", &workspace_target()),
            ),
        "ordered generated Rust common-validation consumer",
    );

    let foreign_generated = stage.path().join("foreign-generated");
    write_package(&package, &foreign_generated);
    let foreign_manifest = foreign_generated.join("Cargo.toml");
    let foreign_manifest_source = fs::read_to_string(&foreign_manifest).unwrap();
    fs::write(
        &foreign_manifest,
        foreign_manifest_source.replace(
            "name = \"type-bridge-generated-schema\"",
            "name = \"type-bridge-generated-schema-foreign\"",
        ),
    )
    .unwrap();
    let foreign_consumer = stage.path().join("foreign-consumer");
    fs::create_dir_all(foreign_consumer.join("src")).unwrap();
    fs::write(
        foreign_consumer.join("Cargo.toml"),
        format!(
            "[package]\nname=\"ordered-rust-foreign-fence\"\nversion=\"0.0.0\"\nedition=\"2024\"\npublish=false\n[dependencies]\nschema_a={{package=\"type-bridge-generated-schema\",path=\"../generated\"}}\nschema_b={{package=\"type-bridge-generated-schema-foreign\",path=\"../foreign-generated\"}}\ntype-bridge={{path=\"{rust_path}\",default-features=false}}\n[patch.crates-io]\ntype-bridge={{path=\"{rust_path}\"}}\n[workspace]\n"
        ),
    )
    .unwrap();
    fs::write(
        foreign_consumer.join("src/main.rs"),
        r#"fn foreign_package_value(player: schema_b::PersonRef) {
    let _ = schema_a::Membership::new().participant(vec![player]).build();
}

fn main() {}
"#,
    )
    .unwrap();
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .arg("check")
        .arg("--quiet")
        .arg("--offline")
        .arg("--manifest-path")
        .arg(foreign_consumer.join("Cargo.toml"))
        .env(
            "CARGO_TARGET_DIR",
            test_build_target("ordered-rust-projected", &workspace_target()),
        )
        .output()
        .unwrap();
    assert!(!output.status.success(), "foreign ordered package compiled");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("type_bridge_generated_schema_foreign::PersonRef")
            && stderr.contains("type_bridge_generated_schema::PersonRef")
            && stderr.contains("type_bridge_generated_schema::MembershipNew::participant"),
        "foreign package rejection did not preserve nominal identities:\n{stderr}",
    );
}
