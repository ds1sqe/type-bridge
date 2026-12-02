use models::*;
use type_bridge::step::{Rows, Write};

pub fn buys_a_coke(buyer: &str) -> Rows<OrderLine, Write, AppSchema> {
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

pub fn cancels_an_order(buyer: &str) -> Rows<OrderLine, Write, AppSchema> {
    OrderLine::get(format!("{buyer}s-coke")).delete()
}

pub type WriteOne<M> = type_bridge::step::Plan<M, Write, AppSchema>;
type Checkout = (
    WriteOne<Account>,
    WriteOne<Listing>,
    Rows<OrderLine, Write, AppSchema>,
);

pub fn checks_out_a_coke(buyer: &str) -> Checkout {
    let coke = Drink::get("coke");
    let store = Store::get("b-bay");
    let account = Account::get(buyer);
    let funded = account.clone().where_(Account::BALANCE.ge(coke.price()));
    let shelf = Listing::where_(Listing::SELLER.eq(&store))
        .where_(Listing::PRODUCT.eq(&coke))
        .where_(Listing::STOCK.gt(0_i64));
    (
        funded
            .set(Account::BALANCE, funded.balance() - coke.price())
            .one(),
        shelf.set(Listing::STOCK, shelf.stock() - 1_i64).one(),
        plan((OrderLine::insert(
            format!("{buyer}s-coke"),
            DateTime::try_new("2026-12-02T09:00:00").unwrap(),
            1_i64,
            &account,
            &coke,
            &store,
        ),)),
    )
}

pub fn takes_the_oldest_open_order() -> Rows<OrderLine, Write, AppSchema> {
    let order = OrderLine::all();
    plan((
        order.clone().sort(OrderLine::PLACED_AT).limit(1),
        order.delete(),
    ))
}
