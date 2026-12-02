//! Facts about the test database, independent of the query planner.
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    Key,
    Required,
    Optional,
    Many,
}
use Cardinality::*;

pub struct Type {
    pub name: &'static str,
    parent: Option<&'static str>,
    abstract_: bool,
    fields: &'static [(&'static str, Cardinality)],
}

// The integer fields are also the numeric domains of the grammar. note-key is text.
const TYPES: &[Type] = &[
    Type {
        name: "stock-owner",
        parent: None,
        abstract_: true,
        fields: &[("stock", Optional)],
    },
    Type {
        name: "item",
        parent: Some("stock-owner"),
        abstract_: false,
        fields: &[("item-id", Key), ("price", Optional), ("tag", Many)],
    },
    Type {
        name: "account",
        parent: Some("stock-owner"),
        abstract_: true,
        fields: &[("balance", Optional)],
    },
    Type {
        name: "buyer",
        parent: Some("account"),
        abstract_: false,
        fields: &[("buyer-id", Key), ("balance", Required)],
    },
    Type {
        name: "note",
        parent: None,
        abstract_: false,
        fields: &[("amount", Optional)],
    },
    Type {
        name: "named-note",
        parent: Some("note"),
        abstract_: false,
        fields: &[("note-key", Key)],
    },
    Type {
        name: "sale",
        parent: None,
        abstract_: false,
        fields: &[("ticket", Key)],
    },
];
const ROLES: &[(&str, &str, Cardinality)] =
    &[("buyer", "buyer", Optional), ("goods", "item", Many)];
const BODY: &str = "match $p has stock $s; let $v = $s + 1; return first $v;";

fn ty(name: &str) -> &'static Type {
    TYPES.iter().find(|t| t.name == name).unwrap()
}
pub fn is_a(name: &str, base: &str) -> bool {
    name == base || ty(name).parent.is_some_and(|p| is_a(p, base))
}
pub fn cardinality(owner: &str, field: &str) -> Option<Cardinality> {
    let t = ty(owner);
    t.fields
        .iter()
        .find(|(k, _)| *k == field)
        .map(|(_, c)| *c)
        .or_else(|| cardinality(t.parent?, field))
}
pub fn required(owner: &str, field: &str) -> bool {
    TYPES
        .iter()
        .filter(|t| !t.abstract_ && is_a(t.name, owner))
        .all(|t| matches!(cardinality(t.name, field), Some(Key | Required)))
}
impl Cardinality {
    fn tql(self) -> &'static str {
        match self {
            Key => " @key",
            Required => " @card(1)",
            Many => " @card(0..3)",
            Optional => "",
        }
    }
    fn yaml(self) -> Value {
        match self {
            Key => json!({"key":true}),
            Required => json!({"card":{"min":1,"max":1}}),
            Many => json!({"card":{"min":0,"max":3}}),
            Optional => json!({}),
        }
    }
}

pub fn definitions() -> (String, String) {
    let mut schema = json!({"format":"typebridge.schema/v2","functions":{"bonus":{"parameters":[{"name":"p","type":"stock-owner"}],"returns":{"scalar":"integer"},"body":{"typeql":BODY}}}});
    let mut attributes = String::from("define ");
    let mut things = String::new();
    for t in TYPES {
        let relation = t.name == "sale";
        let mut props = Map::new();
        let kind = if relation { "relation" } else { "entity" };
        let mut parts = vec![format!("{kind} {}", t.name)];
        if let Some(parent) = t.parent {
            parts.push(format!("sub {parent}"));
            props.insert("sub".into(), json!(parent));
        }
        if t.abstract_ {
            parts[0] += " @abstract";
            props.insert("abstract".into(), json!(true));
        }
        for &(field, card) in t.fields {
            let domain = if field == "note-key" {
                "string"
            } else {
                "integer"
            };
            if schema["attributes"][field].is_null() {
                schema["attributes"][field] = json!({"value":domain});
                attributes += &format!("attribute {field}, value {domain};\n");
            }
            props.entry("owns").or_insert(json!({}))[field] = card.yaml();
            parts.push(format!("owns {field}{}", card.tql()));
        }
        for &(role, player, card) in ROLES {
            if relation {
                props.entry("relates").or_insert(json!({}))[role] = card.yaml();
                parts.push(format!("relates {role}{}", card.tql()));
            } else if player == t.name {
                schema["plays"][player]["sale"] = json!([role]);
                parts.push(format!("plays sale:{role}"));
            }
        }
        schema[if relation { "relations" } else { "entities" }][t.name] = props.into();
        things += &format!("{};\n", parts.join(", "));
    }
    (
        schema.to_string(),
        format!("{attributes}{things}fun bonus($p: stock-owner) -> integer: {BODY}"),
    )
}
