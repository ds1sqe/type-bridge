//! The purchase package's step layer, written by hand in the shape the
//! generator emits: read models that decode, field tokens and kinds,
//! `get`/`all`/`where_`/`insert`/`put`, and the per-model binding and
//! insert traits. It runs under [`super::purchase_models::Shop`].
#![allow(dead_code)]

use type_bridge::__codegen::{
    FieldKind, FieldToken, HydratedRow, HydrationCapability, MaterializeModel, Model,
    NominalUpcast, RolePlayer, RoleToken, ThingKind, ThingModel, ValidationError, ValidationPath,
};
use type_bridge::schema::sealed;
use type_bridge::step::{
    Arg, Binding, Card, Cond, Expr, Insert, One, Optional, Plan, Put, Rows, Verb, Write, plan,
};
use type_bridge::{ErrorCode, Iid};

use super::purchase_models::Shop;

fn owned<'a>(
    row: &'a HydratedRow,
    owns_id_json: &str,
) -> Option<&'a type_bridge::__codegen::EncodedScalar> {
    row.fields()
        .iter()
        .find(|(token, _)| token.as_str() == owns_id_json)
        .and_then(|(_, values)| values.first())
}

fn iid(row: &HydratedRow) -> Result<Iid, ValidationError> {
    Iid::new(row.iid())
        .map_err(|_| ValidationError::new(ValidationPath::root().path(), ErrorCode::INVALID_IID))
}

macro_rules! read_model {
    ($name:ident, $kind:ident, $json:literal, { $($field:ident: $ty:ty = $token:ident via $read:ident),* $(,)? }) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name {
            pub iid: Iid,
            $(pub $field: Option<$ty>,)*
        }
        impl sealed::Sealed for $name {}
        impl Model for $name {
            type Schema = Shop;
            const TYPE_ID_JSON: &'static str = $json;
        }
        impl ThingModel for $name {
            fn thing_kind() -> ThingKind {
                ThingKind::$kind
            }
        }
        impl type_bridge::__codegen::SubtypeRootModel for $name {
            type Subtypes = Self;
            fn __tb_dispatch_subtype(row: &HydratedRow, cap: &HydrationCapability) -> Result<Self, ValidationError> {
                Self::materialize(row, cap)
            }
        }
        impl NominalUpcast<$name> for $name {}
        impl type_bridge::__codegen::Playing for $name {
            type Root = $name;
            type Mode = type_bridge::__codegen::Exact;
        }
        impl MaterializeModel for $name {
            fn materialize(row: &HydratedRow, _: &HydrationCapability) -> Result<Self, ValidationError> {
                if row.type_id_json() != Self::TYPE_ID_JSON {
                    return Err(ValidationError::new(
                        ValidationPath::root().path(),
                        ErrorCode::WRONG_CONCRETE_MODEL_TYPE,
                    ));
                }
                Ok(Self {
                    iid: iid(row)?,
                    $($field: owned(row, $name::$token.owns_id_json()).and_then(|value| value.$read().map(Into::into)),)*
                })
            }
        }
    };
}

read_model!(Item, Entity, r#"{"kind":"entity","label":"item"}"#, {
    item_id: String = ITEM_ID via as_string,
    stock: i64 = STOCK via as_long,
    price: i64 = PRICE via as_long,
});
read_model!(Account, Entity, r#"{"kind":"entity","label":"account"}"#, {
    account_id: String = ACCOUNT_ID via as_string,
    balance: i64 = BALANCE via as_long,
});
read_model!(Purchase, Relation, r#"{"kind":"relation","label":"purchase"}"#, {
    order_id: String = ORDER_ID via as_string,
});
read_model!(Doctor, Entity, r#"{"kind":"entity","label":"doctor"}"#, {
    name: String = NAME via as_string,
    on_call: bool = ON_CALL via as_boolean,
});

// Every field of the race schema is optional: no keys, no cardinalities.
impl FieldKind<Item> for String {
    type Kind = Optional;
}
impl FieldKind<Item> for i64 {
    type Kind = Optional;
}
impl FieldKind<Account> for String {
    type Kind = Optional;
}
impl FieldKind<Account> for i64 {
    type Kind = Optional;
}
impl FieldKind<Purchase> for String {
    type Kind = Optional;
}
impl FieldKind<Doctor> for String {
    type Kind = Optional;
}
impl FieldKind<Doctor> for bool {
    type Kind = Optional;
}

/// The players of `purchase:buyer`.
pub struct PurchaseBuyer;
impl RolePlayer<Account> for PurchaseBuyer {}
/// The players of `purchase:item`.
pub struct PurchaseItem;
impl RolePlayer<Item> for PurchaseItem {}

