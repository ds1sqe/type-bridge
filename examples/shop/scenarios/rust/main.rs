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

// One loss per competing commit. With at most 20 open orders, a 21st conflict has no winner.
const MAX_ATTEMPTS: usize = 21;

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

fn model_answer(models: Vec<OrderLine>) -> Result<Value, Box<dyn std::error::Error>> {
    let snapshots = models
        .into_iter()
        .map(|model| {
            let deleted = model.deleted();
            model_snapshot(model, deleted)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!(["models", snapshots]))
}

type PaymentAndStock = (statements::WriteOne<Account>, statements::WriteOne<Listing>);

async fn race(
    db: &Connection<AppSchema>,
    first: Option<&PaymentAndStock>,
    statement: Rows<OrderLine, Write, AppSchema>,
    racing: bool,
    wait: bool,
) -> Result<Value, Box<dyn std::error::Error>> {
    for attempt in 1..=MAX_ATTEMPTS {
        let mut tx = db.write_transaction().await?;
        if let Some((pay, take)) = first {
            tx.stage(pay.clone())?;
            tx.stage(take.clone())?;
        }
        let bought = tx.stage(statement.clone())?;
        if wait && attempt == 1 {
            println!("ready");
            io::stdout().flush()?;
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            if line != "\n" {
                return Err("race release missing".into());
            }
        }
        match tx.commit().await {
            Ok(()) => return model_answer(bought.result()?),
            Err(error)
                if racing
                    && attempt < MAX_ATTEMPTS
                    && error.retry_safe()
                    && matches!(
                        error.failure(),
                        Some(Failure::Rejected {
                            reason: Reason::Conflict { .. },
                            ..
                        })
                    ) =>
            {
                eprintln!(
                    "conflict {} {attempt}",
                    error.failure().and_then(Failure::code).unwrap()
                );
                continue;
            }
            Err(error)
                if racing
                    && first.is_some()
                    && error.code().as_str() == "query_model_exactly_one" =>
            {
                return Ok(json!(["failure", {"code": error.code().as_str()}]));
            }
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!("the last attempt returns")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::var_os("RUST_LOG").is_some() {
        drop(type_bridge::__legacy::plan::PlanBuilder::<AppSchema>::new());
    }
    let mut arguments = env::args().skip(1);
    let name = arguments.next();
    let buyer = arguments.next().ok_or("Missing buyer")?;
    let packing = name.as_deref() == Some("takes_the_oldest_open_order");
    let (first, statement) = match name.as_deref() {
        Some("takes_the_oldest_open_order") => (None, statements::takes_the_oldest_open_order()),
        Some("buys_a_coke") => (None, statements::buys_a_coke(&buyer)),
        Some("cancels_an_order") => (None, statements::cancels_an_order(&buyer)),
        Some("checks_out_a_coke") => {
            let (pay, take, order) = statements::checks_out_a_coke(&buyer);
            (Some((pay, take)), order)
        }
        name => return Err(format!("Missing statement {name:?}").into()),
    };
    let output = match arguments.next().as_deref() {
        Some("plans") => {
            let mut steps = Vec::new();
            if let Some((pay, take)) = first {
                steps.extend([pay.__statement().0, take.__statement().0]);
            }
            steps.push(statement.__statement().0);
            let mut plans = Vec::new();
            for step in steps {
                let program = type_bridge::__steps::program::<AppSchema>(&step)?;
                for plan in program.plans() {
                    plans.push(
                        plan.canonical_bytes()?
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>(),
                    );
                }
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
            let racing = arguments.next().as_deref() == Some("race");
            if racing || first.is_some() {
                let mut wait = racing;
                loop {
                    let answer =
                        match race(&db, first.as_ref(), statement.clone(), racing, wait).await {
                            Ok(answer) => answer,
                            Err(error)
                                if packing
                                    && racing
                                    && error.downcast_ref::<type_bridge::Error>().is_some_and(
                                        |error| error.code().as_str() == "internal_failure",
                                    ) =>
                            {
                                break json!({"error": "internal_failure"});
                            }
                            Err(error) => return Err(error),
                        };
                    if !packing || !racing || answer[1].as_array().is_none_or(Vec::is_empty) {
                        break answer;
                    }
                    println!("{answer}");
                    wait = false;
                }
            } else {
                model_answer(db.write(statement).await?)?
            }
        }
    };
    println!("{output}");
    Ok(())
}
