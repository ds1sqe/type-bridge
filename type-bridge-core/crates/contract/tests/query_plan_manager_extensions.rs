#[path = "support/plan.rs"]
#[allow(dead_code)]
mod support;

use support::*;
use type_bridge_contract::query_plan::QueryPattern;
use type_bridge_contract::query_plan::{Pattern, QueryPlan, Stage, decode_query_plan};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

#[test]
fn nested_iids_are_capability_fenced_and_round_trip_without_changing_root_iids() {
    let iid = "0x1e00000000000000000001";
    let root = || Pattern::Iid {
        binding: id(0),
        iid: iid.into(),
    };
    let nested = || QueryPattern::Iid {
        binding: id(0),
        iid: string(iid),
    };
    let existing = QueryPlan::new(
        spec(
            vec![Stage::Match {
                patterns: vec![isa(0, entity("account")).into(), root()],
            }],
            vec![0],
        ),
        &schema(),
    )
    .unwrap();
    let equivalent = QueryPlan::new(
        spec(
            vec![Stage::Match {
                patterns: vec![isa(0, entity("account")).into(), nested().into()],
            }],
            vec![0],
        ),
        &schema(),
    )
    .unwrap();
    assert_eq!(
        existing.canonical_bytes().unwrap(),
        equivalent.canonical_bytes().unwrap()
    );
    for predicate in [
        QueryPattern::Or {
            branches: vec![
                vec![nested()],
                vec![QueryPattern::Not {
                    patterns: vec![nested()],
                }],
            ],
        },
        QueryPattern::Not {
            patterns: vec![nested()],
        },
    ] {
        let plan = QueryPlan::new(
            spec(
                vec![Stage::Match {
                    patterns: vec![isa(0, entity("account")).into(), predicate.into()],
                }],
                vec![0],
            ),
            &schema(),
        )
        .unwrap();
        assert!(
            plan.required_capabilities()
                .iter()
                .any(|capability| capability.as_str() == "query.pattern.nested-iid")
        );
        let bytes = plan.canonical_bytes().unwrap();
        assert_eq!(
            decode_query_plan(&bytes, &schema())
                .unwrap()
                .canonical_bytes()
                .unwrap(),
            bytes
        );
    }
}

#[test]
fn nested_iids_require_canonical_ids_and_positively_typed_things_in_their_scope() {
    for (binding, iid, code) in [
        (id(0), "not-an-iid", "query_plan_invalid_iid"),
        (
            id(1),
            "0x1e00000000000000000001",
            "query_plan_iid_untyped_thing",
        ),
    ] {
        let error = QueryPlan::new(
            spec(
                vec![Stage::Match {
                    patterns: vec![
                        isa(0, entity("account")).into(),
                        QueryPattern::Not {
                            patterns: vec![QueryPattern::Iid {
                                binding,
                                iid: string(iid),
                            }],
                        }
                        .into(),
                    ],
                }],
                vec![0],
            ),
            &schema(),
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), code);
    }
}

#[test]
fn subtype_put_is_opt_in_and_exact_put_bytes_omit_the_member() {
    let exact = QueryPlan::new(
        spec(
            vec![Stage::Put {
                things: vec![thing(0)],
                include_subtypes: false,
            }],
            vec![0],
        ),
        &schema(),
    )
    .unwrap();
    let exact_json: serde_json::Value =
        serde_json::from_slice(&exact.canonical_bytes().unwrap()).unwrap();
    assert!(exact_json["pipeline"][0].get("include_subtypes").is_none());
    let inclusive = QueryPlan::new(
        spec(
            vec![Stage::Put {
                things: vec![thing(0)],
                include_subtypes: true,
            }],
            vec![0],
        ),
        &schema(),
    )
    .unwrap();
    assert!(
        inclusive
            .required_capabilities()
            .iter()
            .any(|capability| capability.as_str() == "query.write.put-subtypes")
    );
    assert_eq!(
        inclusive.binding_types(id(0)).unwrap(),
        &std::collections::BTreeSet::from([entity("account"), entity("child_account")])
    );
    let bytes = inclusive.canonical_bytes().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["pipeline"][0]["include_subtypes"], true);
    assert_eq!(
        decode_query_plan(&bytes, &schema())
            .unwrap()
            .canonical_bytes()
            .unwrap(),
        bytes
    );
}

