use models::*;
use serde_json::{Value, json};
use std::env;
use type_bridge::{
    ConnectionOptions, Database, ProxyConnectionPolicy, ProxyDatabase, ProxyEndpoint,
};

mod statements;

fn snapshot(order: &OrderLine) -> Value {
    let product = match order.product() {
        OrderLineProductPlayer::Book(book) => book.iid(),
        OrderLineProductPlayer::Drink(drink) => drink.iid(),
    };
    json!({
        "type": "order-line",
        "iid": order.iid().as_str(),
        "deleted": order.deleted(),
        "fields": {
            "order-id": order.order_id().value(),
            "placed-at": order.placed_at().value().as_str(),
            "quantity": order.quantity().value(),
        },
        "roles": {
            "buyer": order.buyer().iid().as_str(),
            "product": product.map(|iid| iid.as_str()),
            "seller": order.seller().iid().as_str(),
        }
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = env::args().skip(1);
    let statement = match arguments.next().as_deref() {
        Some("alice_cannot_afford_a_coke") => statements::alice_cannot_afford_a_coke(),
        name => return Err(format!("Missing scenario {name:?}").into()),
    };
    let output = match arguments.next().as_deref() {
        Some("plans") => {
            let program = type_bridge::__steps::program::<AppSchema>(&statement.__statement().0)?;
            let mut plans = Vec::new();
            for plan in program.plans() {
                plans.push(
                    plan.canonical_bytes()?
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>(),
                );
            }
            json!(plans)
        }
        route => {
            let orders = match route {
                Some("direct") => {
                    Database::connect(
                        ConnectionOptions::new(
                            env::var("TYPEDB_ADDRESS")?,
                            env::var("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE")?,
                        )
                        .http_port(env::var("TYPEDB_HTTP_PORT")?.parse()?)
                        .credentials(env::var("TYPEDB_USERNAME")?, env::var("TYPEDB_PASSWORD")?),
                    )
                    .await?
                    .with_schema(SCHEMA)?
                    .write(statement)
                    .await?
                }
                Some("proxy") => {
                    ProxyDatabase::connect(ProxyConnectionPolicy::new(ProxyEndpoint::new(
                        env::var("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT")?,
                    )))
                    .await?
                    .with_schema(SCHEMA)?
                    .write(statement)
                    .await?
                }
                _ => return Err("Expected plans, direct or proxy".into()),
            };
            json!(["models", orders.iter().map(snapshot).collect::<Vec<_>>()])
        }
    };
    println!("{output}");
    Ok(())
}
