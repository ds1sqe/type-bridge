//! The shop's optional writes on a live server, the rows that took TypeDB
//! 3.16.0-rc0 down while the library spelled every optional write block
//! `try`: an optional block whose two thing variables are both optional,
//! the first bound and the second empty in some row. The library spells it
//! `try { .. }` for TypeDB 3.14 and `if { isset .. } then { .. }` for 3.15
//! and newer; each story runs on either line (`TYPEDB_ADDRESS` /
//! `TYPEDB_HTTP_PORT`) and asserts the same stored data. Two stories read
//! documents: relation documents whose optional role is filled in one and
//! empty in the other, spelled `$v?` on 3.15+ and bare on 3.14, and an
//! item with its optional listing after a `select`, one document per row.

use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::migration_assertion::{
    AssertionBinding, AssertionRolePlayer, BindingId, QueryVariable, ValueComparator,
};
use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
use type_bridge_contract::query_plan::{
    DeleteItem, DocumentRole, DocumentScalar, Operation, Pattern, PlanSpec, QueryOperand,
    QueryOutput, QueryPattern, QueryPlan, Stage, ThingDocument, WriteReturns,
};
use type_bridge_contract::schema::DocumentId;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_orm::_dynamic::DynamicAttributeMap;
use type_bridge_orm::_entity::{OwnedAttributeInfo, TypeBridgeEntity};
use type_bridge_orm::_manager::{DynamicEntityManager, EntityManager};
use type_bridge_orm::session::backend::QueryResult;
use type_bridge_orm::session::staged::{PlanAnswer, TransactionOptions};
use type_bridge_orm::{AttributeValue, Database, InstalledRuntimeProjection, TxType};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

use super::projected_batch_executor::counted_connection;
use crate::common::rust_binding::setup_db;
use crate::plan_shop as shop;

