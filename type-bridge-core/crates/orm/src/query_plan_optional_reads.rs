//! Matches that read a variable which may be absent in a row, from the
//! shop's own manager calls and step plans, lowered for TypeDB 3.14 (read
//! bare, presence `$v == $v`) and for 3.15 and newer, which warn on that
//! ("Deprecated usage of optional variable"): each block that reads one
//! starts with `isset`, and a presence check is that `isset`. TypeDB 3.16
//! injects the same `isset` itself, so the rows do not change. A fetch
//! entry over such a variable reads it `$v?` on 3.15+, and `iid` / `label`
//! of one are computed by a `let` in the `try` that binds it, since the
//! call warns even as `iid($v?)`.

use super::write_blocks::shop;
use super::{lower_inner, tql};
use crate::_dynamic::{DynamicAttributeMap, DynamicRolePlayerInput};
use crate::AttributeValue;
use crate::plan_builders::bulk_write::WriteKind;
use crate::plan_builders::manager::ManagerPlans;
use std::collections::BTreeSet;
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::migration_assertion::{
    AssertionBinding, AssertionRolePlayer, BindingId, QueryVariable,
};
use type_bridge_contract::query_plan::{
    DeleteItem, DocumentRole, DocumentScalar, Operation, PlanBuilder, PlanSpec, QueryOutput,
    QueryPattern, QueryPlan, Reducer, Stage, ThingDocument,
};

const COKE: &str = "0x1e00000000000000000001";
const PEN: &str = "0x1e00000000000000000002";
const COKE_LISTING: &str = "0x1e00000000000000000003";

fn lowered(plan: &QueryPlan, form: tql::OptionalForm) -> String {
    tql::render(&lower_inner(plan, false, false, form).unwrap().query).unwrap()
}

/// The whole statement in both spellings.
fn spelled_exactly(plan: &QueryPlan, try_form: &str, isset_form: &str) {
    assert_eq!(lowered(plan, tql::OptionalForm::Try), try_form);
    assert_eq!(lowered(plan, tql::OptionalForm::IsSet), isset_form);
}

