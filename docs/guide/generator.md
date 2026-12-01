# Generate application bindings

`type-bridge schema generate` projects a checked Split-YAML workspace into the
configured Python, TypeScript/Node, and Rust outputs. It is the only supported
model-generation entry point.

## Configure outputs

```yaml
format: typebridge.workspace/v1

schema:
  root: schema/schema.yaml
  ownership: exclusive
  managed-scope: application

compatibility:
  semantic-profile: typedb-3.13.6/v1

migrations:
  directory: migrations
  app-label: application
  destructive: require-approval

bindings:
  python:
    output: generated/python/app_models
  typescript:
    output: generated/typescript
  rust:
    output: generated/rust
```

Output paths are confined relative to the workspace and may not overlap the
schema, migration directory, custom trust material, or each other. Ordinary
applications need only generated bindings; no standalone authority JSON is
required.

## Override generated type names

Use `type-names` within each binding output to resolve collisions between model
names and generated reference or helper names. Keys identify the canonical type
kind (`attribute`, `entity`, or `relation`) and its exact database label:

```yaml
bindings:
  typescript:
    output: generated/typescript
    type-names:
      attribute:
        powertrain_ref: PowertrainReferenceValue
```

This keeps entity `Powertrain` and reference `PowertrainRef`, while naming the
attribute model `PowertrainReferenceValue`. It preserves database label
`powertrain_ref`, query tokens, field naming, and schema identity. Changing an
override changes the binding fingerprint. A field alias alone does not rename
the attribute model. Overrides apply before collision validation; unknown types,
invalid identifiers, duplicate identities, and conflicting generated names fail.
Names are exact language identifiers, without case conversion. Python, Rust,
and C outputs support the same mapping under their own binding configuration.

Rust generator integrations can pass the same mapping using
`ProjectionConfig::typescript().with_type_name_override(type_id, name)?` before
calling `project`. Pass canonical `TypeId` values, including their type kind.

Generated member names escape target language keywords and runtime helpers
without changing the database label. Python and TypeScript append `_`; Rust
appends `_` until the name also avoids plan-handle helpers (`where` becomes
`where__`). For example, `type` becomes `type_` in TypeScript and Rust and
remains `type` in Python. If escaping collides with another declared member,
generation reports the collision during `schema check`; rename the field.
Model names that collide with runtime exports also append `_` (`Query_` in
Python/TypeScript, `None_` in Rust, and `queryzk` after a C package prefix). Existing valid names keep their bytes.
Rust schema functions that share a step function's name also append `_`, so `count` and `select` become `count_` and `select_`.

Python, TypeScript, and Rust can reject names that become identical after
target conversion or keyword escaping. Use `type-names` for model-name
conflicts in those targets or rename the conflicting field.


## C package prefix

The C package prefix is `tb_` followed by the app label with hyphens written
as underscores: `my-shop` and `my_shop` both use `tb_my_shop`. A label longer
than 60 bytes, or one that ends in or repeats a separator, uses a
`tbh_sha256_` digest prefix instead. Set `prefix` in the C binding to choose
the prefix explicitly:

```yaml
bindings:
  c:
    output: generated/c
    prefix: tb_my_shop2
```

The value must be a lowercase C identifier of at most 63 bytes (ASCII letters,
digits and `_`, starting with a letter) with no `__` or trailing `_`, and
outside the `type_bridge` runtime namespace. Generation and schema bundles
use it in place of the app-label prefix.

Names are unique within one generated package. Packages generated separately
can clash, and the linker reports the clash as a duplicate symbol:

- Package-wide: apps `my-shop` and `my_shop` share every package symbol. Give
  one of them a distinct `prefix`.
- Model: app `my` with entity `shop-item` emits the same `tb_my_shop_item`
  names as app `my-shop` with entity `item`. Use a `type-names` override in
  one package (`shop-item: tb_my_stock_item`).

An override is used verbatim; callers own its uniqueness across packages.

A prefix equal to a runtime plan-helper family (`tb_integer_64`,
`tb_double_64`, `tb_string`, `tb_bool`, `tb_date`, `tb_datetime`,
`tb_datetime_tz`, `tb_decimal`, `tb_duration`, from app labels such as
`integer-64` or `string`) meets the runtime's own helpers when a model is
named like a helper suffix (`t`, `column`, `eq`, `add`, ...). For example,
app `integer-64` with entity `add` would emit `tb_integer_64_add`. Generation
refuses it with `c_emitter_generated_symbol_collision`, naming the symbol; set
a different `prefix`.

