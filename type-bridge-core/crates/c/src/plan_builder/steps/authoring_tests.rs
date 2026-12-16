//! The typed C carriers retain their recording's identities and first error.
use super::*;
use crate::plan_builder::idioms::*;
use crate::test_support::{byte_view, model_token, package, package_from_source};
use type_bridge_contract::id::{AttributeId, TypeKind};
use type_bridge_contract::migration_assertion::BindingId;

fn root(b: &mut TypeBridgePlanBuilder, name: &str, attribute: &str) -> (u32, u32) {
    let p = if name == "item" {
        super::tests::item_package()
    } else {
        package("condition")
    };
    b.package = Some(Arc::clone(p.state()));
    let (model, [field]) = super::tests::model(b, &p, name, [attribute]);
    let mut thing = u32::MAX;
    // SAFETY: the plan and output are disjoint and live.
    assert_eq!(
        unsafe { type_bridge_plan_step_thing(b, TYPE_BRIDGE_PLAN_STEP_EXACT, model, &mut thing) },
        TypeBridgeStatus::Ok
    );
    (thing, field)
}

#[test]
fn step_subtraction_of_literals_retains_the_first_constructor_error() {
    let mut b = TypeBridgePlanBuilder::new();
    // SAFETY: literals have no borrowed storage.
    unsafe {
        let poison = type_bridge_plan_integer_64_sub(
            type_bridge_plan_integer_64_literal(2),
            type_bridge_plan_integer_64_literal(1),
        );
        assert!(b.error.is_none());
        let mut value = u32::MAX;
        for carrier in [poison, type_bridge_plan_integer_64_literal(1)] {
            assert_eq!(
                type_bridge_plan_integer_64_step_value(&mut b, carrier, &mut value),
                TypeBridgeStatus::Ok
            );
            let error = b.error.as_ref().unwrap();
            assert_eq!(error.code().as_str(), "c_plan_constructor_missing_builder");
            assert_eq!(
                error.message().as_str(),
                "tb_integer_64_sub: no operand carried a builder"
            );
        }
    }
}

#[test]
fn typed_step_reads_share_a_field_and_forward_arithmetic() {
    let mut b = TypeBridgePlanBuilder::new();
    let (thing, field) = root(&mut b, "item", "stock");
    // SAFETY: all carriers belong to this live plan.
    unsafe {
        let first = type_bridge_plan_integer_64_step_field(&mut b, thing, field);
        let second = type_bridge_plan_integer_64_step_field(&mut b, thing, field);
        let condition =
            type_bridge_plan_integer_64_gt(first, type_bridge_plan_integer_64_literal(0));
        let mut refined = u32::MAX;
        assert_eq!(
            type_bridge_plan_step_thing_and(&mut b, thing, condition, &mut refined),
            TypeBridgeStatus::Ok
        );
        // Count the matched bindings before arithmetic adds its result.
        let recorded = b
            .step_thing(refined)
            .unwrap()
            .step()
            .count()
            .record()
            .unwrap();
        assert!(
            recorded
                .builder
                .contains_binding(BindingId::new(1).unwrap())
        );
        assert!(
            !recorded
                .builder
                .contains_binding(BindingId::new(2).unwrap())
        );
        let expr = type_bridge_plan_integer_64_sub(second, type_bridge_plan_integer_64_literal(1));
        let mut value = u32::MAX;
        assert_eq!(
            type_bridge_plan_integer_64_step_value(&mut b, expr, &mut value),
            TypeBridgeStatus::Ok
        );
        let mut step = TypeBridgePlanStep::default();
        assert_eq!(
            type_bridge_plan_step_set(&mut b, refined, &field, &value, 1, &mut step),
            TypeBridgeStatus::Ok
        );
        assert!(b.error.is_none());
        let update = b.step_of(step).unwrap().unwrap().count().record().unwrap();
        assert!(update.builder.contains_binding(BindingId::new(2).unwrap()));
        assert_eq!(b.steps.conditions.len(), 1);
    }
}

#[test]
fn foreign_step_operands_and_unknown_fields_fail_at_construction() {
    let mut a = TypeBridgePlanBuilder::new();
    let mut b = TypeBridgePlanBuilder::new();
    let (owner, field) = root(&mut a, "item", "stock");
    let (other, attribute) = root(&mut b, "item", "stock");
    // SAFETY: both independent builders outlive every carrier here.
    unsafe {
        let left = type_bridge_plan_integer_64_step_field(&mut a, owner, field);
        let right = type_bridge_plan_integer_64_step_field(&mut b, other, attribute);
        let _ = type_bridge_plan_integer_64_sub(left, right);
        assert_eq!(a.error.unwrap().code().as_str(), "plan_context_missing");
        assert_eq!(a.steps.values.len(), 1);
        assert!(b.error.is_none());
        type_bridge_plan_integer_64_step_field(&mut b, u32::MAX, attribute);
        assert_eq!(
            b.error.unwrap().code().as_str(),
            "c_plan_builder_id_unknown"
        );
    }
}

