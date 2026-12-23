//! Native model-plan adaptation, hydration and result regression tests.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::_descriptor::{
    EntityDescriptor, OwnedAttributeDescriptor, RelationDescriptor, RoleDescriptor,
};
use crate::_entity::Annotation;
use crate::_registry::DescriptorRegistry;
use crate::AttributeValue;
use crate::ValueType;
use crate::match_request::descriptor_plan::MatchRequestAdapterAuthority;
use crate::match_request::{
    BindingId as V1BindingId, BindingPair, BoundFieldId, ComparisonOp, DescriptorId, FetchShape,
    FetchSlot, FieldId, MatchBinding, MatchExpr, MatchMode, MatchOperation, MatchOrder, MatchPlan,
    MatchRequest, MissingOrder, RoleEdgeId, RoleId as V1RoleId, RowCardinality, SortDirection,
    ThingKind, Window, validate_match_request,
};
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::query_plan::{QueryOutput, QueryPattern};
use type_bridge_contract::value::ValueTypeTag;

pub(crate) fn registry() -> Arc<DescriptorRegistry> {
    let registry = Arc::new(DescriptorRegistry::new());
    registry
        .register_entity(EntityDescriptor {
            type_name: "person".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: vec![OwnedAttributeDescriptor {
                field_name: "name".to_owned(),
                attr_name: "person-name".to_owned(),
                value_type: ValueType::String,
                annotations: vec![Annotation::Key],
                is_optional: false,
                is_ordered: false,
                doc: None,
                meta: Default::default(),
            }],
            doc: None,
            meta: Default::default(),
        })
        .expect("register person");
    registry
        .register_relation(RelationDescriptor {
            type_name: "employment".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: Vec::new(),
            roles: vec![RoleDescriptor {
                role_name: "worker".into(),
                player_type_names: vec!["person".into()],
                ..Default::default()
            }],
            doc: None,
            meta: Default::default(),
        })
        .expect("register employment");
    registry
        .register_relation(RelationDescriptor {
            type_name: "directed-edge".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: Vec::new(),
            roles: vec![
                RoleDescriptor {
                    role_name: "origin".into(),
                    player_type_names: vec!["person".into()],
                    ..Default::default()
                },
                RoleDescriptor {
                    role_name: "destination".into(),
                    player_type_names: vec!["person".into()],
                    ..Default::default()
                },
            ],
            doc: None,
            meta: Default::default(),
        })
        .expect("register directed edge");
    let inherited_participant = RoleDescriptor {
        role_name: "participant".into(),
        player_type_names: vec!["person".into()],
        ..Default::default()
    };
    registry
        .register_relation(RelationDescriptor {
            type_name: "interaction".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: Vec::new(),
            roles: vec![inherited_participant.clone()],
            doc: None,
            meta: Default::default(),
        })
        .expect("register parent interaction");
    registry
        .register_relation(RelationDescriptor {
            type_name: "assignment".into(),
            is_abstract: false,
            parent_type: Some("interaction".into()),
            owned_attributes: Vec::new(),
            // Runtime descriptors are effective projections, so inherited
            // roles remain present on the child with identical semantics.
            roles: vec![inherited_participant],
            doc: None,
            meta: Default::default(),
        })
        .expect("register child assignment");
    registry
}

pub(crate) fn name_field() -> BoundFieldId {
    name_field_for(0)
}

pub(crate) fn name_field_for(binding: u16) -> BoundFieldId {
    BoundFieldId::new(
        V1BindingId::new(binding),
        FieldId::new(DescriptorId::new("entity:person"), "name"),
    )
}

pub(crate) fn representative_plan() -> MatchPlan {
    MatchPlan {
        bindings: vec![
            MatchBinding {
                id: V1BindingId::new(0),
                descriptor: DescriptorId::new("entity:person"),
                thing_kind: ThingKind::Entity,
                match_mode: MatchMode::Subtypes,
            },
            MatchBinding {
                id: V1BindingId::new(1),
                descriptor: DescriptorId::new("relation:employment"),
                thing_kind: ThingKind::Relation,
                match_mode: MatchMode::Exact,
            },
        ],
        predicate: Some(MatchExpr::And {
            expressions: vec![
                MatchExpr::RoleEdge {
                    id: RoleEdgeId::new(0),
                    relation: V1BindingId::new(1),
                    role: V1RoleId::new(DescriptorId::new("relation:employment"), "worker"),
                    player: V1BindingId::new(0),
                },
                MatchExpr::FieldValue {
                    field: name_field(),
                    operator: ComparisonOp::GreaterThanOrEqual,
                    value: AttributeValue::String("A".to_owned()),
                },
                MatchExpr::Not {
                    expression: Box::new(MatchExpr::FieldValue {
                        field: name_field(),
                        operator: ComparisonOp::Equal,
                        value: AttributeValue::String("blocked".to_owned()),
                    }),
                },
            ],
        }),
        allowed_cross_joins: BTreeSet::new(),
    }
}

pub(crate) fn fetch_rows_operation() -> MatchOperation {
    MatchOperation::FetchRows {
        output: FetchShape::Positional {
            slots: vec![FetchSlot::One {
                binding: V1BindingId::new(0),
            }],
        },
        order: vec![MatchOrder {
            field: name_field(),
            direction: SortDirection::Ascending,
            missing: MissingOrder::Reject,
        }],
        window: Window {
            offset: 0,
            limit: 5,
        },
        cardinality: RowCardinality::BoundedMany,
    }
}

#[test]
fn native_read_stacks_cover_rows_pages_counts_and_exists_without_compatibility() {
    let registry = registry();
    let output = FetchShape::Positional {
        slots: vec![FetchSlot::One {
            binding: V1BindingId::new(0),
        }],
    };
    for operation in [
        fetch_rows_operation(),
        MatchOperation::PageBy {
            root: V1BindingId::new(0),
            output,
            order: vec![],
            window: Window {
                offset: 1,
                limit: 2,
            },
            include_total: true,
        },
        MatchOperation::CountBy {
            root: V1BindingId::new(0),
        },
        MatchOperation::ExistsBy {
            root: V1BindingId::new(0),
        },
    ] {
        let request = validate_match_request(
            &registry,
            MatchRequest::v1(representative_plan(), operation),
        )
        .unwrap();
        let stack =
            crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
        assert!(!stack.plans.is_empty());
        for plan in &stack.plans {
            assert!(!plan.writes());
            crate::query_plan_exec::lower(plan).unwrap();
        }
    }
}

pub(crate) fn native_stack_answers(
    stack: &crate::match_request::plan_adapter::AdaptedMatchRequest,
) -> Vec<crate::query_plan_exec::PlanAnswer> {
    use crate::query_plan_exec::PlanAnswer;
    use type_bridge_contract::query_plan::{Operation, Stage};
    use type_bridge_contract::query_remote::RemoteValue;
    stack.plans.iter().map(|plan| {
        if let Some(Stage::Fetch(document)) = plan.pipeline().last() {
            return PlanAnswer::Documents(vec![if document.thing.get() == 0 {
                serde_json::json!({"_iid":"0x01","_type":"person","attributes":{"person-name":"Alice"}})
            } else {
                serde_json::json!({"_iid":"0x02","_type":"employment","attributes":{},"_role_0_players":[{"_iid":"0x01", "_type":"person", "attributes":{"person-name":"Alice"}}]})
            }]);
        }
        if plan.operation() == Operation::Exists { return PlanAnswer::Exists(true); }
        if plan.operation() == Operation::Count { return PlanAnswer::Count(1); }
        let reduced = plan.pipeline().iter().any(|stage| matches!(stage, Stage::Reduce { .. }));
        let type_bridge_contract::query_plan::QueryOutput::Rows { columns } = plan.output() else { panic!("rows"); };
        let row = columns.iter().map(|column| {
            let value = if reduced && plan.scalar_value_type(*column).is_some() { RemoteValue::Value { value: match plan.scalar_value_type(*column).unwrap() {
                ValueTypeTag::String => type_bridge_contract::value::CanonicalValue::String(type_bridge_contract::value::CanonicalString::new("Alice").unwrap()),
                ValueTypeTag::Long => type_bridge_contract::value::CanonicalValue::Long(1),
                other => panic!("unexpected scalar fixture type: {other:?}"),
            } } }
                else { RemoteValue::Thing { iid: if column.get() == 0 { "0x01" } else { "0x02" }.into(), type_id: TypeId::new(if column.get() == 0 { TypeKind::Entity } else { TypeKind::Relation }, if column.get() == 0 { "person" } else { "employment" }).unwrap() } };
            (variable(plan, column.get()), serde_json::to_value(value).unwrap())
        }).collect::<serde_json::Map<_,_>>();
        PlanAnswer::Rows(vec![serde_json::Value::Object(row)])
    }).collect()
}

#[test]
fn native_stacks_preserve_hydrated_result_proofs_and_refuse_window_mismatches() {
    let registry = registry();
    let policy = crate::QueryExecutionResourceLimits::default();
    for page in [false, true] {
        let operation = if page {
            MatchOperation::PageBy {
                root: V1BindingId::new(0),
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One {
                        binding: V1BindingId::new(0),
                    }],
                },
                order: vec![],
                window: Window {
                    offset: 0,
                    limit: 5,
                },
                include_total: true,
            }
        } else {
            fetch_rows_operation()
        };
        let request = validate_match_request(
            &registry,
            MatchRequest::v1(representative_plan(), operation),
        )
        .unwrap();
        let stack =
            crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
        let answers = native_stack_answers(&stack);
        let result =
            crate::match_request::result_validation::validated_match_result_from_plan_stack(
                &registry, &request, &stack, &answers, policy,
            )
            .unwrap();
        match result.for_request(&request).unwrap() {
            crate::match_request::MatchResult::Rows { rows } => assert_eq!(rows.len(), 1),
            crate::match_request::MatchResult::Page { entries, total, .. } => {
                assert_eq!(entries.len(), 1);
                assert_eq!(*total, Some(1));
            }
            _ => panic!("hydrated result"),
        }
        let crate::match_request::plan_adapter::Layout::Fetch {
            selection,
            mapping,
            hydration,
            ..
        } = &stack.layout
        else {
            panic!("static stack");
        };
        if page {
            assert_eq!(stack.plans.len(), 3);
        }
        let selection = selection.or(*mapping).expect("selection or mapping rows");
        let mut missing = answers.clone();
        missing[hydration[0].0] = crate::query_plan_exec::PlanAnswer::Documents(vec![]);
        assert_eq!(
            crate::match_request::plan_result::resolve(&stack, &request, &missing, policy)
                .unwrap_err()
                .code()
                .as_str(),
            "query_plan_result_window"
        );
        let mut unexpected = answers.clone();
        let crate::query_plan_exec::PlanAnswer::Rows(rows) = &mut unexpected[selection] else {
            panic!("selection");
        };
        rows[0][variable(&stack.plans[selection], 0)]["iid"] = serde_json::json!("0x09");
        assert_eq!(
            crate::match_request::plan_result::resolve(&stack, &request, &unexpected, policy)
                .unwrap_err()
                .code()
                .as_str(),
            "query_plan_result_window"
        );
    }
}

#[test]
fn native_selected_relation_roles_recheck_correlated_hidden_player_identity() {
    let registry = registry();
    let mut plan = representative_plan();
    plan.predicate = Some(MatchExpr::RoleEdge {
        id: RoleEdgeId::new(0),
        relation: V1BindingId::new(1),
        role: V1RoleId::new(DescriptorId::new("relation:employment"), "worker"),
        player: V1BindingId::new(0),
    });
    let request = validate_match_request(
        &registry,
        MatchRequest::v1(
            plan,
            MatchOperation::FetchRows {
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One {
                        binding: V1BindingId::new(1),
                    }],
                },
                order: vec![],
                window: Window {
                    offset: 0,
                    limit: 5,
                },
                cardinality: RowCardinality::Complete,
            },
        ),
    )
    .unwrap();
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
    let mut answers = native_stack_answers(&stack);
    let policy = crate::QueryExecutionResourceLimits::default();
    crate::match_request::plan_result::resolve(&stack, &request, &answers, policy).unwrap();
    let crate::match_request::plan_adapter::Layout::Fetch {
        mapping: Some(mapping),
        ..
    } = &stack.layout
    else {
        panic!("mapping");
    };
    let crate::query_plan_exec::PlanAnswer::Rows(rows) = &mut answers[*mapping] else {
        panic!("rows");
    };
    rows[0][variable(&stack.plans[*mapping], 0)]["iid"] = serde_json::json!("0x03");
    assert_eq!(
        crate::match_request::plan_result::resolve(&stack, &request, &answers, policy)
            .unwrap_err()
            .code()
            .as_str(),
        "query_model_predicate_evidence"
    );
}

