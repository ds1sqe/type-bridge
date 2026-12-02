use models::*;

pub fn alice_cannot_afford_a_coke()
-> impl IntoPlan<Schema = AppSchema, Out = Vec<OrderLine>, Kind = type_bridge::step::Write> {
    let coke = Drink::get("coke");
    let store = Store::get("b-bay");
    let shelf = Listing::where_(Listing::SELLER.eq(&store))
        .where_(Listing::PRODUCT.eq(&coke))
        .where_(Listing::STOCK.gt(0_i64));
    let alice = Account::get("alice").where_(Account::BALANCE.ge(coke.price()));
    plan((
        shelf.set(Listing::STOCK, shelf.stock() - 1_i64),
        alice.set(Account::BALANCE, alice.balance() - coke.price()),
        OrderLine::insert(
            "alices-coke",
            DateTime::try_new("2026-12-02T09:00:00").unwrap(),
            1_i64,
            &alice,
            &coke,
            &store,
        ),
    ))
}