impl Item {
    pub const ITEM_ID: FieldToken<Item, String> = FieldToken::new(
        r#"{"attribute":"item-id","owner":{"kind":"entity","label":"item"}}"#,
        "{}",
    );
    pub const STOCK: FieldToken<Item, i64> = FieldToken::new(
        r#"{"attribute":"stock","owner":{"kind":"entity","label":"item"}}"#,
        "{}",
    );
    pub const PRICE: FieldToken<Item, i64> = FieldToken::new(
        r#"{"attribute":"price","owner":{"kind":"entity","label":"item"}}"#,
        "{}",
    );
    /// The item with this id (the generator emits `get` for an `@key`).
    pub fn get(item_id: impl Arg<String, Shop, Card = One>) -> Binding<Item> {
        Binding::__get(Self::ITEM_ID, item_id)
    }
    pub fn all() -> Binding<Item> {
        Binding::__all()
    }
    pub fn where_(condition: Cond<Item>) -> Binding<Item> {
        Self::all().where_(condition)
    }
    pub fn insert() -> Insert<Item> {
        Insert::__new()
    }
    /// Literal rows built with [`Self::insert`] as one standalone write,
    /// answering the inserted items in input order.
    pub fn insert_many(
        rows: impl IntoIterator<Item = Insert<Item>>,
    ) -> Plan<Vec<Item>, Write, Shop> {
        Insert::__many(rows)
    }
    pub fn put() -> Insert<Item, One, Put> {
        Insert::__new()
    }
}
pub trait ItemFields {
    fn item_id(&self) -> Expr<String, Shop>;
    fn stock(&self) -> Expr<Option<i64>, Shop>;
    fn price(&self) -> Expr<Option<i64>, Shop>;
}
impl ItemFields for Binding<Item> {
    fn item_id(&self) -> Expr<String, Shop> {
        self.__field(Item::ITEM_ID)
    }
    fn stock(&self) -> Expr<Option<i64>, Shop> {
        self.__field(Item::STOCK).into()
    }
    fn price(&self) -> Expr<Option<i64>, Shop> {
        self.__field(Item::PRICE).into()
    }
}
pub trait ItemInsert<C: Card, V> {
    fn item_id<A: Arg<String, Shop>>(self, value: A) -> Insert<Item, C::Join<A::Card>, V>;
    fn stock<A: Arg<i64, Shop>>(self, value: A) -> Insert<Item, C::Join<A::Card>, V>;
    fn price<A: Arg<i64, Shop>>(self, value: A) -> Insert<Item, C::Join<A::Card>, V>;
}
impl<C: Card, V: Verb> ItemInsert<C, V> for Insert<Item, C, V> {
    fn item_id<A: Arg<String, Shop>>(self, value: A) -> Insert<Item, C::Join<A::Card>, V> {
        self.__field(Item::ITEM_ID, value)
    }
    fn stock<A: Arg<i64, Shop>>(self, value: A) -> Insert<Item, C::Join<A::Card>, V> {
        self.__field(Item::STOCK, value)
    }
    fn price<A: Arg<i64, Shop>>(self, value: A) -> Insert<Item, C::Join<A::Card>, V> {
        self.__field(Item::PRICE, value)
    }
}

impl Account {
    pub const ACCOUNT_ID: FieldToken<Account, String> = FieldToken::new(
        r#"{"attribute":"account-id","owner":{"kind":"entity","label":"account"}}"#,
        "{}",
    );
    pub const BALANCE: FieldToken<Account, i64> = FieldToken::new(
        r#"{"attribute":"balance","owner":{"kind":"entity","label":"account"}}"#,
        "{}",
    );
    pub fn get(account_id: impl Arg<String, Shop, Card = One>) -> Binding<Account> {
        Binding::__get(Self::ACCOUNT_ID, account_id)
    }
    pub fn all() -> Binding<Account> {
        Binding::__all()
    }
    pub fn where_(condition: Cond<Account>) -> Binding<Account> {
        Self::all().where_(condition)
    }
    pub fn insert() -> Insert<Account> {
        Insert::__new()
    }
    pub fn put() -> Insert<Account, One, Put> {
        Insert::__new()
    }
}
pub trait AccountFields {
    fn account_id(&self) -> Expr<String, Shop>;
    fn balance(&self) -> Expr<Option<i64>, Shop>;
}
impl AccountFields for Binding<Account> {
    fn account_id(&self) -> Expr<String, Shop> {
        self.__field(Account::ACCOUNT_ID)
    }
    fn balance(&self) -> Expr<Option<i64>, Shop> {
        self.__field(Account::BALANCE).into()
    }
}
pub trait AccountInsert<C: Card, V> {
    fn account_id<A: Arg<String, Shop>>(self, value: A) -> Insert<Account, C::Join<A::Card>, V>;
    fn balance<A: Arg<i64, Shop>>(self, value: A) -> Insert<Account, C::Join<A::Card>, V>;
}
impl<C: Card, V: Verb> AccountInsert<C, V> for Insert<Account, C, V> {
    fn account_id<A: Arg<String, Shop>>(self, value: A) -> Insert<Account, C::Join<A::Card>, V> {
        self.__field(Account::ACCOUNT_ID, value)
    }
    fn balance<A: Arg<i64, Shop>>(self, value: A) -> Insert<Account, C::Join<A::Card>, V> {
        self.__field(Account::BALANCE, value)
    }
}