#[test]
fn native_zero_hop_reachability_uses_the_plan_binding_domains() {
    let registry = registry();
    let plan = MatchPlan {
        bindings: (0..2)
            .map(|id| MatchBinding {
                id: V1BindingId::new(id),
                descriptor: DescriptorId::new("entity:person"),
                thing_kind: ThingKind::Entity,
                match_mode: MatchMode::Exact,
            })
            .collect(),
        predicate: Some(MatchExpr::Reachable {
            relation: DescriptorId::new("relation:directed-edge"),
            role_from: V1RoleId::new(DescriptorId::new("relation:directed-edge"), "origin"),
            role_to: V1RoleId::new(DescriptorId::new("relation:directed-edge"), "destination"),
            source: V1BindingId::new(0),
            target: V1BindingId::new(1),
            min_depth: 0,
            max_depth: 1,
        }),
        allowed_cross_joins: BTreeSet::new(),
    };
    let request = validate_match_request(
        &registry,
        MatchRequest::v1(
            plan,
            MatchOperation::CountBy {
                root: V1BindingId::new(0),
            },
        ),
    )
    .unwrap();
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
    let lowered = crate::query_plan_exec::lower(&stack.plans[0]).unwrap();
    let typeql = type_bridge_core_lib::__internal::render(&lowered.query).unwrap();
    assert!(typeql.contains("isa! person"));
    assert!(typeql.contains("is $R"));
}

#[test]
fn native_relation_subtypes_with_extra_roles_get_exact_complete_hydration_plans() {
    let registry = registry();
    let mut roles = registry.relation("employment").unwrap().roles.clone();
    roles.push(RoleDescriptor {
        role_name: "mentor".into(),
        player_type_names: vec!["person".into()],
        ..Default::default()
    });
    registry
        .register_relation(RelationDescriptor {
            type_name: "special-employment".into(),
            is_abstract: false,
            parent_type: Some("employment".into()),
            owned_attributes: vec![],
            roles,
            doc: None,
            meta: Default::default(),
        })
        .unwrap();
    let request = validate_match_request(
        &registry,
        MatchRequest::v1(
            MatchPlan {
                bindings: vec![MatchBinding {
                    id: V1BindingId::new(0),
                    descriptor: DescriptorId::new("relation:employment"),
                    thing_kind: ThingKind::Relation,
                    match_mode: MatchMode::Subtypes,
                }],
                predicate: None,
                allowed_cross_joins: BTreeSet::new(),
            },
            MatchOperation::FetchRows {
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One {
                        binding: V1BindingId::new(0),
                    }],
                },
                order: vec![],
                window: Window {
                    offset: 0,
                    limit: 5,
                },
                cardinality: RowCardinality::Complete,
            },
        ),
    )
    .unwrap();
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
    let mut sizes = BTreeMap::new();
    for plan in &stack.plans {
        if let Some(type_bridge_contract::query_plan::Stage::Fetch(document)) =
            plan.pipeline().last()
        {
            let types = plan
                .fetch_document_shape()
                .unwrap()
                .type_labels()
                .collect::<Vec<_>>();
            assert_eq!(types.len(), 1);
            sizes.insert(types[0].to_owned(), document.roles.len());
        }
    }
    assert_eq!(
        sizes,
        BTreeMap::from([("employment".into(), 1), ("special-employment".into(), 2)])
    );
}

