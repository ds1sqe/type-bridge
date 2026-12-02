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

fn model_answer<M: IntoHydratedSnapshot>(
    models: Vec<M>,
    is_deleted: fn(&M) -> bool,
) -> Result<Value, Box<dyn std::error::Error>> {
    let snapshots = models
        .into_iter()
        .map(|model| {
            let deleted = is_deleted(&model);
            model_snapshot(model, deleted)
        })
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
    fn step(&self) -> type_bridge::__steps::Step;
    fn stage(&self, tx: &mut Transaction<AppSchema, Write>) -> type_bridge::Result<()>;
}

impl<P: IntoPlan<Schema = AppSchema> + Clone> BeforeAnswer for P {
    fn step(&self) -> type_bridge::__steps::Step {
        self.__statement().0
    }

    fn stage(&self, tx: &mut Transaction<AppSchema, Write>) -> type_bridge::Result<()> {
        tx.stage(self.clone())?;
        Ok(())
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

async fn run<M: IntoHydratedSnapshot>(
    statements: Statements<M>,
    mut arguments: impl Iterator<Item = String>,
    is_deleted: fn(&M) -> bool,
) -> Result<Value, Box<dyn std::error::Error>>
where
    Vec<M>: Decode,
{
    let output = match arguments.next().as_deref() {
        Some("plans") => {
            let steps = statements
                .before
                .iter()
                .map(|p| p.step())
                .chain([statements.answer.__statement().0]);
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
            let mode = arguments.next();
            let racing = mode.is_some();
            let repeats = mode.as_deref() == Some("race-until-empty");
            let refusal = arguments.next();
            if racing || !statements.before.is_empty() {
                let mut wait = racing;
                loop {
                    let answer = match race(&db, &statements, racing, wait).await {
                        Ok(models) => model_answer(models, is_deleted)?,
                        Err(error) => {
                            let code = error.downcast_ref::<type_bridge::Error>().map(|e| e.code());
                            if refusal.is_none()
                                || code.as_ref().map(|c| c.as_str()) != refusal.as_deref()
                            {
                                return Err(error);
                            }
                            break if repeats {
                                json!({"error": refusal})
                            } else {
                                json!(["failure", {"code": refusal}])
                            };
                        }
                    };
                    if !repeats || answer[1].as_array().is_none_or(Vec::is_empty) {
                        break answer;
                    }
                    println!("{answer}");
                    wait = false;
                }
            } else {
                model_answer(db.write(statements.answer).await?, is_deleted)?
            }
        }
    };
    Ok(output)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::var_os("RUST_LOG").is_some() {
        drop(type_bridge::__legacy::plan::PlanBuilder::<AppSchema>::new());
    }
    let mut arguments = env::args().skip(1);
    let name = arguments.next().ok_or("Missing statement")?;
    let actor = arguments.next().ok_or("Missing actor")?;
    use statements::*;
    // Each generated model exposes deleted() on its concrete type.
    macro_rules! run_models {
        ($build:ident) => {
            run($build(&actor).into(), arguments, |model| model.deleted()).await?
        };
    }
    let output = match name.as_str() {
        "buys_a_coke" => run_models!(buys_a_coke),
        "cancels_an_order" => run_models!(cancels_an_order),
        "takes_the_oldest_open_order" => run_models!(takes_the_oldest_open_order),
        "checks_out_a_coke" => run_models!(checks_out_a_coke),
        _ => return Err(format!("Unknown statement {name}").into()),
    };
    println!("{output}");
    Ok(())
}
