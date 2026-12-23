use super::{ModelRows, Statements};
use models::*;
use type_bridge::step::Binding;

fn coke_shelf(store: &Binding<Store>, coke: &Binding<Drink>) -> Binding<Listing> {
    Listing::where_(Listing::SELLER.eq(store))
        .where_(Listing::PRODUCT.eq(coke))
        .where_(Listing::STOCK.gt(0_i64))
}

pub fn buys_a_coke(buyer: &str) -> ModelRows<OrderLine> {
    let coke = Drink::get("coke");
    let store = Store::get("b-bay");
    let shelf = coke_shelf(&store, &coke);
    let account = Account::get(buyer).where_(Account::BALANCE.ge(coke.price()));
    // The buyer who can pay is matched first: every condition comes before
    // the first write.
    plan((
        account.clone(),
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

pub fn cancels_an_order(buyer: &str) -> ModelRows<OrderLine> {
    OrderLine::get(format!("{buyer}s-coke")).delete()
}

pub fn checks_out_a_coke(buyer: &str) -> Statements<OrderLine> {
    let coke = Drink::get("coke");
    let store = Store::get("b-bay");
    let account = Account::get(buyer);
    let funded = account.clone().where_(Account::BALANCE.ge(coke.price()));
    let shelf = coke_shelf(&store, &coke);
    Statements {
        before: vec![
            Box::new(
                funded
                    .set(Account::BALANCE, funded.balance() - coke.price())
                    .one(),
            ),
            Box::new(shelf.set(Listing::STOCK, shelf.stock() - 1_i64).one()),
        ],
        answer: plan((OrderLine::insert(
            format!("{buyer}s-coke"),
            DateTime::try_new("2026-12-02T09:00:00").unwrap(),
            1_i64,
            &account,
            &coke,
            &store,
        ),)),
    }
}

pub fn takes_the_oldest_open_order(_packer: &str) -> ModelRows<OrderLine> {
    let order = OrderLine::all();
    plan((
        order.clone().sort(OrderLine::PLACED_AT).limit(1),
        order.delete(),
    ))
}

pub fn clears_its_sold_out_shelf(store: &str) -> ModelRows<Listing> {
    let item = Item::all();
    let shelf = Listing::where_(Listing::SELLER.eq(&Store::get(store)))
        .where_(Listing::STOCK.eq(0_i64))
        .where_(Listing::PRODUCT.eq(&item));
    let cheapest = plan((shelf.clone(),)).sort(item.price()).limit(2);
    plan((cheapest, shelf.delete()))
}

pub fn what_the_stores_sell() -> type_bridge::step::Selected<
    (Store, Option<ItemFamily>, Vec<Account>),
    type_bridge::step::Read,
    AppSchema,
> {
    let store = Store::all();
    let shelf = Listing::where_(Listing::SELLER.eq(&store));
    let item = Item::where_(Item::PRICE.lt(25_i64)).where_(Listing::PRODUCT.of(&shelf));
    let sale = OrderLine::where_(OrderLine::PRODUCT.eq(&item)).where_(OrderLine::SELLER.eq(&store));
    let buyer = Account::all().where_(OrderLine::BUYER.of(&sale));
    select((&store, optional(&item), collect(&buyer))).sort((store.store_name(), item.price()))
}

pub fn drops_unstocked_items(_actor: &str) -> ModelRows<ItemFamily> {
    let listing = Listing::all();
    Item::all().where_(!Listing::PRODUCT.of(&listing)).delete()
}

pub fn lists_each_drink_dearer_than_a_cheap_one(store: &str) -> ModelRows<Listing> {
    // One row per pair (dearer, cheap): the insert runs once per row.
    let cheap = Drink::where_(Drink::PRICE.lt(10_i64));
    let dearer = Drink::where_(Drink::PRICE.gt(cheap.price()));
    plan((Listing::insert(0_i64, &dearer, &Store::get(store)),))
}

pub fn lists_each_dearer_drink_once(store: &str) -> ModelRows<Listing> {
    let cheap = Drink::where_(Drink::PRICE.lt(10_i64));
    let dearer = Drink::where_(Drink::PRICE.gt(cheap.price()));
    let listed = Listing::insert(0_i64, &dearer, &Store::get(store));
    plan((dearer.clone(), select((&dearer,)).distinct(), listed))
}

pub fn puts_a_coke_listing(store: &str) -> ModelRows<Listing> {
    plan((Listing::put(0_i64, &Drink::get("coke"), &Store::get(store)),))
}

pub fn gives_the_first_customer_a_bonus(_store: &str) -> ModelRows<Account> {
    // The sort key binds the opening date: an account without one is not a row.
    let account = Account::all();
    plan((
        account.clone().sort(Account::OPENED_AT).limit(1),
        account.set(Account::BALANCE, account.balance() + 5_i64),
    ))
}

pub fn adds_a_paperback(_author: &str) -> ModelRows<Book> {
    plan((Book::insert()
        .sku("paperback")
        .price(9_i64)
        .author("Noor Vale"),))
}
