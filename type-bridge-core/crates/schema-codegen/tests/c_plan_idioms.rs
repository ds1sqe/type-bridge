//! Generated nominal plan wrappers compile as C17 and C++17.
use std::fs;
use std::path::Path;
use std::process::Command;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::projection::{BindingTarget, CSymbolPrefix, ProjectionConfig};
use type_bridge_contract::schema::DocumentId;
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
use type_bridge_schema_codegen::{CEmitter, GeneratedPackage};
mod support;
use support::{Stage, runtime_include, write_package};

fn package(source: &str, config: ProjectionConfig) -> Result<GeneratedPackage, Diagnostic> {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("plan.yaml").unwrap(), source)]).unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let resolved = resolve(
        &declared,
        &type_bridge_contract::fingerprint::SemanticProfileId::new(support::TEST_PROFILE).unwrap(),
    )
    .unwrap();
    let emitter = CEmitter::new();
    let projection = project(
        &resolved,
        BindingTarget::C,
        &config,
        &emitter.generator_handlers_for(&resolved),
        &emitter.code_resources_for(&resolved).unwrap(),
    )
    .unwrap();
    emitter.emit(&projection, &support::authority(source))
}

#[test]
fn single_player_role_inputs_reject_a_different_nominal_model() {
    let generated = package(
        include_str!("acceptance/schema-plan-idioms.yaml"),
        ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
    )
    .unwrap();
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let consumer = stage.path().join("wrong-player.c");
    fs::write(&consumer, "#include <acme/models.h>\nvoid wrong(acme_item_handle_t item) { acme_purchase_link_t links; memset(&links, 0, sizeof(links)); links.buyer = item; (void)links; }\n").unwrap();
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let output = Command::new(compiler)
            .args([
                "-x",
                language,
                &format!("-std={standard}"),
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "-I",
            ])
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(&consumer)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "{compiler} admitted an item in the account-only buyer role"
        );
    }
}

#[test]
fn readable_fields_and_helper_members_remain_distinct() {
    let source = "format: typebridge.schema/v2\nattributes:\n  stock: {value: integer}\n  plan-stock: {value: integer}\n  plan_stock: {value: integer}\n  has-stock: {value: integer}\nentities:\n  item:\n    owns:\n      stock: {card: {min: 0, max: 1}}\n      plan-stock: {card: 1}\n      plan_stock: {card: 1}\n      has-stock: {card: 1}\n";
    let generated = package(
        source,
        ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
    )
    .unwrap();
    let header = &header_text(&generated, "acme");
    for symbol in [
        "acme_item_plan_stock",
        "acme_item_plan_stock_2",
        "acme_item_plan_stock_3",
        "has_stock",
        "has_stock_2",
    ] {
        assert!(header.contains(symbol), "missing {symbol}");
    }
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let source = stage.path().join("names.c");
    fs::write(&source, "#include <acme/models.h>\nvoid named(void) { acme_item_values_t row; memset(&row, 0, sizeof(row)); row.stock = 0; row.has_stock = true; row.has_stock_2 = 1; row.plan_stock_2 = 2; row.plan_stock_3 = 3; (void)row; }\n").unwrap();
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let output = Command::new(compiler)
            .args([
                "-x",
                language,
                &format!("-std={standard}"),
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "-I",
            ])
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn plan_helpers_yield_to_explicit_model_names() {
    use type_bridge_contract::id::{TypeId, TypeKind};
    let source = "format: typebridge.schema/v2\nattributes:\n  stock: {value: integer}\nentities:\n  item: {}\n  other:\n    owns:\n      stock: {card: 1}\n";
    let config = ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap())
        .with_type_name_override(
            TypeId::new(TypeKind::Entity, "item").unwrap(),
            "acme_other_plan_stock",
        )
        .unwrap();
    let generated = package(source, config).unwrap();
    let header = &header_text(&generated, "acme");
    assert!(header.contains("acme_other_plan_stock_model"));
    assert!(header.contains("acme_other_plan_stock_2("));
}

