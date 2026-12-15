# Attributes

Attributes are independent schema types. Declare them once in Split-YAML, then
use their generated value classes wherever an entity or relation owns them.

## Declare attribute types

```yaml
format: typebridge.schema/v2

attributes:
  person-id:
    value: string
  age:
    value:
      type: integer
      range: {min: 0, max: 150}
  email:
    value:
      type: string
      regex: '^[^@]+@[^@]+$'
  status:
    value:
      type: string
      values: [active, inactive]
  balance:
    value: decimal
  birthday:
    value: date
  seen-at:
    value: datetime-tz
  session-length:
    value: duration
  audit-note:
    independent: true
    value: string

entities:
  person:
    owns:
      person-id: {key: true}
      age: {}
      email: {}
      balance: {}
```

The built-in value types are `string`, `integer`, `double`, `decimal`,
`boolean`, `date`, `datetime`, `datetime-tz`, and `duration`. `regex`, `range`,
and `values` constrain the value declaration. `doc` and `meta` attach provider
documentation and metadata. `independent: true` permits an attribute instance
to exist without an owner.

### Vectors (TypeDB 3.16)

A vector is TypeDB's `vector(N, "float32")`, spelled as TypeQL spells it. TypeDB
requires each vector attribute to declare its index, `hnsw:cosine`, on the value:

```yaml
attributes:
  embedding:
    value: {type: 'vector(4, "float32")', index: hnsw:cosine}
```

All four SDKs require 1 to 65,535 finite float32 elements. Violating either limit
gives `invalid_canonical_scalar`. This includes NaN, infinity and numbers
that overflow float32. A valid vector whose length differs from the
declared length yields `wrong_scalar_domain`. The error names the attribute
when you build it alone and the owner and field when you construct a model
or write a step. In record JSON, both errors use `json_value_invalid`.
For a field that holds several vectors, `[]` means an empty collection.

The index belongs only to a vector value. TypeDB's own rules stay TypeDB's: a
vector without an index fails at commit (`SVL63`), and `@key` or `@unique` on a
vector ownership is refused (`SVL26`, `SVL27`). A migration defines the index
with the value type and removes it with `undefine @index from ... value
vector(...)`. A value type that becomes a vector is redefined before its index
is defined; one that stops being a vector loses its index first. A migration
that leaves a vector without its index is sent as written, and TypeDB refuses
it at commit (`SVL63`). A new length is a value-type change, like any other.

Run `type-bridge schema check` before generation. Invalid combinations,
unsupported annotations, and scalar constraint mismatches fail in the Rust
schema engine.

## Generated values

=== "Python"

    ```python
    from app_models import Age, Balance, Email
    from decimal import Decimal

    age = Age(36)
    email = Email("ada@example.com")
    balance = Balance(Decimal("12.50"))

    assert age.value == 36
    ```

=== "TypeScript"

    ```ts
    import { Person } from "./generated/models/dist/index.js";

    // Writes take plain values typed by the field (a person owning these
    // attributes); rows hold the attribute wrappers.
    const ada = await db.write(Person.insert({ personId: "ada", age: 36n, email: "ada@example.com", balance: "12.50" }).one());
    ada.age?.value; // 36n
    ```

=== "Rust"

    ```rust
    let age = Age::new(36)?;
    let email = Email::new("ada@example.com")?;
    ```

Integer values use Python `int`, JavaScript `bigint`, and the generated Rust
integer type. Decimal and duration boundaries remain lossless strings or native
language values according to the generated target API.

Generated attribute classes are projection values, not declaration bases. To
rename an attribute or change its scalar/constraint contract, edit Split-YAML,
review a migration, and regenerate.

## Python value ranges

| Schema value | Python output and exact range |
| --- | --- |
| `integer` | `int`, −2⁶³ through 2⁶³−1 |
| `double` | Finite binary64 `float` |
| `decimal` | `Decimal`, −9223372036854775808 through 9223372036854775807.9999999999999999999, at most 19 fractional digits; exponent-form inputs are accepted |
| `boolean`, `string` | `bool`, Unicode `str` (default maximum 1 MiB of UTF-8) |
| `date` | `date`, years 1–9999 in the native view; canonical text supports years −262143 through 262142 |
| `datetime`, `datetime-tz` | `datetime`, years 1–9999 and microsecond precision in the native view; canonical text retains nanoseconds, fixed offsets, and IANA zones |
| `duration` | `timedelta` with no months and microsecond precision in the native view; canonical text retains months, days, and nanoseconds |
| `vector(N, "float32")` | `tuple[float, ...]` of exactly N finite elements, each the float32 the input rounds to (`0.9` reads back as `0.8999999761581421`); compares by equality only |

Temporal attribute constructors accept native values or canonical strings.
Every temporal wrapper exposes read-only `.canonical`. Hydration retains that
text privately, so passing an unchanged attribute to `put` or `update` preserves
its exact value. Assign a newly constructed attribute to change the value.

A temporal value outside the native view's range still hydrates with its model.
Accessing that attribute's `.value` raises `ValueError` pointing to `.canonical`;
other fields remain accessible. For example, `SeenAt("2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]")`
retains the zone and all nine fractional digits through `.canonical`.

Python step selections preserve the attribute class; computed numeric values use their domain class. In raw scalar results there is no attribute wrapper. Errors name the scalar domain and
zero-based column ordinal when a value exceeds the native range or precision; select the attribute or model to access `.canonical`.
Timezone-aware scalar results carry the resolved instant.

Duration strings use canonical `P<months>M<days>DT<seconds>[.<fraction>]S`
components with zero components omitted (`PT0S` for zero), at most nine
fractional digits, and no redundant trailing fractional zeros. Python and Node
accept the same canonical string grammar. Provider writes require nonnegative
values, months and days fitting `u32`, and total time nanoseconds fitting `u64`.

## Ownership is separate

An attribute declaration does not imply an owner. Add it under an entity or
relation's `owns` facts:

```yaml
entities:
  person:
    owns:
      person-id: {key: true}
      age: {card: {min: 0, max: 1}}
      email: {unique: true, card: {min: 0, max: 1}}
```

The generated model constructor and field token are derived from these facts.
See [cardinality](cardinality.md), [entities](entities.md), and
[generated queries](typed-queries.md).