#[cfg(feature = "typedb")]
#[tokio::test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
async fn native_typed_read_stacks_match_live_rows_pages_counts_and_subtype_roles() {
    use crate::query_execution_limits::{QueryExecutionDeadline, QueryExecutionResourceLimits};
    use crate::session::backend::{AnswerCancellation, TxType};
    use crate::session::database::Database;
    use crate::session::real_driver::ConnectOptions;
    println!("NATIVE_READ_RUNNER pid={}", std::process::id());
    let database_name = crate::live_database::name("native");
    let options = {
        let mut options = ConnectOptions::default();
        options.http_port = std::env::var("TYPEDB_HTTP_PORT").unwrap().parse().unwrap();
        options
    };
    let db = Database::connect_with_options(
        &std::env::var("TYPEDB_ADDRESS").unwrap(),
        &database_name,
        "admin",
        "password",
        options,
    )
    .await
    .unwrap();
    db.create_database().await.unwrap();
    let execution = crate::match_request::selected_result_executor::catch_execution_unwind(async {
        db.execute_raw("define attribute person-name, value string; entity person, owns person-name @key, plays employment:worker, plays special-employment:mentor, plays directed-edge:origin, plays directed-edge:destination, plays interaction:participant; relation employment, relates worker; relation special-employment sub employment, relates mentor; relation directed-edge, relates origin, relates destination; relation interaction, relates participant; relation assignment sub interaction; attribute score, value integer; attribute category, value string; attribute bucket, value string; entity measurement, owns score @card(0..1), owns category, owns bucket;", TxType::Schema).await.unwrap();
        db.execute_raw("insert $a isa person, has person-name \"Alice\"; $b isa person, has person-name \"Bob\"; $e1 isa employment, links(worker:$a); $e2 isa employment, links(worker:$b); $s isa special-employment, links(worker:$b,mentor:$a); $m1 isa measurement, has score 10, has category \"g\", has bucket \"all\"; $m2 isa measurement, has score 20, has category \"g\", has bucket \"all\"; $m3 isa measurement, has category \"x\", has bucket \"all\"; $m4 isa measurement, has score 40, has category \"y\", has bucket \"all\";", TxType::Write).await.unwrap();
        for (columns, given, expected) in [(&[0, 1][..], true, 1), (&[0, 1][..], false, 2), (&[0, 1, 3][..], false, 4)] {
            use type_bridge_contract::migration_assertion::BindingId;
            let (models, selection) = generic_model_selection(columns, given);
            let slots = columns.iter().filter(|id| **id != 1).map(|id| (BindingId::new(*id).unwrap(), DescriptorId::new("entity:person"))).collect::<Vec<_>>();
            let stack = crate::match_request::build_plan_fetch_stack(&models, &selection, &slots).unwrap();
            let policy = stack.execution_limits(QueryExecutionResourceLimits::default());
            let answers = db.execute_plans(stack.plans(), &policy, &AnswerCancellation::default(), QueryExecutionDeadline::for_limits(policy)).await.unwrap();
            let result = stack.resolve(&models, &answers, policy).unwrap();
            assert_eq!(result.model_rows().len(), expected);
            assert_eq!(result.validation_count(), stack.plans().len());
            let type_bridge_contract::query_remote::StagedAnswer::Rows {rows} = result.selection().to_staged(stack.selection_plan()).unwrap() else { panic!("generic selection rows"); };
            assert!(rows.iter().all(|row| row.iter().any(|value| matches!(value,type_bridge_contract::query_remote::RemoteValue::Value {value:type_bridge_contract::value::CanonicalValue::Long(7)}))));
            println!("GENERIC_NATIVE_READ_OK given={given} models={} rows={expected} plans={}",slots.len(),stack.plans().len());
        }
        let registry = registry();
        registry.register_entity(EntityDescriptor { type_name: "measurement".into(), is_abstract: false, parent_type: None, owned_attributes: vec![
            OwnedAttributeDescriptor { field_name: "score".into(), attr_name: "score".into(), value_type: ValueType::Long, annotations: vec![], is_optional: true, is_ordered: false, doc: None, meta: Default::default() },
            OwnedAttributeDescriptor { field_name: "bucket".into(), attr_name: "bucket".into(), value_type: ValueType::String, annotations: vec![], is_optional: false, is_ordered: false, doc: None, meta: Default::default() },
            OwnedAttributeDescriptor { field_name: "category".into(), attr_name: "category".into(), value_type: ValueType::String, annotations: vec![], is_optional: false, is_ordered: false, doc: None, meta: Default::default() },
        ], doc: None, meta: Default::default() }).unwrap();
        let measure_plan = MatchPlan { bindings: vec![MatchBinding { id: V1BindingId::new(0), descriptor: DescriptorId::new("entity:measurement"), thing_kind: ThingKind::Entity, match_mode: MatchMode::Exact }], predicate: None, allowed_cross_joins: BTreeSet::new() };
        // No measurement has this category: a global reduce over no rows.
        let empty_plan = MatchPlan { predicate: Some(MatchExpr::FieldValue { field: BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "category")), operator: ComparisonOp::Equal, value: AttributeValue::String("none".into()) }), ..measure_plan.clone() };
        let reducers = [crate::match_request::Reduction::Count, crate::match_request::Reduction::Sum, crate::match_request::Reduction::Min, crate::match_request::Reduction::Max, crate::match_request::Reduction::Mean, crate::match_request::Reduction::Median, crate::match_request::Reduction::Std].into_iter().map(|reduction| crate::match_request::ReduceTerm { reduction, input: reduction.requires_input().then(|| BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "score"))) }).collect::<Vec<_>>();
        let category = BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "category"));
        let mut roles = registry.relation("employment").unwrap().roles.clone();
        roles.push(RoleDescriptor { role_name: "mentor".into(), player_type_names: vec!["person".into()], ..Default::default() });
        registry.register_relation(RelationDescriptor { type_name: "special-employment".into(), is_abstract: false, parent_type: Some("employment".into()), owned_attributes: vec![], roles, doc: None, meta: Default::default() }).unwrap();
        let output = FetchShape::Positional { slots: vec![FetchSlot::One { binding: V1BindingId::new(0) }] };
        let subtype_plan = MatchPlan { bindings: vec![MatchBinding { id: V1BindingId::new(0), descriptor: DescriptorId::new("relation:employment"), thing_kind: ThingKind::Relation, match_mode: MatchMode::Subtypes }], predicate: None, allowed_cross_joins: BTreeSet::new() };
        let string_plan = |operator, value: &str| {
            let mut plan = representative_plan();
            plan.predicate = Some(MatchExpr::And { expressions: vec![plan.predicate.take().unwrap(), MatchExpr::FieldValue { field: BoundFieldId::new(V1BindingId::new(0),FieldId::new(DescriptorId::new("entity:person"),"name")), operator, value: AttributeValue::String(value.into()) }] });
            plan
        };
        let hidden_field_plan = MatchPlan {bindings:(0..2).map(|id| MatchBinding {id:V1BindingId::new(id),descriptor:DescriptorId::new("entity:person"),thing_kind:ThingKind::Entity,match_mode:MatchMode::Exact}).collect(),predicate:Some(MatchExpr::FieldValue {field:name_field_for(1),operator:ComparisonOp::Equal,value:AttributeValue::String("Bob".into())}),allowed_cross_joins:BTreeSet::from([BindingPair::new(V1BindingId::new(0),V1BindingId::new(1))])};
        let raw_float_statistics = db.execute_raw("match $m isa measurement, has score $score; let $double_score = $score * 1.0; reduce $deviation = std($double_score);", TxType::Read).await.unwrap();
        println!("NATIVE_PROMOTED_STD_10_20_40 {raw_float_statistics:?}");
        for (label, plan, operation) in [
            ("rows", representative_plan(), fetch_rows_operation()),
            ("hidden-field", hidden_field_plan, fetch_rows_operation()),
            ("contains", string_plan(ComparisonOp::Contains,"lic"), fetch_rows_operation()),
            ("starts", string_plan(ComparisonOp::StartsWith,"Ali"), fetch_rows_operation()),
            ("ends", string_plan(ComparisonOp::EndsWith,"ice"), fetch_rows_operation()),
            ("regex", string_plan(ComparisonOp::Regex,"^Ali.*"), fetch_rows_operation()),
            ("page-total", representative_plan(), MatchOperation::PageBy { root: V1BindingId::new(0), output: output.clone(), order: vec![], window: Window { offset: 1, limit: 1 }, include_total: true }),
            ("count", representative_plan(), MatchOperation::CountBy { root: V1BindingId::new(0) }),
            ("exists", representative_plan(), MatchOperation::ExistsBy { root: V1BindingId::new(0) }),
            ("reduce", measure_plan.clone(), MatchOperation::ReduceBy { root: V1BindingId::new(0), group: None, reducers: reducers.clone() }),
            ("reduce-empty", empty_plan, MatchOperation::ReduceBy { root: V1BindingId::new(0), group: None, reducers: reducers.clone() }),
            ("reduce-field", measure_plan.clone(), MatchOperation::ReduceByField { root: V1BindingId::new(0), group: category.clone(), reducers: reducers.clone() }),
            ("reduce-fields", measure_plan, MatchOperation::ReduceByFields { root: V1BindingId::new(0), groups: vec![category, BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "bucket"))], reducers }),
            ("subtype-roles", subtype_plan, MatchOperation::FetchRows { output, order: vec![], window: Window { offset: 0, limit: 10 }, cardinality: RowCardinality::Complete }),
        ] {
            let request = validate_match_request(&registry, MatchRequest::v1(plan, operation)).unwrap();
            let stack = crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
            if label.starts_with("reduce") { assert_eq!(stack.plans.len(), 2); }
            let policy = QueryExecutionResourceLimits::default().for_adapter_statements(stack.plans.len());
            if stack.plans.len() > 3 {
                let strict = QueryExecutionResourceLimits { statements: Some(3), ..Default::default() };
                let error = db.execute_plans(&stack.plans, &strict, &AnswerCancellation::default(), QueryExecutionDeadline::for_limits(strict)).await.unwrap_err();
                assert!(matches!(error, crate::OrmError::Match(error) if error.code().as_str() == type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str()));
            }
            let answers = db.execute_plans(&stack.plans, &policy, &AnswerCancellation::default(), QueryExecutionDeadline::for_limits(policy)).await.unwrap_or_else(|error| panic!("{label}: {error:?}"));
            let result = crate::match_request::result_validation::validated_match_result_from_plan_stack(&registry, &request, &stack, &answers, policy).unwrap_or_else(|error| panic!("{label}: {error:?}"));
            let facade = db.execute_match(&registry, &request).await.unwrap_or_else(|error| panic!("{label} facade: {error:?}"));
            assert_eq!(facade.for_request(&request).unwrap(), result.for_request(&request).unwrap());
            match (label, result.for_request(&request).unwrap()) {
                ("rows" | "hidden-field", crate::match_request::MatchResult::Rows { rows }) => assert_eq!(rows.len(), 2),
                ("contains" | "starts" | "ends" | "regex", crate::match_request::MatchResult::Rows { rows }) => assert_eq!(rows.len(),1),
                ("page-total", crate::match_request::MatchResult::Page { entries, total, .. }) => { assert_eq!(entries.len(), 1); assert_eq!(*total, Some(2)); },
                ("count", crate::match_request::MatchResult::Count { value, .. }) => assert_eq!(*value, 2),
                ("exists", crate::match_request::MatchResult::Exists { value, .. }) => assert!(*value),
                ("reduce-empty", crate::match_request::MatchResult::Reduction { rows, .. }) => {
                    use crate::match_request::ReducedValue;
                    assert_eq!(rows.len(), 1);
                    assert_eq!(rows[0].values()[..4], [ReducedValue::Count(0), ReducedValue::Long(Some(0)), ReducedValue::Long(None), ReducedValue::Long(None)]);
                    assert_eq!(rows[0].values()[4..], [ReducedValue::Double(None), ReducedValue::Double(None), ReducedValue::Double(None)]);
                }
                ("reduce", crate::match_request::MatchResult::Reduction { rows, .. }) => {
                    assert_eq!(rows.len(), if label == "reduce" { 1 } else { 3 });
                    assert_eq!(rows[0].values()[1], crate::match_request::ReducedValue::Long(Some(70)));
                    use crate::match_request::ReducedValue;
                    assert_eq!(rows[0].values()[0], ReducedValue::Count(4));
                    assert_eq!(rows[0].values()[2], ReducedValue::Long(Some(10)));
                    assert_eq!(rows[0].values()[3], ReducedValue::Long(Some(40)));
                    for (index, expected) in [(4, 70.0_f64 / 3.0), (5, 20.0), (6, f64::from_bits(4624788820634841821))] {
                        let ReducedValue::Double(Some(actual)) = rows[0].values()[index] else { panic!("missing reducer {index}"); };
                        assert_eq!(actual.to_bits(), expected.to_bits(), "reducer {index}");
                    }
                }
                ("reduce-field", crate::match_request::MatchResult::FieldReduction { rows, .. }) | ("reduce-fields", crate::match_request::MatchResult::FieldTupleReduction { rows, .. }) => {
                    assert_eq!(rows.len(), 3);
                    assert_eq!(rows[0].values()[1], crate::match_request::ReducedValue::Long(Some(30)));
                }
                ("subtype-roles", crate::match_request::MatchResult::Rows { rows }) => {
                    assert_eq!(rows.len(), 3);
                    assert!(rows.iter().any(|row| matches!(&row.slots()[0], crate::match_request::SlotValue::One(thing) if thing.concrete_descriptor().as_str() == "relation:special-employment" && thing.roles().len() == 2)));
                }
                _ => panic!("{label}: wrong result kind"),
            }
            println!("NATIVE_READ_OK shape={label} plans={}", stack.plans.len());
        }

        db.execute_raw("insert $m1 isa measurement, has score 9223372036854775807, has category \"overflow\", has bucket \"all\"; $m2 isa measurement, has score 9223372036854775807, has category \"overflow\", has bucket \"all\";", TxType::Write).await.unwrap();
        db.execute_raw("insert $m1 isa measurement, has score -9223372036854775808, has category \"negative-overflow\", has bucket \"all\"; $m2 isa measurement, has score -9223372036854775808, has category \"negative-overflow\", has bucket \"all\"; $a isa measurement, has score -9223372036854775808, has category \"halves\", has bucket \"all\"; $b isa measurement, has score -9223372036854775807, has category \"halves\", has bucket \"all\"; $c isa measurement, has score -1, has category \"halves\", has bucket \"all\"; $d isa measurement, has score 9223372036854775807, has category \"halves\", has bucket \"all\";", TxType::Write).await.unwrap();
        let halves = db.execute_raw("match $m isa measurement, has category \"halves\", has score $score; let $low = $score % 4294967296; let $upper = $score - $low; let $ratio = $upper / 4294967296; let $high = floor($ratio); select $score, $low, $upper, $ratio, $high; sort $score asc;", TxType::Read).await.unwrap();
        let crate::session::backend::QueryResult::Rows(rows) = halves else { panic!("native halves rows"); };
        println!("NATIVE_LONG_HALVES {}", serde_json::to_string(&rows).unwrap());
        assert_eq!(rows.len(), 4);
        let integer = |value: &serde_json::Value| value.as_i64().or_else(|| value.as_str().and_then(|value| value.parse().ok())).unwrap();
        for row in &rows {
            assert_eq!(row["ratio"]["value_type"], "double");
            assert_eq!(row["high"]["value_type"], "integer");
            let score = integer(&row["score"]["value"]);
            let low = integer(&row["low"]["value"]);
            let high = integer(&row["high"]["value"]);
            let upper = integer(&row["upper"]["value"]);
            assert!((0..(1_i64 << 32)).contains(&low));
            assert_eq!(low, score.rem_euclid(1_i64 << 32));
            assert_eq!(i128::from(high) * (1_i128 << 32) + i128::from(low), i128::from(score));
            assert_eq!(i128::from(upper), i128::from(score) - i128::from(low));
            assert_eq!(row["ratio"]["value"].as_f64().unwrap(), high as f64);
        }
        let mut native_statistics_valid = true;
        for (category, expected) in [("overflow", i64::MAX), ("negative-overflow", i64::MIN)] {
            let query = format!("match $m isa measurement, has category \"{category}\", has score $score; reduce $average = mean($score), $deviation = std($score), $middle = median($score), $minimum = min($score), $maximum = max($score);");
            let statistics = db.execute_raw(&query, TxType::Read).await.unwrap();
            let crate::session::backend::QueryResult::Rows(rows) = statistics else { panic!("native extreme statistics rows"); };
            println!("NATIVE_EXTREME_STATISTICS category={category} {}", serde_json::to_string(&rows).unwrap());
            native_statistics_valid &= rows[0]["average"]["value"].as_f64().unwrap() == expected as f64
                && rows[0]["deviation"]["value"].as_f64().unwrap() == 0.0;
            assert_eq!(integer(&rows[0]["minimum"]["value"]), expected);
            assert_eq!(integer(&rows[0]["maximum"]["value"]), expected);
            let query = format!("match $m isa measurement, has category \"{category}\", has score $score; let $double_score = $score * 1.0; reduce $average = mean($double_score), $deviation = std($double_score), $middle = median($double_score);");
            let statistics = db.execute_raw(&query, TxType::Read).await.unwrap();
            let crate::session::backend::QueryResult::Rows(rows) = statistics else { panic!("native promoted statistics rows"); };
            println!("NATIVE_EXTREME_FLOAT_STATISTICS category={category} {}", serde_json::to_string(&rows).unwrap());
            assert_eq!(rows[0]["average"]["value"].as_f64().unwrap(), expected as f64);
            assert_eq!(rows[0]["deviation"]["value"].as_f64().unwrap(), 0.0);
            assert_eq!(rows[0]["middle"]["value"].as_f64().unwrap(), expected as f64);
        }
        println!("NATIVE_LONG_STATISTICS_SAFE={native_statistics_valid}");
        let extreme_request = |category: &str, reductions: &[crate::match_request::Reduction]| {
            validate_match_request(&registry, MatchRequest::v1(MatchPlan {
                bindings: vec![MatchBinding { id: V1BindingId::new(0), descriptor: DescriptorId::new("entity:measurement"), thing_kind: ThingKind::Entity, match_mode: MatchMode::Exact }],
                predicate: Some(MatchExpr::FieldValue {
                    field: BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "category")),
                    operator: ComparisonOp::Equal, value: AttributeValue::String(category.into()),
                }), allowed_cross_joins: BTreeSet::new(),
            }, MatchOperation::ReduceBy { root: V1BindingId::new(0), group: None, reducers: reductions.iter().map(|reduction| crate::match_request::ReduceTerm {
                reduction: *reduction, input: Some(BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "score"))),
            }).collect() })).unwrap()
        };
        db.execute_raw("insert $m1 isa measurement, has score -9223372036854775808, has category \"mixed-extremes\", has bucket \"all\"; $m2 isa measurement, has score 9223372036854775807, has category \"mixed-extremes\", has bucket \"all\";", TxType::Write).await.unwrap();
        for (category, expected) in [("overflow", i64::MAX as f64), ("negative-overflow", i64::MIN as f64), ("mixed-extremes", -0.5)] {
            use crate::match_request::{Reduction, ReducedValue, MatchResult};
            let request = extreme_request(category, &[Reduction::Mean, Reduction::Std, Reduction::Median, Reduction::Min, Reduction::Max]);
            let stack = crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
            assert_eq!(stack.plans.len(), 2);
            let result = db.execute_match(&registry, &request).await.unwrap();
            let MatchResult::Reduction { rows, .. } = result.result() else { panic!("typed extreme statistics"); };
            let ReducedValue::Double(Some(mean)) = rows[0].values()[0] else { panic!("mean"); };
            assert_eq!(mean.to_bits(), expected.to_bits());
            let ReducedValue::Double(Some(std)) = rows[0].values()[1] else { panic!("std"); };
            assert!(std.is_finite() && std >= 0.0);
            if category != "mixed-extremes" { assert_eq!(std.to_bits(), 0); }
            let ReducedValue::Double(Some(median)) = rows[0].values()[2] else { panic!("median"); };
            assert_eq!(median.to_bits(), if category == "mixed-extremes" { 0.0_f64.to_bits() } else { expected.to_bits() });
            let (minimum, maximum) = if category == "mixed-extremes" { (i64::MIN, i64::MAX) } else if category == "overflow" { (i64::MAX, i64::MAX) } else { (i64::MIN, i64::MIN) };
            assert_eq!(rows[0].values()[3], ReducedValue::Long(Some(minimum)));
            assert_eq!(rows[0].values()[4], ReducedValue::Long(Some(maximum)));
            println!("TYPED_EXTREME_STATISTICS category={category} mean_bits={} std_bits={}", mean.to_bits(), std.to_bits());
        }
        db.execute_raw("insert $a isa measurement, has score 9223372036854775805, has category \"odd-extremes\", has bucket \"all\"; $b isa measurement, has score 9223372036854775806, has category \"odd-extremes\", has bucket \"all\"; $c isa measurement, has score 9223372036854775807, has category \"odd-extremes\", has bucket \"all\";", TxType::Write).await.unwrap();
        {
            use crate::match_request::result::{BoundConceptEvidence, ConceptId, HydratedAttribute, HydratedThing, ProviderSolutionEvidence};
            use crate::match_request::reducer::{LoweredReduceTerm, LoweredReduceInput, ReduceDomain, reduce_rows};
            let field = FieldId::new(DescriptorId::new("entity:measurement"), "score");
            let roots = ["0xa1", "0xa2", "0xa3"].map(str::to_owned);
            let solutions = roots.iter().zip([i64::MAX-2, i64::MAX-1, i64::MAX]).map(|(iid, value)| ProviderSolutionEvidence::new(vec![BoundConceptEvidence::new(V1BindingId::new(0), HydratedThing::new(
                ConceptId::new(iid), DescriptorId::new("entity:measurement"), DescriptorId::new("entity:measurement"), ThingKind::Entity,
                vec![HydratedAttribute::new(field.clone(), vec![AttributeValue::Long(value)])], vec![],
            ))])).collect::<Vec<_>>();
            let terms = [LoweredReduceTerm { reduction: crate::match_request::Reduction::Median, input: Some(LoweredReduceInput { binding: V1BindingId::new(0), field, domain: ReduceDomain::Long }) }];
            let old = reduce_rows(V1BindingId::new(0), None, &terms, &roots, &solutions, 10, 10).unwrap();
            let request = extreme_request("odd-extremes", &[crate::match_request::Reduction::Median]);
            let result = db.execute_match(&registry, &request).await.unwrap();
            let crate::match_request::MatchResult::Reduction { rows, .. } = result.result() else { panic!("odd median"); };
            let crate::match_request::ReducedValue::Double(Some(actual)) = rows[0].values()[0] else { panic!("median"); };
            let crate::match_request::ReducedValue::Double(Some(expected)) = old[0].values()[0] else { panic!("released median"); };
            assert_eq!(actual.to_bits(), expected.to_bits());
            assert_ne!((i64::MAX - 1) as i128, ((i64::MAX - 1) as f64) as i128);
            println!("TYPED_ODD_LONG_MEDIAN bits={}", actual.to_bits());
        }
        let overflow = validate_match_request(&registry, MatchRequest::v1(MatchPlan {
            bindings: vec![MatchBinding { id: V1BindingId::new(0), descriptor: DescriptorId::new("entity:measurement"), thing_kind: ThingKind::Entity, match_mode: MatchMode::Exact }],
            predicate: Some(MatchExpr::FieldValue {
                field: BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "category")),
                operator: ComparisonOp::Equal, value: AttributeValue::String("overflow".into()),
            }), allowed_cross_joins: BTreeSet::new(),
        }, MatchOperation::ReduceBy { root: V1BindingId::new(0), group: None, reducers: vec![crate::match_request::ReduceTerm {
            reduction: crate::match_request::Reduction::Sum,
            input: Some(BoundFieldId::new(V1BindingId::new(0), FieldId::new(DescriptorId::new("entity:measurement"), "score"))),
        }] })).unwrap();
        let error = db.execute_match(&registry, &overflow).await.expect_err("integer sum overflow must refuse rather than wrap");
        println!("NATIVE_SUM_OVERFLOW code={:?} failure={:?}", match &error { crate::OrmError::Match(error) => error.code().as_str(), _ => "provider" }, error.failure());
    }).await;
    db.delete_database().await.unwrap();
    if let Err(payload) = execution {
        std::panic::resume_unwind(payload);
    }
}