impl Purchase {
    pub const ORDER_ID: FieldToken<Purchase, String> = FieldToken::new(
        r#"{"attribute":"order-id","owner":{"kind":"relation","label":"purchase"}}"#,
        "{}",
    );
    pub const BUYER: RoleToken<Purchase, PurchaseBuyer> =
        RoleToken::new(r#"{"declaring_relation":"purchase","label":"buyer"}"#, "{}");
    pub const ITEM: RoleToken<Purchase, PurchaseItem> =
        RoleToken::new(r#"{"declaring_relation":"purchase","label":"item"}"#, "{}");
    pub fn all() -> Binding<Purchase> {
        Binding::__all()
    }
    pub fn where_(condition: Cond<Purchase>) -> Binding<Purchase> {
        Self::all().where_(condition)
    }
    pub fn insert() -> Insert<Purchase> {
        Insert::__new()
    }
    /// Rows built with [`Self::insert`], players included, as one
    /// standalone write answering the inserted purchases.
    pub fn insert_many(
        rows: impl IntoIterator<Item = Insert<Purchase>>,
    ) -> Plan<Vec<Purchase>, Write, Shop> {
        Insert::__many(rows)
    }
}
pub trait PurchaseInsert<C: Card, V> {
    fn order_id<A: Arg<String, Shop>>(self, value: A) -> Insert<Purchase, C::Join<A::Card>, V>;
    fn buyer<P: type_bridge::__codegen::Playing>(
        self,
        player: &Binding<P>,
    ) -> Insert<Purchase, C, V>
    where
        PurchaseBuyer: type_bridge::__codegen::RoleWritePlayer<P::Root, P::Mode>;
    fn item<P: type_bridge::__codegen::Playing>(
        self,
        player: &Binding<P>,
    ) -> Insert<Purchase, C, V>
    where
        PurchaseItem: type_bridge::__codegen::RoleWritePlayer<P::Root, P::Mode>;
}
impl<C: Card, V: Verb> PurchaseInsert<C, V> for Insert<Purchase, C, V> {
    fn order_id<A: Arg<String, Shop>>(self, value: A) -> Insert<Purchase, C::Join<A::Card>, V> {
        self.__field(Purchase::ORDER_ID, value)
    }
    fn buyer<P: type_bridge::__codegen::Playing>(
        self,
        player: &Binding<P>,
    ) -> Insert<Purchase, C, V>
    where
        PurchaseBuyer: type_bridge::__codegen::RoleWritePlayer<P::Root, P::Mode>,
    {
        self.__player(Purchase::BUYER, player)
    }
    fn item<P: type_bridge::__codegen::Playing>(self, player: &Binding<P>) -> Insert<Purchase, C, V>
    where
        PurchaseItem: type_bridge::__codegen::RoleWritePlayer<P::Root, P::Mode>,
    {
        self.__player(Purchase::ITEM, player)
    }
}

impl Doctor {
    pub const NAME: FieldToken<Doctor, String> = FieldToken::new(
        r#"{"attribute":"name","owner":{"kind":"entity","label":"doctor"}}"#,
        "{}",
    );
    pub const ON_CALL: FieldToken<Doctor, bool> = FieldToken::new(
        r#"{"attribute":"on-call","owner":{"kind":"entity","label":"doctor"}}"#,
        "{}",
    );
    pub fn all() -> Binding<Doctor> {
        Binding::__all()
    }
    pub fn insert() -> Insert<Doctor> {
        Insert::__new()
    }
    pub fn insert_many(
        rows: impl IntoIterator<Item = Insert<Doctor>>,
    ) -> Plan<Vec<Doctor>, Write, Shop> {
        Insert::__many(rows)
    }
}
pub trait DoctorFields {
    fn on_call(&self) -> Expr<Option<bool>, Shop>;
}
impl DoctorFields for Binding<Doctor> {
    fn on_call(&self) -> Expr<Option<bool>, Shop> {
        self.__field(Doctor::ON_CALL).into()
    }
}
pub trait DoctorInsert<C: Card, V> {
    fn name<A: Arg<String, Shop>>(self, value: A) -> Insert<Doctor, C::Join<A::Card>, V>;
    fn on_call<A: Arg<bool, Shop>>(self, value: A) -> Insert<Doctor, C::Join<A::Card>, V>;
}
impl<C: Card, V: Verb> DoctorInsert<C, V> for Insert<Doctor, C, V> {
    fn name<A: Arg<String, Shop>>(self, value: A) -> Insert<Doctor, C::Join<A::Card>, V> {
        self.__field(Doctor::NAME, value)
    }
    fn on_call<A: Arg<bool, Shop>>(self, value: A) -> Insert<Doctor, C::Join<A::Card>, V> {
        self.__field(Doctor::ON_CALL, value)
    }
}

/// The design's purchase: take the item, charge the buyer who can pay
/// its price, record the order. It records the native step purchase.
pub fn purchase(order: &str) -> Rows<Purchase, Write, Shop> {
    let item = Item::get("I1").where_(Item::STOCK.gt(0));
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
    plan((
        buyer.clone(),
        item.set(Item::STOCK, item.stock() - 1),
        buyer.set(Account::BALANCE, buyer.balance() - item.price()),
        Purchase::insert().order_id(order).buyer(&buyer).item(&item),
    ))
}