/// The shop's managers, as an application installs them.
fn plans() -> ManagerPlans {
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_schema::{project, resolve};
    let resolved = resolve(
        &shop::declared(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let installed = crate::InstalledRuntimeProjection::try_new(
        project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &[ProjectionHandler::rust_v1()],
            &[],
        )
        .unwrap(),
    )
    .unwrap();
    ManagerPlans::new(installed.manager_registry().unwrap())
}

/// The plan of the first statement a manager call sends.
fn first_statement(
    name: &str,
    kind: WriteKind,
    rows: &[(
        Option<&str>,
        &DynamicAttributeMap,
        &[DynamicRolePlayerInput],
    )],
) -> QueryPlan {
    let mut program = plans().write_many(name, kind, rows).unwrap();
    program.next().unwrap().unwrap().plan.local().clone()
}

fn named(name: &str) -> (String, AttributeValue) {
    ("name".into(), AttributeValue::String(name.into()))
}

fn priced(price: i64) -> (String, AttributeValue) {
    ("price".into(), AttributeValue::Long(price))
}

fn coke_repriced_pen_untouched() -> QueryPlan {
    // `EntityManager::update_many`: Coke's row sets 21, Pen's nothing. The
    // price owner is matched only in rows that bring a price.
    first_statement(
        "item",
        WriteKind::PartialUpdate,
        &[
            (Some(COKE), &vec![priced(21)], &[]),
            (Some(PEN), &vec![], &[]),
        ],
    )
}

#[test]
fn update_many_reads_the_price_column_and_the_owner_it_matched_optionally() {
    // 3.15+: the owner's `try` starts with `isset $field_0_0` (it was the
    // presence check), each IID branch reads the optional target column,
    // and the clear's match reads the owner bound in that `try`.
    spelled_exactly(
        &coke_repriced_pen_untouched(),
        "given $ordinal_input: integer, $target_iid: string?, $identity_route: integer, $field_0_0: integer?; \
        match $root0 isa item; { { $target_iid == \"0x1e00000000000000000001\"; \
        $root0 iid 0x1e00000000000000000001; \
        } or { $target_iid == \"0x1e00000000000000000002\"; \
        $root0 iid 0x1e00000000000000000002; }; \
        } or { not { $target_iid == $target_iid; \n}; }; \
        try { $field_owner2 isa item; \n $identity_route == 0; \n $field_0_0 == $field_0_0; \n { $target_iid == \"0x1e00000000000000000001\"; \
        $field_owner2 iid 0x1e00000000000000000001; \
        } or { $target_iid == \"0x1e00000000000000000002\"; \
        $field_owner2 iid 0x1e00000000000000000002; }; \n}; let $ordinal1 = $ordinal_input; \
        match try { $field_owner2 has price $PlanHas1x0; \n $PlanHas1x0 isa! price; \n}; \
        delete try { has $PlanHas1x0 of $field_owner2; }; \
        insert try { $root0 has price == $field_0_0; \n}; reduce $PlanCount = count;",
        "given $ordinal_input: integer, $target_iid: string?, $identity_route: integer, $field_0_0: integer?; \
        match $root0 isa item; { { isset $target_iid; \
        $target_iid == \"0x1e00000000000000000001\"; $root0 iid 0x1e00000000000000000001; \
        } or { isset $target_iid; $target_iid == \"0x1e00000000000000000002\"; \
        $root0 iid 0x1e00000000000000000002; }; } or { not { isset $target_iid; \n}; }; \
        try { isset $field_0_0; \n $field_owner2 isa item; \n $identity_route == 0; \n { isset $target_iid; \
        $target_iid == \"0x1e00000000000000000001\"; \
        $field_owner2 iid 0x1e00000000000000000001; } or { isset $target_iid; \
        $target_iid == \"0x1e00000000000000000002\"; \
        $field_owner2 iid 0x1e00000000000000000002; }; \n}; let $ordinal1 = $ordinal_input; \
        match try { isset $field_owner2; \n $field_owner2 has price $PlanHas1x0; \n $PlanHas1x0 isa! price; \n}; \
        delete if { isset $field_owner2; isset $PlanHas1x0; \
        } then { has $PlanHas1x0 of $field_owner2; }; insert if { isset $field_0_0; \
        } then { $root0 has price == $field_0_0; }; reduce $PlanCount = count;",
    );
}

fn coke_repriced_pen_cleared() -> QueryPlan {
    // `update_many_and_get_exact`: every field is named, so Pen's row
    // without a price clears Pen's price.
    first_statement(
        "item",
        WriteKind::Update,
        &[
            (Some(COKE), &vec![named("Coke"), priced(21)], &[]),
            (Some(PEN), &vec![named("Pen")], &[]),
        ],
    )
}

#[test]
fn a_full_update_replaces_the_key_and_clears_pens_price() {
    // Every row names its item by IID, so the key `name` is cleared and
    // written like the price; the clears read only mandatory `$root0`, so
    // their `try` has no `isset`.
    spelled_exactly(
        &coke_repriced_pen_cleared(),
        "given $ordinal_input: integer, $target_iid: string, $field_0_0: string, $field_1_0: integer?; match $root0 isa! item; { $target_iid == \"0x1e00000000000000000001\"; $root0 iid 0x1e00000000000000000001; } or { $target_iid == \"0x1e00000000000000000002\"; $root0 iid 0x1e00000000000000000002; }; let $ordinal1 = $ordinal_input; match try { $root0 has name $PlanHas1x0; \n $PlanHas1x0 isa! name; \n}; try { $root0 has price $PlanHas1x1; \n $PlanHas1x1 isa! price; \n}; delete try { has $PlanHas1x0 of $root0; }; try { has $PlanHas1x1 of $root0; }; insert try { $root0 has name == $field_0_0; \n}; try { $root0 has price == $field_1_0; \n}; select $root0, $ordinal1; distinct; fetch { \"_iid\": iid($root0), \"_type\": ( match $root0 isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $root0.*}, \"ordinal\": $ordinal1};",
        "given $ordinal_input: integer, $target_iid: string, $field_0_0: string, $field_1_0: integer?; match $root0 isa! item; { $target_iid == \"0x1e00000000000000000001\"; $root0 iid 0x1e00000000000000000001; } or { $target_iid == \"0x1e00000000000000000002\"; $root0 iid 0x1e00000000000000000002; }; let $ordinal1 = $ordinal_input; match try { $root0 has name $PlanHas1x0; \n $PlanHas1x0 isa! name; \n}; try { $root0 has price $PlanHas1x1; \n $PlanHas1x1 isa! price; \n}; delete if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $root0; }; if { isset $PlanHas1x1; } then { has $PlanHas1x1 of $root0; }; insert $root0 has name == $field_0_0; if { isset $field_1_0; } then { $root0 has price == $field_1_0; }; select $root0, $ordinal1; distinct; fetch { \"_iid\": iid($root0), \"_type\": ( match $root0 isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $root0.*}, \"ordinal\": $ordinal1};",
    );
}

fn coke_becomes_cola() -> QueryPlan {
    // `update_many` that changes Coke's key.
    first_statement(
        "item",
        WriteKind::PartialUpdate,
        &[
            (Some(COKE), &vec![named("Cola")], &[]),
            (Some(PEN), &vec![], &[]),
        ],
    )
}

#[test]
fn a_key_changing_update_writes_cokes_new_name() {
    // The key is a field like any other for a thing named by IID: Coke's
    // `name` is cleared and written. Pen names no field, so it is not in
    // the first statement.
    spelled_exactly(
        &coke_becomes_cola(),
        "given $ordinal_input: integer, $target_iid: string?, $identity_route: integer, $field_0_0: string; match $root0 isa item; { $root0 iid 0x1e00000000000000000001; } or { not { $target_iid == $target_iid; \n}; }; let $ordinal1 = $ordinal_input; match try { $root0 has name $PlanHas1x0; \n $PlanHas1x0 isa! name; \n}; delete try { has $PlanHas1x0 of $root0; }; insert try { $root0 has name == $field_0_0; \n}; reduce $PlanCount = count;",
        "given $ordinal_input: integer, $target_iid: string?, $identity_route: integer, $field_0_0: string; match $root0 isa item; { $root0 iid 0x1e00000000000000000001; } or { not { isset $target_iid; \n}; }; let $ordinal1 = $ordinal_input; match try { $root0 has name $PlanHas1x0; \n $PlanHas1x0 isa! name; \n}; delete if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $root0; }; insert $root0 has name == $field_0_0; reduce $PlanCount = count;",
    );
}

fn coke_repriced_and_pen_put() -> QueryPlan {
    // `DynamicEntityManager::put_many`: Coke with 21, a new Pen with no
    // price.
    first_statement(
        "item",
        WriteKind::PartialPut,
        &[
            (None, &vec![named("Coke"), priced(21)], &[]),
            (None, &vec![named("Pen")], &[]),
        ],
    )
}

#[test]
fn put_many_reads_the_price_column_where_it_finds_the_owner() {
    spelled_exactly(
        &coke_repriced_and_pen_put(),
        "given $ordinal_input: integer, $field_0_0: string, $field_1_0: integer?; \
        match try { $field_owner2 isa item; \n $field_1_0 == $field_1_0; \n $field_owner2 has name $owner_key3; \n $owner_key3 == $field_0_0; \n}; \
        let $ordinal1 = $ordinal_input; put $root0 isa item, has name == $field_0_0; \
        match try { $field_owner2 has price $PlanHas2x0; \n $PlanHas2x0 isa! price; \n}; \
        delete try { has $PlanHas2x0 of $field_owner2; }; \
        insert try { $root0 has price == $field_1_0; \n}; select $root0, $ordinal1; \
        distinct; select $ordinal1, $root0;",
        "given $ordinal_input: integer, $field_0_0: string, $field_1_0: integer?; \
        match try { isset $field_1_0; \n $field_owner2 isa item; \n $field_owner2 has name $owner_key3; \n $owner_key3 == $field_0_0; \n}; \
        let $ordinal1 = $ordinal_input; put $root0 isa item, has name == $field_0_0; \
        match try { isset $field_owner2; \n $field_owner2 has price $PlanHas2x0; \n $PlanHas2x0 isa! price; \n}; \
        delete if { isset $field_owner2; isset $PlanHas2x0; \
        } then { has $PlanHas2x0 of $field_owner2; }; insert if { isset $field_1_0; \
        } then { $root0 has price == $field_1_0; }; select $root0, $ordinal1; distinct; \
        select $ordinal1, $root0;",
    );
}

fn bay_lists_coke_and_an_empty_shelf() -> QueryPlan {
    // A listing insert: B-bay sells Coke in the first row, and nothing yet
    // in the second, whose product column is absent.
    let player = |role: &str, player_type: &str, name: &str| DynamicRolePlayerInput {
        role_name: role.into(),
        player_type_name: player_type.into(),
        iid: None,
        key: Some(("name".into(), AttributeValue::String(name.into()))),
    };
    let bay = player("seller", "store", "B-bay");
    first_statement(
        "listing",
        WriteKind::Insert,
        &[
            (
                None,
                &vec![],
                &[bay.clone(), player("product", "item", "Coke")],
            ),
            (None, &vec![], &[bay]),
        ],
    )
}

#[test]
fn a_listing_insert_reads_its_product_column_only_where_the_row_has_one() {
    // The product's `try`, and the `or` branch that requires it to exist,
    // start with `isset $player_0_0`; the absence branch is
    // `not { isset $player_0_0; }`. The document read back reads its
    // roles, both bound in a `try`, with `?` (3.15+).
    spelled_exactly(
        &bay_lists_coke_and_an_empty_shelf(),
        "given $ordinal_input: integer, $player_0_0: string?, $player_1_0: string; \
        match try { $optional_player4 isa! item; \n $optional_player4 has name $key5; \n $key5 == $player_0_0; \n}; \
        { not { $player_0_0 == $player_0_0; \n}; } or { $guard2 isa! item; \
        $guard2 has name $key3; $key3 == $player_0_0; }; { $player6 isa! store; \
        $player6 has name $key7; $key7 == $player_1_0; }; let $ordinal1 = $ordinal_input; \
        insert $root0 isa listing; \
        insert try { $root0 links (product: $optional_player4); \n}; \
        $root0 links (seller: $player6); select $root0, $ordinal1; distinct; \
        match \
        try { $root0 links (product: $PlanFetchRole0); \n $PlanFetchRole0 isa! $PlanFetchRole0Type; \n}; \
        try { $root0 links (seller: $PlanFetchRole1); \n $PlanFetchRole1 isa! $PlanFetchRole1Type; \n}; \
        fetch { \"_iid\": iid($root0), \"_type\": ( match $root0 isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $root0.*}, \"ordinal\": $ordinal1, \"_role_0_iid\": iid($PlanFetchRole0), \"_role_0_type\": label($PlanFetchRole0Type), \"_role_0_attributes\": {  $PlanFetchRole0.*}, \"_role_1_iid\": iid($PlanFetchRole1), \"_role_1_type\": label($PlanFetchRole1Type), \"_role_1_attributes\": {  $PlanFetchRole1.*}};",
        "given $ordinal_input: integer, $player_0_0: string?, $player_1_0: string; \
        match try { isset $player_0_0; \n $optional_player4 isa! item; \n $optional_player4 has name $key5; \n $key5 == $player_0_0; \n}; \
        { not { isset $player_0_0; \n}; } or { isset $player_0_0; $guard2 isa! item; \
        $guard2 has name $key3; $key3 == $player_0_0; }; { $player6 isa! store; \
        $player6 has name $key7; $key7 == $player_1_0; }; let $ordinal1 = $ordinal_input; \
        insert $root0 isa listing; insert if { isset $optional_player4; \
        } then { $root0 links (product: $optional_player4); }; \
        $root0 links (seller: $player6); select $root0, $ordinal1; distinct; \
        match \
        try { $root0 links (product: $PlanFetchRole0); \n $PlanFetchRole0 isa! $PlanFetchRole0Type; \n \
        let $PlanFetchRole0Iid = iid($PlanFetchRole0); \n let $PlanFetchRole0Label = label($PlanFetchRole0Type); \n}; \
        try { $root0 links (seller: $PlanFetchRole1); \n $PlanFetchRole1 isa! $PlanFetchRole1Type; \n \
        let $PlanFetchRole1Iid = iid($PlanFetchRole1); \n let $PlanFetchRole1Label = label($PlanFetchRole1Type); \n}; \
        fetch { \"_iid\": iid($root0), \"_type\": ( match $root0 isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $root0.*}, \"ordinal\": $ordinal1, \
        \"_role_0_iid\": $PlanFetchRole0Iid?, \"_role_0_type\": $PlanFetchRole0Label?, \"_role_0_attributes\": {  $PlanFetchRole0?.*}, \
        \"_role_1_iid\": $PlanFetchRole1Iid?, \"_role_1_type\": $PlanFetchRole1Label?, \"_role_1_attributes\": {  $PlanFetchRole1?.*}};",
    );
}

fn listing_stock_where_listed() -> QueryPlan {
    // Every item with its listing where it has one, then that listing's
    // stock: Pen has no listing.
    let declared = shop::declared();
    let mut plan = PlanBuilder::new();
    let item = plan.exact(shop::entity("item"));
    plan.optional();
    let listing = plan.exact(shop::listing_type());
    plan.links(listing, shop::role("product"), item);
    plan.end();
    plan.rematch();
    plan.optional();
    let stock = plan.field(listing, shop::attribute("stock"));
    plan.end();
    plan.returning(vec![item, stock]);
    plan.build(&declared, shop::semantics(&declared)).unwrap()
}

#[test]
fn a_later_match_guards_the_listing_an_earlier_try_bound() {
    spelled_exactly(
        &listing_stock_where_listed(),
        "match $item isa! item; try { $listing isa! listing, links (product: $item); \n}; \
        match try { $listing has stock $listing_stock; \n}; select $item, $listing_stock;",
        "match $item isa! item; try { $listing isa! listing, links (product: $item); \n}; \
        match try { isset $listing; \n $listing has stock $listing_stock; \n}; \
        select $item, $listing_stock;",
    );
}

fn listings_stocked_below_their_cheapest_price() -> QueryPlan {
    // B-bay's listings whose stock is below their item's cheapest price;
    // the gift card has no price, so its listing's `min` is unset.
    let declared = shop::declared();
    let shop::Shelf {
        mut plan,
        listing,
        price,
        ..
    } = shop::bay_listings(false, true);
    let cheapest = plan.reduce(vec![listing], &[(Reducer::Min, Some(price))])[0];
    plan.rematch();
    let stock = plan.field(listing, shop::attribute("stock"));
    plan.compare(
        shop::value(stock),
        ValueComparator::Less,
        shop::value(cheapest),
    );
    plan.returning(vec![listing, cheapest]);
    plan.build(&declared, shop::semantics(&declared)).unwrap()
}

#[test]
fn a_later_match_guards_the_cheapest_price_a_min_may_leave_unset() {
    spelled_exactly(
        &listings_stocked_below_their_cheapest_price(),
        "given $name: string; match $store isa! store; $item isa! item; \
        $store has name $store_name; \
        $listing isa! listing, links (product: $item, seller: $store); $store_name == $name; \
        try { $item has price $item_price; \n}; \
        reduce $min_item_price = min($item_price) groupby $listing; \
        match $listing has stock $listing_stock; $listing_stock < $min_item_price; \
        select $listing, $min_item_price;",
        "given $name: string; match $store isa! store; $item isa! item; \
        $store has name $store_name; \
        $listing isa! listing, links (product: $item, seller: $store); $store_name == $name; \
        try { $item has price $item_price; \n}; \
        reduce $min_item_price = min($item_price) groupby $listing; \
        match isset $min_item_price; $listing has stock $listing_stock; \
        $listing_stock < $min_item_price; select $listing, $min_item_price;",
    );
}

fn listings_with_their_products() -> QueryPlan {
    // Every listing as a document with its seller and its product: Coke's
    // listing has a product, the empty shelf's has none.
    let declared = shop::declared();
    let mut plan = PlanBuilder::new();
    let listing = plan.exact(shop::listing_type());
    plan.fetch(
        listing,
        vec![
            DocumentRole::new(shop::role("seller"), true),
            DocumentRole::new(shop::role("product"), false),
        ],
    );
    plan.build(&declared, shop::semantics(&declared)).unwrap()
}

#[test]
fn a_listing_document_reads_its_absent_product_with_a_question_mark() {
    // 3.15+: the product's IID and type label are computed in its `try`
    // and every product entry reads `?`; the required seller is read bare.
    spelled_exactly(
        &listings_with_their_products(),
        "match $listing isa! listing; match \
        $listing links (seller: $PlanFetchRole0); $PlanFetchRole0 isa! $PlanFetchRole0Type; \
        try { $listing links (product: $PlanFetchRole1); \n $PlanFetchRole1 isa! $PlanFetchRole1Type; \n}; \
        fetch { \"_iid\": iid($listing), \"_type\": ( match $listing isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $listing.*}, \
        \"_role_0_iid\": iid($PlanFetchRole0), \"_role_0_type\": label($PlanFetchRole0Type), \"_role_0_attributes\": {  $PlanFetchRole0.*}, \
        \"_role_1_iid\": iid($PlanFetchRole1), \"_role_1_type\": label($PlanFetchRole1Type), \"_role_1_attributes\": {  $PlanFetchRole1.*}};",
        "match $listing isa! listing; match \
        $listing links (seller: $PlanFetchRole0); $PlanFetchRole0 isa! $PlanFetchRole0Type; \
        try { $listing links (product: $PlanFetchRole1); \
        \n $PlanFetchRole1 isa! $PlanFetchRole1Type; \
        \n let $PlanFetchRole1Iid = iid($PlanFetchRole1); \
        \n let $PlanFetchRole1Label = label($PlanFetchRole1Type); \n}; \
        fetch { \"_iid\": iid($listing), \"_type\": ( match $listing isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $listing.*}, \"_role_0_iid\": iid($PlanFetchRole0), \"_role_0_type\": label($PlanFetchRole0Type), \"_role_0_attributes\": {  $PlanFetchRole0.*}, \"_role_1_iid\": $PlanFetchRole1Iid?, \"_role_1_type\": $PlanFetchRole1Label?, \"_role_1_attributes\": {  $PlanFetchRole1?.*}};",
    );
}

#[test]
fn deleting_a_listing_snapshots_its_absent_product_with_a_question_mark() {
    // `delete(.., returning)`: the snapshot fetched before the delete
    // lists every role as optional, the seller too.
    let plan = plans()
        .delete("listing", COKE_LISTING, true, true)
        .unwrap()
        .local()
        .clone();
    let snapshot = |form| {
        tql::render(
            &lower_inner(&plan, false, false, form)
                .unwrap()
                .snapshot
                .unwrap(),
        )
        .unwrap()
    };
    assert_eq!(
        snapshot(tql::OptionalForm::Try),
        "match $root0 isa! listing; $root0 iid 0x1e00000000000000000003; \
        match try { $root0 links (product: $PlanFetchRole0); \
        \n $PlanFetchRole0 isa! $PlanFetchRole0Type; \n}; \
        try { $root0 links (seller: $PlanFetchRole1); \
        \n $PlanFetchRole1 isa! $PlanFetchRole1Type; \n}; \
        fetch { \"_iid\": iid($root0), \"_type\": ( match $root0 isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $root0.*}, \"_role_0_iid\": iid($PlanFetchRole0), \"_role_0_type\": label($PlanFetchRole0Type), \"_role_0_attributes\": {  $PlanFetchRole0.*}, \"_role_1_iid\": iid($PlanFetchRole1), \"_role_1_type\": label($PlanFetchRole1Type), \"_role_1_attributes\": {  $PlanFetchRole1.*}};"
    );
    assert_eq!(
        snapshot(tql::OptionalForm::IsSet),
        "match $root0 isa! listing; $root0 iid 0x1e00000000000000000003; \
        match try { $root0 links (product: $PlanFetchRole0); \
        \n $PlanFetchRole0 isa! $PlanFetchRole0Type; \
        \n let $PlanFetchRole0Iid = iid($PlanFetchRole0); \
        \n let $PlanFetchRole0Label = label($PlanFetchRole0Type); \n}; \
        try { $root0 links (seller: $PlanFetchRole1); \
        \n $PlanFetchRole1 isa! $PlanFetchRole1Type; \
        \n let $PlanFetchRole1Iid = iid($PlanFetchRole1); \
        \n let $PlanFetchRole1Label = label($PlanFetchRole1Type); \n}; \
        fetch { \"_iid\": iid($root0), \"_type\": ( match $root0 isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $root0.*}, \"_role_0_iid\": $PlanFetchRole0Iid?, \"_role_0_type\": $PlanFetchRole0Label?, \"_role_0_attributes\": {  $PlanFetchRole0?.*}, \"_role_1_iid\": $PlanFetchRole1Iid?, \"_role_1_type\": $PlanFetchRole1Label?, \"_role_1_attributes\": {  $PlanFetchRole1?.*}};"
    );
}

fn items_with_their_listing() -> QueryPlan {
    // Every item as a document with its listing's IID where it has one:
    // Pen has none. The listing is bound in a `try` of the match before
    // the fetch's own.
    let id = |n: u16| BindingId::new(n).unwrap();
    let (item, listing) = (id(0), id(1));
    let mut document = ThingDocument::new(item, vec![]);
    document.scalars.push(DocumentScalar {
        key: QueryVariable::new("listing").unwrap(),
        binding: listing,
    });
    let declared = shop::declared();
    QueryPlan::new(
        PlanSpec {
            bindings: vec![
                AssertionBinding::new(item, QueryVariable::new("item").unwrap()),
                AssertionBinding::new(listing, QueryVariable::new("listing").unwrap()),
            ],
            inputs: vec![],
            given_rows: None,
            operation: Operation::Rows,
            pipeline: vec![
                Stage::Match {
                    patterns: vec![
                        QueryPattern::Isa {
                            binding: item,
                            type_id: shop::entity("item"),
                            include_subtypes: false,
                        }
                        .into(),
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
                    ],
                },
                Stage::Fetch(document),
            ],
            output: QueryOutput::Rows { columns: vec![] },
            managed_semantics: shop::semantics(&declared),
            functions: vec![],
        },
        &declared,
    )
    .unwrap()
}

#[test]
fn an_item_document_reads_the_listing_an_earlier_try_bound() {
    // 3.15+: the listing's IID is read in the fetch entry's own match,
    // which starts with `isset $listing`; a match before the fetch would
    // merge equal rows.
    spelled_exactly(
        &items_with_their_listing(),
        "match $item isa! item; try { $listing isa! listing, links (product: $item); \n}; \
        fetch { \"_iid\": iid($item), \"_type\": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $item.*}, \"listing\": iid($listing)};",
        "match $item isa! item; try { $listing isa! listing, links (product: $item); \n}; \
        fetch { \"_iid\": iid($item), \"_type\": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), \"attributes\": {  $item.*}, \"listing\": ( match isset $listing; let $PlanFetchScalar0 = iid($listing); return first $PlanFetchScalar0; )};",
    );
}

#[test]
fn every_read_of_an_optional_variable_has_its_isset_in_its_block() {
    // Plans this file does not pin: the shop's and the purchase race's,
    // as the crate's other tests build them.
    use super::race;
    let declared = shop::declared();
    let semantics = || shop::semantics(&declared);
    // B-bay clears the stock of each listing, where Coke or Pen has one.
    let clear_stock = Stage::Delete {
        items: vec![DeleteItem::Has {
            optional: true,
            owner: BindingId::new(2).unwrap(),
            field: shop::stock(),
        }],
    };
    for plan in [
        shop::cheapest_per_listing(&declared, semantics()),
        shop::restock_with_cheapest(&declared, semantics()),
        shop::restock_every_listing(&declared, semantics()),
        shop::bay_takes_over(true, true, shop::bay_sells()).unwrap(),
        shop::bay_takes_over(true, false, shop::bay_stops_selling()).unwrap(),
        shop::bay_takes_over(true, false, clear_stock).unwrap(),
        race::purchase_fetch(),
        race::void_purchases(true).unwrap(),
        race::name_the_buyer(true).unwrap(),
    ] {
        every_optional_read_is_guarded(&lowered(&plan, tql::OptionalForm::IsSet));
    }
}

/// In each match block of `query`, the optional variables the block's own
/// statements read are named by an `isset` that is the block's first
/// statement, and that `isset` names only optional variables (read ⊆
/// guard ⊆ optional: a presence check is the `isset` alone, so it may
/// name more than the block reads); no presence check `$v == $v` on an
/// optional variable is left. Which variables are optional is derived
/// from the query text by TypeDB's rules, not from the lowering: a
/// `given` column typed `?`; a variable bound only inside a match `try`
/// until a later match binds it outright; a reducer output other than
/// `count` and `sum`, and a group key that was optional. Inserted and put
/// things are set. A fetch reads each optional variable `$v?`, and no
/// `iid(..)` or `label(..)` in it takes one.
fn every_optional_read_is_guarded(query: &str) {
    use typeql::query::QueryStructure;
    use typeql::query::stage::write_pattern::WritePattern;
    use typeql::query::stage::{Operator, Stage, reduce::Reducer};
    use typeql::token::ReduceOperatorStat;
    let parsed = typeql::parse_query(query).unwrap();
    let QueryStructure::Pipeline(pipeline) = parsed.structure else {
        panic!("a pipeline: {query}");
    };
    let mut optional = BTreeSet::new();
    let mut bound = BTreeSet::new();
    for stage in &pipeline.stages {
        match stage {
            Stage::Given(given) => {
                for column in &given.variables {
                    let name = column.var.to_string();
                    if column.to_string().ends_with('?') {
                        optional.insert(name);
                    } else {
                        bound.insert(name);
                    }
                }
            }
            Stage::Match(stage) => {
                guarded_block(&stage.patterns, &optional, query);
                let (root, in_try) = bindings(&stage.patterns);
                optional.retain(|name| !root.contains(name));
                optional.extend(
                    in_try
                        .difference(&bound)
                        .filter(|name| !root.contains(*name))
                        .cloned(),
                );
                bound.extend(root);
            }
            Stage::Insert(typeql::query::stage::Insert { patterns, .. })
            | Stage::Put(typeql::query::stage::Put { patterns, .. }) => {
                // A plain statement binds what it writes; a write block's
                // variables keep their status.
                for pattern in patterns {
                    if let WritePattern::Statement(statement) = pattern {
                        for name in variables(&statement.to_string()) {
                            optional.remove(&name);
                            bound.insert(name);
                        }
                    }
                }
            }
            Stage::Operator(Operator::Reduce(reduce)) => {
                let groups: Vec<String> = reduce
                    .groupby
                    .iter()
                    .flatten()
                    .map(ToString::to_string)
                    .collect();
                let mut next = BTreeSet::new();
                for assignment in &reduce.reduce_assignments {
                    let total = match &assignment.reducer {
                        Reducer::Count(_) => true,
                        Reducer::Stat(stat) => stat.reduce_operator == ReduceOperatorStat::Sum,
                        Reducer::Collect(_) => true,
                    };
                    if !total {
                        next.insert(assignment.variable.to_string());
                    }
                }
                next.extend(
                    groups
                        .iter()
                        .filter(|name| optional.contains(*name))
                        .cloned(),
                );
                bound = groups
                    .into_iter()
                    .chain(
                        reduce
                            .reduce_assignments
                            .iter()
                            .map(|a| a.variable.to_string()),
                    )
                    .filter(|name| !next.contains(name))
                    .collect();
                optional = next;
            }
            Stage::Fetch(fetch) => fetch_reads_marked(&fetch.object, &optional, query),
            Stage::Operator(Operator::Select(select)) => {
                let kept: BTreeSet<String> =
                    select.variables.iter().map(ToString::to_string).collect();
                optional.retain(|name| kept.contains(name));
                bound.retain(|name| kept.contains(name));
            }
            _ => {}
        }
    }
}

/// `$names` in TypeQL text.
fn variables(text: &str) -> BTreeSet<String> {
    reads(text).into_iter().map(|(name, _)| name).collect()
}

/// `$names` in TypeQL text, each with whether it is read `$name?`.
fn reads(text: &str) -> BTreeSet<(String, bool)> {
    let mut names = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find('$') {
        let tail = &rest[start + 1..];
        let end = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(tail.len());
        if end > 0 {
            names.insert((format!("${}", &tail[..end]), tail[end..].starts_with('?')));
        }
        rest = &tail[end..];
    }
    names
}

/// Every entry of a fetch object reads an optional variable `$v?` and
/// passes none to a function. A list entry is a subquery with its own
/// match, which binds what it reads.
fn fetch_reads_marked(
    object: &typeql::query::stage::fetch::FetchObject,
    optional: &BTreeSet<String>,
    query: &str,
) {
    use typeql::query::stage::fetch::{FetchObjectBody, FetchSingle, FetchSome};
    let marked = |text: &str| {
        for (name, read_marked) in reads(text) {
            assert!(
                !optional.contains(&name) || read_marked,
                "{name} is read without `?` in `{text}`: {query}"
            );
        }
    };
    match &object.body {
        FetchObjectBody::AttributesAll(variable) => marked(&variable.to_string()),
        FetchObjectBody::Entries(entries) => {
            for entry in entries {
                match &entry.value {
                    FetchSome::Object(inner) => fetch_reads_marked(inner, optional, query),
                    FetchSome::List(_) => {}
                    FetchSome::Single(FetchSingle::Expression(typeql::Expression::Function(
                        call,
                    ))) => {
                        let text = call.to_string();
                        assert!(
                            variables(&text).is_disjoint(optional),
                            "`{text}` takes an optional variable: {query}"
                        );
                    }
                    FetchSome::Single(single) => marked(&single.to_string()),
                }
            }
        }
    }
}

fn guarded_block(block: &[typeql::Pattern], optional: &BTreeSet<String>, query: &str) {
    use typeql::Pattern;
    use typeql::statement::Statement;
    let mut read = BTreeSet::new();
    let mut guard = None;
    for (index, pattern) in block.iter().enumerate() {
        match pattern {
            Pattern::Statement(Statement::IsSet(isset)) => {
                assert_eq!(index, 0, "the isset comes first: {query}");
                guard = Some(variables(&isset.to_string()));
            }
            Pattern::Statement(statement) => {
                let text = statement.to_string();
                let text = match statement {
                    // A `let` reads its right-hand side only.
                    Statement::Assignment(assignment) => assignment.rhs.to_string(),
                    _ => text,
                };
                let names = variables(&text);
                if let Statement::Comparison(comparison) = statement {
                    assert!(
                        !(names.len() == 1
                            && comparison.lhs.to_string() == comparison.comparison.rhs.to_string()
                            && names.iter().all(|name| optional.contains(name))),
                        "a presence check is spelled isset: {query}"
                    );
                }
                read.extend(names.into_iter().filter(|name| optional.contains(name)));
            }
            Pattern::Conjunction(inner) => guarded_block(&inner.patterns, optional, query),
            Pattern::Negation(inner) => guarded_block(&inner.patterns, optional, query),
            Pattern::Optional(inner) => guarded_block(&inner.patterns, optional, query),
            Pattern::Disjunction(inner) => {
                for branch in &inner.branches {
                    guarded_block(branch, optional, query);
                }
            }
        }
    }
    // A presence check is the `isset` alone, so it may name more than the
    // other statements read, but only optional variables.
    let guard = guard.unwrap_or_default();
    assert!(read.is_subset(&guard), "a block reads {read:?}: {query}");
    assert!(
        guard.is_subset(optional),
        "{guard:?} are not all optional: {query}"
    );
}

/// The variables a match binds at its root, and those it binds only in a
/// `try`.
fn bindings(block: &[typeql::Pattern]) -> (BTreeSet<String>, BTreeSet<String>) {
    use typeql::Pattern;
    use typeql::statement::Statement;
    let mut root = BTreeSet::new();
    let mut in_try = BTreeSet::new();
    for pattern in block {
        match pattern {
            Pattern::Statement(Statement::IsSet(_)) => {}
            Pattern::Statement(statement) => root.extend(variables(&statement.to_string())),
            Pattern::Optional(inner) => {
                for pattern in &inner.patterns {
                    if !matches!(pattern, Pattern::Statement(Statement::IsSet(_))) {
                        in_try.extend(variables(&pattern.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    (root, in_try)
}