#[test]
fn collected_roles_and_scalar_fields_are_default_preserving_and_fail_closed() {
    use std::collections::BTreeMap;
    use type_bridge_contract::migration_assertion::QueryVariable;
    use type_bridge_contract::query_plan::{
        DocumentRole, DocumentScalar, Expr, Operation, ThingDocument,
    };
    use type_bridge_contract::query_remote::RemoteFieldValue;
    use type_bridge_contract::query_remote::StagedAnswer;
    let mut document = ThingDocument::new(id(0), vec![DocumentRole::collected(role())]);
    document.scalars.push(DocumentScalar {
        key: QueryVariable::new("ordinal").unwrap(),
        binding: id(2),
    });
    let mut native = spec(
        vec![
            Stage::Match {
                patterns: vec![
                    isa(0, relation()).into(),
                    Pattern::Let {
                        binding: id(2),
                        expr: Expr::Operand(literal(7)),
                    },
                ],
            },
            Stage::Fetch(document),
        ],
        vec![],
    );
    native.operation = Operation::Rows;
    let plan = QueryPlan::new(native, &schema()).unwrap();
    let bytes = plan.canonical_bytes().unwrap();
    assert_eq!(
        decode_query_plan(&bytes, &schema())
            .unwrap()
            .canonical_bytes()
            .unwrap(),
        bytes
    );
    for expected in ["query.fetch.role-lists", "query.fetch.scalar-fields"] {
        assert!(
            plan.required_capabilities()
                .iter()
                .any(|capability| capability.as_str() == expected)
        );
    }
    let scalar = |value| RemoteFieldValue::Scalar { value };
    let text = |value| scalar(CanonicalValue::String(CanonicalString::new(value).unwrap()));
    let player = BTreeMap::from([
        ("_iid".into(), text("0x02")),
        ("_type".into(), text("account")),
        (
            "attributes".into(),
            RemoteFieldValue::Document {
                fields: BTreeMap::from([("id".into(), text("A"))]),
            },
        ),
    ]);
    let root = BTreeMap::from([
        ("_iid".into(), text("0x01")),
        ("_type".into(), text("membership")),
        (
            "attributes".into(),
            RemoteFieldValue::Document {
                fields: BTreeMap::new(),
            },
        ),
        ("ordinal".into(), scalar(CanonicalValue::Long(7))),
        (
            "_role_0_players".into(),
            RemoteFieldValue::Documents {
                documents: vec![player.clone()],
            },
        ),
    ]);
    let answer = |document| StagedAnswer::Documents {
        documents: vec![document],
    };
    answer(root.clone()).validate_for(&plan).unwrap();
    assert_eq!(answer(root.clone()).item_count(), 2);
    assert_eq!(answer(root.clone()).resource_counts(), [2, 1, 2, 1]);
    let mut empty = root.clone();
    empty.insert(
        "_role_0_players".into(),
        RemoteFieldValue::Documents { documents: vec![] },
    );
    answer(empty).validate_for(&plan).unwrap();
    for key in ["ordinal", "_role_0_players"] {
        let mut bad = root.clone();
        bad.remove(key);
        assert!(answer(bad).validate_for(&plan).is_err(), "missing {key}");
    }
    let mut extra = root.clone();
    extra.insert(
        "_role_1_players".into(),
        RemoteFieldValue::Documents { documents: vec![] },
    );
    assert_eq!(
        answer(extra)
            .validate_for(&plan)
            .unwrap_err()
            .code()
            .as_str(),
        "query_remote_document_key"
    );
    let mut duplicate = root.clone();
    duplicate.insert(
        "_role_0_players".into(),
        RemoteFieldValue::Documents {
            documents: vec![player.clone(), player.clone()],
        },
    );
    assert_eq!(
        answer(duplicate)
            .validate_for(&plan)
            .unwrap_err()
            .code()
            .as_str(),
        "query_remote_document_role"
    );
    let mut wrong = player;
    wrong.insert("_type".into(), text("other"));
    let mut bad = root;
    bad.insert(
        "_role_0_players".into(),
        RemoteFieldValue::Documents {
            documents: vec![wrong],
        },
    );
    assert_eq!(
        answer(bad).validate_for(&plan).unwrap_err().code().as_str(),
        "query_remote_document_role"
    );
    let old = ThingDocument::new(id(0), vec![DocumentRole::new(role(), false)]);
    let old = serde_json::to_value(old).unwrap();
    assert!(old.get("scalars").is_none());
    assert!(old["roles"][0].get("collect").is_none());
}