/// A fresh shop database with `seed` written.
async fn shop_with(seed: &str) -> Database {
    let database = setup_db().await;
    database.delete_database().await.unwrap();
    database.create_database().await.unwrap();
    database
        .execute_raw(shop::SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    database.execute_raw(seed, TxType::Write).await.unwrap();
    database
}

/// True when the server takes `if { isset .. }` write blocks (3.15+).
fn spells_if(database: &Database) -> bool {
    let version = database
        .server_version()
        .expect("the live server reports its version");
    version.major > 3 || (version.major == 3 && version.minor >= 15)
}

/// The optional write blocks of `statement` are spelled for the server:
/// on 3.15+ each `if` block guards exactly `guards` (one entry per block,
/// in order), since TypeDB 3.16 only warns on a missing `isset`.
fn spelled_for_server(database: &Database, statement: &str, guards: &[&str]) {
    let write_try = ["insert try", "delete try", "update try", "put try"]
        .iter()
        .any(|stage| statement.contains(stage));
    if spells_if(database) {
        let guarded: Vec<&str> = statement
            .split("if { ")
            .skip(1)
            .map(|block| block.split(" } then").next().unwrap())
            .collect();
        assert_eq!(guarded, guards, "{statement}");
        assert!(!write_try, "{statement}");
    } else {
        assert!(write_try, "{statement}");
        assert!(!statement.contains("isset"), "{statement}");
    }
}

async fn count(database: &Database, query: &str) -> usize {
    match database.execute_raw(query, TxType::Read).await.unwrap() {
        QueryResult::Rows(rows) => rows.len(),
        other => panic!("expected rows, got {other:?}"),
    }
}

fn shop_projection() -> InstalledRuntimeProjection {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("shop.yaml").unwrap(), shop::SOURCE)]).unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(
        project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &[ProjectionHandler::rust_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap()
}

/// An item whose update names only the fields it sets.
struct Item {
    iid: Option<String>,
    fields: Vec<(&'static str, AttributeValue)>,
}

impl TypeBridgeEntity for Item {
    const TYPE_NAME: &'static str = "item";
    fn owned_attributes() -> &'static [OwnedAttributeInfo] {
        &[]
    }
    fn iid(&self) -> Option<&str> {
        self.iid.as_deref()
    }
    fn set_iid(&mut self, iid: String) {
        self.iid = Some(iid);
    }
    fn to_attribute_values(&self) -> Vec<(&'static str, AttributeValue)> {
        self.fields.clone()
    }
    fn from_document(
        document: &serde_json::Map<String, serde_json::Value>,
    ) -> type_bridge_orm::Result<Self> {
        let mut fields = Vec::new();
        if let Some(serde_json::Value::String(name)) = document.get("name") {
            fields.push(("name", AttributeValue::String(name.clone())));
        }
        if let Some(price) = document.get("price").and_then(serde_json::Value::as_i64) {
            fields.push(("price", AttributeValue::Long(price)));
        }
        Ok(Self { iid: None, fields })
    }
}

const COKE_AND_GIFT_CARD: &str = r#"insert
$coke isa item, has name "Coke", has price 19;
$gift isa item, has name "Gift card";"#;

fn priced(name: &str, price: i64) -> String {
    format!(r#"match $i isa item, has name "{name}", has price {price}; select $i;"#)
}

fn unpriced(name: &str) -> String {
    format!(r#"match $i isa item, has name "{name}"; not {{ $i has price $p; }}; select $i;"#)
}

/// The gift card gets its first price in the same `update_many` as a Coke
/// row that sets nothing: the gift card's old price, which the update
/// clears, is absent on a present owner, and Coke's row has no owner.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn the_gift_card_gets_a_price_while_coke_keeps_its_own_live() {
    let _guard = crate::common::integration_test_guard().await;
    let database = shop_with("insert $bay isa store, has name \"B-bay\";").await;
    let installed = shop_projection();
    let registry = installed.manager_registry().unwrap();
    let items = DynamicEntityManager::from_registry(
        &database,
        registry.clone(),
        registry.entity("item").unwrap(),
    );
    let seeded = items
        .insert_many(&[
            vec![
                ("name".into(), AttributeValue::String("Coke".into())),
                ("price".into(), AttributeValue::Long(19)),
            ],
            vec![("name".into(), AttributeValue::String("Gift card".into()))],
        ])
        .await
        .unwrap();
    let (coke, gift) = (seeded[0].clone(), seeded[1].clone());
    let (counted, log) = counted_connection(&database, false).await;
    let typed = EntityManager::<Item>::from_registry(&counted, registry.clone()).unwrap();

    typed
        .update_many(&[
            Item {
                iid: Some(gift),
                fields: vec![("price", AttributeValue::Long(5))],
            },
            Item {
                iid: Some(coke),
                fields: vec![],
            },
        ])
        .await
        .unwrap();

    let statements = log.lock().unwrap().statements.clone();
    assert_eq!(statements.len(), 1, "{statements:?}");
    // The clear guards the alias owner (bound only in rows that clear) and
    // the cleared value; the insert guards the optional input column.
    spelled_for_server(
        &database,
        &statements[0],
        &[
            "isset $field_owner2; isset $PlanHas1x0;",
            "isset $field_0_0;",
        ],
    );
    assert_eq!(count(&database, &priced("Gift card", 5)).await, 1);
    assert_eq!(count(&database, &priced("Coke", 19)).await, 1);
    assert_eq!(count(&database, "match $p isa price; select $p;").await, 2);
    database.delete_database().await.unwrap();
}

/// Coke's price changes and a new Pen with no price is put in the same
/// `put_many`.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn coke_is_repriced_and_a_pen_without_a_price_is_put_live() {
    let _guard = crate::common::integration_test_guard().await;
    let database = shop_with(COKE_AND_GIFT_CARD).await;
    let installed = shop_projection();
    let registry = installed.manager_registry().unwrap();
    let (counted, log) = counted_connection(&database, false).await;
    let items = DynamicEntityManager::from_registry(
        &counted,
        registry.clone(),
        registry.entity("item").unwrap(),
    );
    let rows: Vec<DynamicAttributeMap> = vec![
        vec![
            ("name".into(), AttributeValue::String("Coke".into())),
            ("price".into(), AttributeValue::Long(21)),
        ],
        vec![("name".into(), AttributeValue::String("Pen".into()))],
    ];

    let iids = items.put_many(&rows).await.unwrap();

    assert_eq!(iids.len(), 2);
    let statements = log.lock().unwrap().statements.clone();
    assert_eq!(statements.len(), 1, "{statements:?}");
    spelled_for_server(
        &database,
        &statements[0],
        &[
            "isset $field_owner2; isset $PlanHas2x0;",
            "isset $field_1_0;",
        ],
    );
    assert_eq!(count(&database, &priced("Coke", 21)).await, 1);
    assert_eq!(count(&database, &unpriced("Pen")).await, 1);
    assert_eq!(count(&database, &unpriced("Gift card")).await, 1);
    assert_eq!(count(&database, "match $p isa price; select $p;").await, 1);
    database.delete_database().await.unwrap();
}

/// Runs `plan` in one write transaction; answers the rows it matched.
async fn write(database: &Database, plan: &QueryPlan) -> u64 {
    let mut tx = database.transaction(TransactionOptions::default());
    let answer = tx.stage_plan(plan).unwrap();
    tx.commit().await.unwrap();
    match *answer.get().unwrap() {
        PlanAnswer::Matched(rows) => rows,
        ref other => panic!("expected a matched count, got {other:?}"),
    }
}

const SELLERS: &str = "match $l isa listing, links (seller: $s); select $l;";
const BAY_SELLS_COKE: &str = r#"match $l isa listing, links (seller: $s, product: $i);
$s has name "B-bay"; $i has name "Coke"; select $l;"#;

/// B-bay takes over Coke's listing, which has no seller yet, while Pen has
/// no listing: the listing and B-bay are both matched in a `try`. Without
/// B-bay, Coke's row has the listing and no store and Pen's row neither;
/// nothing is written. Once B-bay opens, Coke's listing is B-bay's, then
/// B-bay stops selling it.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn bay_takes_over_coke_only_once_it_opens_live() {
    let _guard = crate::common::integration_test_guard().await;
    let database = shop_with(
        r#"insert
$coke isa item, has name "Coke", has price 19; $pen isa item, has name "Pen";
$l isa listing, links (product: $coke);"#,
    )
    .await;
    let sells = shop::bay_takes_over(true, true, shop::bay_sells()).unwrap();
    let stops = shop::bay_takes_over(true, true, shop::bay_stops_selling()).unwrap();

    assert_eq!(write(&database, &sells).await, 2);
    assert_eq!(write(&database, &stops).await, 2);
    assert_eq!(count(&database, SELLERS).await, 0);

    database
        .execute_raw(r#"insert $bay isa store, has name "B-bay";"#, TxType::Write)
        .await
        .unwrap();
    assert_eq!(write(&database, &sells).await, 2);
    assert_eq!(count(&database, SELLERS).await, 1);
    assert_eq!(count(&database, BAY_SELLS_COKE).await, 1);
    assert_eq!(write(&database, &stops).await, 2);
    assert_eq!(count(&database, SELLERS).await, 0);
    assert_eq!(
        count(
            &database,
            "match $l isa listing, links (product: $i); select $l;"
        )
        .await,
        1
    );
    database.delete_database().await.unwrap();
}

/// Coke or Pen, its listing where it has one, then that listing's stock
/// where it has one, then `delete`: `match $item isa! item, has name
/// $item_name; { $item_name == "Coke"; } or { $item_name == "Pen"; }; try
/// { $listing isa! listing, links (product: $item); }; match try {
/// $listing has stock $listing_stock; }; delete ..;`.
fn listing_stock_deleted(delete: DeleteItem) -> QueryPlan {
    let id = |n: u16| BindingId::new(n).unwrap();
    let (item, item_name, listing, listing_stock) = (id(0), id(1), id(2), id(3));
    let named = |name: &str| QueryPattern::Value {
        comparator: ValueComparator::Equal,
        left: shop::value(item_name),
        right: QueryOperand::Literal {
            value: CanonicalValue::String(CanonicalString::new(name).unwrap()),
        },
    };
    let first: Vec<Pattern> = vec![
        QueryPattern::Isa {
            binding: item,
            include_subtypes: false,
            type_id: shop::entity("item"),
        }
        .into(),
        QueryPattern::Has {
            owner: item,
            attribute: item_name,
            attribute_id: shop::attribute("name"),
        }
        .into(),
        QueryPattern::Or {
            branches: vec![vec![named("Coke")], vec![named("Pen")]],
        }
        .into(),
        QueryPattern::Try {
            patterns: vec![
                QueryPattern::Isa {
                    binding: listing,
                    include_subtypes: false,
                    type_id: shop::listing_type(),
                },
                QueryPattern::Links {
                    relation: listing,
                    relation_id: shop::listing_type(),
                    include_subtypes: false,
                    players: vec![AssertionRolePlayer::new(shop::role("product"), item)],
                },
            ],
        }
        .into(),
    ];
    let second: Vec<Pattern> = vec![
        QueryPattern::Try {
            patterns: vec![QueryPattern::Has {
                owner: listing,
                attribute: listing_stock,
                attribute_id: shop::attribute("stock"),
            }],
        }
        .into(),
    ];
    let declared = shop::declared();
    let spec = PlanSpec {
        bindings: ["item", "item_name", "listing", "listing_stock"]
            .iter()
            .enumerate()
            .map(|(n, name)| {
                AssertionBinding::new(
                    id(u16::try_from(n).unwrap()),
                    QueryVariable::new(*name).unwrap(),
                )
            })
            .collect(),
        inputs: vec![],
        given_rows: None,
        operation: Operation::Write {
            returns: WriteReturns::Matched,
        },
        pipeline: vec![
            Stage::Match { patterns: first },
            Stage::Match { patterns: second },
            Stage::Delete {
                items: vec![delete],
            },
        ],
        output: QueryOutput::Rows { columns: vec![] },
        managed_semantics: shop::semantics(&declared),
        functions: vec![],
    };
    QueryPlan::new(spec, &declared).unwrap()
}

const STOCKED: &str = "match $l isa listing, has stock $k; select $l;";

/// Coke's listing has no stock and Pen has no listing: deleting the
/// listing's stock value, or clearing its stock, finds nothing to delete.
/// Once Pen is listed with stock 4, each removes that stock and leaves the
/// unrelated Chips listing's stock.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn a_listing_without_stock_loses_nothing_and_pens_stock_goes_live() {
    let _guard = crate::common::integration_test_guard().await;
    let listing = BindingId::new(2).unwrap();
    let deletes = [
        DeleteItem::HasValue {
            optional: true,
            owner: listing,
            field: shop::stock(),
            value: BindingId::new(3).unwrap(),
        },
        DeleteItem::Has {
            optional: true,
            owner: listing,
            field: shop::stock(),
        },
    ];
    for delete in deletes {
        let database = shop_with(
            r#"insert
$coke isa item, has name "Coke", has price 19; $pen isa item, has name "Pen";
$chips isa item, has name "Chips", has price 25;
$l1 isa listing, links (product: $coke); $l2 isa listing, links (product: $chips), has stock 3;"#,
        )
        .await;
        let plan = listing_stock_deleted(delete.clone());

        assert_eq!(write(&database, &plan).await, 2, "{delete:?}");
        assert_eq!(count(&database, STOCKED).await, 1, "{delete:?}");
        assert_eq!(
            count(&database, "match $l isa listing; select $l;").await,
            2
        );

        database
            .execute_raw(
                r#"match $pen isa item, has name "Pen";
insert $l isa listing, links (product: $pen), has stock 4;"#,
                TxType::Write,
            )
            .await
            .unwrap();
        assert_eq!(count(&database, STOCKED).await, 2);
        assert_eq!(write(&database, &plan).await, 2, "{delete:?}");
        assert_eq!(count(&database, STOCKED).await, 1, "{delete:?}");
        assert_eq!(
            count(&database, "match $l isa listing, has stock 3; select $l;").await,
            1,
            "{delete:?}"
        );
        database.delete_database().await.unwrap();
    }
}