pub(crate) fn generic_model_selection(
    columns: &[u16],
    given: bool,
) -> (
    Arc<DescriptorRegistry>,
    type_bridge_contract::query_plan::QueryPlan,
) {
    use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
    use type_bridge_contract::query_plan::{Expr, Operation, PlanSpec, QueryPlan, Stage};
    use type_bridge_contract::query_plan::{InputColumn, InputColumnId, InputRow, QueryOperand};
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};
    let registry = registry();
    let authority = MatchRequestAdapterAuthority::from_registry(&registry).unwrap();
    let binding = |n| BindingId::new(n).unwrap();
    let mut patterns = vec![
        QueryPattern::Isa {
            binding: binding(0),
            include_subtypes: false,
            type_id: TypeId::new(TypeKind::Entity, "person").unwrap(),
        }
        .into(),
        type_bridge_contract::query_plan::Pattern::Let {
            binding: binding(1),
            expr: Expr::Operand(QueryOperand::Literal {
                value: CanonicalValue::Long(7),
            }),
        },
    ];
    if given {
        patterns.push(
            QueryPattern::Has {
                owner: binding(0),
                attribute: binding(2),
                attribute_id: AttributeId::new("person-name").unwrap(),
            }
            .into(),
        );
        patterns.push(
            QueryPattern::Value {
                comparator: type_bridge_contract::migration_assertion::ValueComparator::Equal,
                left: QueryOperand::Binding {
                    binding: binding(2),
                },
                right: QueryOperand::Input {
                    column: InputColumnId::new(0),
                },
            }
            .into(),
        );
    }
    let tuple = columns.contains(&3);
    if tuple {
        patterns.push(
            QueryPattern::Isa {
                binding: binding(3),
                include_subtypes: false,
                type_id: TypeId::new(TypeKind::Entity, "person").unwrap(),
            }
            .into(),
        );
    }
    let columns = columns.iter().map(|n| binding(*n)).collect::<Vec<_>>();
    let plan = QueryPlan::new_with_limits(
        PlanSpec {
            bindings: (0..if tuple { 4 } else { 3 })
                .map(|n| {
                    AssertionBinding::new(binding(n), QueryVariable::new(format!("b{n}")).unwrap())
                })
                .collect(),
            inputs: if given {
                vec![InputColumn::new(
                    InputColumnId::new(0),
                    QueryVariable::new("input0").unwrap(),
                    ValueTypeTag::String,
                    false,
                )]
            } else {
                vec![]
            },
            given_rows: given.then(|| {
                vec![InputRow::new(vec![Some(CanonicalValue::String(
                    CanonicalString::new("Alice").unwrap(),
                ))])]
            }),
            operation: Operation::Rows,
            pipeline: vec![
                Stage::Match { patterns },
                Stage::Select {
                    bindings: columns.clone(),
                },
            ],
            output: QueryOutput::Rows { columns },
            managed_semantics: authority
                .context()
                .managed_state()
                .managed_semantic_schema()
                .clone(),
            functions: vec![],
        },
        authority.declared(),
        type_bridge_contract::limits::QueryLimits::CANONICAL,
    )
    .unwrap();
    (registry, plan)
}

/// Two given rows name Alice and Bob. A distinct selection of each person
/// beside the given name is split into the rows and a rematch of the
/// persons. When the rematch reads no given column it merges rows as the
/// authored `distinct` does, so it is answered. When the rematch matches
/// the person by the given name, its window names the given column and
/// keeps the two given rows apart where the authored `distinct` merges
/// them: only that shape is the library's refusal
/// (`plan_returning_models_given_window`).
#[test]
fn a_distinct_split_over_given_rows_is_refused_only_where_it_answers_apart() {
    use type_bridge_contract::migration_assertion::{
        AssertionBinding, BindingId, QueryVariable, ValueComparator,
    };
    use type_bridge_contract::query_plan::{
        Expr, InputColumn, InputColumnId, InputRow, Operation, Pattern, PlanSpec, QueryOperand,
        QueryPlan, Stage,
    };
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};
    let registry = registry();
    let authority = MatchRequestAdapterAuthority::from_registry(&registry).unwrap();
    let binding = |n| BindingId::new(n).unwrap();
    let given = QueryOperand::Input {
        column: InputColumnId::new(0),
    };
    let selection = |by_name: bool| {
        let mut patterns: Vec<Pattern> = vec![
            QueryPattern::Isa {
                binding: binding(0),
                include_subtypes: false,
                type_id: TypeId::new(TypeKind::Entity, "person").unwrap(),
            }
            .into(),
            QueryPattern::Has {
                owner: binding(0),
                attribute: binding(2),
                attribute_id: AttributeId::new("person-name").unwrap(),
            }
            .into(),
            Pattern::Let {
                binding: binding(1),
                expr: Expr::Operand(given.clone()),
            },
        ];
        if by_name {
            patterns.push(
                QueryPattern::Value {
                    comparator: ValueComparator::Equal,
                    left: QueryOperand::Binding {
                        binding: binding(2),
                    },
                    right: given.clone(),
                }
                .into(),
            );
        }
        let name = |text: &str| {
            InputRow::new(vec![Some(CanonicalValue::String(
                CanonicalString::new(text).unwrap(),
            ))])
        };
        QueryPlan::new_with_limits(
            PlanSpec {
                bindings: (0..3)
                    .map(|n| {
                        AssertionBinding::new(
                            binding(n),
                            QueryVariable::new(format!("b{n}")).unwrap(),
                        )
                    })
                    .collect(),
                inputs: vec![InputColumn::new(
                    InputColumnId::new(0),
                    QueryVariable::new("name").unwrap(),
                    ValueTypeTag::String,
                    false,
                )],
                given_rows: Some(vec![name("Alice"), name("Bob")]),
                operation: Operation::Rows,
                pipeline: vec![
                    Stage::Match { patterns },
                    Stage::Select {
                        bindings: vec![binding(0), binding(1)],
                    },
                    Stage::Distinct,
                ],
                output: QueryOutput::Rows {
                    columns: vec![binding(0), binding(1)],
                },
                managed_semantics: authority
                    .context()
                    .managed_state()
                    .managed_semantic_schema()
                    .clone(),
                functions: vec![],
            },
            authority.declared(),
            type_bridge_contract::limits::QueryLimits::CANONICAL,
        )
        .unwrap()
    };
    let slots = [(binding(0), DescriptorId::new("entity:person"))];
    assert!(
        crate::match_request::build_plan_fetch_stack(&registry, &selection(false), &slots).is_ok()
    );
    let refused = crate::match_request::build_plan_fetch_stack(&registry, &selection(true), &slots);
    assert!(
        matches!(refused, Err(error) if error.code().as_str() == "plan_returning_models_given_window")
    );
}

#[test]
fn generic_model_stack_preserves_mixed_rows_duplicates_and_core_ordinals() {
    use crate::query_plan_exec::PlanAnswer;
    use type_bridge_contract::migration_assertion::BindingId;
    use type_bridge_contract::query_plan::Stage;
    use type_bridge_contract::query_remote::RemoteValue;
    use type_bridge_contract::value::CanonicalValue;
    for columns in [&[0][..], &[0, 1][..]] {
        let (registry, plan) = generic_model_selection(columns, true);
        let stack = crate::match_request::build_plan_fetch_stack(
            &registry,
            &plan,
            &[(
                BindingId::new(0).unwrap(),
                DescriptorId::new("entity:person"),
            )],
        )
        .unwrap();
        // Authored rows may repeat a root with independent scalar evidence.
        // Their mapping and fetch must keep the original rematch predicate.
        let explanation = crate::execution_program::explain_stack(&stack).unwrap();
        assert_eq!(explanation.steps.len(), stack.plans().len());
        assert!(explanation.steps.len() >= 3);
        for step in &explanation.steps {
            let crate::execution_program::ExplainedStep::Bound { plan, .. } = step else {
                panic!("authored non-unique stack requires a static selection rematch");
            };
            assert_eq!(plan.statements.len(), 1);
            assert!(plan.statements[0].contains("person-name"));
        }
        let mut row = BTreeMap::new();
        row.insert(
            "b0".to_owned(),
            serde_json::to_value(RemoteValue::Thing {
                iid: "0x01".into(),
                type_id: TypeId::new(TypeKind::Entity, "person").unwrap(),
            })
            .unwrap(),
        );
        if columns.contains(&1) {
            row.insert(
                "b1".to_owned(),
                serde_json::to_value(RemoteValue::Value {
                    value: CanonicalValue::Long(7),
                })
                .unwrap(),
            );
        }
        let row = serde_json::to_value(row).unwrap();
        let answers = stack.plans().iter().map(|plan| if matches!(plan.pipeline().last(), Some(Stage::Fetch(_))) {
            PlanAnswer::Documents(vec![serde_json::json!({"_iid":"0x01","_type":"person","attributes":{"person-name":"Alice"}})])
        } else { PlanAnswer::Rows(vec![row.clone(), row.clone()]) }).collect::<Vec<_>>();
        let result = stack
            .resolve(
                &registry,
                &answers,
                crate::QueryExecutionResourceLimits::default(),
            )
            .unwrap();
        let changed = DescriptorRegistry::new();
        for descriptor in registry.snapshot() {
            match descriptor {
                crate::_descriptor::TypeDescriptor::Entity(mut entity) => {
                    if entity.type_name == "person" {
                        entity.owned_attributes.clear();
                    }
                    changed.register_entity(entity).unwrap();
                }
                crate::_descriptor::TypeDescriptor::Relation(relation) => {
                    changed.register_relation(relation).unwrap();
                }
            }
        }
        let stale = stack.resolve(
            &changed,
            &answers,
            crate::QueryExecutionResourceLimits::default(),
        );
        assert!(matches!(stale, Err(error) if error.code().as_str() == "stale_schema"));
        let excess = vec![
            (
                BindingId::new(0).unwrap(),
                DescriptorId::new("entity:person")
            );
            17
        ];
        let refused = crate::match_request::build_plan_fetch_stack(&registry, &plan, &excess);
        assert!(
            matches!(refused, Err(error) if error.code().as_str() == "plan_returning_models_slot_limit")
        );
        assert_eq!(result.validation_count(), stack.plans().len());
        assert_eq!(result.model_rows(), &[0, 0]);
        assert_eq!(result.model_bindings().len(), 1);
        assert_eq!(result.model_bindings()[0].get(), 0);
        assert!(matches!(result.selection(), PlanAnswer::Rows(rows) if rows.len()==2));
        let mut missing = answers;
        *missing.last_mut().unwrap() = PlanAnswer::Documents(vec![]);
        assert!(
            stack
                .resolve(
                    &registry,
                    &missing,
                    crate::QueryExecutionResourceLimits::default()
                )
                .is_err()
        );
    }
}

