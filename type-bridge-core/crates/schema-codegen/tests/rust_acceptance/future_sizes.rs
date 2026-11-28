use generated::{AppSchema, Employment, NetworkLink, Person};
use generated::__legacy::{EmploymentNew, NetworkLinkNew, PersonNew};
use type_bridge::{Iid};
use type_bridge::__legacy::{Binding, EntityManager, Query, RelationManager};

type People = EntityManager<'static, AppSchema, Person>;
type Employments = RelationManager<'static, AppSchema, Employment>;
type Links = RelationManager<'static, AppSchema, NetworkLink>;
type PersonQuery = Query<'static, 'static, AppSchema, Binding<AppSchema, Person>>;

fn assert_future_size<Args, F, Fut>(name: &str, _factory: F, budget: usize)
where
    F: FnOnce(Args) -> Fut,
    Fut: std::future::Future,
{
    // Naming the concrete future type measures the same layout as size_of_val on
    // an unpolled value, without constructing a connected database or fake handles.
    let bytes = std::mem::size_of::<Fut>();
    println!("public future {name}: {bytes} bytes");
    assert!(
        bytes <= budget && bytes <= 20 * 1024,
        "{name} future is {bytes} bytes (budget {budget}); find values held across an await before increasing its size budget"
    );
}

fn main() {
    // Measured with Rust 1.94.1 on x86_64-unknown-linux-gnu, unoptimized dev profile.
    // Each rounded budget allows about 10–15%; the overall public ceiling is 20 KiB.
    assert_future_size("entity.count", |m: &'static People| m.count(), 6400);
    assert_future_size("entity.all", |m: &'static People| m.all(), 5632);
    assert_future_size(
        "entity.get_by_iid",
        |(m, iid): (&'static People, &'static Iid)| m.get_by_iid(iid),
        9216,
    );
    assert_future_size(
        "entity.insert",
        |(m, input): (&'static People, PersonNew)| m.insert(input),
        15872,
    );
    assert_future_size(
        "entity.put",
        |(m, input): (&'static People, PersonNew)| m.put(input),
        15872,
    );
    assert_future_size(
        "entity.update",
        |(m, iid, input): (&'static People, &'static Iid, PersonNew)| m.update(iid, input),
        18432,
    );
    assert_future_size(
        "entity.delete",
        |(m, iid): (&'static People, &'static Iid)| m.delete(iid),
        14080,
    );
    assert_future_size(
        "relation.insert_many",
        |(m, inputs): (&'static Employments, Vec<EmploymentNew<type_bridge::__legacy::plan::ManagerInput>>)| m.insert_many(inputs),
        12544,
    );
    assert_future_size(
        "relation.put_many",
        |(m, inputs): (&'static Employments, Vec<EmploymentNew<type_bridge::__legacy::plan::ManagerInput>>)| m.put_many(inputs),
        12544,
    );
    assert_future_size(
        "relation.update_many",
        |(m, inputs): (&'static Employments, Vec<(Iid, EmploymentNew<type_bridge::__legacy::plan::ManagerInput>)>)| m.update_many(inputs),
        13056,
    );
    assert_future_size(
        "relation.delete_many",
        |(m, iids): (&'static Employments, &'static [Iid])| m.delete_many(iids),
        14080,
    );
    assert_future_size(
        "relation.insert",
        |(m, input): (&'static Links, NetworkLinkNew<type_bridge::__legacy::plan::ManagerInput>)| m.insert(input),
        15360,
    );
    assert_future_size(
        "relation.put",
        |(m, input): (&'static Links, NetworkLinkNew<type_bridge::__legacy::plan::ManagerInput>)| m.put(input),
        15360,
    );
    assert_future_size(
        "relation.update",
        |(m, iid, input): (&'static Links, &'static Iid, NetworkLinkNew)| m.update(iid, input),
        17920,
    );
    assert_future_size(
        "relation.delete",
        |(m, iid): (&'static Links, &'static Iid)| m.delete(iid),
        14080,
    );
    assert_future_size("query.count", |q: &'static PersonQuery| q.count(), 8192);
    assert_future_size("query.exists", |q: &'static PersonQuery| q.exists(), 8192);
}