#[test]
fn document_scalars_capture_bound_thing_iids_and_optional_absence() {
    use std::collections::BTreeMap;
    use type_bridge_contract::migration_assertion::QueryVariable;
    use type_bridge_contract::query_plan::{DocumentScalar, ThingDocument};
    use type_bridge_contract::query_remote::RemoteFieldValue;
    use type_bridge_contract::query_remote::StagedAnswer;
    let text = |value: &str| RemoteFieldValue::Scalar {
        value: CanonicalValue::String(CanonicalString::new(value).unwrap()),
    };
    for optional in [false, true] {
        let mut document = ThingDocument::new(id(0), vec![]);
        document.scalars.push(DocumentScalar {
            key: QueryVariable::new("reference").unwrap(),
            binding: id(1),
        });
        let peer = isa(1, entity("account"));
        let plan = QueryPlan::new(
            spec(
                vec![
                    Stage::Match {
                        patterns: vec![
                            isa(0, entity("account")).into(),
                            if optional {
                                QueryPattern::Try {
                                    patterns: vec![peer],
                                }
                                .into()
                            } else {
                                peer.into()
                            },
                        ],
                    },
                    Stage::Fetch(document.clone()),
                ],
                vec![],
            ),
            &schema(),
        )
        .unwrap();
        let bytes = plan.canonical_bytes().unwrap();
        assert_eq!(
            decode_query_plan(&bytes, &schema())
                .unwrap()
                .canonical_bytes()
                .unwrap(),
            bytes
        );
        let root = BTreeMap::from([
            ("_iid".into(), text("0x01")),
            ("_type".into(), text("account")),
            (
                "attributes".into(),
                RemoteFieldValue::Document {
                    fields: BTreeMap::from([("id".into(), text("A"))]),
                },
            ),
            ("reference".into(), text("0x02")),
        ]);
        let answer = |document| StagedAnswer::Documents {
            documents: vec![document],
        };
        answer(root.clone()).validate_for(&plan).unwrap();
        let mut absent = root.clone();
        absent.remove("reference");
        assert_eq!(answer(absent.clone()).validate_for(&plan).is_ok(), optional);
        absent.insert("reference".into(), RemoteFieldValue::Absent);
        assert_eq!(answer(absent).validate_for(&plan).is_ok(), optional);
        let mut malformed = root.clone();
        malformed.insert("reference".into(), text("not-an-iid"));
        assert!(answer(malformed).validate_for(&plan).is_err());
        let mut bad = spec(
            vec![
                Stage::Match {
                    patterns: vec![isa(0, entity("account")).into()],
                },
                Stage::Fetch(document.clone()),
            ],
            vec![],
        );
        assert_eq!(
            QueryPlan::new(bad.clone(), &schema())
                .unwrap_err()
                .code()
                .as_str(),
            "query_plan_fetch_scalar_binding"
        );
        // An optional attribute is not a thing IID and remains outside the allowance.
        let Stage::Match { patterns } = &mut bad.pipeline[0] else {
            unreachable!()
        };
        patterns.push(
            QueryPattern::Try {
                patterns: vec![QueryPattern::Has {
                    attribute: id(1),
                    owner: id(0),
                    attribute_id: type_bridge_contract::id::AttributeId::new("id").unwrap(),
                }],
            }
            .into(),
        );
        assert_eq!(
            QueryPlan::new(bad, &schema()).unwrap_err().code().as_str(),
            "query_plan_fetch_scalar_binding"
        );
    }
}