#[test]
fn generic_model_tuple_uses_one_shared_validation_pass_and_refuses_invalid_slots() {
    use crate::query_plan_exec::PlanAnswer;
    use type_bridge_contract::migration_assertion::BindingId;
    use type_bridge_contract::query_plan::Stage;
    use type_bridge_contract::query_remote::RemoteValue;
    use type_bridge_contract::value::CanonicalValue;
    let (registry, plan) = generic_model_selection(&[0, 1, 3], false);
    let id = |n| BindingId::new(n).unwrap();
    let person = DescriptorId::new("entity:person");
    for slots in [
        vec![],
        vec![(id(0), person.clone()), (id(0), person.clone())],
        vec![(id(1), person.clone())],
        vec![(id(0), DescriptorId::new("relation:employment"))],
    ] {
        assert!(crate::match_request::build_plan_fetch_stack(&registry, &plan, &slots).is_err());
    }
    let stack = crate::match_request::build_plan_fetch_stack(
        &registry,
        &plan,
        &[(id(0), person.clone()), (id(3), person)],
    )
    .unwrap();
    assert_eq!(stack.plans().len(), 4);
    let row = serde_json::json!({"b0":serde_json::to_value(RemoteValue::Thing { iid:"0x01".into(), type_id:TypeId::new(TypeKind::Entity,"person").unwrap() }).unwrap(),"b1":serde_json::to_value(RemoteValue::Value { value:CanonicalValue::Long(7) }).unwrap(),"b3":serde_json::to_value(RemoteValue::Thing { iid:"0x02".into(),type_id:TypeId::new(TypeKind::Entity,"person").unwrap() }).unwrap()});
    let answers = stack.plans().iter().map(|plan| match plan.pipeline().last() {
        Some(Stage::Fetch(document)) => PlanAnswer::Documents(vec![if document.thing==id(0) { serde_json::json!({"_iid":"0x01","_type":"person","attributes":{"person-name":"Alice"}}) } else { serde_json::json!({"_iid":"0x02","_type":"person","attributes":{"person-name":"Bob"}}) }]),
        _ => PlanAnswer::Rows(vec![row.clone(),row.clone()]),
    }).collect::<Vec<_>>();
    let result = stack
        .resolve(
            &registry,
            &answers,
            crate::QueryExecutionResourceLimits::default(),
        )
        .unwrap();
    assert_eq!(result.validation_count(), 4);
    assert_eq!(result.model_bindings(), &[id(0), id(3)]);
    assert_eq!(result.model_rows(), &[0, 0]);
    assert_eq!(result.model_ordinal(1, id(3)), Some((0, 1)));
    assert_eq!(result.model_ordinal(2, id(3)), None);
    assert!(
        matches!(result.result().for_request(result.request()).unwrap(),crate::match_request::MatchResult::Rows { rows } if rows.len()==1 && rows[0].slots().len()==2)
    );
}

#[test]
fn native_witness_reduction_uses_minimum_witness_iid_with_existing_reducer() {
    use crate::_descriptor::TypeDescriptor;
    use crate::query_plan_exec::PlanAnswer;
    use type_bridge_contract::query_plan::Stage;
    let modified = DescriptorRegistry::new();
    for descriptor in registry().snapshot() {
        match descriptor {
            TypeDescriptor::Entity(entity) => {
                modified.register_entity(entity).unwrap();
            }
            TypeDescriptor::Relation(mut relation) => {
                if relation.type_name == "employment" {
                    relation.owned_attributes.push(OwnedAttributeDescriptor {
                        field_name: "score".into(),
                        attr_name: "score".into(),
                        value_type: ValueType::Long,
                        annotations: vec![],
                        is_optional: false,
                        is_ordered: false,
                        doc: None,
                        meta: Default::default(),
                    });
                }
                modified.register_relation(relation).unwrap();
            }
        }
    }
    let request = validate_match_request(
        &modified,
        MatchRequest::v1(
            representative_plan(),
            MatchOperation::ReduceBy {
                root: V1BindingId::new(0),
                group: None,
                reducers: vec![crate::match_request::ReduceTerm {
                    reduction: crate::match_request::Reduction::Sum,
                    input: Some(BoundFieldId::new(
                        V1BindingId::new(1),
                        FieldId::new(DescriptorId::new("relation:employment"), "score"),
                    )),
                }],
            },
        ),
    )
    .unwrap();
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&modified, &request).unwrap();
    assert!(matches!(
        stack.layout,
        crate::match_request::plan_adapter::Layout::WitnessReduction { .. }
    ));
    let mut answers = native_stack_answers(&stack);
    for (plan, answer) in stack.plans.iter().zip(&mut answers) {
        match answer {
            PlanAnswer::Rows(rows) => {
                let mut second = rows[0].clone();
                second[variable(plan, 1)]["iid"] = serde_json::json!("0x03");
                rows.push(second);
            }
            PlanAnswer::Documents(documents) if matches!(plan.pipeline().last(),Some(Stage::Fetch(document)) if document.thing.get()==1) =>
            {
                documents[0]["attributes"] = serde_json::json!({"score":99});
                let mut second = documents[0].clone();
                second["_iid"] = serde_json::json!("0x03");
                second["attributes"] = serde_json::json!({"score":20});
                documents.push(second);
            }
            _ => {}
        }
    }
    let result = crate::match_request::result_validation::validated_match_result_from_plan_stack(
        &modified,
        &request,
        &stack,
        &answers,
        crate::QueryExecutionResourceLimits::default(),
    )
    .unwrap();
    assert!(
        matches!(result.for_request(&request).unwrap(),crate::match_request::MatchResult::Reduction { rows,.. } if rows.len()==1 && rows[0].values()==[crate::match_request::ReducedValue::Long(Some(99))])
    );
}

#[test]
fn native_abstract_selection_materializes_only_constructible_descendants() {
    let source = registry();
    let registry = DescriptorRegistry::new();
    let mut descendant = None;
    for descriptor in source.snapshot() {
        match descriptor {
            crate::_descriptor::TypeDescriptor::Entity(mut descriptor) => {
                if descriptor.type_name == "person" {
                    let mut child = descriptor.clone();
                    child.type_name = "employee".into();
                    child.parent_type = Some("person".into());
                    descendant = Some(child);
                    descriptor.is_abstract = true;
                }
                registry.register_entity(descriptor).unwrap();
            }
            crate::_descriptor::TypeDescriptor::Relation(descriptor) => {
                registry.register_relation(descriptor).unwrap();
            }
        }
    }
    registry.register_entity(descendant.unwrap()).unwrap();
    let request = validate_match_request(
        &registry,
        MatchRequest::v1(
            MatchPlan {
                bindings: vec![representative_plan().bindings.remove(0)],
                predicate: None,
                allowed_cross_joins: Default::default(),
            },
            fetch_rows_operation(),
        ),
    )
    .unwrap();
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
    assert_eq!(stack.plans.len(), 1);
    let answers = vec![crate::query_plan_exec::PlanAnswer::Documents(vec![
        serde_json::json!({"_iid":"0x01","_type":"employee","attributes":{"person-name":"Alice"}}),
    ])];
    crate::match_request::plan_result::resolve(
        &stack,
        &request,
        &answers,
        crate::QueryExecutionResourceLimits::default(),
    )
    .unwrap();
}

#[test]
fn generic_model_partition_refuses_exhausted_binding_budget_before_io() {
    use type_bridge_contract::migration_assertion::BindingId;
    let (registry, source) = generic_model_selection(&[0, 1, 3], false);
    let authority =
        crate::match_request::descriptor_plan::MatchRequestAdapterAuthority::from_registry(
            &registry,
        )
        .unwrap();
    let mut limits = source.limits();
    limits.structural.bindings = source.bindings().len();
    limits.structural.selected_slots = limits.structural.bindings;
    let source = type_bridge_contract::query_plan::decode_query_plan_with_limits(
        &source.canonical_bytes().unwrap(),
        authority.declared(),
        limits,
    )
    .unwrap();
    let slots = [
        (
            BindingId::new(0).unwrap(),
            DescriptorId::new("entity:person"),
        ),
        (
            BindingId::new(3).unwrap(),
            DescriptorId::new("entity:person"),
        ),
    ];
    let refusal = crate::match_request::build_plan_fetch_stack(&registry, &source, &slots)
        .err()
        .expect("grouping needs one fresh binding");
    assert_eq!(
        refusal.code().as_str(),
        "plan_returning_models_binding_limit"
    );
}

fn wide_relation_registry(roles: usize) -> Arc<DescriptorRegistry> {
    let registry = registry();
    registry
        .register_relation(RelationDescriptor {
            type_name: "wide-relation".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: vec![],
            roles: (0..roles)
                .map(|index| RoleDescriptor {
                    role_name: format!("player-{index}"),
                    player_type_names: vec!["person".into()],
                    ..Default::default()
                })
                .collect(),
            doc: None,
            meta: Default::default(),
        })
        .unwrap();
    registry
}

fn wide_relation_request(
    registry: &DescriptorRegistry,
    grouped: bool,
    limits: type_bridge_contract::limits::QueryLimits,
) -> crate::match_request::ValidatedMatchRequest {
    let mut plan = MatchPlan {
        bindings: vec![MatchBinding {
            id: V1BindingId::new(0),
            descriptor: DescriptorId::new("relation:wide-relation"),
            thing_kind: ThingKind::Relation,
            match_mode: MatchMode::Exact,
        }],
        predicate: None,
        allowed_cross_joins: BTreeSet::new(),
    };
    if grouped {
        plan.bindings.push(MatchBinding {
            id: V1BindingId::new(1),
            descriptor: DescriptorId::new("entity:person"),
            thing_kind: ThingKind::Entity,
            match_mode: MatchMode::Exact,
        });
        plan.predicate = Some(MatchExpr::RoleEdge {
            id: RoleEdgeId::new(0),
            relation: V1BindingId::new(0),
            role: V1RoleId::new(DescriptorId::new("relation:wide-relation"), "player-0"),
            player: V1BindingId::new(1),
        });
    }
    crate::match_request::validate_match_request_with_limits(
        registry,
        MatchRequest::v1(
            plan,
            if grouped {
                MatchOperation::ReduceBy {
                    root: V1BindingId::new(1),
                    group: Some(V1BindingId::new(0)),
                    reducers: vec![crate::match_request::ReduceTerm {
                        reduction: crate::match_request::Reduction::Count,
                        input: None,
                    }],
                }
            } else {
                MatchOperation::FetchRows {
                    output: FetchShape::Positional {
                        slots: vec![FetchSlot::One {
                            binding: V1BindingId::new(0),
                        }],
                    },
                    order: vec![],
                    window: Window {
                        offset: 0,
                        limit: 5,
                    },
                    cardinality: RowCardinality::Complete,
                }
            },
        ),
        limits,
    )
    .unwrap()
}

#[test]
fn wide_relation_fetch_and_grouped_reduction_equal_raised_limits() {
    use crate::match_request::plan_adapter::{Layout, adapt_match_request};
    use crate::query_plan_exec::PlanAnswer;
    use serde_json::json;
    use type_bridge_contract::query_plan::Stage;
    let registry = wide_relation_registry(300);
    for grouped in [false, true] {
        let mut results = Vec::new();
        for budget in [256, 1024] {
            let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
            limits.structural.boolean_terms = budget;
            let request = wide_relation_request(&registry, grouped, limits);
            let stack = adapt_match_request(&registry, &request).unwrap();
            assert!(if grouped {
                matches!(stack.layout, Layout::Reduction { .. })
            } else {
                matches!(stack.layout, Layout::Fetch { .. })
            });
            let fetches = stack
                .plans
                .iter()
                .filter(|plan| plan.fetch_document_shape().is_some())
                .count();
            assert_eq!(fetches, if budget == 256 { 2 } else { 1 });
            let answers = stack.plans.iter().map(|plan| {
                if let Some(Stage::Fetch(fetch)) = plan.pipeline().last() {
                    let mut document = json!({"_iid":"0x20", "_type":"wide-relation", "attributes":{}});
                    for index in 0..fetch.roles.len() {
                        document[format!("_role_{index}_players")] = json!([
                            {"_iid":"0x10", "_type":"person", "attributes":{"person-name":"Alice"}},
                            {"_iid":"0x11", "_type":"person", "attributes":{"person-name":"Bob"}}
                        ]);
                    }
                    PlanAnswer::Documents(vec![document])
                } else {
                    let QueryOutput::Rows { columns } = plan.output() else { panic!("rows") };
                    let row = columns.iter().map(|column| {
                        let value = if column.get() == 0 {
                            json!({"kind":"thing", "iid":"0x20", "type_id":{"kind":"relation", "label":"wide-relation"}})
                        } else { serde_json::to_value(type_bridge_contract::query_remote::RemoteValue::Value { value: type_bridge_contract::value::CanonicalValue::Long(1) }).unwrap() };
                        (variable(plan, column.get()),value)
                    }).collect::<serde_json::Map<_,_>>();
                    PlanAnswer::Rows(vec![row.into()])
                }
            }).collect::<Vec<_>>();
            let result =
                crate::match_request::result_validation::validated_match_result_from_plan_stack(
                    &registry,
                    &request,
                    &stack,
                    &answers,
                    crate::QueryExecutionResourceLimits::default()
                        .for_adapter_statements(stack.plans.len()),
                )
                .unwrap();
            results.push(result.for_request(&request).unwrap().clone());
        }
        assert_eq!(results[0], results[1]);
    }
}