/// B-bay lists Coke with stock 5 and keeps an empty shelf. Each listing is
/// read back as a document with its seller and its product: the empty
/// shelf's product keys are null, Coke's listing has Coke. On 3.15+ the read
/// computes the product's IID and type label in its `try` and reads the
/// product with `?`; 3.14 reads it bare. The documents are the same.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn bays_listings_read_back_with_and_without_a_product_live() {
    let _guard = crate::common::integration_test_guard().await;
    let database = shop_with(
        r#"insert
$bay isa store, has name "B-bay"; $coke isa item, has name "Coke", has price 19;
$l1 isa listing, links (seller: $bay, product: $coke), has stock 5;
$l2 isa listing, links (seller: $bay);"#,
    )
    .await;
    let declared = shop::declared();
    let mut builder = type_bridge_contract::query_plan::PlanBuilder::new();
    let listing = builder.exact(shop::listing_type());
    builder.fetch(
        listing,
        vec![
            DocumentRole::new(shop::role("seller"), true),
            DocumentRole::new(shop::role("product"), false),
        ],
    );
    let plan = builder
        .build(&declared, shop::semantics(&declared))
        .unwrap();
    let (counted, log) = counted_connection(&database, false).await;

    let mut tx = counted.transaction(TransactionOptions::default());
    let answer = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    let PlanAnswer::Documents(documents) = (*answer.get().unwrap()).clone() else {
        panic!("expected documents");
    };

    let statements = log.lock().unwrap().statements.clone();
    assert_eq!(statements.len(), 1, "{statements:?}");
    let statement = &statements[0];
    if spells_if(&database) {
        assert!(statement.contains("$PlanFetchRole1?.*"), "{statement}");
        assert!(
            statement.contains("\"_role_1_iid\": $PlanFetchRole1Iid?"),
            "{statement}"
        );
    } else {
        assert!(!statement.contains('?'), "{statement}");
    }
    // The IIDs differ per run: each one read is "<iid>", an absent one null.
    let mut read: Vec<serde_json::Value> = documents
        .into_iter()
        .map(|mut document| {
            for (key, value) in document.as_object_mut().unwrap() {
                if key.ends_with("_iid") && value.is_string() {
                    *value = serde_json::json!("<iid>");
                }
            }
            document
        })
        .collect();
    read.sort_by_key(|document| document.to_string());
    let bay = serde_json::json!({"name": "B-bay"});
    assert_eq!(
        read,
        vec![
            serde_json::json!({
                "_iid": "<iid>", "_type": "listing", "attributes": {},
                "_role_0_iid": "<iid>", "_role_0_type": "store", "_role_0_attributes": bay,
                "_role_1_iid": null, "_role_1_type": null, "_role_1_attributes": null,
            }),
            serde_json::json!({
                "_iid": "<iid>", "_type": "listing", "attributes": {"stock": 5},
                "_role_0_iid": "<iid>", "_role_0_type": "store", "_role_0_attributes": bay,
                "_role_1_iid": "<iid>", "_role_1_type": "item",
                "_role_1_attributes": {"name": "Coke", "price": 19},
            }),
        ]
    );
    database.delete_database().await.unwrap();
}

