use models::*;

pub fn buys_a_coke(
    buyer: &str,
) -> impl IntoPlan<Schema = AppSchema, Out = Vec<OrderLine>, Kind = type_bridge::step::Write> {
    let coke = Drink::get("coke");
    let store = Store::get("b-bay");
    let shelf = Listing::where_(Listing::SELLER.eq(&store))
        .where_(Listing::PRODUCT.eq(&coke))
        .where_(Listing::STOCK.gt(0_i64));
    let account = Account::get(buyer).where_(Account::BALANCE.ge(coke.price()));
    plan((
        shelf.set(Listing::STOCK, shelf.stock() - 1_i64),
        account.set(Account::BALANCE, account.balance() - coke.price()),
        OrderLine::insert(
            format!("{buyer}s-coke"),
            DateTime::try_new("2026-12-02T09:00:00").unwrap(),
            1_i64,
            &account,
            &coke,
            &store,
        ),
    ))
}