C projects hyphens to underscores and preserves literal `z` and ordinary
underscores. Bare C and C++ keyword members take a `zk` suffix, so `class`
becomes `classzk`. Model helpers reserve names such as `type` and `where`.
Row views reserve `kind` and `deleted` for their headers.

The generator reports collisions and assigns the first available numeric
suffix, beginning at `_2`. For example, the schema labels `order-line` and
`order_line` generate `tb_shop_order_line` and `tb_shop_order_line_2`
in a package with prefix `tb_shop`. The public header declares schema-named
tokens alongside the model and field wrappers.

## Generate

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
```

`schema check` and `schema generate` are offline. They do not connect to TypeDB
or apply a migration. Use the explicit [migration workflow](migrations.md) for
database changes. One `schema generate` invocation captures the workspace once,
builds one verified authority, embeds it in every configured package, and
writes a byte-equivalent generic-server artifact last when that optional output
is configured.

## Generated package contract

Every target contains:

- exact attribute, entity, relation, and reference types;
- field and role tokens tied to their declaring model;
- schema-typed reads and writes, with model steps in Python and managers in the other SDKs;
- direct and proxy connections;
- embedded compiled schema authority plus canonical runtime-projection and
  schema fingerprints;
- target-language declarations suitable for Pyright, TypeScript, or Rust.

Python and TypeScript packages install their embedded projection into the native
runtime during import. Installation verifies exact generated classes and
fingerprints. Rust generated crates bind the equivalent `SchemaPackage` through
the public SDK.

Generated proxy connections derive query authority from those private
package bytes. Use `connect_proxy` in Python, `connectProxy` or
`ExchangeConnection` in TypeScript, `SCHEMA.connect(ProxyConnectionPolicy)` in Rust, and
`type_bridge_proxy_connection_open_v1` with the package in C. Applications
supply a server endpoint (or advertisement bytes and a caller-owned exchange)
and resource limits; they do not read an authority file or construct
`PlanAuthority`.

## Server authority artifact

Configure a standalone authority artifact only when deploying the generic
TypeBridge server:

```yaml
artifacts:
  schema-authority:
    output: generated/schema-authority.json
```

When configured, `generated/schema-authority.json` uses the versioned
`typebridge.schema-authority/v1` canonical JSON codec. JSON is an internal,
bounded, deterministic, language-neutral encoding that lets the generic server
reconstruct and verify declared facts, required capabilities, managed scope,
semantic profile, and fingerprints without application source code. It is not
a user-maintained schema format: never edit it, use it as Split-YAML input, or
generate it independently from the language packages. Regenerate every output
from `typebridge.yaml` after a schema change.

The generic server cannot import an arbitrary generated application package and
does not compile raw Split-YAML at startup. Mount this generated artifact
read-only and reference it with `[staged].schema_authority_file`. The server
trusts this artifact and does not verify it against the live TypeDB schema;
restart or redeploy the server after every schema migration. It serves the
artifact and its fingerprint on demand (see
[Schema changes](typed-queries.md#schema-changes-fail-then-catch)).

Generated code is deterministic for the same workspace inputs and toolchain
version. Do not edit, subclass, or reconstruct it. Change Split-YAML, review the
schema/migration diff, regenerate, and run the target type checker.

## Use the outputs

=== "Python"

    ```python
    from app_models import Person

    ada = db.write(Person.put(person_id="ada", age=36))
    ```

=== "TypeScript"

    ```ts
    import { Age, Person, PersonId } from "./generated/typescript/dist/index.js";

    const ada = Person.create({
      personId: PersonId.create("ada"),
      age: Age.create(36n),
    });
    Person.manager(db).put(ada);
    ```

=== "Rust"

    ```rust
    let people: Vec<Person> = db.write(Person::put("ada").age(36)).await?;
    ```

Exact constructor order and optional fields in Rust are schema-generated; use
the emitted API rather than copying this illustrative signature.

## CI check

Run generation in a clean checkout and fail when tracked generated artifacts
change unexpectedly, or generate into the build directory and compile the clean
consumer. TypeBridge's own acceptance suites generate fresh packages and reject
dependencies on handwritten authoring modules.

Programmatic TypeQL/TOML-to-model functions and target-language model factories
are removed. Use Split-YAML generation. Convert historical TOML with TypeBridge
2.3.x before upgrading to 3.0.

## Abstract attributes

Abstract attribute types can describe a family of concrete attribute subtypes.
Generated models in 3.0 must own the concrete subtypes rather than the abstract
attribute itself. All four generators refuse abstract-attribute ownership with
the owner, attribute and source location. `schema check` applies this rule when
bindings are configured; schema-only checking and canonical migrations still
accept the valid TypeDB schema.