/// B-bay lists Coke and the shop has a second store, Corner. Coke read
/// with its listing's IID, crossed with both stores and then `select $item,
/// $listing`, answers two equal documents, one per row, as TypeDB answers
/// the hand-written statement. Fails if the listing's IID is read in a
/// match before the fetch, which sees the two equal rows once (one
/// document on 3.15+).
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn coke_with_its_listing_answers_a_document_per_store_live() {
    let _guard = crate::common::integration_test_guard().await;
    let database = shop_with(
        r#"insert
$bay isa store, has name "B-bay"; $corner isa store, has name "Corner";
$coke isa item, has name "Coke";
$l isa listing, links (seller: $bay, product: $coke);"#,
    )
    .await;
    let QueryResult::Documents(by_hand) = database
        .execute_raw(
            "match $item isa! item; try { $listing isa! listing, links (product: $item); };
$store isa! store; select $item, $listing; fetch { \"listing\": iid($listing) };",
            TxType::Read,
        )
        .await
        .unwrap()
    else {
        panic!("expected documents");
    };

    let id = |n: u16| BindingId::new(n).unwrap();
    let (item, listing, store) = (id(0), id(1), id(2));
    let mut document = ThingDocument::new(item, vec![]);
    document.scalars.push(DocumentScalar {
        key: QueryVariable::new("listing").unwrap(),
        binding: listing,
    });
    let isa = |binding, name| -> Pattern {
        QueryPattern::Isa {
            binding,
            type_id: shop::entity(name),
            include_subtypes: false,
        }
        .into()
    };
    let declared = shop::declared();
    let plan = QueryPlan::new(
        PlanSpec {
            bindings: vec![
                AssertionBinding::new(item, QueryVariable::new("item").unwrap()),
                AssertionBinding::new(listing, QueryVariable::new("listing").unwrap()),
                AssertionBinding::new(store, QueryVariable::new("store").unwrap()),
            ],
            inputs: vec![],
            given_rows: None,
            operation: Operation::Rows,
            pipeline: vec![
                Stage::Match {
                    patterns: vec![
                        isa(item, "item"),
                        QueryPattern::Try {
                            patterns: vec![QueryPattern::Links {
                                relation: listing,
                                relation_id: shop::listing_type(),
                                include_subtypes: false,
                                players: vec![AssertionRolePlayer::new(
                                    shop::role("product"),
                                    item,
                                )],
                            }],
                        }
                        .into(),
                        isa(store, "store"),
                    ],
                },
                Stage::Select {
                    bindings: vec![item, listing],
                },
                Stage::Fetch(document),
            ],
            output: QueryOutput::Rows { columns: vec![] },
            managed_semantics: shop::semantics(&declared),
            functions: vec![],
        },
        &declared,
    )
    .unwrap();
    let mut tx = database.transaction(TransactionOptions::default());
    let answer = tx.stage_plan(&plan).unwrap();
    tx.commit().await.unwrap();
    let PlanAnswer::Documents(documents) = (*answer.get().unwrap()).clone() else {
        panic!("expected documents");
    };

    assert_eq!(by_hand.len(), 2, "{by_hand:?}");
    assert_eq!(documents.len(), by_hand.len(), "{documents:?}");
    for document in &documents {
        assert_eq!(document["listing"], by_hand[0]["listing"], "{documents:?}");
    }
    database.delete_database().await.unwrap();
}

/// The stationer's schema: an item's tags hold several values, its note
/// and its price at most one.
const STATIONER_TYPEQL: &str = "define
attribute name, value string; attribute tag, value string;
attribute note, value string; attribute price, value integer;
entity item, owns name @key, owns tag @card(0..), owns note @card(0..1),
  owns price @card(0..1);";

/// The pen has two tags and a note; the mug has a note and no tags.
const PEN_AND_MUG: &str = r#"insert
$pen isa item, has name "Pen", has tag "blue", has tag "refill", has note "fragile", has price 3;
$mug isa item, has name "Mug", has note "chipped", has price 8;"#;

/// Every item as `name tags note price`, sorted, to compare stored state.
const STATIONERY: &str = r#"match $i isa item, has name $n;
fetch { "name": $n, "tags": [ $i.tag ], "note": $i.note, "price": $i.price };"#;

/// `name`'s tags and note are cleared and its price set from a plan input,
/// in one statement: one match binds the old values, one delete removes
/// them, the update reads the input.
fn clear_and_reprice(name: &str, price: i64) -> QueryPlan {
    use type_bridge_contract::id::{TypeId, TypeKind};
    use type_bridge_contract::query_plan::{InputColumn, InputColumnId, InputRow, Set};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint;
    use type_bridge_contract::value::ValueTypeTag;
    let declared = type_bridge_schema_compat::typeql_to_declared(
        DocumentId::new("stationer.tql").unwrap(),
        STATIONER_TYPEQL,
    )
    .unwrap();
    let id = |n: u16| BindingId::new(n).unwrap();
    let (item, item_name) = (id(0), id(1));
    let item_type = TypeId::new(TypeKind::Entity, "item").unwrap();
    let field =
        |attribute: &str| OwnsFactId::new(item_type.clone(), shop::attribute(attribute)).unwrap();
    let column = InputColumnId::new(0);
    let spec = PlanSpec {
        bindings: ["item", "item_name"]
            .iter()
            .enumerate()
            .map(|(n, binding)| {
                AssertionBinding::new(
                    id(u16::try_from(n).unwrap()),
                    QueryVariable::new(*binding).unwrap(),
                )
            })
            .collect(),
        inputs: vec![InputColumn::new(
            column,
            QueryVariable::new("price").unwrap(),
            ValueTypeTag::Long,
            false,
        )],
        given_rows: Some(vec![InputRow::new(vec![Some(CanonicalValue::Long(price))])]),
        operation: Operation::Write {
            returns: WriteReturns::Matched,
        },
        pipeline: vec![
            Stage::Match {
                patterns: vec![
                    QueryPattern::Isa {
                        binding: item,
                        include_subtypes: false,
                        type_id: item_type.clone(),
                    }
                    .into(),
                    QueryPattern::Has {
                        owner: item,
                        attribute: item_name,
                        attribute_id: shop::attribute("name"),
                    }
                    .into(),
                    QueryPattern::Value {
                        comparator: ValueComparator::Equal,
                        left: shop::value(item_name),
                        right: QueryOperand::Literal {
                            value: CanonicalValue::String(CanonicalString::new(name).unwrap()),
                        },
                    }
                    .into(),
                ],
            },
            Stage::Delete {
                items: ["tag", "note"]
                    .map(|attribute| DeleteItem::Has {
                        optional: false,
                        owner: item,
                        field: field(attribute),
                    })
                    .to_vec(),
            },
            Stage::Update {
                sets: vec![Set::Field {
                    optional: false,
                    owner: item,
                    field: field("price"),
                    operand: QueryOperand::Input { column },
                }],
            },
        ],
        output: QueryOutput::Rows { columns: vec![] },
        managed_semantics: ManagedSemanticSchemaFingerprint::compute(
            SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            STATIONER_TYPEQL.as_bytes(),
        )
        .unwrap(),
        functions: vec![],
    };
    QueryPlan::new(spec, &declared).unwrap()
}

/// A fresh stationer's database with the pen and the mug.
async fn stationer(database: &Database) {
    database.delete_database().await.unwrap();
    database.create_database().await.unwrap();
    database
        .execute_raw(STATIONER_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    database
        .execute_raw(PEN_AND_MUG, TxType::Write)
        .await
        .unwrap();
}

async fn stationery(database: &Database) -> Vec<String> {
    let QueryResult::Documents(documents) = database
        .execute_raw(STATIONERY, TxType::Read)
        .await
        .unwrap()
    else {
        panic!("expected documents");
    };
    let mut items: Vec<String> = documents.iter().map(ToString::to_string).collect();
    items.sort();
    items
}

/// Clearing the pen's tags and note and repricing it from an input answers
/// two rows, one per old tag: the `try` that binds the old tags yields one
/// row each, as TypeDB does for the same TypeQL (measured on 3.16.0-rc0;
/// two fields with two values each answer four). The mug, whose note is
/// its only cleared value, answers one row. Each run stores exactly what
/// the hand-written TypeQL stores, and the lowered statement has no
/// `select` or `distinct` between the clear and the update.
#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn clearing_the_pens_two_tags_answers_two_rows_as_typedb_does_live() {
    let _guard = crate::common::integration_test_guard().await;
    let database = setup_db().await;
    let block = |value: &str| {
        if spells_if(&database) {
            format!("if {{ isset ${value}; }} then {{ has ${value} of $i; }};")
        } else {
            format!("try {{ has ${value} of $i; }};")
        }
    };
    for (name, rows) in [("Pen", 2), ("Mug", 1)] {
        stationer(&database).await;
        let by_hand = format!(
            r#"match $i isa item, has name "{name}";
try {{ $i has tag $t; }}; try {{ $i has note $o; }};
delete {} {}
update $i has price 4;
reduce $count = count;"#,
            block("t"),
            block("o"),
        );
        let QueryResult::Rows(counted) =
            database.execute_raw(&by_hand, TxType::Write).await.unwrap()
        else {
            panic!("expected the count row");
        };
        assert_eq!(counted.len(), 1, "{counted:?}");
        assert_eq!(counted[0]["count"]["value"], rows, "{counted:?}");
        let stored_by_hand = stationery(&database).await;

        stationer(&database).await;
        let (counted, log) = counted_connection(&database, false).await;
        let plan = clear_and_reprice(name, 4);
        assert_eq!(write(&counted, &plan).await, rows, "{name}");
        assert_eq!(stationery(&database).await, stored_by_hand, "{name}");
        let statements = log.lock().unwrap().statements.clone();
        assert_eq!(statements.len(), 1, "{statements:?}");
        assert!(!statements[0].contains("distinct"), "{}", statements[0]);
        assert!(!statements[0].contains("select"), "{}", statements[0]);
    }
    database.delete_database().await.unwrap();
}
