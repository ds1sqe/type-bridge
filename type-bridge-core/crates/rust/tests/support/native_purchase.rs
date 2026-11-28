//! The design's purchase spelled with the core's step calls: the program a
//! typed purchase must lower to, byte for byte. The Rust guide's example is
//! checked against it too.

use type_bridge::__steps::{Thing, Value, insert, plan, program};
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::ArithOp;
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

/// The canonical explanation bytes of buying item `I1` for account `A1`
/// as `order`: take one from stock, charge the price, record the purchase.
pub fn native_purchase<S: type_bridge::schema::PlanSchema>(order: &str) -> Vec<u8> {
    let attribute = |name| AttributeId::new(name).unwrap();
    let entity = |name| TypeId::new(TypeKind::Entity, name).unwrap();
    let relation = TypeId::new(TypeKind::Relation, "purchase").unwrap();
    let owns = |owner: &TypeId, name| OwnsFactId::new(owner.clone(), attribute(name)).unwrap();
    let text =
        |value: &str| Value::literal(CanonicalValue::String(CanonicalString::new(value).unwrap()));
    let long = |value| Value::literal(CanonicalValue::Long(value));
    let item = Thing::get(entity("item"), attribute("item-id"), text("I1"));
    let item = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let buyer = Thing::get(entity("account"), attribute("account-id"), text("A1"));
    let buyer = buyer.and(buyer.field(attribute("balance")).compare(
        ValueComparator::GreaterOrEqual,
        &item.field(attribute("price")),
    ));
    let take = item.set(vec![(
        owns(&entity("item"), "stock"),
        Value::arith(ArithOp::Sub, item.field(attribute("stock")), long(1)),
    )]);
    let charge = buyer.set(vec![(
        owns(&entity("account"), "balance"),
        Value::arith(
            ArithOp::Sub,
            buyer.field(attribute("balance")),
            item.field(attribute("price")),
        ),
    )]);
    let (record, _) = insert(
        relation.clone(),
        vec![(owns(&relation, "order-id"), text(order))],
        vec![
            (RoleId::new("purchase", "buyer").unwrap(), buyer),
            (RoleId::new("purchase", "item").unwrap(), item),
        ],
    );
    program::<S>(&plan(&[take, charge, record]))
        .expect("the native purchase builds")
        .explain()
        .expect("the native purchase explains")
        .canonical_bytes()
        .expect("the explanation encodes")
}