#[test]
fn row_header_collisions_escape_only_the_view_payload_members() {
    let source = "format: typebridge.schema/v2\nattributes:\n  kind: {value: integer}\n  deleted: {value: integer}\nentities:\n  item:\n    owns:\n      kind: {card: 1}\n      deleted: {card: 1}\n";
    let generated = package(
        source,
        ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
    )
    .unwrap();
    let header = &header_text(&generated, "acme");
    assert!(header.contains("int64_t kindzk;") && header.contains("int64_t deletedzk;"));
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let consumer = stage.path().join("row-headers.c");
    fs::write(&consumer, "#include <acme/models.h>\nvoid probe(void) { acme_item_values_t value; memset(&value, 0, sizeof(value)); value.kind = 1; value.deleted = 2; (void)&acme_item_kind; (void)&acme_item_deleted; (void)value; }\n").unwrap();
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let output = Command::new(compiler)
            .args([
                "-x",
                language,
                &format!("-std={standard}"),
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "-I",
            ])
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(&consumer)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn authoring_keyword_members_are_lossless_in_c_and_cpp() {
    let source = "format: typebridge.schema/v2\nattributes:\n  class: {value: integer}\n  int: {value: integer}\n  operator: {value: integer}\n  classz: {value: integer}\n  new: {value: integer}\n  \"RAND_MAX\": {value: integer}\n  \"SIZE_MAX\": {value: integer}\n  \"INT64_MAX\": {value: integer}\n  \"NULL\": {value: integer}\n  \"bool\": {value: integer}\n  \"offsetof\": {value: integer}\n  \"typeof\": {value: integer}\n  \"char8_t\": {value: integer}\nentities:\n  item:\n    owns:\n      class: {card: 1}\n      int: {card: 1}\n      operator: {card: 1}\n      classz: {card: 1}\n      new: {card: 1}\n      \"RAND_MAX\": {card: 1}\n      \"SIZE_MAX\": {card: 1}\n      \"INT64_MAX\": {card: 1}\n      \"NULL\": {card: 1}\n      \"bool\": {card: 1}\n      \"offsetof\": {card: 1}\n      \"typeof\": {card: 1}\n      \"char8_t\": {card: 1}\n";
    let generated = package(
        source,
        ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
    )
    .unwrap();
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let consumer = stage.path().join("keywords.c");
    fs::write(&consumer, "#include <acme/models.h>\nvoid keywords(type_bridge_plan_builder_t *p, acme_item_handle_t h) { acme_item_values_t v; acme_item_set_t s; memset(&v, 0, sizeof(v)); memset(&s, 0, sizeof(s)); v.classzk = 1; v.intzk = 2; v.operatorzk = 3; v.classz = 4; v.newzk = 5; v.RAND_MAXzk = 1; v.SIZE_MAXzk = 1; v.INT64_MAXzk = 1; v.NULLzk = 1; v.boolzk = 1; v.offsetofzk = 1; v.typeofzk = 1; v.char8_tzk = 1;  tb_step_t step; s.classzk = tb_integer_64(1); (void)acme_item_set(p, h, &s, &step); (void)acme_item_plan_class(p, h); (void)v; }\n").unwrap();
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let output = Command::new(compiler)
            .args([
                "-x",
                language,
                &format!("-std={standard}"),
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "-I",
            ])
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(&consumer)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn runtime_short_aliases_refuse_only_actual_generated_collisions() {
    use type_bridge_contract::id::{TypeId, TypeKind};
    let source = "format: typebridge.schema/v2\nentities:\n  item: {}\n";
    let prefix = || ProjectionConfig::c(CSymbolPrefix::new("tb").unwrap());
    assert!(package(source, prefix()).is_ok());
    for name in [
        "tb_integer_64",
        "tb_integer_64_t",
        "tb_integer_64_none",
        "tb_cond",
        "tb_string_contains",
        "tb_string_starts_with",
        "tb_string_ends_with",
        "tb_string_like",
    ] {
        let config = prefix()
            .with_type_name_override(TypeId::new(TypeKind::Entity, "item").unwrap(), name)
            .unwrap();
        let error = match package(source, config) {
            Err(error) => error,
            Ok(_) => panic!("runtime identifier {name} must not be shadowed"),
        };
        assert_eq!(
            error.code().as_str(),
            "c_emitter_generated_symbol_collision"
        );
    }
}

#[test]
fn wide_model_handles_have_the_same_pinned_layout() {
    let mut source = String::from("format: typebridge.schema/v2\nattributes:\n");
    for index in 0..140 {
        source.push_str(&format!("  a{index}: {{value: integer}}\n"));
    }
    source.push_str("entities:\n  item:\n    owns:\n");
    for index in 0..140 {
        source.push_str(&format!("      a{index}: {{card: 1}}\n"));
    }
    let generated = package(
        &source,
        ProjectionConfig::c(CSymbolPrefix::new("wide").unwrap()),
    )
    .unwrap();
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let consumer = stage.path().join("layout.c");
    fs::write(&consumer, "#include <wide/models.h>\n").unwrap();
    let header = &header_text(&generated, "wide");
    assert!(header.contains("uint32_t model_ordinal; } wide_item_handle_t;"));
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let output = Command::new(compiler)
            .args([
                &format!("-std={standard}"),
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "-I",
            ])
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .args(["-x", language])
            .arg(&consumer)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{compiler}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// Ordered models get the step layer's single writes like every other
/// constructible model, with no member for the ordered list or role (steps
/// write none); the legacy recording layer keeps no constructor for them.
#[test]
fn ordered_models_insert_on_steps_without_their_ordered_members() {
    for (source, steps, legacy, ordered) in [
        (
            include_str!("acceptance/schema-plan-ordered-roles.yaml"),
            &[
                "acme_team_insert(",
                "acme_team_put(",
                "acme_team_insert_many(",
                "acme_team_put_many(",
            ][..],
            &[
                "acme_team_insert_t",
                "acme_team_link_t",
                "acme_team_unlink_t",
            ][..],
            &[("acme_team_values_t", "member")][..],
        ),
        (
            include_str!("acceptance/schema-ordered.yaml"),
            &[
                "acme_person_insert(",
                "acme_person_put(",
                "acme_membership_insert(",
                "acme_membership_put(",
            ][..],
            &[
                "acme_person_insert_t",
                "acme_person_plan_bind_rows",
                "acme_membership_insert_t",
                "acme_membership_link_t",
            ][..],
            &[
                ("acme_person_values_t", "tag"),
                ("acme_membership_values_t", "member"),
            ][..],
        ),
    ] {
        let generated = package(
            source,
            ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
        )
        .unwrap();
        let header = &header_text(&generated, "acme");
        for symbol in steps {
            assert!(header.contains(symbol), "missing step write: {symbol}");
        }
        for symbol in legacy {
            assert!(
                !header.contains(symbol),
                "legacy ordered constructor: {symbol}"
            );
        }
        for (values, member) in ordered {
            let body = header
                .split(&format!("typedef struct {values} {{"))
                .nth(1)
                .and_then(|rest| rest.split('}').next())
                .unwrap_or_else(|| panic!("{values} is emitted"));
            assert!(
                !body.contains(member),
                "{values} carries ordered {member}: {body}"
            );
        }
    }
}

#[test]
fn root_and_player_view_names_participate_in_the_clash_check() {
    use type_bridge_contract::id::{TypeId, TypeKind};
    let source = "format: typebridge.schema/v2\nentities:\n  item: {}\n  other: {}\n";
    for suffix in [
        "plan_view_t",
        "plan_player_view_t",
        "plan_exact_view_t",
        "plan_player_exact_view_t",
    ] {
        let config = ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap())
            .with_type_name_override(
                TypeId::new(TypeKind::Entity, "other").unwrap(),
                format!("acme_item_{suffix}"),
            )
            .unwrap();
        let generated = package(source, config).unwrap();
        let header = &header_text(&generated, "acme");
        assert!(header.contains(&format!("acme_item_{suffix}_model")));
        assert!(header.contains(&format!("acme_item_2_{suffix}")));
    }
}

#[test]
fn cyclic_relation_player_views_are_nonrecursive_and_compile_in_c_and_cpp() {
    let source = "format: typebridge.schema/v2\nattributes:\n  id: { value: string }\nrelations:\n  node:\n    owns:\n      id: { key: true }\n    relates:\n      next: { card: { min: 0, max: 3 } }\nplays:\n  node:\n    node: [next]\n";
    let generated = package(
        source,
        ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
    )
    .unwrap();
    let header = &header_text(&generated, "acme");
    assert!(header.contains("acme_node_plan_player_view_t"));
    assert!(header.contains("const acme_node_plan_next_player_view_t * next;"));
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let consumer = stage.path().join("cyclic.c");
    fs::write(&consumer, "#include <acme/models.h>\nvoid inspect(const acme_node_plan_view_t *node) { size_t i; for (i = 0u; i < node->next_count; ++i) { const acme_node_plan_player_view_t *player = &node->next[i]; const char *id = player->id; bool present = player->has_id; (void)id; (void)present; (void)player->iid; (void)player->deleted; } }\n").unwrap();
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let output = Command::new(compiler)
            .args([
                "-x",
                language,
                &format!("-std={standard}"),
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "-I",
            ])
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(&consumer)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{compiler}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn cross_binding_comparisons_check_the_scalar_type() {
    let generated = package(
        include_str!("acceptance/schema-plan-idioms.yaml"),
        ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
    )
    .unwrap();
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let header = "#include <acme/models.h>\n";
    let positive = stage.path().join("price-left.c");
    fs::write(&positive, format!("{header}tb_cond_t ok(type_bridge_plan_builder_t *p, acme_item_handle_t item, acme_account_handle_t buyer) {{ (void)acme_item_plan_item_id(p, item); return tb_integer_64_le(acme_item_plan_price(p, item), acme_account_plan_balance(p, buyer)); }}\n")).unwrap();
    let negative = stage.path().join("wrong-scalar.c");
    fs::write(&negative, format!("{header}tb_cond_t wrong(type_bridge_plan_builder_t *p, acme_item_handle_t item, acme_account_handle_t buyer) {{ return tb_integer_64_le(acme_item_plan_item_id(p, item), acme_account_plan_balance(p, buyer)); }}\n")).unwrap();
    let wrong_owner = stage.path().join("wrong-owner.c");
    fs::write(&wrong_owner, format!("{header}tb_cond_t wrong(type_bridge_plan_builder_t *p, acme_account_handle_t buyer) {{ return tb_integer_64_eq(acme_item_plan_price(p, buyer), tb_integer_64(1)); }}\n")).unwrap();
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let check = |source: &Path| {
            Command::new(compiler)
                .args([
                    "-x",
                    language,
                    &format!("-std={standard}"),
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fsyntax-only",
                    "-I",
                ])
                .arg(runtime_include())
                .arg("-I")
                .arg(stage.path().join("include"))
                .arg(source)
                .output()
                .unwrap()
        };
        let accepted = check(&positive);
        assert!(
            accepted.status.success(),
            "{compiler}: {}",
            String::from_utf8_lossy(&accepted.stderr)
        );
        let refused_owner = check(&wrong_owner);
        assert!(
            !refused_owner.status.success(),
            "{compiler} accepted a price on the wrong owner"
        );
        assert!(
            String::from_utf8_lossy(&refused_owner.stderr).contains("acme_item_plan_price"),
            "{compiler}: {}",
            String::from_utf8_lossy(&refused_owner.stderr)
        );
        let refused = check(&negative);
        assert!(
            !refused.status.success(),
            "{compiler} compared a string field with an integer field"
        );
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("tb_integer_64_le"),
            "{compiler}: {}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
}

#[test]
fn an_abstract_binding_plays_a_role_as_typedb_has_it() {
    // Person and robot are actors and both are members, so an actor binding
    // links as a member. A robot plays no employee: TypeDB narrows an actor
    // binding to the persons in a condition, and refuses to write it as an
    // employee (INF4), so that write takes a person only.
    let generated = package(
        "format: typebridge.schema/v2
attributes:
  name: { value: string }
entities:
  actor: { abstract: true, owns: { name: { key: true } } }
  person: { sub: actor }
  robot: { sub: actor }
relations:
  membership: { relates: { member: { card: 1 } } }
  employment: { relates: { employee: { card: 1 } } }
plays:
  person: { membership: [member], employment: [employee] }
  robot: { membership: [member] }
",
        ProjectionConfig::c(CSymbolPrefix::new("acme").unwrap()),
    )
    .unwrap();
    let stage = Stage::new();
    write_package(&generated, stage.path());
    let header = "#include <acme/models.h>\n";
    let positive = stage.path().join("actor-member.c");
    fs::write(&positive, format!("{header}type_bridge_status_t link(type_bridge_plan_builder_t *p, acme_membership_handle_t m, acme_actor_handle_t actor, tb_step_t *step) {{ acme_membership_plan_member_player_t player; player.actor = actor; return acme_membership_link_member(p, m, player, step); }}
tb_cond_t member(type_bridge_plan_builder_t *p, acme_membership_handle_t m, acme_actor_handle_t actor) {{ acme_membership_plan_member_player_t player; player.actor = actor; return acme_membership_links_member(p, m, player); }}
tb_cond_t employee(type_bridge_plan_builder_t *p, acme_employment_handle_t e, acme_actor_handle_t actor) {{ acme_employment_plan_employee_match_t player; player.actor = actor; return acme_employment_links_employee(p, e, player); }}\n")).unwrap();
    let negative = stage.path().join("actor-employee.c");
    fs::write(&negative, format!("{header}type_bridge_status_t wrong(type_bridge_plan_builder_t *p, acme_employment_handle_t e, acme_actor_handle_t actor, tb_step_t *step) {{ return acme_employment_link_employee(p, e, actor, step); }}\n")).unwrap();
    for (compiler, language, standard) in [("cc", "c", "c17"), ("c++", "c++", "c++17")] {
        let check = |source: &Path| {
            Command::new(compiler)
                .args([
                    "-x",
                    language,
                    &format!("-std={standard}"),
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fsyntax-only",
                    "-I",
                ])
                .arg(runtime_include())
                .arg("-I")
                .arg(stage.path().join("include"))
                .arg(source)
                .output()
                .unwrap()
        };
        let accepted = check(&positive);
        assert!(
            accepted.status.success(),
            "{compiler}: {}",
            String::from_utf8_lossy(&accepted.stderr)
        );
        let refused = check(&negative);
        assert!(
            !refused.status.success(),
            "{compiler} wrote an actor binding as an employee"
        );
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("acme_employment_link_employee"),
            "{compiler}: {}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
}

/// The generated header text, `models.h`.
fn header_text(package: &GeneratedPackage, prefix: &str) -> String {
    let path = format!("include/{prefix}/models.h");
    std::str::from_utf8(package.get(&path).expect("generated header exists"))
        .expect("generated header is UTF-8")
        .to_owned()
}