fn reduced_accounts(
    groups: Vec<type_bridge_contract::migration_assertion::BindingId>,
) -> Vec<Stage> {
    use type_bridge_contract::query_plan::{ReduceAssignment, Reducer};
    vec![
        Stage::Match {
            patterns: vec![
                isa(0, entity("account")).into(),
                QueryPattern::Has {
                    owner: id(0),
                    attribute: id(1),
                    attribute_id: type_bridge_contract::id::AttributeId::new("score").unwrap(),
                }
                .into(),
            ],
        },
        Stage::Select {
            bindings: vec![id(0), id(1)],
        },
        Stage::Distinct,
        Stage::Reduce {
            assignments: vec![ReduceAssignment::new(id(2), Reducer::Count, None)],
            groups,
        },
    ]
}

#[test]
fn reduced_read_rematch_preserves_typed_thing_scalar_groups_and_count() {
    use type_bridge_contract::query_plan::{ArithOp, Expr};
    let mut pipeline = reduced_accounts(vec![id(0), id(1)]);
    pipeline.extend([
        Stage::Match {
            patterns: vec![Pattern::Let {
                binding: id(3),
                expr: Expr::Arith {
                    op: ArithOp::Add,
                    lhs: Box::new(Expr::Operand(
                        type_bridge_contract::query_plan::QueryOperand::Binding { binding: id(1) },
                    )),
                    rhs: Box::new(Expr::Operand(
                        type_bridge_contract::query_plan::QueryOperand::Binding { binding: id(2) },
                    )),
                },
            }],
        },
        Stage::Select {
            bindings: vec![id(0), id(2), id(3)],
        },
    ]);
    let mut specification = spec(pipeline, vec![0, 2, 3]);
    specification.bindings.push(binding(3, "sum"));
    let plan = QueryPlan::new(specification, &schema()).unwrap();
    assert_eq!(
        plan.scalar_value_type(id(2)),
        Some(type_bridge_contract::value::ValueTypeTag::Long)
    );
    assert_eq!(
        plan.scalar_value_type(id(3)),
        Some(type_bridge_contract::value::ValueTypeTag::Long)
    );
    assert_eq!(
        plan.binding_types(id(0)).unwrap(),
        &std::collections::BTreeSet::from([entity("account")])
    );
    let bytes = plan.canonical_bytes().unwrap();
    assert_eq!(decode_query_plan(&bytes, &schema()).unwrap(), plan);
}

#[test]
fn reduced_rematch_feeds_a_write_with_or_without_projection() {
    use type_bridge_contract::query_plan::Set;
    for projected in [false, true] {
        let mut pipeline = reduced_accounts(vec![id(0)]);
        pipeline.push(Stage::Match {
            patterns: vec![
                QueryPattern::Value {
                    comparator: type_bridge_contract::migration_assertion::ValueComparator::Greater,
                    left: type_bridge_contract::query_plan::QueryOperand::Binding {
                        binding: id(2),
                    },
                    right: literal(0),
                }
                .into(),
            ],
        });
        if projected {
            pipeline.extend([
                Stage::Select {
                    bindings: vec![id(0)],
                },
                Stage::Distinct,
            ]);
        }
        pipeline.push(Stage::Update {
            sets: vec![Set::Field {
                optional: false,
                owner: id(0),
                field: field("score"),
                operand: literal(1),
            }],
        });
        // TypeQL runs a write after a reduce and its re-match, so the format
        // takes it.
        let plan = QueryPlan::new(spec(pipeline, vec![0]), &schema()).unwrap();
        assert_eq!(
            decode_query_plan(&plan.canonical_bytes().unwrap(), &schema()).unwrap(),
            plan
        );
    }
}

