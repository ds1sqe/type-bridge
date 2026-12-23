use models::*;
use serde_json::{Map, Value, json};
use std::env;
use std::io::{self, Write as _};
use type_bridge::__codegen::{EncodedScalar, IntoHydratedSnapshot};
use type_bridge::failure::{Failure, Reason};
use type_bridge::step::{Decode, IntoPlan, Rows, Transaction, Write};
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

type Snapshot<M> = fn(M) -> Result<Value, Box<dyn std::error::Error>>;

fn model_answer<M>(
    models: Vec<M>,
    snapshot: Snapshot<M>,
) -> Result<Value, Box<dyn std::error::Error>> {
    let snapshots = models
        .into_iter()
        .map(snapshot)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!(["models", snapshots]))
}

type ModelRows<M> = Rows<M, Write, AppSchema>;

struct Statements<M> {
    before: Vec<Box<dyn BeforeAnswer>>,
    answer: ModelRows<M>,
}

// Earlier statements have different Rust result types. Only the last answer is printed.
trait BeforeAnswer {
    fn stage(&self, tx: &mut Transaction<AppSchema, Write>) -> type_bridge::Result<()>;
    fn plans(&self) -> type_bridge::Result<Vec<Vec<u8>>>;
}

impl<P: IntoPlan<Schema = AppSchema> + Clone> BeforeAnswer for P {
    fn stage(&self, tx: &mut Transaction<AppSchema, Write>) -> type_bridge::Result<()> {
        tx.stage(self.clone())?;
        Ok(())
    }
    fn plans(&self) -> type_bridge::Result<Vec<Vec<u8>>> {
        self.plan_bytes()
    }
}

impl<M> Statements<M>
where
    Vec<M>: Decode,
{
    /// Every plan the statements stage, in order, from the plan bytes accessor.
    fn plans(&self) -> type_bridge::Result<Value> {
        let mut plans = Vec::new();
        for step in &self.before {
            plans.extend(step.plans()?);
        }
        plans.extend(self.answer.plan_bytes()?);
        Ok(encoded_plans(&plans))
    }
}

impl<M> From<ModelRows<M>> for Statements<M> {
    fn from(answer: ModelRows<M>) -> Self {
        Self {
            before: Vec::new(),
            answer,
        }
    }
}

async fn race<M>(
    db: &Connection<AppSchema>,
    statements: &Statements<M>,
    racing: bool,
    wait: bool,
) -> Result<Vec<M>, Box<dyn std::error::Error>>
where
    Vec<M>: Decode,
{
    for attempt in 1..=MAX_ATTEMPTS {
        let mut tx = db.write_transaction().await?;
        for step in &statements.before {
            step.stage(&mut tx)?;
        }
        let bought = tx.stage(statements.answer.clone())?;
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
            Ok(()) => return Ok(bought.result()?),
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
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!("the last attempt returns")
}

fn encoded_plans(plans: &[Vec<u8>]) -> Value {
    let hex = plans.iter().map(|plan| {
        plan.iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    });
    json!(["plans", hex.collect::<Vec<_>>()])
}

async fn connection(
    route: Option<&str>,
) -> Result<Connection<AppSchema>, Box<dyn std::error::Error>> {
    Ok(match route {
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
            ProxyDatabase::connect(ProxyConnectionPolicy::new(ProxyEndpoint::new(env::var(
                "TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT",
            )?)))
            .await?
            .with_schema(SCHEMA)?,
        ),
        _ => return Err("Expected direct, proxy or plans".into()),
    })
}

fn item_snapshot(model: ItemFamily) -> Result<Value, Box<dyn std::error::Error>> {
    let deleted = model.deleted();
    match model {
        ItemFamily::Book(book) => model_snapshot(book, deleted),
        ItemFamily::Drink(drink) => model_snapshot(drink, deleted),
    }
}

