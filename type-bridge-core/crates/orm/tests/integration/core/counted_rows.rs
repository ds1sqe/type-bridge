//! A count counts the rows that reach it, as TypeDB does: the library adds
//! no `select` and no `distinct` before a count. Items dearer than some
//! cheap item (under 10) on Pen 2, Mug 5 and Coke 19 are the rows
//! (Mug, Pen), (Coke, Pen) and (Coke, Mug): three rows, two items.

use type_bridge_contract::migration_assertion::ValueComparator::{Greater, Less};
use type_bridge_contract::query_plan::{PlanBuilder, QueryOperand, QueryPlan};
use type_bridge_contract::query_steps::{Thing, Value};
use type_bridge_contract::value::CanonicalValue;
use type_bridge_orm::session::backend::QueryResult;
use type_bridge_orm::session::staged::{PlanAnswer, TransactionOptions};
use type_bridge_orm::{Database, TxType};

use crate::common::rust_binding::setup_db;
use crate::plan_shop as shop;

const SEED: &str = r#"insert
$pen isa item, has name "Pen", has price 2;
$mug isa item, has name "Mug", has price 5;
$coke isa item, has name "Coke", has price 19;"#;

const JOIN: &str = "match $c isa item, has price $cp; $cp < 10; \
                    $d isa item, has price $dp; $dp > $cp;";

async fn counted(database: &Database, plan: &QueryPlan) -> PlanAnswer {
    let mut tx = database.transaction(TransactionOptions::default());
    let answer = tx.stage_plan(plan).unwrap();
    tx.commit().await.unwrap();
    (*answer.get().unwrap()).clone()
}

async fn raw_count(database: &Database, tail: &str) -> i64 {
    let query = format!("{JOIN} {tail} reduce $n = count;");
    let QueryResult::Rows(rows) = database.execute_raw(&query, TxType::Read).await.unwrap() else {
        panic!("rows");
    };
    rows[0]["n"]["value"].as_i64().unwrap()
}

#[tokio::test]
#[ignore = "requires a live TypeDB server"]
async fn a_count_over_dearer_items_counts_the_rows_of_the_join_live() {
    let _guard = crate::common::integration_test_guard().await;
    let database = setup_db().await;
    database.delete_database().await.unwrap();
    database.create_database().await.unwrap();
    database
        .execute_raw(shop::SCHEMA_TYPEQL, TxType::Schema)
        .await
        .unwrap();
    database.execute_raw(SEED, TxType::Write).await.unwrap();
    let declared = shop::declared();
    let build = |select: bool, distinct: bool, exists: bool| {
        let mut plan = PlanBuilder::new();
        let cheap = plan.exact(shop::entity("item"));
        let dearer = plan.exact(shop::entity("item"));
        let cheap_price = plan.field(cheap, shop::attribute("price"));
        let dearer_price = plan.field(dearer, shop::attribute("price"));
        plan.compare(
            QueryOperand::Binding {
                binding: cheap_price,
            },
            Less,
            QueryOperand::Literal {
                value: CanonicalValue::Long(10),
            },
        );
        plan.compare(
            QueryOperand::Binding {
                binding: dearer_price,
            },
            Greater,
            QueryOperand::Binding {
                binding: cheap_price,
            },
        );
        if select {
            plan.select(vec![dearer]);
        }
        if distinct {
            plan.distinct();
        }
        if exists {
            plan.exists();
        } else {
            plan.count();
        }
        plan.build(&declared, shop::semantics(&declared)).unwrap()
    };

    // TypeDB's own counts of the same TypeQL.
    assert_eq!(raw_count(&database, "").await, 3);
    assert_eq!(raw_count(&database, "select $d;").await, 3);
    assert_eq!(raw_count(&database, "select $d; distinct;").await, 2);

    // The builder's counts are TypeDB's: every row, a `select` keeps every
    // row, and the `distinct` the caller writes counts each item once.
    assert_eq!(
        counted(&database, &build(false, false, false)).await,
        PlanAnswer::Count(3)
    );
    assert_eq!(
        counted(&database, &build(true, false, false)).await,
        PlanAnswer::Count(3)
    );
    assert_eq!(
        counted(&database, &build(true, true, false)).await,
        PlanAnswer::Count(2)
    );
    assert_eq!(
        counted(&database, &build(false, false, true)).await,
        PlanAnswer::Exists(true)
    );

    // A step count counts the match's rows, as the raw count above: the
    // step lowering adds no `select` or `distinct`.
    let cheap = Thing::exact(shop::entity("item"));
    let cheap = cheap.and(
        cheap
            .field(shop::attribute("price"))
            .compare(Less, &Value::literal(CanonicalValue::Long(10))),
    );
    let dearer = Thing::exact(shop::entity("item"));
    let dearer = dearer.and(
        dearer
            .field(shop::attribute("price"))
            .compare(Greater, &cheap.field(shop::attribute("price"))),
    );
    let step = dearer
        .step()
        .count()
        .record()
        .unwrap()
        .builder
        .build(&declared, shop::semantics(&declared))
        .unwrap();
    assert_eq!(counted(&database, &step).await, PlanAnswer::Count(3));
    database.delete_database().await.unwrap();
}