#[test]
fn selected_string_limits_apply_to_step_literals() {
    use type_bridge_contract::limits::QueryLimits;
    let text = "x".repeat(MAX_CANONICAL_STRING_BYTES + 1);
    let mut selected = QueryLimits::CANONICAL;
    selected.codec.max_string_bytes = text.len();
    selected.codec.max_bytes = selected.codec.max_bytes.max(text.len());
    for limits in [QueryLimits::CANONICAL, selected] {
        let mut b = TypeBridgePlanBuilder::new();
        b.core = PlanBuilder::with_limits(limits);
        let literal = type_bridge_plan_string_literal(byte_view(text.as_bytes()));
        let mut id = u32::MAX;
        // SAFETY: text outlives literal consumption.
        assert_eq!(
            unsafe { type_bridge_plan_string_step_value(&mut b, literal, &mut id) },
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            b.error.is_none(),
            limits.codec.max_string_bytes == text.len()
        );
    }
}

#[test]
fn step_text_and_boolean_literals_validate_only_on_consumption() {
    let mut b = TypeBridgePlanBuilder::new();
    let bad = type_bridge_plan_string_literal(byte_view(&[0xff]));
    assert!(b.error.is_none());
    let mut id = u32::MAX;
    // SAFETY: the invalid UTF-8 byte is readable, and the Boolean is by value.
    unsafe {
        assert_eq!(
            type_bridge_plan_string_step_value(&mut b, bad, &mut id),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            b.error.unwrap().code().as_str(),
            "c_plan_builder_value_invalid"
        );
        let mut b = TypeBridgePlanBuilder::new();
        let bad = type_bridge_plan_bool_literal(2);
        assert!(b.error.is_none());
        assert_eq!(
            type_bridge_plan_bool_step_value(&mut b, bad, &mut id),
            TypeBridgeStatus::Ok
        );
        assert_eq!(b.error.unwrap().code().as_str(), "wrong_scalar_domain");
    }
}

#[test]
fn step_literal_only_string_comparison_names_its_constructor() {
    let mut b = TypeBridgePlanBuilder::new();
    let (person, _) = root(&mut b, "person", "identifier");
    let empty = type_bridge_plan_string_literal(byte_view(b""));
    // SAFETY: empty literals borrow no bytes. The plan is live.
    unsafe {
        let poison = type_bridge_plan_string_gt(empty, empty);
        let mut out = u32::MAX;
        assert_eq!(
            type_bridge_plan_step_thing_and(&mut b, person, poison, &mut out),
            TypeBridgeStatus::Ok
        );
    }
    assert_eq!(
        b.error.unwrap().message().as_str(),
        "tb_string_gt: no operand carried a builder"
    );
}

#[test]
fn empty_step_assignments_omit_values_and_nonfinite_doubles_are_sticky() {
    let mut b = TypeBridgePlanBuilder::new();
    let (owner, field) = root(&mut b, "item", "price");
    let mut step = TypeBridgePlanStep::default();
    // SAFETY: no fields or values are read for zero assignments.
    unsafe {
        assert_eq!(
            type_bridge_plan_step_set(&mut b, owner, ptr::null(), ptr::null(), 0, &mut step),
            TypeBridgeStatus::Ok
        );
        assert!(b.error.is_none() && b.steps.values.is_empty());
        let mut id = u32::MAX;
        assert_eq!(
            type_bridge_plan_double_64_step_value(
                &mut b,
                type_bridge_plan_double_64_literal(f64::NAN),
                &mut id
            ),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_plan_step_set(&mut b, owner, &field, &id, 1, &mut step),
            TypeBridgeStatus::Ok
        );
        assert_eq!(b.error.unwrap().code().as_str(), "wrong_scalar_domain");
    }
}

#[test]
fn step_string_conditions_match_core_plan_bytes() {
    let package = package("string_ops");
    let authority = &package.state()._authority;
    let functions = [
        (
            type_bridge_plan_string_contains
                as unsafe extern "C" fn(
                    TypeBridgePlanString,
                    TypeBridgePlanString,
                ) -> TypeBridgePlanCondition,
            ValueComparator::Contains,
        ),
        (
            type_bridge_plan_string_starts_with,
            ValueComparator::StartsWith,
        ),
        (type_bridge_plan_string_ends_with, ValueComparator::EndsWith),
        (type_bridge_plan_string_like, ValueComparator::Like),
    ];
    for (constructor, comparator) in functions {
        let mut b = TypeBridgePlanBuilder::new();
        let (person, field) = root(&mut b, "person", "identifier");
        let mut step = TypeBridgePlanStep::default();
        // SAFETY: the field and literal remain live through consumption.
        unsafe {
            let left = type_bridge_plan_string_step_field(&mut b, person, field);
            let cond = constructor(left, type_bridge_plan_string_literal(byte_view(b"ada")));
            let mut refined = u32::MAX;
            assert_eq!(
                type_bridge_plan_step_thing_and(&mut b, person, cond, &mut refined),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_plan_step_of(&mut b, refined, &mut step),
                TypeBridgeStatus::Ok
            );
        }
        let raw = Thing::exact(TypeId::new(TypeKind::Entity, "person").unwrap());
        let left = raw.field(AttributeId::new("identifier").unwrap());
        let right = Value::literal(CanonicalValue::String(CanonicalString::new("ada").unwrap()));
        let build = |s: Step| {
            s.count()
                .record()
                .unwrap()
                .builder
                .build(
                    authority.declared_schema(),
                    authority.managed_state().managed_semantic_schema().clone(),
                )
                .unwrap()
                .canonical_bytes()
                .unwrap()
        };
        assert_eq!(
            build(b.step_of(step).unwrap().unwrap()),
            build(raw.and(left.compare(comparator, &right)).step())
        );
    }
}