async fn inventory(route: Option<&str>) -> Result<Value, Box<dyn std::error::Error>> {
    let read = statements::what_the_stores_sell();
    if route == Some("plans") {
        return Ok(encoded_plans(&read.plan_bytes()?));
    }
    let db = connection(route).await?;
    let mut stores: Vec<(String, Vec<Value>)> = Vec::new();
    for (store, item, buyers) in db.read(read).await? {
        let iid = store.iid().as_str();
        if stores.last().is_none_or(|(last, _)| last != iid) {
            stores.push((iid.to_owned(), Vec::new()));
        }
        if let Some(item) = item {
            let buyers: Vec<_> = buyers
                .iter()
                .map(|account| account.iid().as_str())
                .collect();
            let (_, items) = stores.last_mut().ok_or("missing store")?;
            items.push(json!([item_snapshot(item)?, buyers]));
        } else if !buyers.is_empty() {
            return Err("buyers without a product".into());
        }
    }
    Ok(json!(["inventory", stores]))
}

async fn run<M>(
    statements: Statements<M>,
    mut arguments: impl Iterator<Item = String>,
    snapshot: Snapshot<M>,
) -> Result<Value, Box<dyn std::error::Error>>
where
    Vec<M>: Decode,
{
    let route = arguments.next();
    if route.as_deref() == Some("plans") {
        return Ok(statements.plans()?);
    }
    let db = connection(route.as_deref()).await?;
    let mode = arguments.next();
    let racing = mode.is_some();
    let repeats = mode.as_deref() == Some("race-until-empty");
    let refusal = arguments.next();
    let output = if racing || !statements.before.is_empty() {
        let mut wait = racing;
        loop {
            let answer = match race(&db, &statements, racing, wait).await {
                Ok(models) => model_answer(models, snapshot)?,
                Err(error) => {
                    let code = error.downcast_ref::<type_bridge::Error>().map(|e| e.code());
                    if refusal.is_none() || code.as_ref().map(|c| c.as_str()) != refusal.as_deref()
                    {
                        return Err(error);
                    }
                    break json!(["failure", {"code": refusal}]);
                }
            };
            if !repeats || answer[1].as_array().is_none_or(Vec::is_empty) {
                break answer;
            }
            println!("{answer}");
            wait = false;
        }
    } else {
        model_answer(db.write(statements.answer).await?, snapshot)?
    };
    Ok(output)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // With RUST_LOG set, traces show the plans and commits.
    type_bridge::debug::init();
    let mut arguments = env::args().skip(1);
    let name = arguments.next().ok_or("Missing statement")?;
    let actor = arguments.next().ok_or("Missing actor")?;
    use statements::*;
    // Each generated model exposes deleted() on its concrete type.
    macro_rules! run_models {
        ($build:ident) => {
            run($build(&actor).into(), arguments, |model| {
                let deleted = model.deleted();
                model_snapshot(model, deleted)
            })
            .await?
        };
    }
    let output = match name.as_str() {
        "buys_a_coke" => run_models!(buys_a_coke),
        "cancels_an_order" => run_models!(cancels_an_order),
        "takes_the_oldest_open_order" => run_models!(takes_the_oldest_open_order),
        "clears_its_sold_out_shelf" => run_models!(clears_its_sold_out_shelf),
        "what_the_stores_sell" => inventory(arguments.next().as_deref()).await?,
        "drops_unstocked_items" => {
            run(
                drops_unstocked_items(&actor).into(),
                arguments,
                item_snapshot,
            )
            .await?
        }
        "checks_out_a_coke" => run_models!(checks_out_a_coke),
        "lists_each_drink_dearer_than_a_cheap_one" => {
            run_models!(lists_each_drink_dearer_than_a_cheap_one)
        }
        "lists_each_dearer_drink_once" => run_models!(lists_each_dearer_drink_once),
        "puts_a_coke_listing" => run_models!(puts_a_coke_listing),
        "gives_the_first_customer_a_bonus" => run_models!(gives_the_first_customer_a_bonus),
        "adds_a_paperback" => run_models!(adds_a_paperback),
        _ => return Err(format!("Unknown statement {name}").into()),
    };
    println!("{output}");
    Ok(())
}
