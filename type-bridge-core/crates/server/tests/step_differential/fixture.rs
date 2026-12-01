use super::data::Model;
use serde_json::Value as Json;
use std::collections::BTreeMap;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
use type_bridge_contract::schema::{DeclaredSchema, DocumentId};
use type_bridge_orm::session::{backend::QueryResult, database::Database};
use type_bridge_orm::{InstalledRuntimeProjection, TxType};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

pub const TYPEQL: &str = r#"define
attribute item-id, value integer; attribute buyer-id, value integer;
attribute stock, value integer; attribute price, value integer;
attribute tag, value integer; attribute balance, value integer;
attribute amount, value integer; attribute ticket, value integer;
entity item, owns item-id @key, owns stock, owns price, owns tag @card(0..3), plays sale:goods;
entity buyer, owns buyer-id @key, owns balance, owns stock, plays sale:buyer;
attribute note-key, value string; entity note, owns amount; entity named-note sub note, owns note-key @key;
relation sale, owns ticket @key, relates buyer, relates goods @card(0..3);"#;

const SOURCE: &str = r#"format: typebridge.schema/v2
attributes:
  item-id: {value: integer}
  buyer-id: {value: integer}
  stock: {value: integer}
  price: {value: integer}
  tag: {value: integer}
  balance: {value: integer}
  note-key: {value: string}
  amount: {value: integer}
  ticket: {value: integer}
entities:
  item:
    owns: {item-id: {key: true}, stock: {}, price: {}, tag: {card: {min: 0, max: 3}}}
  buyer:
    owns: {buyer-id: {key: true}, balance: {}, stock: {}}
  note:
    owns: {amount: {}}
  named-note:
    sub: note
    owns: {note-key: {key: true}}
relations:
  sale:
    owns: {ticket: {key: true}}
    relates: {buyer: {}, goods: {card: {min: 0, max: 3}}}
plays:
  item:
    sale: [goods]
  buyer:
    sale: [buyer]
"#;

pub fn projection() -> (InstalledRuntimeProjection, DeclaredSchema) {
    let docs = SchemaDocumentSet::parse([(DocumentId::new("diff.yaml").unwrap(), SOURCE)]).unwrap();
    let declared = normalize_documents(&docs).unwrap();
    let resolved = resolve(
        &declared,
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let p = project(
        &resolved,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &[ProjectionHandler::python_v1()],
        &[],
    )
    .unwrap();
    (InstalledRuntimeProjection::try_new(p).unwrap(), declared)
}

pub async fn reset(db: &Database) {
    for query in [
        "match $s isa sale; delete $s;",
        "match { $e isa item; } or { $e isa buyer; } or { $e isa note; }; delete $e;",
        r#"insert
        $n isa note, has amount 200; $z isa named-note, has note-key "alpha", has amount 41;
        $a isa item, has item-id 1, has price 4, has stock 10, has tag 6, has tag 7;
        $b isa item, has item-id 2, has price 4, has stock 20, has tag 8;
        $x isa buyer, has buyer-id 1, has balance 100, has stock 9;
        $y isa buyer, has buyer-id 2, has balance 200;
        $s0 isa sale, has ticket 0, links (buyer:$x, goods:$a, goods:$b);
        $s1 isa sale, has ticket 1, links (buyer:$x);
        $s2 isa sale, has ticket 2, links (buyer:$x);
        $s3 isa sale, has ticket 3, links (buyer:$x);"#,
    ] {
        db.execute_raw(query, TxType::Write)
            .await
            .unwrap_or_else(|e| panic!("{query}: {e}"));
    }
}

pub struct Snapshot(pub BTreeMap<String, Model>);
impl Snapshot {
    pub fn state(&self) -> Vec<Model> {
        let mut rows: Vec<_> = self.0.values().cloned().collect();
        rows.sort();
        rows
    }
    pub fn iid(&self, pred: impl Fn(&Model) -> bool) -> &str {
        self.0.iter().find(|(_, m)| pred(m)).unwrap().0
    }
}

pub async fn snapshot(db: &Database) -> Snapshot {
    let mut map = BTreeMap::new();
    let entity = r#"match $x isa! $t; { $x isa item; } or { $x isa buyer; } or { $x isa note; };
        fetch {"iid":iid($x),"type":label($t),"attr":{$x.*}};"#;
    let sale = r#"match $x isa sale;
        fetch {"iid":iid($x),"type":"sale","attr":{$x.*},
          "buyer":[match $x links (buyer:$b); $b has buyer-id $k; fetch {"k":$k};],
          "goods":[match $x links (goods:$a); $a has item-id $k; fetch {"k":$k};]};"#;
    for q in [entity, sale] {
        let QueryResult::Documents(docs) = db.execute_raw(q, TxType::Read).await.unwrap() else {
            panic!("fetch documents")
        };
        for doc in docs {
            let numbers = |key: &str| {
                if let Some(n) = doc["attr"][key].as_i64() {
                    return vec![n];
                }
                let mut ns: Vec<_> = doc["attr"][key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| v.as_i64().unwrap())
                    .collect();
                ns.sort();
                ns
            };
            let key = |k| {
                *numbers(k)
                    .first()
                    .unwrap_or_else(|| panic!("missing {k} in {doc}"))
            };
            let model = match doc["type"].as_str().unwrap() {
                "item" => Model::Item {
                    id: key("item-id"),
                    price: key("price"),
                    stock: numbers("stock").first().copied(),
                    tags: numbers("tag"),
                },
                "buyer" => Model::Buyer {
                    id: key("buyer-id"),
                    balance: key("balance"),
                    stock: numbers("stock").first().copied(),
                },
                "note" => Model::Note(key("amount")),
                "named-note" => Model::NamedNote(
                    doc["attr"]["note-key"].as_str().unwrap().into(),
                    key("amount"),
                ),
                "sale" => {
                    let refs = |role: &str| {
                        let mut ns: Vec<_> = doc[role]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| v["k"].as_i64().unwrap())
                            .collect();
                        ns.sort();
                        ns
                    };
                    Model::Sale {
                        ticket: key("ticket"),
                        buyer: refs("buyer")[0],
                        goods: refs("goods"),
                    }
                }
                label => panic!("unexpected type {label}"),
            };
            assert!(
                map.insert(doc["iid"].as_str().unwrap().into(), model)
                    .is_none()
            );
        }
    }
    Snapshot(map)
}