#[test]
fn wide_relation_single_role_refuses_after_root_and_prefix_fit() {
    use crate::match_request::plan_adapter::adapt_match_request;
    use crate::match_request::plan_fetch_stack::{FetchPrefix, append_hydration_partitions};
    use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
    use type_bridge_contract::query_plan::{Operation, PlanSpec, QueryPlan, Stage, ThingDocument};
    let registry = wide_relation_registry(1);
    let request = wide_relation_request(
        &registry,
        false,
        type_bridge_contract::limits::QueryLimits::PLAN,
    );
    let stack = adapt_match_request(&registry, &request).unwrap();
    let authority = MatchRequestAdapterAuthority::from_registry(&registry).unwrap();
    let binding = BindingId::new(0).unwrap();
    let isa = Stage::Match {
        patterns: vec![
            QueryPattern::Isa {
                binding,
                type_id: TypeId::new(TypeKind::Relation, "wide-relation").unwrap(),
                include_subtypes: false,
            }
            .into(),
        ],
    };
    let prefix = vec![
        isa.clone(),
        Stage::Select {
            bindings: vec![binding],
        },
        Stage::Distinct,
    ];
    let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
    limits.structural.boolean_terms = 1;
    let build = |pipeline, columns| {
        QueryPlan::new_with_limits(
            PlanSpec {
                bindings: vec![AssertionBinding::new(
                    binding,
                    QueryVariable::new("root").unwrap(),
                )],
                inputs: vec![],
                given_rows: None,
                operation: Operation::Rows,
                pipeline,
                output: QueryOutput::Rows { columns },
                managed_semantics: stack.plans[0].managed_semantics().clone(),
                functions: vec![],
            },
            authority.declared(),
            limits,
        )
    };
    let source = build(prefix.clone(), vec![binding]).expect("selection prefix fits");
    let mut root_only = prefix.clone();
    root_only.extend([isa, Stage::Fetch(ThingDocument::new(binding, vec![]))]);
    build(root_only, vec![]).expect("root fetch plus the exact hydration prefix fits");
    let error = append_hydration_partitions(
        FetchPrefix {
            source: &source,
            stages: &prefix,
            rematch: &[],
            origins: &[],
            baseline: Some(binding),
        },
        stack.hydration.bindings(),
        &stack.hydration,
        &authority,
        &mut vec![],
    )
    .unwrap_err();
    assert_eq!(error.code().as_str(), "query_plan_write_term_limit");
}

#[test]
fn keyless_windows_use_iid_tie_breakers() {
    use crate::match_request::SessionHandle;
    let registry = registry();
    let session = SessionHandle::new(Arc::clone(&registry));
    let relation = session.exact("employment").unwrap();
    let query = session
        .query(session.positional([relation.one()]).unwrap())
        .unwrap();
    let window = Window {
        offset: 0,
        limit: 1,
    };
    for request in [
        query
            .validate_fetch_rows(&[], window, RowCardinality::BoundedMany)
            .unwrap(),
        query
            .validate_page_by(&relation, &[], window, true)
            .unwrap(),
    ] {
        assert!(request.stable_order().terms().is_empty());
        let stack =
            crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
        let statements: Vec<_> = stack
            .plans
            .iter()
            .map(|plan| {
                let lowered = crate::query_plan_exec::lower(plan).unwrap();
                type_bridge_core_lib::__internal::render(&lowered.query).unwrap()
            })
            .collect();
        assert!(
            statements
                .iter()
                .any(|typeql| typeql.contains("iid(") && typeql.contains("sort ")),
            "{statements:?}"
        );
    }
}