#[test]
fn subtype_steps_use_declaring_field_tokens() {
    use crate::canonical_archive::{
        type_bridge_canonical_bytes_close, type_bridge_canonical_bytes_view,
    };
    use crate::plan_builder::context::*;
    let package = package_from_source(
        "inherited",
        "format: typebridge.schema/v2\nattributes:\n  doc-id: { value: string }\n  status: { value: string }\nentities:\n  document:\n    abstract: true\n    owns:\n      doc-id: { key: true }\n      status: { card: 1 }\n  report:\n    sub: document\n",
    );
    let token = model_token(&package, TypeId::new(TypeKind::Entity, "report").unwrap());
    let document = TypeId::new(TypeKind::Entity, "document").unwrap();
    let mut b = TypeBridgePlanBuilder::new();
    b.package = Some(Arc::clone(package.state()));
    let (mut model, mut owner) = (0, 0);
    // SAFETY: the plan, token, bytes and outputs remain live and disjoint.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_type_token(
                &mut b,
                &token,
                byte_view(b"inherited_plan_open"),
                &mut model
            ),
            TypeBridgeStatus::Ok
        );
        let fields = [0, 1].map(|i| type_bridge_plan_builder_model_field(&mut b, token.ordinal, i));
        for field in fields {
            assert_eq!(b.field_id(field).unwrap().owner(), &document);
        }
        let literals =
            ["R1", "archived"].map(|s| type_bridge_plan_string_literal(byte_view(s.as_bytes())));
        let values = literals.map(|literal| {
            let mut id = 0;
            assert_eq!(
                type_bridge_plan_string_step_value(&mut b, literal, &mut id),
                TypeBridgeStatus::Ok
            );
            id
        });
        let mut insert = TypeBridgePlanStep::default();
        assert_eq!(
            type_bridge_plan_step_insert(
                &mut b,
                model,
                0,
                fields.as_ptr(),
                values.as_ptr(),
                2,
                ptr::null(),
                ptr::null(),
                0,
                &mut insert,
                &mut owner
            ),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_plan_step_thing(&mut b, TYPE_BRIDGE_PLAN_STEP_EXACT, model, &mut owner),
            TypeBridgeStatus::Ok
        );
        let mut update = TypeBridgePlanStep::default();
        for i in 0..2 {
            let cond = type_bridge_plan_string_eq(
                type_bridge_plan_string_step_field(&mut b, owner, fields[i]),
                literals[i],
            );
            assert_eq!(
                type_bridge_plan_step_thing_and(&mut b, owner, cond, &mut owner),
                TypeBridgeStatus::Ok
            );
            if i == 0 {
                assert_eq!(
                    type_bridge_plan_step_set(
                        &mut b,
                        owner,
                        &fields[1],
                        &values[1],
                        1,
                        &mut update
                    ),
                    TypeBridgeStatus::Ok
                );
            }
        }
        let mut filter = TypeBridgePlanStep::default();
        assert_eq!(
            type_bridge_plan_step_of(&mut b, owner, &mut filter),
            TypeBridgeStatus::Ok
        );
        for step in [insert, update, filter] {
            let (mut out, mut d) = (ptr::null_mut(), ptr::null_mut());
            assert_eq!(
                type_bridge_plan_step_explain(
                    &mut b,
                    &step,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut out,
                    &mut d
                ),
                TypeBridgeStatus::Ok
            );
            let mut view = byte_view(b"");
            assert_eq!(
                type_bridge_canonical_bytes_view(out, &mut view),
                TypeBridgeStatus::Ok
            );
            let text =
                std::str::from_utf8(std::slice::from_raw_parts(view.data, view.length)).unwrap();
            assert!(text.contains("report") && text.contains("status"), "{text}");
            assert_eq!(
                type_bridge_canonical_bytes_close(&mut out),
                TypeBridgeStatus::Ok
            );
        }
    }
}