/// Decode the full positional model, resolving role IIDs against raw data.
/// Require the returned IID to denote this very model in its snapshot.
pub fn model(
    cell: &Json,
    before: &Snapshot,
    after: &Snapshot,
) -> Result<(Model, bool, String), String> {
    let bad = || format!("unrecognised model {cell}");
    let iid = cell[1].as_str().ok_or_else(bad)?;
    let deleted = cell[2].as_bool().ok_or_else(bad)?;
    let db = if deleted { before } else { after };
    let num = |j: &Json| {
        j.as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or_else(bad)
    };
    let nums = |j: &Json| -> Result<Vec<i64>, String> {
        let mut v = j
            .as_array()
            .ok_or_else(bad)?
            .iter()
            .map(num)
            .collect::<Result<Vec<_>, _>>()?;
        v.sort();
        Ok(v)
    };
    let player = |j: &Json| -> Result<i64, String> {
        let actual = db.0.get(j[1].as_str().ok_or_else(bad)?).ok_or_else(bad)?;
        let (label, id) = match actual {
            Model::Item { id, .. } => ("item", id),
            Model::Buyer { id, .. } => ("buyer", id),
            _ => return Err(bad()),
        };
        if j[0] != label {
            return Err(bad());
        }
        if j.as_array().ok_or_else(bad)?.len() == 3 {
            if num(&j[2])? != *id {
                return Err(bad());
            }
        } else {
            let mut full = j.as_array().ok_or_else(bad)?.clone();
            full.insert(2, Json::Bool(false));
            model(&Json::Array(full), db, db)?;
        }
        Ok(*id)
    };
    let m = match cell[0].as_str() {
        Some("item") => Model::Item {
            id: num(&cell[3])?,
            price: num(&cell[4])?,
            stock: if cell[5].is_null() {
                None
            } else {
                Some(num(&cell[5])?)
            },
            tags: nums(&cell[6])?,
        },
        Some("buyer") => Model::Buyer {
            balance: num(&cell[3])?,
            id: num(&cell[4])?,
            stock: (!cell[5].is_null()).then(|| num(&cell[5])).transpose()?,
        },
        Some("note") => Model::Note(num(&cell[3])?),
        Some("sale") => {
            let mut goods = cell[5]
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .map(player)
                .collect::<Result<Vec<_>, _>>()?;
            goods.sort();
            Model::Sale {
                ticket: num(&cell[3])?,
                buyer: player(&cell[4])?,
                goods,
            }
        }
        _ => return Err(bad()),
    };
    let identity_matches = if deleted {
        matches!((db.0.get(iid),&m),(Some(Model::Item{id:a,..}),Model::Item{id:b,..}) if a==b)
            && !after.0.contains_key(iid)
    } else {
        db.0.get(iid) == Some(&m)
    };
    if !identity_matches {
        return Err(format!(
            "model {m:?} at {iid} differs from raw snapshot {:?}",
            db.0.get(iid)
        ));
    }
    Ok((m, deleted, iid.into()))
}