#[test]
fn key_ordered_windows_need_no_iid_tie_breaker() {
    use crate::match_request::SessionHandle;
    let registry = registry();
    let session = SessionHandle::new(Arc::clone(&registry));
    let person = session.exact("person").unwrap();
    let query = session
        .query(session.positional([person.one()]).unwrap())
        .unwrap();
    let window = Window {
        offset: 0,
        limit: 1,
    };
    // `person-name` is a present @key scalar: request validation appends it
    // as the unique tie breaker, which already orders the window totally.
    for request in [
        query
            .validate_fetch_rows(&[], window, RowCardinality::BoundedMany)
            .unwrap(),
        query.validate_page_by(&person, &[], window, true).unwrap(),
    ] {
        assert_eq!(request.stable_order().terms().len(), 1);
        let explanation = crate::execution_program::explain_match(&registry, &request).unwrap();
        let statements = explanation
            .steps
            .iter()
            .filter_map(|step| match step {
                crate::execution_program::ExplainedStep::Bound { plan, .. } => {
                    Some(plan.statements.clone())
                }
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        let window = statements
            .iter()
            .find_map(|typeql| typeql.split_once("limit ").map(|(window, _)| window))
            .unwrap_or_else(|| panic!("{statements:?}"));
        assert!(!window.contains("iid("), "{window}");
        assert_eq!(
            window
                .split("sort ")
                .nth(1)
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .matches('$')
                .count(),
            1,
            "{window}"
        );
    }
}

/// The window statement of a key-only `rows` read over `account`, exact or
/// with its `vip-account` subtype, keyed by a unique field of `value_type`.
fn keyed_window(
    value_type: ValueType,
    subtypes: bool,
) -> Result<String, type_bridge_contract::diagnostic::Diagnostic> {
    use crate::match_request::SessionHandle;
    let registry = Arc::new(DescriptorRegistry::new());
    for (name, parent) in [("account", None), ("vip-account", Some("account"))] {
        registry
            .register_entity(EntityDescriptor {
                type_name: name.into(),
                is_abstract: false,
                parent_type: parent.map(Into::into),
                // Descriptors list inherited fields too.
                owned_attributes: {
                    vec![OwnedAttributeDescriptor {
                        field_name: "code".to_owned(),
                        attr_name: "account-code".to_owned(),
                        value_type,
                        annotations: vec![Annotation::Key],
                        is_optional: false,
                        is_ordered: false,
                        doc: None,
                        meta: Default::default(),
                    }]
                },
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
    }
    let session = SessionHandle::new(Arc::clone(&registry));
    let account = if subtypes {
        session.subtypes("account").unwrap()
    } else {
        session.exact("account").unwrap()
    };
    let query = session
        .query(session.positional([account.one()]).unwrap())
        .unwrap();
    let window = Window {
        offset: 0,
        limit: 1,
    };
    let request = query
        .validate_fetch_rows(&[], window, RowCardinality::BoundedMany)
        .unwrap();
    assert_eq!(request.stable_order().terms().len(), 1);
    let explanation = crate::execution_program::explain_match(&registry, &request)?;
    Ok(explanation
        .steps
        .iter()
        .filter_map(|step| match step {
            crate::execution_program::ExplainedStep::Bound { plan, .. } => {
                Some(plan.statements.clone())
            }
            _ => None,
        })
        .flatten()
        .find_map(|typeql| {
            typeql
                .split_once("limit ")
                .map(|(window, _)| window.to_owned())
        })
        .unwrap())
}

#[test]
fn only_totally_ordered_key_types_replace_the_iid_tie_breaker() {
    // Distinct datetime-tz keys can share an instant; the client order would
    // tie on them, so the IID term stays.
    for (value_type, keyed) in [
        (ValueType::String, true),
        (ValueType::Long, true),
        (ValueType::Boolean, true),
        (ValueType::Date, true),
        (ValueType::DateTime, true),
        (ValueType::Decimal, true),
        (ValueType::DateTimeTz, false),
    ] {
        for subtypes in [false, true] {
            let window = keyed_window(value_type, subtypes).unwrap();
            assert_eq!(
                !window.contains("iid("),
                keyed,
                "{value_type:?} subtypes={subtypes}: {window}"
            );
            if subtypes {
                assert!(window.contains("isa account;"), "{window}");
            }
        }
    }
    // A double key never reaches the lowerer: like TypeDB (SVL27), the schema
    // authority refuses it. The lowerer also keeps the IID term for doubles,
    // whose `partial_cmp` ties `0.0` and `-0.0`.
    let refused = keyed_window(ValueType::Double, false).unwrap_err();
    assert_eq!(refused.code().as_str(), "query_adapter_registry_projection");
}

#[test]
fn abstract_bindings_refuse_exact_and_lower_subtype_reads() {
    use crate::match_request::SessionHandle;
    let registry = Arc::new(DescriptorRegistry::new());
    registry
        .register_entity(EntityDescriptor {
            type_name: "party".into(),
            is_abstract: true,
            parent_type: None,
            owned_attributes: vec![],
            doc: None,
            meta: Default::default(),
        })
        .unwrap();
    registry
        .register_relation(RelationDescriptor {
            type_name: "connection".into(),
            is_abstract: true,
            parent_type: None,
            owned_attributes: vec![],
            roles: vec![],
            doc: None,
            meta: Default::default(),
        })
        .unwrap();
    let session = SessionHandle::new(Arc::clone(&registry));
    for name in ["party", "connection"] {
        let refused = session.exact(name).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("query_plan_abstract_exact_read"),
            "{refused}"
        );
        let binding = session.subtypes(name).unwrap();
        assert_eq!(binding.match_mode(), MatchMode::Subtypes);
        let query = session
            .query(session.positional([binding.one()]).unwrap())
            .unwrap();
        let request = query.validate_count_by(&binding).unwrap();
        assert_eq!(
            request.request().plan.bindings[0].match_mode,
            MatchMode::Subtypes
        );
        let stack =
            crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
        let lowered = crate::query_plan_exec::lower(&stack.plans[0]).unwrap();
        let typeql = type_bridge_core_lib::__internal::render(&lowered.query).unwrap();
        assert!(typeql.contains(&format!("isa {name}")), "{typeql}");
        assert!(!typeql.contains("isa!"), "{typeql}");
    }
}

/// The variable a built plan gives binding `binding`.
fn variable(plan: &type_bridge_contract::query_plan::QueryPlan, binding: u16) -> String {
    plan.bindings()[usize::from(binding)]
        .variable()
        .as_str()
        .to_owned()
}

/// A typed read and a recorded read of one query build one plan, and the
/// order of a typed request's conditions does not change it.
#[test]
fn typed_and_recorded_reads_of_one_query_build_the_same_plan() {
    use crate::match_request::{ReduceTerm, Reduction};
    use type_bridge_contract::migration_assertion::{BindingId, ValueComparator};
    use type_bridge_contract::query_plan::{
        OrderDirection, OrderTerm, PlanBuilder, QueryOperand, QueryPlan, Reducer, Stage,
    };
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};
    let registry = registry();
    let authority = MatchRequestAdapterAuthority::from_registry(&registry).unwrap();
    let text = |plan: &QueryPlan| String::from_utf8(plan.canonical_bytes().unwrap()).unwrap();
    let typed = |plan: MatchPlan, operation| {
        let request = validate_match_request(&registry, MatchRequest::v1(plan, operation)).unwrap();
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap()
    };
    let recorded = |record: &dyn Fn(&mut PlanBuilder)| {
        let mut plan = PlanBuilder::new();
        record(&mut plan);
        plan.build(
            authority.declared(),
            authority
                .context()
                .managed_state()
                .managed_semantic_schema()
                .clone(),
        )
        .unwrap()
    };
    let person = TypeId::new(TypeKind::Entity, "person").unwrap();
    let employment = TypeId::new(TypeKind::Relation, "employment").unwrap();
    let name = AttributeId::new("person-name").unwrap();
    let value = |text: &str| QueryOperand::Literal {
        value: CanonicalValue::String(CanonicalString::new(text).unwrap()),
    };
    let binding = |binding| QueryOperand::Binding { binding };
    let condition = |operator, text: &str| MatchExpr::FieldValue {
        field: name_field(),
        operator,
        value: AttributeValue::String(text.into()),
    };
    let people = |predicate| MatchPlan {
        bindings: vec![MatchBinding {
            id: V1BindingId::new(0),
            descriptor: DescriptorId::new("entity:person"),
            thing_kind: ThingKind::Entity,
            match_mode: MatchMode::Exact,
        }],
        predicate: Some(predicate),
        allowed_cross_joins: BTreeSet::new(),
    };
    let named = |plan: &mut PlanBuilder| {
        let root = plan.exact(person.clone());
        let field = plan.field(root, name.clone());
        plan.compare(binding(field), ValueComparator::GreaterOrEqual, value("A"));
        root
    };
    let root = V1BindingId::new(0);
    let by_name = vec![MatchOrder {
        field: name_field(),
        direction: SortDirection::Ascending,
        missing: MissingOrder::Reject,
    }];

    // One binding with a predicate, read as models.
    let rows = typed(
        people(condition(ComparisonOp::GreaterThanOrEqual, "A")),
        MatchOperation::FetchRows {
            output: FetchShape::Positional {
                slots: vec![FetchSlot::One { binding: root }],
            },
            order: by_name.clone(),
            window: Window {
                offset: 0,
                limit: 2,
            },
            cardinality: RowCardinality::BoundedMany,
        },
    );
    assert_eq!(rows.plans.len(), 1);
    assert_eq!(
        text(&rows.plans[0]),
        text(&recorded(&|plan| {
            let root = named(plan);
            let order = plan.field(root, name.clone());
            plan.select(vec![root, order])
                .distinct()
                .sort(vec![OrderTerm::new(order, OrderDirection::Ascending)])
                .limit(2)
                .fetch(root, vec![]);
        }))
    );

    // Count and exists.
    let count = typed(
        people(condition(ComparisonOp::GreaterThanOrEqual, "A")),
        MatchOperation::CountBy { root },
    );
    assert_eq!(
        text(&count.plans[0]),
        text(&recorded(&|plan| {
            let root = named(plan);
            // The session counts distinct roots and writes the `distinct`.
            plan.select(vec![root]).distinct().count();
        }))
    );
    let exists = typed(
        people(condition(ComparisonOp::GreaterThanOrEqual, "A")),
        MatchOperation::ExistsBy { root },
    );
    assert_eq!(
        text(&exists.plans[0]),
        text(&recorded(&|plan| {
            let root = named(plan);
            plan.select(vec![root]).exists();
        }))
    );

    // A grouped reduce.
    let grouped = typed(
        people(condition(ComparisonOp::GreaterThanOrEqual, "A")),
        MatchOperation::ReduceByField {
            root,
            group: name_field(),
            reducers: vec![ReduceTerm {
                reduction: Reduction::Count,
                input: None,
            }],
        },
    );
    assert_eq!(
        text(&grouped.plans[0]),
        text(&recorded(&|plan| {
            let root = named(plan);
            let group = plan.field(root, name.clone());
            let reduced = plan
                .select(vec![root, group])
                .distinct()
                .reduce(vec![group], &[(Reducer::Count, None)]);
            plan.returning(vec![group, reduced[0]]);
        }))
    );

    // A two-binding join with a sort and a limit: the typed stack's mapping
    // plan opens with the recorded window.
    let join = typed(
        MatchPlan {
            bindings: vec![
                MatchBinding {
                    id: root,
                    descriptor: DescriptorId::new("entity:person"),
                    thing_kind: ThingKind::Entity,
                    match_mode: MatchMode::Exact,
                },
                MatchBinding {
                    id: V1BindingId::new(1),
                    descriptor: DescriptorId::new("relation:employment"),
                    thing_kind: ThingKind::Relation,
                    match_mode: MatchMode::Exact,
                },
            ],
            predicate: Some(MatchExpr::RoleEdge {
                id: RoleEdgeId::new(0),
                relation: V1BindingId::new(1),
                role: V1RoleId::new(DescriptorId::new("relation:employment"), "worker"),
                player: root,
            }),
            allowed_cross_joins: BTreeSet::new(),
        },
        MatchOperation::FetchRows {
            output: FetchShape::Positional {
                slots: vec![
                    FetchSlot::One { binding: root },
                    FetchSlot::One {
                        binding: V1BindingId::new(1),
                    },
                ],
            },
            order: by_name,
            window: Window {
                offset: 0,
                limit: 2,
            },
            cardinality: RowCardinality::BoundedMany,
        },
    );
    let window = recorded(&|plan| {
        let root = plan.exact(person.clone());
        let relation = plan.exact(employment.clone());
        plan.links(
            relation,
            type_bridge_contract::id::RoleId::new("employment", "worker").unwrap(),
            root,
        );
        let order = plan.field(root, name.clone());
        // The key orders the person totally; the relation needs a tie-break.
        let tie = plan.let_value(
            type_bridge_contract::query_plan::Site::new(relation, "iid"),
            type_bridge_contract::query_plan::Expr::Iid { binding: relation },
        );
        plan.select(vec![root, relation, order, tie])
            .distinct()
            .sort(vec![
                OrderTerm::new(order, OrderDirection::Ascending),
                OrderTerm::new(tie, OrderDirection::Ascending),
            ])
            .limit(2)
            .returning(vec![root, relation]);
    });
    let crate::match_request::plan_adapter::Layout::Fetch {
        mapping: Some(mapping),
        ..
    } = &join.layout
    else {
        panic!("a join maps its window")
    };
    let mapped = &join.plans[*mapping];
    assert_eq!(
        mapped.pipeline()[..window.pipeline().len()],
        *window.pipeline()
    );
    assert_eq!(
        mapped.bindings()[..window.bindings().len()],
        *window.bindings()
    );
    assert!(matches!(window.pipeline()[3], Stage::Sort { .. }));

    // The order of a typed request's conditions does not change its plan.
    let both = |first, second| {
        typed(
            people(MatchExpr::And {
                expressions: vec![first, second],
            }),
            MatchOperation::CountBy { root },
        )
        .plans
        .remove(0)
    };
    assert_eq!(
        text(&both(
            condition(ComparisonOp::GreaterThanOrEqual, "A"),
            condition(ComparisonOp::NotEqual, "Z")
        )),
        text(&both(
            condition(ComparisonOp::NotEqual, "Z"),
            condition(ComparisonOp::GreaterThanOrEqual, "A")
        ))
    );
    let _ = BindingId::new(0);
}

/// Global statistics need no constant group; the reduction is one row
/// whose statistics are optional.
#[test]
fn global_statistics_reduce_without_a_group() {
    use crate::match_request::{ReduceTerm, Reduction};
    use type_bridge_contract::query_plan::Stage;
    let registry = registry();
    registry
        .register_entity(EntityDescriptor {
            type_name: "measurement".into(),
            is_abstract: false,
            parent_type: None,
            owned_attributes: vec![OwnedAttributeDescriptor {
                field_name: "score".into(),
                attr_name: "score".into(),
                value_type: ValueType::Long,
                annotations: vec![],
                is_optional: true,
                is_ordered: false,
                doc: None,
                meta: Default::default(),
            }],
            doc: None,
            meta: Default::default(),
        })
        .unwrap();
    let root = V1BindingId::new(0);
    let request = validate_match_request(
        &registry,
        MatchRequest::v1(
            MatchPlan {
                bindings: vec![MatchBinding {
                    id: root,
                    descriptor: DescriptorId::new("entity:measurement"),
                    thing_kind: ThingKind::Entity,
                    match_mode: MatchMode::Exact,
                }],
                predicate: None,
                allowed_cross_joins: BTreeSet::new(),
            },
            MatchOperation::ReduceBy {
                root,
                group: None,
                reducers: vec![ReduceTerm {
                    reduction: Reduction::Max,
                    input: Some(BoundFieldId::new(
                        root,
                        FieldId::new(DescriptorId::new("entity:measurement"), "score"),
                    )),
                }],
            },
        ),
    )
    .unwrap();
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
    let reduction = stack.plans.last().unwrap();
    assert!(reduction.pipeline().iter().any(|stage| matches!(stage,
        Stage::Reduce { groups, .. } if groups.is_empty())));
    let lowered = crate::query_plan_exec::lower(reduction).unwrap();
    let text = type_bridge_core_lib::__internal::render(&lowered.query).unwrap();
    assert!(
        text.contains("= max(") && !text.contains("groupby"),
        "{text}"
    );
}

#[test]
fn a_role_edge_to_a_relation_with_no_concrete_type_still_connects() {
    let registry = registry();
    registry
        .register_relation(RelationDescriptor {
            type_name: "affiliation".into(),
            is_abstract: true,
            parent_type: None,
            owned_attributes: Vec::new(),
            roles: vec![RoleDescriptor {
                role_name: "affiliate".into(),
                player_type_names: vec!["person".into()],
                ..Default::default()
            }],
            doc: None,
            meta: Default::default(),
        })
        .unwrap();
    let request = validate_match_request(
        &registry,
        MatchRequest::v1(
            MatchPlan {
                bindings: vec![
                    MatchBinding {
                        id: V1BindingId::new(0),
                        descriptor: DescriptorId::new("entity:person"),
                        thing_kind: ThingKind::Entity,
                        match_mode: MatchMode::Exact,
                    },
                    MatchBinding {
                        id: V1BindingId::new(1),
                        descriptor: DescriptorId::new("relation:affiliation"),
                        thing_kind: ThingKind::Relation,
                        match_mode: MatchMode::Subtypes,
                    },
                ],
                predicate: Some(MatchExpr::RoleEdge {
                    id: RoleEdgeId::new(0),
                    relation: V1BindingId::new(1),
                    role: V1RoleId::new(DescriptorId::new("relation:affiliation"), "affiliate"),
                    player: V1BindingId::new(0),
                }),
                allowed_cross_joins: BTreeSet::new(),
            },
            MatchOperation::FetchRows {
                output: FetchShape::Positional {
                    slots: vec![FetchSlot::One {
                        binding: V1BindingId::new(0),
                    }],
                },
                order: vec![],
                window: Window {
                    offset: 0,
                    limit: 10,
                },
                cardinality: RowCardinality::BoundedMany,
            },
        ),
    )
    .unwrap();
    // Nothing can match, but typed validation counts the edge, so the
    // plan must not refuse the pair as disconnected.
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
    assert!(!stack.plans.is_empty());
}

/// Two people with three and two jobs: the collected stack answers each
/// person once with their jobs, and only when the collected binding is
/// named; inferred from the plan's shape alone it is refused. Which two
/// people TypeDB keeps is its own order: the selection, staged first,
/// carries the statement's lint.
#[test]
fn collected_members_resolve_beside_each_row_only_when_named() {
    use crate::query_plan_exec::PlanAnswer;
    use type_bridge_contract::id::RoleId;
    use type_bridge_contract::query_plan::Stage;
    use type_bridge_contract::query_remote::RemoteValue;
    use type_bridge_contract::query_steps::{Column, Thing, select};
    let registry = registry();
    let authority = MatchRequestAdapterAuthority::from_registry(&registry).unwrap();
    let person_type = TypeId::new(TypeKind::Entity, "person").unwrap();
    let job_type = TypeId::new(TypeKind::Relation, "employment").unwrap();
    let person = Thing::exact(person_type.clone());
    let job = Thing::exact(job_type.clone());
    let job = job.and(job.links(RoleId::new("employment", "worker").unwrap(), &person));
    let plan = select(vec![Column::Model(person), Column::Collect(job)])
        .limit(2)
        .record()
        .unwrap()
        .builder
        .build(
            authority.declared(),
            authority
                .context()
                .managed_state()
                .managed_semantic_schema()
                .clone(),
        )
        .unwrap();
    let QueryOutput::Rows { columns } = plan.output() else {
        panic!("rows")
    };
    let (person_column, job_column) = (columns[0], columns[1]);
    let slots = [
        (person_column, DescriptorId::new("entity:person")),
        (job_column, DescriptorId::new("relation:employment")),
    ];
    assert!(crate::match_request::build_plan_fetch_stack(&registry, &plan, &slots).is_err());
    let stack = crate::match_request::build_collected_plan_fetch_stack(
        &registry,
        &plan,
        &slots,
        &[job_column],
    )
    .unwrap();
    let codes = |plan: &type_bridge_contract::query_plan::QueryPlan| -> Vec<&str> {
        plan.lints()
            .iter()
            .map(|lint| lint.code().as_str())
            .collect()
    };
    assert_eq!(codes(&plan), ["lint_window_order"]);
    let (entries, _) = stack.hydration_entries().unwrap();
    let staged: Vec<_> = entries.iter().map(|entry| codes(entry.plan())).collect();
    assert_eq!(staged[0], ["lint_window_order"]);
    assert!(staged[1..].iter().all(Vec::is_empty), "{staged:?}");
    let people = [("0x01", "Ann"), ("0x02", "Bo")];
    let jobs = [
        ("0x11", "0x01"),
        ("0x12", "0x01"),
        ("0x13", "0x01"),
        ("0x14", "0x02"),
        ("0x15", "0x02"),
    ];
    let name_of = |iid: &str| people.iter().find(|(person, _)| *person == iid).unwrap().1;
    let thing = |iid: &str, type_id: &TypeId| {
        serde_json::to_value(RemoteValue::Thing {
            iid: iid.into(),
            type_id: type_id.clone(),
        })
        .unwrap()
    };
    let answers = stack
        .plans()
        .iter()
        .map(|plan| {
            if let Some(Stage::Fetch(document)) = plan.pipeline().last() {
                let fetches_jobs = plan
                    .binding_types(document.thing)
                    .is_some_and(|types| types.contains(&job_type));
                return PlanAnswer::Documents(if fetches_jobs {
                    jobs.iter()
                        .map(|(job, worker)| {
                            serde_json::json!({"_iid": job, "_type": "employment", "attributes": {},
                                "_role_0_players":[{"_iid":worker, "_type":"person", "attributes":{"person-name": name_of(worker)}}]})
                        })
                        .collect()
                } else {
                    people
                        .iter()
                        .map(|(iid, name)| {
                            serde_json::json!({"_iid": iid, "_type": "person",
                                "attributes": {"person-name": name}})
                        })
                        .collect()
                });
            }
            let QueryOutput::Rows { columns } = plan.output() else {
                panic!("rows")
            };
            let name =
                |binding| crate::plan_lowering::local_variable(plan.bindings(), binding).unwrap();
            let row = |cells: Vec<(
                type_bridge_contract::migration_assertion::BindingId,
                serde_json::Value,
            )>| {
                serde_json::to_value(
                    cells
                        .into_iter()
                        .map(|(binding, value)| (name(binding), value))
                        .collect::<BTreeMap<_, _>>(),
                )
                .unwrap()
            };
            PlanAnswer::Rows(if columns.contains(&job_column) {
                jobs.iter()
                    .map(|(job, worker)| {
                        row(vec![
                            (person_column, thing(worker, &person_type)),
                            (job_column, thing(job, &job_type)),
                        ])
                    })
                    .collect()
            } else {
                people
                    .iter()
                    .map(|(iid, _)| row(vec![(person_column, thing(iid, &person_type))]))
                    .collect()
            })
        })
        .collect::<Vec<_>>();
    let result = stack
        .resolve(
            &registry,
            &answers,
            crate::QueryExecutionResourceLimits::default(),
        )
        .unwrap();
    let selected: Vec<usize> = (0..result.model_rows().len())
        .map(|row| result.collections()[0].members(row).len())
        .collect();
    assert_eq!(selected, [3, 2]);
}

/// Two jobs end. Unlinking their workers builds the statement once;
/// deleting the jobs builds it a second time without the deletion
/// snapshot, whose capture orders the cut by IID, to lint the cut as the
/// caller wrote it. Which two jobs TypeDB keeps is its own order either way.
#[test]
fn only_a_cut_before_a_delete_is_built_again_without_its_snapshot() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
    use type_bridge_contract::id::RoleId;
    use type_bridge_contract::query_steps::Thing;
    /// Counts plan builds: each opens one `tb.orm.plan` span.
    struct Builds(Arc<AtomicUsize>);
    impl<S: tracing::Subscriber> Layer<S> for Builds {
        fn on_new_span(
            &self,
            attributes: &tracing::span::Attributes<'_>,
            _: &tracing::span::Id,
            _: Context<'_, S>,
        ) {
            if attributes.metadata().name() == "tb.orm.plan" {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    let registry = registry();
    let worker = RoleId::new("employment", "worker").unwrap();
    let person = Thing::exact(TypeId::new(TypeKind::Entity, "person").unwrap());
    let job = Thing::exact(TypeId::new(TypeKind::Relation, "employment").unwrap());
    let job = job.and(job.links(worker.clone(), &person));
    let two_jobs = job.step().limit(2);
    for (ended, builds) in [
        (two_jobs.link(&job, worker, &person, true), 1),
        (two_jobs.delete(&job), 2),
    ] {
        let count = Arc::new(AtomicUsize::new(0));
        let dispatch =
            crate::debug::scoped(tracing_subscriber::registry().with(Builds(Arc::clone(&count))));
        let program = tracing::dispatcher::with_default(&dispatch, || {
            crate::step_program::StepProgram::new(Arc::clone(&registry), ended.record().unwrap())
        })
        .unwrap();
        assert_eq!(count.load(Ordering::Relaxed), builds);
        let codes: Vec<_> = program
            .lints()
            .iter()
            .map(|lint| lint.code().as_str())
            .collect();
        assert_eq!(codes, ["lint_window_order"]);
    }
}

/// A page of friendships, each with the parties it links. `party` is
/// abstract with `person` and `employee` below it: the parties' hydration
/// plan matches them again after the window dropped them, narrowed to the
/// concrete types it fetches, which the plan admits for an entity.
#[test]
fn a_page_of_friendships_collects_their_parties_of_every_subtype() {
    use crate::match_request::SessionHandle;
    let registry = Arc::new(DescriptorRegistry::new());
    let identifier = OwnedAttributeDescriptor {
        field_name: "identifier".to_owned(),
        attr_name: "identifier".to_owned(),
        value_type: ValueType::String,
        annotations: vec![Annotation::Key],
        is_optional: false,
        is_ordered: false,
        doc: None,
        meta: Default::default(),
    };
    for (name, is_abstract, parent) in [
        ("party", true, None),
        ("person", false, Some("party")),
        ("employee", false, Some("person")),
    ] {
        registry
            .register_entity(EntityDescriptor {
                type_name: name.into(),
                is_abstract,
                parent_type: parent.map(Into::into),
                owned_attributes: vec![identifier.clone()],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
    }
    for (name, is_abstract, parent) in [
        ("association", true, None),
        ("friendship", false, Some("association")),
    ] {
        registry
            .register_relation(RelationDescriptor {
                type_name: name.into(),
                is_abstract,
                parent_type: parent.map(Into::into),
                owned_attributes: vec![identifier.clone()],
                roles: ["participant", "peer"]
                    .into_iter()
                    .map(|role| RoleDescriptor {
                        role_name: role.into(),
                        player_type_names: vec!["party".into()],
                        ..Default::default()
                    })
                    .collect(),
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
    }
    let session = SessionHandle::new(Arc::clone(&registry));
    let friendship = session.exact("friendship").unwrap();
    let party = session.subtypes("party").unwrap();
    let request = session
        .query(
            session
                .positional([friendship.one(), party.collect()])
                .unwrap(),
        )
        .unwrap()
        .where_predicate(
            friendship
                .role("participant")
                .unwrap()
                .connects(&party)
                .unwrap(),
        )
        .unwrap()
        .validate_page_by(
            &friendship,
            &[],
            Window {
                offset: 0,
                limit: 16,
            },
            true,
        )
        .unwrap();
    let stack =
        crate::match_request::plan_adapter::adapt_match_request(&registry, &request).unwrap();
    let statements = stack
        .plans
        .iter()
        .map(|plan| {
            let lowered = crate::query_plan_exec::lower(plan).unwrap();
            type_bridge_core_lib::__internal::render(&lowered.query).unwrap()
        })
        .collect::<Vec<_>>();
    assert!(
        statements
            .iter()
            .any(|typeql| typeql.contains("isa! employee") && typeql.contains("isa! person")),
        "{statements:?}"
    );
}

/// Two people named Ann and Bo, with their collected jobs, as TypeDB
/// answers `match $person isa! person; limit 100001; match $person has
/// person-name $name; try { $job isa! employment, links (worker:
/// $person); }; select $name, $person, $job; distinct;`: the first Ann
/// with her two jobs, the second Ann and Bo with none. The selection
/// answers the names and the people the jobs join, which no answer shape
/// reads; each row carries its own person's members, not its name's.
#[test]
fn collected_members_join_rows_by_their_owners() {
    use crate::query_plan_exec::PlanAnswer;
    use type_bridge_contract::id::{AttributeId, RoleId};
    use type_bridge_contract::query_plan::Stage;
    use type_bridge_contract::query_remote::RemoteValue;
    use type_bridge_contract::query_steps::{Column, Thing, select};
    use type_bridge_contract::value::CanonicalValue;
    let registry = registry();
    let authority = MatchRequestAdapterAuthority::from_registry(&registry).unwrap();
    let person_type = TypeId::new(TypeKind::Entity, "person").unwrap();
    let job_type = TypeId::new(TypeKind::Relation, "employment").unwrap();
    let person = Thing::exact(person_type.clone());
    let job = Thing::exact(job_type.clone());
    let job = job.and(job.links(RoleId::new("employment", "worker").unwrap(), &person));
    let name = person.field(AttributeId::new("person-name").unwrap());
    let plan = select(vec![Column::Value(name), Column::Collect(job)])
        .record()
        .unwrap()
        .builder
        .build(
            authority.declared(),
            authority
                .context()
                .managed_state()
                .managed_semantic_schema()
                .clone(),
        )
        .unwrap();
    let QueryOutput::Rows { columns } = plan.output() else {
        panic!("rows")
    };
    let (name_column, job_column) = (columns[0], columns[1]);
    let person_column = plan
        .bindings()
        .iter()
        .map(|binding| binding.id())
        .find(|id| {
            plan.binding_types(*id)
                .is_some_and(|types| types.contains(&person_type))
        })
        .unwrap();
    let stack = crate::match_request::build_collected_plan_fetch_stack(
        &registry,
        &plan,
        &[(job_column, DescriptorId::new("relation:employment"))],
        &[job_column],
    )
    .unwrap();
    let jobs = [("0x11", "0x01", "Ann"), ("0x12", "0x01", "Ann")];
    let cell = |value: RemoteValue| serde_json::to_value(value).unwrap();
    let named = |name: &str| {
        cell(RemoteValue::Attribute {
            type_id: TypeId::new(TypeKind::Attribute, "person-name").unwrap(),
            value: CanonicalValue::String(
                type_bridge_contract::value::CanonicalString::new(name).unwrap(),
            ),
        })
    };
    let answers = stack
        .plans()
        .iter()
        .map(|plan| {
            if let Some(Stage::Fetch(_)) = plan.pipeline().last() {
                return PlanAnswer::Documents(
                    jobs.iter()
                        .map(|(job, worker, name)| {
                            serde_json::json!({"_iid": job, "_type": "employment", "attributes": {},
                                "_role_0_players":[{"_iid":worker, "_type":"person", "attributes":{"person-name": name}}]})
                        })
                        .collect(),
                );
            }
            let QueryOutput::Rows { columns } = plan.output() else {
                panic!("rows")
            };
            let var =
                |binding| crate::plan_lowering::local_variable(plan.bindings(), binding).unwrap();
            let thing = |iid: &str, type_id: &TypeId| {
                cell(RemoteValue::Thing {
                    iid: iid.into(),
                    type_id: type_id.clone(),
                })
            };
            let who = |iid: &str| (person_column, thing(iid, &person_type));
            let rows: Vec<Vec<_>> = if columns.contains(&job_column) {
                vec![
                    vec![
                        (name_column, named("Ann")),
                        who("0x01"),
                        (job_column, thing("0x11", &job_type)),
                    ],
                    vec![
                        (name_column, named("Ann")),
                        who("0x01"),
                        (job_column, thing("0x12", &job_type)),
                    ],
                    vec![
                        (name_column, named("Ann")),
                        who("0x03"),
                        (job_column, serde_json::Value::Null),
                    ],
                    vec![
                        (name_column, named("Bo")),
                        who("0x02"),
                        (job_column, serde_json::Value::Null),
                    ],
                ]
            } else {
                vec![
                    vec![(name_column, named("Ann")), who("0x01")],
                    vec![(name_column, named("Ann")), who("0x03")],
                    vec![(name_column, named("Bo")), who("0x02")],
                ]
            };
            PlanAnswer::Rows(
                rows.into_iter()
                    .map(|cells| {
                        serde_json::to_value(
                            cells
                                .into_iter()
                                .map(|(binding, value)| (var(binding), value))
                                .collect::<BTreeMap<_, _>>(),
                        )
                        .unwrap()
                    })
                    .collect(),
            )
        })
        .collect::<Vec<_>>();
    let result = stack
        .resolve(
            &registry,
            &answers,
            crate::QueryExecutionResourceLimits::default(),
        )
        .unwrap();
    let members: Vec<usize> = (0..result.model_rows().len())
        .map(|row| result.collections()[0].members(row).len())
        .collect();
    assert_eq!(members, [2, 0, 0]);
}