#[test]
fn reduced_rematch_refuses_dropped_binding_and_keeps_count_type_checks() {
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::QueryOperand;
    for (binding, comparator, right, code) in [
        (
            id(1),
            ValueComparator::Equal,
            literal(1),
            "query_plan_reduce_dropped_binding",
        ),
        (
            id(2),
            ValueComparator::Contains,
            string("x"),
            "query_plan_compare_string_type",
        ),
    ] {
        let mut pipeline = reduced_accounts(vec![id(0)]);
        pipeline.push(Stage::Match {
            patterns: vec![
                QueryPattern::Value {
                    comparator,
                    left: QueryOperand::Binding { binding },
                    right,
                }
                .into(),
            ],
        });
        assert_eq!(
            QueryPlan::new(spec(pipeline, vec![0]), &schema())
                .unwrap_err()
                .code()
                .as_str(),
            code
        );
    }
    let mut pipeline = reduced_accounts(vec![id(0)]);
    pipeline.insert(
        2,
        Stage::Select {
            bindings: vec![id(0)],
        },
    );
    pipeline.push(Stage::Match {
        patterns: vec![isa(0, entity("account")).into()],
    });
    // A select before the reduce leaves the group key for the re-match.
    let plan = QueryPlan::new(spec(pipeline, vec![0]), &schema()).unwrap();
    assert_eq!(
        decode_query_plan(&plan.canonical_bytes().unwrap(), &schema()).unwrap(),
        plan
    );
}

#[test]
fn terminal_count_retains_its_scalar_domain_through_codec_roundtrip() {
    let plan = QueryPlan::new(spec(reduced_accounts(vec![]), vec![2]), &schema()).unwrap();
    let decoded = decode_query_plan(&plan.canonical_bytes().unwrap(), &schema()).unwrap();
    for plan in [plan, decoded] {
        assert_eq!(
            plan.scalar_value_type(id(2)),
            Some(type_bridge_contract::value::ValueTypeTag::Long)
        );
    }
}

