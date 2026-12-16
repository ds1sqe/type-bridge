//! The shop's items as application JSON: one schema in both spellings and
//! the Coke document TypeDB 3.16.0-rc0's `fetch { $i.* }` prints for it.
//! Shared by the offline JSON record tests and the live Coke story.
#![allow(dead_code)]

use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
use type_bridge_contract::schema::{DocumentId, OwnsFactId};
use type_bridge_orm::InstalledRuntimeProjection;
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

/// The schema as TypeDB receives it.
pub const SCHEMA_TYPEQL: &str = r#"define
attribute name, value string @regex("^[A-Z][a-z]+$");
attribute stock, value integer @range(0..);
attribute size, value string @values("small", "large");
attribute in-stock, value boolean; attribute weight, value double;
attribute price, value decimal; attribute made-on, value date;
attribute stocked-at, value datetime; attribute sold-at, value datetime-tz;
attribute shelf-life, value duration; attribute tag, value string;
entity item, owns name @key, owns stock @card(1..1), owns size, owns in-stock,
  owns weight, owns price, owns made-on, owns stocked-at, owns sold-at,
  owns shelf-life, owns tag @card(0..2);"#;

/// The same schema as the library projects it.
pub const SOURCE: &str = "format: typebridge.schema/v2
attributes:
  name:
    value: { type: string, regex: '^[A-Z][a-z]+$' }
  stock:
    value: { type: integer, range: { min: 0 } }
  size:
    value: { type: string, values: [small, large] }
  in-stock: { value: boolean }
  weight: { value: double }
  price: { value: decimal }
  made-on: { value: date }
  stocked-at: { value: datetime }
  sold-at: { value: datetime-tz }
  shelf-life: { value: duration }
  tag: { value: string }
entities:
  item:
    owns:
      name: { key: true }
      stock: { card: 1 }
      size: {}
      in-stock: {}
      weight: {}
      price: {}
      made-on: {}
      stocked-at: {}
      sold-at: {}
      shelf-life: {}
      tag: { card: { min: 0, max: 2 } }
";

/// The supplier's Coke, written in TypeQL.
pub const COKE_INSERT: &str = r#"insert $i isa item, has name "Coke", has stock 19,
has size "small", has in-stock true, has weight 0.5, has price 1.25dec,
has made-on 2026-12-09, has stocked-at 2026-12-09T10:15:30.123456789,
has sold-at 2026-12-09T10:15:30.123456789+09:00,
has shelf-life P1Y2M3DT4H5M6.789S, has tag "fizzy", has tag "cold";"#;

/// What `match $i isa item, has name "Coke"; fetch { $i.* };` answers for
/// it over HTTP, byte for byte (keys sorted, tags in TypeDB's order).
pub const COKE_FETCH: &str = r#"{"in-stock":true,"made-on":"2026-12-09","name":"Coke","price":"1.25dec","shelf-life":"P1Y2M3DT4H5M6.789000000S","size":"small","sold-at":"2026-12-09T10:15:30.123456789+09:00","stock":19,"stocked-at":"2026-12-09T10:15:30.123456789","tag":["cold","fizzy"],"weight":0.5}"#;

pub fn installed() -> InstalledRuntimeProjection {
    installed_for(SOURCE)
}

/// The installed Rust projection of one schema document.
pub fn installed_for(source: &str) -> InstalledRuntimeProjection {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("json-shop.yaml").unwrap(), source)]).unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let projection = project(
        &resolved,
        BindingTarget::Rust,
        &ProjectionConfig::rust(),
        &[ProjectionHandler::rust_v1()],
        &[],
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(projection).unwrap()
}

pub fn item() -> TypeId {
    TypeId::new(TypeKind::Entity, "item").unwrap()
}

pub fn field(label: &str) -> OwnsFactId {
    OwnsFactId::new(item(), AttributeId::new(label).unwrap()).unwrap()
}
