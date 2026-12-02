use models::*;
use serde_json::{Map, Value, json};
use std::env;
use std::io::{self, Write as _};
use type_bridge::__codegen::{EncodedScalar, IntoHydratedSnapshot};
use type_bridge::failure::{Failure, Reason};
use type_bridge::step::{Rows, Write};
use type_bridge::{
    Connection, ConnectionOptions, Database, ProxyConnectionPolicy, ProxyDatabase, ProxyEndpoint,
};

mod statements;

fn model_snapshot(
    model: impl IntoHydratedSnapshot,
    deleted: bool,
) -> Result<Value, Box<dyn std::error::Error>> {
    let row = model.into_hydrated_snapshot()?;
    let mut fields = Map::new();
    let mut roles = Map::new();
    for (token, values) in row.fields() {
        let identity: Value = serde_json::from_str(token)?;
        let name = identity["attribute"]
            .as_str()
            .ok_or("Missing field label")?;
        let [scalar] = values.as_slice() else {
            return Err("Expected one shop field value".into());
        };
        let value = match scalar {
            EncodedScalar::String(value) => json!(value),
            EncodedScalar::Long(value) => json!(value),
            EncodedScalar::DateTime(value) => json!(value.as_str()),
            _ => return Err("Unexpected shop scalar domain".into()),
        };
        fields.insert(name.into(), value);
    }
    for (token, players) in row.roles() {
        let identity: Value = serde_json::from_str(token)?;
        let name = identity["label"].as_str().ok_or("Missing role label")?;
        let [player] = players.as_slice() else {
            return Err("Expected one shop role player".into());
        };
        roles.insert(name.into(), json!(player.iid()));
    }
    let model_type: Value = serde_json::from_str(row.type_id_json())?;
    Ok(
        json!({"type": model_type["label"], "iid": row.iid(), "deleted": deleted,
              "fields": fields, "roles": roles}),
    )
}

async fn race(
    db: &Connection<AppSchema>,
    statement: Rows<OrderLine, Write, AppSchema>,
) -> Result<Vec<OrderLine>, Box<dyn std::error::Error>> {
    for attempt in 1..=20 {
        eprintln!("attempt");
        let mut tx = db.write_transaction().await?;
        let bought = tx.stage(statement.clone())?;
        if attempt == 1 {
            println!("ready");
            io::stdout().flush()?;
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            if line != "\n" {
                return Err("race release missing".into());
            }
        }
        match tx.commit().await {
            Ok(()) => return Ok(bought.result()?),
            Err(error)
                if attempt < 20
                    && error.retry_safe()
                    && matches!(
                        error.failure(),
                        Some(Failure::Rejected {
                            reason: Reason::Conflict { .. },
                            ..
                        })
                    ) =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!("the last attempt returns")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = env::args().skip(1);
    let name = arguments.next();
    let buyer = arguments.next().ok_or("Missing buyer")?;
    let statement = match name.as_deref() {
        Some("buys_a_coke") => statements::buys_a_coke(&buyer),
        Some("cancels_an_order") => statements::cancels_an_order(&buyer),
        name => return Err(format!("Missing statement {name:?}").into()),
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
            let db = match route {
                Some("direct") => Connection::Direct(
                    Database::connect(
                        ConnectionOptions::new(
                            env::var("TYPEDB_ADDRESS")?,
                            env::var("TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE")?,
                        )
                        .http_port(env::var("TYPEDB_HTTP_PORT")?.parse()?)
                        .credentials(env::var("TYPEDB_USERNAME")?, env::var("TYPEDB_PASSWORD")?),
                    )
                    .await?
                    .with_schema(SCHEMA)?,
                ),
                Some("proxy") => Connection::Proxy(
                    ProxyDatabase::connect(ProxyConnectionPolicy::new(ProxyEndpoint::new(
                        env::var("TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT")?,
                    )))
                    .await?
                    .with_schema(SCHEMA)?,
                ),
                _ => return Err("Expected plans, direct or proxy".into()),
            };
            let models = if arguments.next().as_deref() == Some("race") {
                race(&db, statement).await?
            } else {
                db.write(statement).await?
            };
            let snapshots = models
                .into_iter()
                .map(|model| {
                    let deleted = model.deleted();
                    model_snapshot(model, deleted)
                })
                .collect::<Result<Vec<_>, _>>()?;
            json!(["models", snapshots])
        }
    };
    println!("{output}");
    Ok(())
}