#[test]
fn sorted_bounded_attach_and_delete_keep_the_matching_binding_types() {
    use type_bridge_contract::query_plan::{AttachItem, DeleteItem};
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm, QueryOperand};
    let prefix = || Stage::Match {
        patterns: vec![
            isa(0, entity("account")).into(),
            QueryPattern::Has {
                owner: id(0),
                attribute: id(1),
                attribute_id: type_bridge_contract::id::AttributeId::new("score").unwrap(),
            }
            .into(),
        ],
    };
    let sort = || Stage::Sort {
        terms: vec![OrderTerm::new(id(1), OrderDirection::Ascending)],
    };
    let limit = || Stage::Limit { rows: 37 };
    let attach = || Stage::Attach {
        items: vec![AttachItem::Has {
            optional: false,
            owner: id(0),
            field: field("score"),
            operand: QueryOperand::Binding { binding: id(1) },
        }],
    };
    let delete = || Stage::Delete {
        items: vec![DeleteItem::Has {
            optional: false,
            owner: id(0),
            field: field("score"),
        }],
    };
    for mutation in [attach(), delete()] {
        let plan = QueryPlan::new(
            spec(vec![prefix(), sort(), limit(), mutation], vec![0, 1]),
            &schema(),
        )
        .unwrap();
        assert_eq!(
            plan.scalar_value_type(id(1)),
            Some(type_bridge_contract::value::ValueTypeTag::Long)
        );
        assert_eq!(
            decode_query_plan(&plan.canonical_bytes().unwrap(), &schema()).unwrap(),
            plan
        );
        assert_eq!(plan.statement_counts(), (0, 1));
    }
    // A read segment shapes a write's rows in any stage order; offset and
    // limit still need a sort before them.
    for (middle, expected) in [
        (vec![limit()], Some("query_plan_unordered_truncation")),
        (vec![sort()], None),
        (
            vec![limit(), sort()],
            Some("query_plan_unordered_truncation"),
        ),
        (vec![sort(), Stage::Offset { rows: 1 }, limit()], None),
        (vec![sort(), limit(), Stage::Distinct], None),
    ] {
        let mut pipeline = vec![prefix()];
        pipeline.extend(middle);
        pipeline.push(attach());
        assert_eq!(
            QueryPlan::new(spec(pipeline, vec![]), &schema())
                .err()
                .map(|error| error.code().as_str().to_owned())
                .as_deref(),
            expected
        );
    }
    // A window after a write, and one before an update, are ordinary
    // segments.
    for pipeline in [
        vec![prefix(), attach(), sort(), limit(), delete()],
        vec![
            prefix(),
            sort(),
            limit(),
            Stage::Update {
                sets: vec![type_bridge_contract::query_plan::Set::Field {
                    optional: false,
                    owner: id(0),
                    field: field("score"),
                    operand: literal(1),
                }],
            },
        ],
    ] {
        QueryPlan::new(spec(pipeline, vec![]), &schema()).unwrap();
    }
}

#[test]
fn unordered_single_witness_requires_terminal_select_limit_one_and_read_only_rows() {
    use type_bridge_contract::query_plan::{AttachItem, Operation};
    let matched = || Stage::Match {
        patterns: vec![isa(0, entity("account")).into()],
    };
    let selected = || Stage::Select {
        bindings: vec![id(0)],
    };
    let plan = QueryPlan::new(
        spec(
            vec![matched(), selected(), Stage::Limit { rows: 1 }],
            vec![0],
        ),
        &schema(),
    )
    .unwrap();
    assert_eq!(plan.statement_counts(), (1, 0));
    assert_eq!(
        decode_query_plan(&plan.canonical_bytes().unwrap(), &schema()).unwrap(),
        plan
    );
    for (tail, expected) in [
        (
            vec![selected(), Stage::Limit { rows: 2 }],
            "query_plan_unordered_truncation",
        ),
        (
            vec![
                selected(),
                Stage::Offset { rows: 0 },
                Stage::Limit { rows: 1 },
            ],
            "query_plan_unordered_truncation",
        ),
        (
            vec![Stage::Limit { rows: 1 }, selected()],
            "query_plan_unordered_truncation",
        ),
    ] {
        let mut pipeline = vec![matched()];
        pipeline.extend(tail);
        assert_eq!(
            QueryPlan::new(spec(pipeline, vec![0]), &schema())
                .unwrap_err()
                .code()
                .as_str(),
            expected
        );
    }
    for operation in [Operation::Count, Operation::Exists] {
        let mut specification = spec(
            vec![matched(), selected(), Stage::Limit { rows: 1 }],
            vec![],
        );
        specification.operation = operation;
        assert_eq!(
            QueryPlan::new(specification, &schema())
                .unwrap_err()
                .code()
                .as_str(),
            "query_plan_unordered_truncation"
        );
    }
    let write = Stage::Attach {
        items: vec![AttachItem::Has {
            optional: false,
            owner: id(0),
            field: field("score"),
            operand: literal(1),
        }],
    };
    assert_eq!(
        QueryPlan::new(
            spec(
                vec![matched(), write, selected(), Stage::Limit { rows: 1 }],
                vec![0]
            ),
            &schema()
        )
        .unwrap_err()
        .code()
        .as_str(),
        "query_plan_unordered_truncation"
    );
}
