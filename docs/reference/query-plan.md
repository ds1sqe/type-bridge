# Query-plan wire format

A query plan is an ordered, schema-checked read/write program encoded as canonical UTF-8
JSON. A producer can construct these bytes without Rust. SDKs delegate encoding
and validation to Rust. This document specifies the format, its TypeQL
lowering, the shared builder and batch-split rules, and the staged remote
envelope that carries ordered stacks of plans.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
The connection refuses older servers. The [TypeDB integration guide](../development/typedb.md#optional-write-blocks)
describes the guards used in optional reads and writes.

## Root object

Required members are `format`, `bindings`, `inputs`, `functions`, `pipeline`,
`output`, `operation`, `managed_semantics`, and `required_capabilities`.
`format` is exactly `typebridge.query-plan/v3`. The optional `given_rows` member is omitted when absent. Empty required arrays remain
present. Unknown fields, duplicate keys, unknown tags and forged capability
claims are rejected. The schema is provided separately to the decoder; the
embedded managed fingerprint is an expected identity, not schema authority.
Execution must compare it with the receiving authority before sending a query.

| Member | Shape |
| --- | --- |
| `bindings` | Ordered `[{"id":0,"variable":"item"},...]` |
| `inputs` | Ordered `[{"id":0,"optional":false,"public_name":"item_id","value_type":"string"},...]` |
| `functions` | Ordered local function declarations or `[]` |
| `pipeline` | Nonempty ordered stage array |
| `output` | Rows or documents, below |
| `operation` | Terminal operation, below |
| `managed_semantics` | Managed schema fingerprint object |
| `required_capabilities` | Sorted duplicate-free array of derived strings |

Binding IDs and input IDs are separate dense zero-based unsigned sequences.
Bindings default to at most 256; configured `QueryLimits` may raise this to
65,536. Input columns use the same binding ceiling. Variables and public names are unique identifiers matching
`[a-z][a-z0-9_]*`, at most 128 UTF-8 bytes. Array order and variable spelling
are part of identity.

A type is `{"kind":"entity","label":"account"}`, with kind `entity`,
`relation` or `attribute`. An attribute is a label string. A role is
`{"declaring_relation":"membership","label":"member"}`. An ownership is
`{"attribute":"score","owner":{"kind":"entity","label":"account"}}`.
Labels are at most 255 UTF-8 bytes: first character `_` or Unicode XID_Start,
then Unicode XID_Continue or `-`. The exact reserved labels are `with`, `given`,
`match`, `fetch`, `update`, `define`, `undefine`, `redefine`, `insert`, `put`,
`delete`, `end`, `entity`, `relation`, `attribute`, `role`, `asc`, `desc`, `struct`,
`fun`, `return`, `alias`, `sub`, `owns`, `as`, `plays`, `relates`, `iid`, `isa`,
`links`, `has`, `is`, `or`, `not`, `try`, `in`, `true`, `false`, `of`, `from`,
`first`, `last`. Function-call names additionally exclude builtin spellings
`abs`, `ceil`, `floor`, `iid`, `label`, `len`, `max`, `min`, `round`.
The common serialized semantic identity ceiling is 512 bytes.

Fingerprints contain `algorithm` (`sha256`), `canonicalization`, `digest` (64
lowercase hex digits), `domain`, and an optional `semantic_profile`. The managed
fingerprint uses domain `typebridge.schema.managed-semantic`, canonicalization
`typebridge.managed-semantic/v1`, and the provider profile. Its digest is opaque
and cannot be derived from plan bytes.

## Scalars, operands and expressions

| Domain | Wire value |
| --- | --- |
| string | `{"kind":"string","value":"text"}` |
| long | `{"kind":"long","value":"-42"}`; signed 64-bit decimal string |
| double | `{"bits":"3ff0000000000000","kind":"double"}`; finite binary64 bits, 16 lowercase hex digits |
| boolean | `{"kind":"boolean","value":true}` |
| decimal | `{"kind":"decimal","value":"1.25"}` |
| date | `{"kind":"date","value":"2026-10-15"}` |
| datetime | `{"kind":"datetime","value":"2026-10-15T12:00:00"}` |
| datetime_tz | `{"kind":"datetime_tz","value":{"effective_offset_seconds":0,"local":"2026-10-15T12:00:00","zone":{"kind":"utc"}}}` |
| duration | `{"kind":"duration","value":"P1DT7200S"}` |
| vector(N, "float32") | `{"kind":"vector","value":[0.8999999761581421,0.10000000149011612,0.0,0.0]}`; N finite float32 elements |

Longs have no leading plus or redundant zeros. Decimal strings have no exponent,
`dec` suffix or redundant leading/trailing zeros; zero is `0`. At most 19
fractional digits are accepted. The whole part fits signed 64-bit; the negative
minimum cannot have a nonzero fractional part. Double bits
preserve negative zero; NaN and infinity fail. Dates are Gregorian in years -262143 through 262142, with four year digits for
0..9999, a leading plus for larger positive years and a minus for negative
years. Month/day are two digits. Datetimes append `T` and `HH:MM:SS`, optionally
1..9 fractional second digits with no trailing zero; hours are 0..23 and minutes
and seconds 0..59. There are no leap seconds.

A vector carries 1 to 65535 finite float32 elements; its value type is TypeDB's
`vector(N, "float32")`, so two lengths are two value types and a value of the
wrong length is refused by the same domain check as any other mismatch. Each
element is written as the double it widens to, as TypeDB prints it; a double
read in rounds to the nearest float32, as TypeDB rounds it.

Datetime-tz's value is an object with `local`, `zone` and
`effective_offset_seconds`. Zone is `{"kind":"utc"}` (effective offset zero),
`{"kind":"offset_seconds","seconds":3600}` (same nonzero effective offset),
or `{"kind":"named","name":"Europe/London"}` with provider-resolved effective
offset. Absolute offsets are at most 86399 seconds. A named zone is 1..255 ASCII
bytes from letters, digits, `/`, `_`, `-`, `+`; the producer supplies the
resolved offset without relying on receiver timezone-database versions.

Duration spelling is optional `-`, `P`, optional unsigned months plus `M`,
optional unsigned days plus `D`, then optional `T` seconds plus `S`. Seconds may
have 1..9 fractional digits with no trailing zero. Components are u64; omit zero
components and use `PT0S` for zero, never negative zero. There are no year/week/
hour/minute components in canonical bytes; convert those to months/days/seconds.

Operands have exactly one of these shapes:

```json
{"binding":0,"kind":"binding"}
{"kind":"literal","value":{"kind":"long","value":"1"}}
{"column":0,"kind":"input"}
```

Expressions use adjacent `kind` / `value` tags:

| Kind | `value` |
| --- | --- |
| `operand` | One operand |
| `arith` | `{"op":"sub","lhs":expression,"rhs":expression}` |
| `call` | `{"func":"abs","args":[expression,...]}` |

Arithmetic operators are `add`, `sub`, `mul`, `div`, `mod`, `pow`. Both arguments
must be numeric. Add/sub/mul promote double over decimal over long. Div/pow
always return double. Mod returns long for two longs and double otherwise.

| Builtin | Arguments | Result |
| --- | --- | --- |
| abs | One numeric | Same domain |
| ceil, floor, round | One decimal or double | Long |
| min, max | Exactly two numerics of the same domain | Same domain |
| length | One string | Long |

Binding operands must be present scalar bindings with schema-inferred attribute
or function-return domains. Input operands must reference required columns.
Write assignments require the exact target attribute domain: arithmetic
promotion does not implicitly cast its result back to that domain.

Comparison operands must have the same scalar domain, except that long,
decimal, and double values may compare across numeric domains. The builder
refuses incompatible literal, input, and known field domains with
`query_plan_value_type_mismatch`. A naive datetime and a datetime-tz are
different domains; no implicit timezone conversion is applied.

## Match patterns

A match is `{"kind":"match","patterns":[...]}`. Patterns form a conjunction.
In the table, B is a binding ID, T a type, R a role, O an operand, P a pattern.
Member names are literal wire names, and each listed member is required.

| `kind` | Additional members |
| --- | --- |
| isa | `binding:B`, `type_id:T`, `include_subtypes:boolean` |
| has | `owner:B`, `attribute:B`, `attribute_id:string` |
| links | `relation:B`, `relation_id:T`, `players:[{"player":B,"role":R},...]`; `include_subtypes:true` also matches a relation of a subtype of T and is omitted when false |
| value | `left:O`, `comparator:string`, `right:O` |
| or | `branches:[[P,...],...]` |
| not, try | `patterns:[P,...]` |
| reachable | `source:B`, `target:B`, `relation:T`, `role_from:R`, `role_to:R`, `min_depth:integer`, `max_depth:integer` |
| function_call | `assigned:B`, `function:string`, `arguments:[O,...]` |
| let | `binding:B`, `expr:expression` |
| iid | `binding:B`, `iid:string` at the root, or `iid:O` in any match scope |

Comparators are `contains`, `starts_with`, `ends_with`, `like`,
`equal`, `not_equal`, `less`, `less_or_equal`, `greater`,
`greater_or_equal`. Boolean branches are nonempty. The builder preserves
the order of the arms of `or`, including when it sorts the conditions
within an arm. On TypeDB 3.16.0-rc1 that order can change how many
rows match a multivalued field. Reachability bounds satisfy
`0 <= min_depth <= max_depth <= 64` (the receiver's predicate-depth limit),
with root-only reachability and expanded-hop node-budget checks. Functions use checked declarations and
argument and return types. A `let` or scalar `function_call` can appear at the
match root or directly in a native `try` body. It assigns a fresh binding
using inputs available outside the body or bound earlier in it. A row where
the body has no answer keeps an absent result. Either assignment inside
`try` adds `query.pattern.optional-assignment` to the capabilities for the
`try` and the assignment itself.

A native `or` arm or `not` block may also bind a local expression
with `let`. It reads outer bindings or inputs bound earlier in that
branch. Only later patterns in the same branch and its children can
read the result. This adds `query.pattern.branch-let` alongside
`query.let` and the expression's own capabilities.

A root string iid pattern names a canonical thing IID (`0x` followed by 1..256
hexadecimal digits) and constrains a mandatory binding that positive patterns
of the same match type only as entities or relations; it adds
`query.pattern.iid`.

Let assigns a fresh declared scalar binding in source order. It cannot overwrite
an earlier let, concept, attribute or function result, including one produced
in only one disjunction arm. Forward/cyclic expression references fail. Positive
matches establish mandatory bindings; disjunction exports the intersection of
mandatory bindings. Try-only bindings are optional; negated bindings do not
escape. Every write target must be mandatory and alive.

A native `try` body may contain disjunctions of the existing positive patterns.
Only bindings established in every arm become optional output bindings.
Negation, nested `try`, reachability, assignments and function calls remain refused inside
these arms.

Local functions have `name`, `bindings`, `parameters`, `body`, `returns`.
Parameters are ordered label strings. Bindings use an independent dense scope.
Returns is `{"input":0,"reducer":"count","value_type":"long"}`. Local returns
admit only count (long) and sum (numeric), total on empty streams. Bodies are
flat isa/has/links/value patterns; parameters declare leading bindings by schema
type label. Undeclared or recursive calls are invalid. Pipeline reducers also
admit `max`, `min`, `mean`, `median`, `std` under the read contract's domain and
empty-stream checks.

A nested IID predicate uses a string literal or input operand and requires
`query.pattern.nested-iid`. The thing must have a positive entity/relation type
in its lexical scope. Every present IID input is checked for canonical format
before I/O. Literal root IID patterns keep their existing string representation
and bytes; given operands lower to `iid($thing) == $input`, including inside
`try`, `or` and `not`.

## Stages and output

The stages lower in order to one TypeQL pipeline and take any order TypeQL
takes. The first stage is match, insert or put (`query_plan_match_not_first`:
a TypeQL data pipeline starts with one of them). After it, matches, writes
and read stages follow in any order and number: a write after a `reduce`, a
match after a `select`, `sort`, `limit`, `reduce`, write or another match,
`limit` before `sort`, two sorts. A read stage before a write shapes the rows
the write runs over. A later match sees the bindings the stages before it
leave and may bind new ones. Write stage payloads are nonempty.

A stage sees only the bindings the stages before it leave: `select` and
`reduce` drop the others. Reading a dropped binding later fails with
`query_plan_stage_unknown_binding`, or in a match after a reduce with
`query_plan_reduce_dropped_binding` (TypeDB's `REP18` / `REP40` / `REP44`); a
later match or reduce may bind a dropped name again. A `select` keeps the plan
inputs the stages after it read: the lowering names them as given variables
in it (`select $item, $price;`), as TypeDB keeps a given variable a `select`
names, an optional one too. A reduce drops every plan input: one read after a
reduce fails with `query_plan_input_after_reduce` (`REP40` / `REP44`); group
by a binding and read that binding instead. A reduce may not assign a binding that
is still visible, an earlier reduce's output or group key included (`REP48`),
and a later match may not declare a visible value binding (a reduce output, a
`let`, or a call that returns a value) as a thing or an attribute, not even
inside a negation (`REP35`); both fail with `query_plan_reduce_assigned_bound`.
A later match may not assign a visible binding by a call either
(`query_plan_let_binding_not_fresh`).

A name keeps its category for the whole plan: an entity or relation, an
attribute, or a value. Every declaration of it, visible or dropped, in any
branch, must give the category its first one gave, or it fails with
`query_plan_reduce_assigned_bound`. A declaration that states types takes the
category from their schema kind; one that states none takes it from its
position: a role player, the relation of `links`, a `has` owner or an endpoint
of `reachable` is an entity or relation, the value of a `has` an attribute, a
`let` or a reduce output a value. A function call takes its category and type
from the function's return: a schema function that returns an entity,
relation or attribute type states that type; a local function, or one that
returns a value type, gives a value. TypeDB refuses a visible name declared
as another category (`REP1`, `INF11`); it accepts a dropped one, or two
categories in the branches of an `or`, but the lowering reads one category
per binding (an
entity or relation as `iid($x)`, an attribute or a value as `$x`). Within
its category, a dropped name bound again may state other entity or relation
types, and the plan records the union; an attribute states the attribute
types it had, since its value type decodes the answer; a declaration without
types keeps the types the name had; a value is free in its value type.

A name bound only inside a negation (visible
neither before the match nor outside the `not`) is not a declaration:
nothing is recorded or checked for it, and a binding outside the negation
takes no type from it. The format does not model TypeDB's scope rules for
such a name: reading it outside its negation, or using one name in two
negations of a match, builds and is refused by TypeDB when the statement
runs (`REP44`).

These refusals hold in every order, each for TypeDB's reason:

| Code | Reason |
| --- | --- |
| `query_plan_empty_stage_set` | an empty `select` is a TypeQL syntax error |
| `query_plan_require_optional_reserved` | `require` of a `try` binding gets no answer from TypeDB 3.16 |
| `query_plan_write_unbound_target`, `query_plan_write_optional_operand` | a write reads an optional binding outside an optional item (below): TypeDB `REP252` |
| `query_plan_write_binding_not_fresh` | insert or put names a bound binding (`WCP1`) |
| `query_plan_fetch_not_last` | `fetch` ends a TypeQL pipeline; a deletion snapshot (below) is the one exception |

An `offset` or `limit` keeps the rows TypeDB chooses, as TypeDB runs it:
the format adds no sort term and refuses no unsorted window. A window
whose cut rows are not fixed is reported as `lint_window_order`
([Lints](#lints); see [Statements as steps](#statements-as-steps) for the
tie-break step).
`select([Value(top_score())])` is
`match let $top_score = top_score(); limit 100001; select $top_score;`,
and its column is optional. With nothing to return, TypeDB answers a
`max`-style function (`return max($s);`) as one row with the cell
absent, so its count is 1, and a `first`-style one (`return first $s;`)
as no row, so its count is 0 and its exists false. For that reason,
any top-level function result in an answer is an optional column.

A match after the first stage requires `query.pipeline.rematch`. A `select`,
`require`, `distinct`, `sort`, `offset` or `limit` directly before a write
requires `query.pipeline.write-projection`.

| `kind` | Additional members |
| --- | --- |
| insert, put | `things:[Thing,...]` |
| update | `sets:[Set,...]` |
| delete | `items:[Delete,...]` |
| attach | `items:[Attach,...]` |
| fetch | `thing:B`, `roles:[R,...]` |
| collect | `bindings:[B,...]` |

`collect` ends a write that returns rows. The preceding match consists
of one `try` per listed binding, in order. Each introduces the thing it
returns. A list can refer to incoming bindings. Its local variables
stay inside that match. Each list occupies one column of each result
row. A cell such as `{"kind":"collection","members":[]}` is present even
on a row with no members. Each member carries its `iid` and `type_id`.
The result preserves the outer rows, including repetitions.

Step and plan builders record a plain put with `include_subtypes:true`,
requiring `query.write.put-subtypes`. It matches the declared type and
its subtypes while inserting the declared type on a miss. An exact put
matches `isa!`. On the wire the default remains false, omitted from
canonical bytes, so recorded exact plans keep their meaning.

A Thing has `binding`, `type_id`, `fields`, `players`. Fields are ordered pairs
`[[ownership,operand],...]`; players are ordered pairs `[[role,binding],...]`.
Absent fields/players use empty arrays. Insert/put bind fresh variables of
concrete declared entity/relation types; attribute types are refused. A player
may be created in the same stage. A relation may be inserted or put with no
player, as TypeDB runs `insert $r isa purchase;`: the statement answers its
rows, and TypeDB drops a relation left without players at commit. Ownership,
relates and plays facts must be declared, including inherited declarations.

A Set is `{"kind":"field","owner":B,"field":ownership,"operand":O}` (with an
optional `optional:true`, see optional items below) or
`{"kind":"link","relation":B,"role":R,"player":B}`. A key ownership is
updated like any other field, as TypeDB updates it; TypeDB refuses a key
value two things share (`CNT9`). Field updates require an ownership whose
maximum cardinality is one (`query_plan_update_cardinality`). Descendants are enumerated from the declared subtype facts. A Delete is `{"kind":"thing","binding":B}`,
`{"kind":"has","owner":B,"field":ownership}`,
`{"kind":"has_value","owner":B,"field":ownership,"value":B}` (one bound
value), `{"kind":"links","relation":B,"role":R,"player":B}`, or
`{"kind":"players","relation":B,"role":R}`; `thing`, `has`, `has_value`
and `links` may carry `optional:true` (optional items below). A players deletion removes every
player of one declared role, as an ownership deletion removes every value;
every possible type of the relation binding must descend from the role's
declaring relation. Followed by an attach, it replaces a multi-player role.
Thing deletion ends its binding lifetime after that stage (all thing
deletions of a stage end together at its boundary, not in item order);
scalar let/function results are not thing deletion targets; later
stages/output cannot refer to it.
Ownership/link/players deletion leaves the owner/relation alive. Required
ownerships, keys included (a key is owned exactly once), must be replaced in
the same plan (`query_plan_required_field_delete`). All
inferred possible owner/player types must satisfy the requested fact;
inference is conservative.

An Attach is `{"kind":"has","owner":B,"field":ownership,"operand":O}` or
`{"kind":"links","relation":B,"role":R,"player":B}`. It adds a value or a
player to a bound thing and keeps the existing ones, which `update` (a
replacement, valid only up to one value) cannot do for multi-valued
ownerships and roles. Key ownerships may be attached under
`query.write.attach-key`; the provider enforces key uniqueness and cardinality.
A delete of a key followed by an attach replaces it, as in TypeDB; a write
that leaves two things with one key is refused by TypeDB. Targets, scalar domains and roles
are checked against the declared ownership and plays facts. An attach adds
`query.write.attach`.

An update `field` set, an attach `has` or `links` item and a delete `thing`,
`has`, `has_value` or `links` item may carry `optional:true`. An optional item lowers
inside a TypeQL write block and runs only in the rows where the optional
bindings it reads are present; in the other rows it writes nothing and the
row goes on. Only an optional item may read an optional
binding or input column, as owner, relation, player, value or operand;
elsewhere a target fails with `query_plan_write_unbound_target` and an operand
with `query_plan_write_optional_operand`. An optional item that reads no
optional binding is valid and runs in every row, as in TypeDB. False is the
default and is omitted from canonical bytes. An optional attach requires
`query.write.optional-attach`; an optional update or delete needs only its
stage's capability. Insert has no optional field: insert the thing, then
attach the field in an optional item. Optional `given` columns retain their
`?` in the provider header.

On TypeDB 3.16, `if { isset $a; isset $b; } then { ... }` guards each
write item that reads optional inputs. The guard names every optional
binding or input column the item reads, including a reduction result or a
value matched in a `try` before deletion. A plain statement runs in every
row when the item reads no optional inputs. Offline `lower`, `explain`,
direct execution and proxy execution use the same form.

Each match block that reads optional bindings starts with `isset $a, $b;`.
A presence check is `isset $in;` and a fetch reads an optional value as
`$a?`. For a binding from an earlier stage, the fetch entry uses
`( match isset $x; let $v = iid($x); return first $v; )`, which answers
null where `$x` is absent.

For example, B-bay restocks each listing to its item's price where the item
has one (the price is bound in a `try`, so the reduce's `min` may be absent;
binding 0 is the listing, 6 the `min`):

```json
{"kind":"update","sets":[{"field":{"attribute":"stock","owner":{"kind":"relation","label":"listing"}},"kind":"field","operand":{"binding":6,"kind":"binding"},"optional":true,"owner":0}]}
```

```text
given $stock: integer, $name: string; match $store isa! store; $item isa! item;
$listing has stock $listing_stock; $store has name $store_name;
$listing isa! listing, links (product: $item, seller: $store);
$listing_stock == $stock; $store_name == $name;
try { $item has price $item_price; };
reduce $min_item_price = min($item_price) groupby $listing;
update if { isset $min_item_price; } then { $listing has stock == $min_item_price; };
reduce $PlanCount = count;
```

Coke's listing gets its price; the gift card's listing has no price and keeps
its stock. Without `optional` the plan fails with
`query_plan_write_optional_operand`.

A fetch is `{"kind":"fetch","thing":B,"roles":[R,...]}`. It is normally
the last stage. The binding must be present and typed as an entity or
relation. The operation is `rows` or `write` returning `rows`, with
`{"kind":"rows","columns":[]}` as its output. Fetch requires
`query.fetch.thing`. A nonempty role list also requires `query.fetch.role-lists`.

Each incoming row produces one document with `_iid`, `_type` (the exact
type label) and `attributes` (all owned attributes). For each listed role
at position `N`, `_role_N_players` contains a list of complete player
documents with `_iid`, `_type` and `attributes`. Each role ID must occur
once and be declared on at least one possible type or its ancestor. If
a role has no player or does not apply to the concrete type, the list is
empty. Fetch preserves the order and multiplicity of the incoming rows,
even if several rows select the same relation.

To require a player, include a `links` pattern in the calling match.
Each matching player can contribute a row. The fetch on each row
includes all players of that role. Use `select` and `distinct` explicitly
to collapse equal selections.

A fetch may include `scalars:[{"key":"ordinal","binding":B},...]` under
`query.fetch.scalar-fields`. A binding may be a present typed scalar or a
bound entity or relation. A thing binding emits `iid($binding)`; an absent
optional thing omits the field or returns an explicit absence. Its present
value must be a canonical IID. This preserves source identity evidence when a
write changes a referenced thing's keys. Unbound and optional non-thing
bindings are refused. Keys are unique, cannot start with `_`, and cannot be
`attributes`. Empty `scalars` is omitted. Missing required or incorrectly
typed scalar evidence is refused.

The verifier rejects missing or extra lists, duplicate player IIDs in a
list and players outside the declared domain. Nested documents count
toward the item and byte budgets. Excess evidence fails the request.
Direct and staged execution use the same decoder and schema-derived
verifier. Model hydration rejects populated ordered roles because this
document shape carries no player ordinals.

An opt-in deletion snapshot permits a fetch immediately before the last
write, a `delete`, with `write` returning `rows` and empty output columns
(`query_plan_fetch_delete_operation` otherwise). It requires
`query.write.delete-snapshot` in addition to the ordinary fetch/delete
capabilities. Its answer is validated against the environment before deletion;
the deleted binding remains unavailable afterward. The delete must remove
exactly the fetched thing (`query_plan_fetch_delete_target` otherwise).
Only `sort`, `offset` and `limit` may follow this delete.
The capture and the delete are two statements over one prefix, so each
offset or limit before the fetch is ordered by IID after the caller's sort
terms (a sort of its own where it has none): the two cut the same rows.
That order fixes which rows they agree on, not which tied rows the caller
meant, so such a window still reports `lint_window_order` unless the
caller's sort orders it totally.
A sort before the delete already orders the snapshots.
These stages shape the snapshots returned. The delete still removes every
thing matched by its prefix.
Write prefixes are refused with `query_plan_fetch_delete_prefix` because
executing the prefix for both capture and deletion would repeat mutations.
Existing plain delete plans, answers and fingerprints are unchanged.

`query.write.attach`, `query.fetch.thing` and `query.write.delete-snapshot` are advertised by
`GET /v3/capabilities` and admitted on the staged route. Fetch answers use
schema-validated document evidence. The fixtures `attach.json`,
`replace_players.json` (players deletion then attach), `fetch_entity.json`
and `fetch_relation.json` in `tests/contracts/plan` show their canonical
bytes.

The read stages are:

| `kind` | Additional members |
| --- | --- |
| select, require | `bindings:[B,...]` |
| distinct | None |
| reduce | `assignments:[{"assigned":B,"input":B,"reducer":"count"},...]`, `groups:[B,...]` |
| sort | `terms:[{"binding":B,"direction":"ascending"},...]` |
| offset, limit | `rows:unsigned_integer` |

Sort directions are `ascending`/`descending`; an absent value sorts first
ascending. Select restricts scope; require names bindings that must be
present, mandatory ones only (above). Reduce exposes its groups and fresh
outputs. A group may be an optional binding: rows without it form one group
with an absent key. A reduce without groups answers one row even over no
rows. Bare `count` counts rows, and reducers with an input skip its absent
values. Duplicate selected/output bindings and sort terms fail.

Reduce outputs take TypeDB's types, at a later write, match or output, and
each reducer takes the input value types TypeDB takes:

| Reducer | Takes | May be absent | Type |
| --- | --- | --- | --- |
| `count` | any input | never (zero over no rows) | integer |
| `sum` | integer, double, decimal | never (zero over no rows) | its input's |
| `min`, `max` | integer, double, decimal, string, date, datetime, datetime-tz | in every reduce, grouped or not | its input's |
| `mean`, `median` | integer, double, decimal | in every reduce | double; decimal for a decimal input |
| `std` | integer, double, decimal | in every reduce | double |

Only `count` takes a boolean, a duration or a vector. A reducer given an
unsupported input fails with `query_plan_reduce_input_type` (TypeDB's `QUA15`).

A sort may name an output that may be absent. A write may read one only in
an optional item. A sort term on a duration binding fails
(`query_plan_sort_unordered_value`), and a `value` pattern that orders a
duration operand with `less`, `less_or_equal`, `greater` or
`greater_or_equal` fails with `query_plan_duration_range` before execution on every profile.
Compare a derived numeric value or use duration equality.

A vector (TypeDB 3.16) has no order. A sort term on one fails with
`query_plan_sort_unordered_value` (TypeDB `QUA20`). A `let` rejects vector
constants and vector bindings with `query_plan_expression_type` (TypeDB
`CEX21` and `INF6`). The core sends range comparisons (`less`, `less_or_equal`,
`greater`, `greater_or_equal`) with a vector operand as written. TypeDB 3.16
returns no rows and no error. You can still compare vectors for equality
and group by a vector.

Rows output is `{"kind":"rows","columns":[B,...]}`. Documents output is
`{"kind":"documents","fields":[{"key":"item","source":{"kind":"binding","binding":0}}]}`.
A source may instead be
`{"kind":"attribute_list","owner":0,"attribute":"tag"}`. Document keys
are unique validated output names.

Operations are `{"kind":"rows"}`, `{"kind":"count"}`, `{"kind":"exists"}`,
`{"kind":"write","returns":"matched"}`, or
`{"kind":"write","returns":"rows"}`. Write requires a write stage; read
operations reject write stages. Rows/write-rows require a projection;
write-matched requires `{"kind":"rows","columns":[]}`. Count/exists allow
empty rows output. The raw `write/matched` operation appends
`reduce $PlanCount = count;` to count the rows reaching the end of its
pipeline. Write-rows projects the same pipeline after the writes.

## Given rows

Optional `given_rows` is a nonempty array of positional rows. Each row contains
exactly one canonical scalar or null per input column. Domains must match;
null is permitted only for optional columns. Supplied rows require nonempty
input declarations. The ceiling is 4,096 rows and 4 MiB canonical row-array
bytes. Bound rows participate in the plan fingerprint.

Omission preserves a reusable template. A template with inputs must be bound
before execution. User values become typed given parameters, with one provider
exception: TypeDB requires a literal regex for `like`. The string-only
`starts_with`, `ends_with` and `like` comparisons reuse the shared compiler's
escaped literal rendering; starts/ends escape regex metacharacters and add
anchors. `contains` accepts a given variable. A regex right operand must be a
literal or a required string input, never an attribute binding. Invalid domains
fail with `query_plan_compare_string_type`.

Given regexes are guarded by their input value when several input rows differ.
The entire rendered statement remains bounded by
`query_plan_lowered_typeql_byte_limit`. Given-sourced literal terms are marked
value-bearing and shown as placeholders naming their input column in explain
and traces. Embedded plan constants remain visible. Fingerprints hash canonical
plan bytes (including bound given rows), never rendered TypeQL. All four string
comparators require `query.pattern.string-operators`.

## Batch splitting

A batch is one plan over all of its rows as `given` and fires once. It is
split only when its rows would pass a limit, into same-shape plans that run
in the same transaction, so the batch stays all-or-nothing. Every language
binding and the proxy call the one pure function
`type_bridge_contract::split::split`, so they split identically.

The input is the encoded plan size and an ordered list of units. A unit is
the `given` rows one input row produces, with their encoded bytes; it is
never divided. `SplitLimits::CANONICAL` is 4,096 rows and the 32 MiB
envelope; `SplitLimits::new` lets a caller tighten them. Each chunk holds at most
`max_rows` rows and at most `max_bytes` minus the plan bytes of row bytes.

Chunks are contiguous, order-preserving ranges of unit indexes, filled
greedily: a batch within the limits is exactly one range, the result depends
only on its inputs, and an empty batch yields no ranges. For example, 10,000
one-row units give `0..4096`, `4096..8192`, `8192..10000`. The split is
refused with `PlanTooLarge` when the plan leaves no byte budget for rows, and
with `UnitTooLarge` (naming the first such unit) when one unit alone exceeds
the row or byte budget.

## Canonicalization and fingerprint

Canonical JSON is compact UTF-8, without BOM, whitespace or terminal newline.
Object keys are lexicographically sorted by Unicode scalar value. Array order
is retained. Escape quote, backslash and controls using JSON's short control
escapes where available, otherwise lowercase `\u00xx`. Do not escape `/` or
printable Unicode, or normalize Unicode. IDs/counts/bounds are minimal unsigned
JSON integers; scalar longs are strings and doubles are bits. Required members
are not omitted just because their value is empty or false.

Decode, validate, re-encode and require exact byte equality. Whitespace,
noncanonical key order, alternate scalar spelling and incorrect capability
lists therefore fail.

| Ceiling | Value |
| --- | --- |
| Complete canonical artifact | 16 MiB |
| JSON depth (root = 1) | 64 |
| Members in one collection | 65,536 |
| One string/key | 1 MiB |
| Bindings / native output columns | 256 / 256 |
| Predicate/expression nodes / depth | 4,096 / 64 |
| Boolean children / order terms | 256 / 64 |
| Cross-join pairs | 1,024 |
| Given rows / canonical row bytes | 4,096 / 4 MiB |

staged defaults output columns to the binding ceiling and refuses a column ceiling
above the configured binding ceiling. The staged advertisement carries this default;
a receiver advertising fewer columns still enforces its named `selected_slots`
limit. Released `MatchRequest`/`FetchShape` user slots and frozen V1/V2 outputs
retain their limit of 16. Hidden matched things add identity/type columns only;
complete attributes arrive through the separately bounded hydration plans.

JSON depth may reject a tree before its semantic depth ceiling. Callers can raise `QueryLimits.canonical_string_bytes` through the existing
query-limit options (Rust: `codec.max_string_bytes`). The default is 1 MiB,
and an SDK refuses a longer string value when the value is built, whatever
the connection's limit;
the complete artifact ceiling still applies (16 MiB by default). staged plans or
invocation rows containing a larger string require `query.input.wide-strings`.
The receiver applies its own configured ceiling, and refusals name
`canonical_string_bytes`. Frozen V1/V2 scalar decoders retain their default
ceiling. Receivers can choose tighter supported limits; limits are local
policy and not hashed.
Diagnostics contain stable bounded metadata without user values or fragments.

The plan fingerprint uses domain `typebridge.query.plan`, canonicalization
`typebridge.query-plan-c14n/v3`, SHA-256 and no outer semantic profile. Define
`frame(x)` as an unsigned 64-bit big-endian byte length followed by x. Hash:

```text
UTF8("typebridge.fingerprint/v1") || 0x00
|| frame(UTF8("typebridge.query.plan"))
|| frame(UTF8("typebridge.query-plan-c14n/v3"))
|| 0x00
|| frame(canonical_plan_bytes)
```

Render the digest as 64 lowercase hex digits. The managed fingerprint already
carries its profile inside the hashed bytes. Operation and bound row changes
produce a different plan digest.

## Capabilities

Recompute the sorted union from syntax. staged includes `query.plan.v3`; released
read syntax also derives `query.plan`. New stages add `query.write.insert`,
`query.write.put`, `query.write.update`, `query.write.delete`,
`query.write.attach`, `query.fetch.thing` and `query.fetch.collections`. A deletion snapshot also requires
`query.write.delete-snapshot`. Let adds `query.let`; an iid
pattern adds `query.pattern.iid`. A `let` or scalar call inside `try` also adds
`query.pattern.optional-assignment`. An assignment inside a negation
or an `or` arm adds `query.pattern.branch-let`. Expression operators and builtins add
`query.expr.` plus their exact wire name, including `query.expr.length`.

The retained read vocabulary is `query.pattern.isa`, `query.pattern.isa-subtypes`,
`query.pattern.has`, `query.pattern.links`, `query.pattern.value`,
`query.pattern.negation`, `query.pattern.disjunction`, `query.pattern.try`,
`query.pattern.function-call`, `query.pattern.reachable`, `query.function.local`,
`query.input.columns`, `query.stage.select`, `query.stage.require`,
`query.stage.distinct`, `query.stage.reduce`, `query.stage.sort`,
`query.stage.offset`, `query.stage.limit`, `query.output.rows`, and
`query.output.documents`. Each construct contributes its corresponding feature.
Inputs or any literal/input operand add `query.input.given-rows`.
Providers must advertise every required feature.

Derivation and advertisement are separate. `query_plan_capability_vocabulary()`
owns the complete advertised read vocabulary, including `query.pattern.iid`,
`query.plan.v3`, the insert/update/delete/put write capabilities, `query.let`
and every `query.expr.*` name. The staged advertisement at
`GET /v3/capabilities` is the executor's base capabilities, that
vocabulary, `query.remote.envelope-v3`, `query.remote.write`,
`query.stage.result_ref`, `query.stage.hydration-v1` and `query.remote.answer-dimensions`.
`query.write.attach` and `query.fetch.thing` are included in that vocabulary.

## Plan builder

`query_plan::PlanBuilder` is the one rule set every SDK builder calls, so
the same program gives the same canonical bytes in every language:

- Binding IDs are dense and follow creation order; input column IDs follow
  `input` call order.
- `exact`, `subtypes`, `field`, `links`, `compare` and `let_` add to the
  plan's single leading `match`, in call order. A plan with no such call has
  no match stage. After `rematch()` they add to a match stage after the
  stages so far instead, in call order.
- `not`, `optional` (TypeQL `try`) and `or`/`or_branch` open a nested
  conjunction that later patterns join until `end`; `isa`, `links_as`,
  `reachable` and `function_call` add the remaining patterns. Inside
  `optional`, `let_` assigns its result in that body. Inside an `or`
  arm or a negation the assignment stays in that block. A `field_value`
  first read inside a nested conjunction is reused only there.
- `links` reads the relation as its binding was matched: through a
  `subtypes` binding it also matches a relation of a subtype
  (`include_subtypes`). `links_as` reads exactly the type it names.
- Write and read-stage calls (`select`, `require`, `distinct`, `reduce`,
  `sort`, `offset`, `limit`) append to one stage list in call order.
  Consecutive write calls of the same kind share one stage:
  `update`/`update_player` one update, `insert` one insert, `put` one put,
  and `delete`/`delete_field`/`delete_player` one delete. `thing_field` and
  `thing_player` extend an inserted or put thing.
- `row` appends a given row; with no rows the plan is a template.

A plan without a bulk table has one canonical form. A typed read
and a recorded read of the same query give the same bytes. Reordering
the terms of a conjunction preserves those bytes. Reordering the arms
of `or` can change them. Write stages keep their recorded order.

- A count or exists answers over the rows that reach it: the canonical form
  adds no `select` and no `distinct`. A count over a join counts every row
  of the join; to count each thing once, write `select` and `distinct`
  before it. A count keeps the `count` operation; its lowered TypeQL ends in
  `reduce $PlanCount = count;`, so the server counts.
- Within a conjunction, the sort key uses labels, comparators, values and
  the IDs of bindings created by `exact`/`subtypes`; `let`s and function calls
  follow the definitions they read. Created bindings and explicit input
  columns keep their IDs; every other binding takes the remaining IDs in
  first-occurrence order.
- Literals of value comparisons and function calls become required input
  columns, named after the compared attribute (`$sku`) or `{function}_arg`,
  after any explicit columns; `bind_value` cells are treated as literals.
  In a write plan every other literal is a parameter too: `let` expressions
  (a literal beside a binding is named after that binding's attribute) and
  inserted, put, updated and attached values. A read's `let` literals stay
  literals. A template (explicit columns, no
  rows) keeps its literals. Known limit: with an input table of several
  rows, each such literal is repeated in every row, so a large table reaches
  `query_invocation_input_byte_limit` sooner than when the literal appeared
  once.
- Names are assigned last, from labels, created bindings first.
- An `offset` or `limit` keeps the order its sort gives, or TypeDB's
  order without one: the canonical form adds no sort term. The tie-break
  step ([Statements as steps](#statements-as-steps)) and a deletion
  snapshot's windows are the IID terms it writes.

A plan runs bindings created in its leading match that no positive
pattern connects as TypeDB runs them, answering every combination of their
matches. `cross(left, right)` says the product is meant and is not part of
the plan bytes.

`optional` is the public form of TypeQL `try`: bindings created inside it
are optional columns, `null` in a row where the block does not match. They
can be selected and returned.

Derived variable names come from labels. `exact`, `subtypes`, `insert` and
`put` use the type label's stem: ASCII letters are lowercased, digits and `_`
are kept, every other character becomes `_`, and a stem not starting with a
lowercase letter gains a `v` prefix (`purchase-id` gives `purchase_id`).
`field` uses `{owner variable}_{attribute stem}` (`item_stock`). A stem is cut
to 120 bytes; if it is taken, `_2`, `_3`, ... is appended, using the first
unused suffix (a second `item` is `item_2`). Explicit names (`input`, `let_`)
are used as given and must be fresh; bindings and inputs share one
namespace.

<a id="implicit-input-names"></a>

The [generated authoring guide](../guide/typed-queries.md#generated-plan-authoring)
uses this naming rule for caller values.

`bind_value(Site::new(binding, field), value)` binds a caller value in
place. The canonical form reads it as a literal, so, like every literal of
a comparison, a function call or a write, it becomes a required parameter
named after the attribute it compares or writes (`$stock`, `$order_id`),
with the collision suffixes above. Explicit `input`/`row` columns keep the
caller's names and ids, so the two spellings are separate forms and give
different bytes; explicit columns are for templates, staged result
references and bulk tables. Caller values stay in given rows, outside
TypeQL text.

`bind_rows(columns, rows)` binds a bulk table: each column is a `(Site,
ValueTypeTag)` pair, and each row supplies one canonical value per column.
Ragged rows fail with `plan_builder_row_arity`; value types are checked by
plan validation. An empty table is refused as `query_invocation_missing_inputs`,
rather than becoming an unbound template. A builder accepts one bulk table. Explicit `input`/`row`,
scalar `bind_value`, and bulk `bind_rows` are separate input forms: mixing
them, or calling `bind_rows` twice, fails with `plan_builder_mixed_inputs`.
An input site must refer to an existing binding (`plan_builder_unknown_site`).

`build` chooses the operation. A plan with write stages answers
`{"kind":"write","returns":"matched"}` (including when `count` is requested),
or `"rows"` when `returning` named columns or `fetch` requests
documents; a read answers `rows`, or `count`/`exists` with empty output
columns. Every method is infallible: the first invalid call is kept and
returned by `build`, which then runs full plan validation. Builder codes are
`query_plan_builder_duplicate_name`, `query_plan_binding_limit` (the
configured binding ceiling), `query_plan_builder_scope` (an unbalanced
`end` or `or_branch`, or a nested conjunction left open),
`query_plan_builder_untyped_relation` (`links` needs a relation bound by
`exact`/`subtypes`), `query_plan_builder_not_created` (fields and players on
a thing that was not inserted or put) and `query_plan_builder_write_operation`
(a write plan that asked for exists). `fetch(thing, roles)` returns the thing's IID, exact type, all attributes,
and listed role players as documents, with empty output columns. Pass a `Vec<RoleId>`
in document order. Use `links` to require a player.
A fetch before `delete(thing)` returns a deletion snapshot. Fetch is allowed
once (`query_plan_builder_fetch_once`) and cannot be combined with
`returning`, `count` or `exists` in either order
(`query_plan_builder_terminal_conflict`).

The builder has no attach, players-deletion or iid call; such plans are constructed as a
`PlanSpec` and validated by `QueryPlan::new`.

## Rows

A statement built from steps lowers to one TypeQL pipeline and answers
TypeDB's rows, stage for stage. The lowering adds no `distinct` that the
steps do not write, and no `select` before a later stage; the answer ends
in a `select` of its columns, which keeps every row. The one exception is
a collected column, whose rows and members are read once each (`select
...; distinct;`). Its only added `limit`
is a read's answer bound (`limit 100001`, see
[Result shapes](#result-shapes)). Where a match gives a thing several
rows, each step after it sees every row. This section says what a
row is and what each step does with repeated rows, so a caller can choose:
accept the rows, write `select([x]).distinct()` to go on once per thing,
or narrow the match itself.

The steps are described in [Statements as steps](#statements-as-steps).
The examples use two casts. The shop has the items Pen (price 2), Mug (5)
and Coke (19), and the accounts of Alice, Danial, Jack and Mina, where
Danial and Mina have one order each, Jack has two and Alice none. The person family has the persons A (no
score), B (score 1) and C (score 2), and the company K. The examples spell
the core steps; each is shown beside the first TypeQL statement it lowers
to, where a literal travels as a `given` parameter (`$price` is the 10 of
"cheap"). The handles:

```rust
let cheap = Thing::exact(item);
let cheap = cheap.and(cheap.field(price).compare(Less, &literal(10)));
let dearer = Thing::exact(item);
let dearer_price = dearer.field(price);
let dearer = dearer.and(dearer_price.compare(Greater, &cheap.field(price)));
let account = Thing::exact(account_type);
let order = Thing::exact(order_type);
let order = order.and(order.links(buyer, &account));
let persons = Thing::subtypes(person);
```

`note` inserts a `restock-note` relating `dearer`, `put_note` puts one,
and `holding` inserts a `holding` relating `account`.

### What a row is

A row is one binding of every handle in scope: each thing a step has
matched, and each value a match binds. "Items dearer than some cheap
item" binds two things, so its rows are pairs, and Coke fills two of them:

| `cheap` | `dearer` |
|---|---|
| Pen | Mug |
| Pen | Coke |
| Mug | Coke |

<!-- rows-example: dearer-count -->
```rust
dearer.step().count()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
reduce $PlanCount = count;
```

Three rows over two items: the count is 3.

### When a match multiplies rows

A match gives a thing one row per binding of the other handles:

- A comparison with another thing: Coke is dearer than Pen and than Mug,
  two rows (above).
- A thing related to several others: Jack is the buyer of two orders, so
  the accounts with an order are four rows over three accounts
  (`holdings`, below).
- A field with several values: each value bound is a row. An `unset` of a
  person's two tags binds both old values, so it answers two rows for that
  person ([below](#what-a-write-does-with-repeated-rows)).

A holding inserted per row of the accounts with an order stores four
holdings, one for Danial, two for Jack and one for Mina:

<!-- rows-example: holdings -->
```rust
plan(&[order.step(), holding]).count()
```

```typeql
match $account isa! account; $order isa! order, links (buyer: $account);
insert $holding isa holding, links (held: $account);
reduce $PlanCount = count;
```

### Stages run in order

Steps run in the order written, as the stages of a TypeQL pipeline do. A
thing, a condition and a write value are matched where a step first
mentions them: a step after a write opens a later `match`, which runs on
every row so far and sees what the write stored. A `match` stage sees each
distinct row once, as TypeDB runs it: rows equal on every handle and value
in scope are one row to it. Rows stay distinct until a `select` or a
`delete` drops a handle ([below](#select-and-distinct)). A window (`sort`,
`offset`, `limit`) before a write shapes the rows the write sees; one
after the last write shapes the answer.

<!-- rows-example: set-then-nope -->
```rust
plan(&[persons.set(score = 7), person("NOPE").step()]).count()
```

```typeql
given $score: integer, $code: string;
match $person isa person; let $person_score = $score;
update $person has score == $person_score;
match $person_2 isa person; $person_2 has code $person_2_code;
  $person_2_code == $code;
reduce $PlanCount = count;
```

<!-- rows-example: nope-then-set -->
```rust
plan(&[person("NOPE").step(), persons.set(score = 7)]).count()
```

```typeql
given $score: integer, $code: string;
match $person isa person; $person_2 isa person;
  $person has code $person_code; $person_code == $code;
  let $person_2_score = $score;
update $person_2 has score == $person_2_score;
reduce $PlanCount = count;
```

| Statement (no person has code `NOPE`) | Count | Scores written |
|---|---|---|
| the set, then the lookup | 0 | A, B and C have score 7 |
| the lookup, then the set | 0 | none |

A `Value` handle is one TypeQL variable, as a person writing the
statement's TypeQL with one variable for it would bind it. The library
writes the `has` (or `let`) that binds it in the innermost block that holds
every read of the handle while it is live:

- read only inside one `not`, one `any` branch or one optional or
  collected column's `try`, it is bound there, and the variable stays
  inside;
- read there and anywhere else while it is live (a top-level condition in
  any order, another block, a later match, a sort key, an answer column, a
  group key, a reducer's input, a write's value), it is bound at the top
  level of the match that first reads it, and every read is that variable;
- it is live from its first read until a `select` that does not keep it,
  or a `reduce` that does not group by it; read after that, it is read
  afresh by the same rules. A `delete` does not
  end it: a value read before the delete keeps what it read, as TypeQL keeps
  a variable bound before `delete $item;`;
- a thing a `select` or `delete` dropped and a later match names again is
  matched afresh with its conditions: the handles its own conditions read
  are read afresh, on the new thing, a handle kept on purpose too, since
  those conditions are about the new thing; every other handle keeps its
  variable;
- reading a live handle names no thing: a `select` that keeps a value but
  drops its thing leaves the thing out of later matches;
- a later step that names a reduce's group thing again keeps its match and
  conditions, whatever ends the statement: only the thing's binding is the
  kept variable, and a bare later step on an optional group makes it
  required, as a later `match $other isa! item;` does;
- two handles of one field (`thing.field(attribute)` called twice) are two
  variables wherever they are read: conditions, columns, sort keys, group
  keys and write values. The Python and TypeScript SDKs resolve each
  field reference (`Item.tag`) to a new handle where it is used, so a
  field read twice there is two variables: on the shop (Pen red and blue,
  Mug red), `len(Item.tag) + len(Item.tag)` as a write value runs on 5
  rows (Pen's four pairs, Mug's one) where one variable runs on 3,
  `Item.tag, Item.tag` as group keys gives the four pairs, and as sort
  keys gives 5 rows. Naming a Python expression once also leaves
  each field read independent. With `n = person.tag.length() + 1`,
  `(n > 2) & (n < 3)` can match someone with tags `"a"` and `"bb"`.
  The Rust builder's handle is a value. Using it twice names one
  variable, so a single integer would have to satisfy both comparisons.

The positions of the conditions in a conjunction do not decide the
scope of a handle. The order of alternatives in `any` is preserved.
TypeDB can reject a statement that uses one variable in two places.
The library maps that error like other server errors. It
finds these places by recording the statement again, at most four more
times; a statement whose bindings still move after that is refused with
`query_plan_step_handles_unsettled`, an internal error, rather than sent
with a handle split in two. Every shape measured settles in two. An optional field
(`Thing::optional_field`) is the caller's own `try`: it is bound in a `try`
of its own where the rules above place it, and a sort key, an answer cell
or a reducer reads that optional variable; a comparison over it is one
TypeDB refuses (`REP44`). A field of an optional column's thing is bound
inside that thing's `try`, since the thing can be bound nowhere else, and a
later sort key reads it there as optional.

On the shop cast, with the tags Pen red and blue, Mug red, Coke none, `t`
one handle of an item's tag, `u` another, the dear items those over 3 and
`alike` a second item whose tag equals `t`; given values are written in
place:

| Shape | Steps | TypeQL | TypeDB answers |
|---|---|---|---|
| read inside one `not` only | `item.and(not(t == "blue")).step().count()` | `match $item isa! item; not { $item has tag $t; $t == "blue"; }; reduce $n = count;` | 2 (Mug, Coke) |
| two comparisons | `item.and(t == "red").and(t == "blue")` | `$item has tag $t; $t == "red"; $t == "blue";` | no item |
| a comparison, then `not` | `item.and(t == "red").and(not(t == "blue"))` | `$item has tag $t; $t == "red"; not { $t == "blue"; };` | Pen, Mug |
| `not` first, then a comparison | `item.and(not(t == "red")).and(t == "blue")` | `$item has tag $t; $t == "blue"; not { $t == "red"; };` | Pen (its blue tag) |
| `any` first, then a comparison | `item.and(any(t == "red", t == "green")).and(t == "blue")` | `$item has tag $t; $t == "blue"; { $t == "red"; } or { $t == "green"; };` | no item |
| two `any` | `item.and(any(t == "red", t == "x")).and(any(t == "blue", t == "y"))` | `$item has tag $t; { $t == "red"; } or { $t == "x"; }; { $t == "blue"; } or { $t == "y"; };` | no item |
| two `not` | `item.and(not(t == "red")).and(not(t == "blue"))` | `$item has tag $t; not { $t == "red"; }; not { $t == "blue"; };` | no item: no tag is neither |
| two handles | `item.and(t == "red").and(not(u == "blue"))` | `$item has tag $t; $t == "red"; not { $item has tag $u; $u == "blue"; };` | Mug |
| two handles as group keys | `item.step().reduce([t, u], count)` | `$item has tag $t; $item has tag $u; reduce $n = count groupby $t, $u;` | red red: 2, red blue: 1, blue red: 1, blue blue: 1 |
| two handles in a write value | `item.set(stock = len(t) + len(u)).count()` | `$item has tag $t; $item has tag $u; let $s = len($t) + len($u); update $item has stock == $s;` | 5 rows (Pen's four pairs, Mug's one) |
| two handles in two `not` | `item.and(not(t == "red")).and(not(u == "blue"))` | `not { $item has tag $t; $t == "red"; }; not { $item has tag $u; $u == "blue"; };` | Coke |
| `not`, then an answer column | `plan([item.and(not(t == "blue")).step(), select([Model(item), Value(t)])])` | `$item has tag $t; not { $t == "blue"; }; select $item, $t;` | Pen red, Mug red |
| `not`, then a group key | `item.and(not(t == "blue")).step().reduce([t], count)` | `$item has tag $t; not { $t == "blue"; }; reduce $n = count groupby $t;` | red: 2 |
| `not`, then a sort key | `item.and(not(t == "blue")).step().sort(t)` | `$item has tag $t; not { $t == "blue"; }; sort $t;` | Pen, Mug |
| `not`, a write, a later match | `plan([item.and(not(t == "blue")).set(stock = 0), item.and(t == "red").step()]).count()` | `$item has tag $t; not { $t == "blue"; }; update $item has stock == 0; match $t == "red"; reduce $n = count;` | 2; Pen and Mug have stock 0 |
| an optional column's `try`, then a sort key | `select([Model(item), Optional(other.and(other.tag == t))]).sort(t)` | `$item has tag $t; try { $other isa! item; $other has tag $o; $o == $t; }; sort $t;` | 5 rows: Pen with Pen (blue); Pen and Mug each with Pen and Mug (red); no Coke |
| a group thing of an optional column | `select([Model(item), Optional(other)]).reduce([Value::thing(other)], count)`; before another step, `plan([that, item.step()]).count()` | `$item isa! item; try { $other isa! item; $item has tag $t; $other has tag $o; $o == $t; }; reduce $n = count groupby $other;` | Pen 3, Mug 2 and the absent group 1 (Coke); 9 before `item.step()` |
| a group thing named again with a condition | `plan([per_item, item.and(price > 3).step()])` with `per_item = item.step().reduce([Value::thing(item)], count(t))`, ending in `.count()`, `.exists()` (over 100), `.reduce([], sum(c))` or rows | `try { $item has tag $t; }; reduce $c = count($t) groupby $item; match $item has price $p; $p > 3; reduce $n = count;` | 2; no row over 100; sum 1; Mug and Coke. Grouped by the optional `other` above, then `other.and(price > 3)`: 1; no row; sum 2; Mug |
| an optional group thing named again, bare | `plan([select([Model(item), Optional(other)]).reduce([Value::thing(other)], count), other.step()])` | `... reduce $n = count groupby $other; match $other isa! item; select $other;` | Pen and Mug: the absent group is no row |
| a dropped thing named again | `plan([dear.delete(), dear.step()]).count()` | `$item has price $p; $p > 3; delete $item; match $item_2 isa! item; $item_2 has price $p2; $p2 > 3; reduce $n = count;` | 0 |
| a kept value; its thing named again | `plan([select([Value(price)]), dear.set(stock = 0)]).count()` | `$item has price $p; select $p; match $item_2 isa! item; $item_2 has price $p2; $p2 > 3; update $item_2 has stock == 0; reduce $n = count;` | 6; Pen keeps 3 |
| a kept value of a kept thing; another thing named again | `plan([select([item, t, alike]), select([item, t]), select([t, alike])]).count()` | `$item has tag $t; $alike has tag $a; $a == $t; select $item, $alike, $t; select $item, $t; match $alike_2 isa! item; $alike_2 has tag $a2; $a2 == $t; reduce $n = count;` | 5 |
| a kept value of a dropped thing | `plan([item.and(t == "red").step(), alike.step(), select([Value(t)]), alike.step()]).count()` | `... $t == "red"; $a == $t; select $t; match $alike_2 isa! item; $alike_2 has tag $a2; $a2 == $t; reduce $n = count;` | 2 |
| a kept sort key, its deleted thing named again and compared with it | `plan([item.step().sort(price).limit(1), item.delete(), item.and(item.price > price).step()]).count()` | `... sort $p; limit 1; delete $item; match $item_2 isa! item; $item_2 has price $p2; $item_2 has price $p3; $p2 > $p3; reduce $n = count;` | 0: the item's own condition reads both prices afresh; on another root, `other.and(other.price > price)` keeps `$p` and answers 2 (Mug and Coke) |
| a value column after a `delete` of its thing | `plan([dear.delete(), select([Value(price)])])` | `$item has price $p; $p > 3; delete $item; select $p;` | 5 and 19, the deleted prices |
| a group key after a `delete`, its thing named again | `plan([item.step().sort(price).limit(1), item.delete(), item.step()]).reduce([price], count)` | `... sort $p; limit 1; delete $item; match $item_2 isa! item; reduce $n = count groupby $p;` | 2: 2 (Pen deleted; Mug and Coke in its group) |
| a sum after a sort and a `delete` | `plan([item.step().sort(price), item.delete()]).reduce([], sum(price))` | `... sort $p; delete $item; reduce $s = sum($p);` | 26 |
| an optional column of the matched thing | `select([Model(item), Optional(dear)])` | `$item has price $p; $p > 3; select $item, $item;` | Mug and Coke, each twice in its row |
| a count's output, after its reduce | `let n = item.step().count(); n.set(item, stock = n.outputs()[0])` | `match $item isa! item; reduce $n = count; match $item_2 isa! item; update $item_2 has stock == $n;` | 3 writes; every item has stock 3 |
| a handle read after a reduce | `plan([item.and(t == "red").step().count(), item.and(t == "blue").step()]).count()` | `... $t == "red"; reduce $n = count; match $item_2 isa! item; $item_2 has tag $t2; $t2 == "blue"; reduce $c = count;` | 1 (Pen); TypeDB answers the same with `$t` bound again there; reading `$t` without binding it again is `REP44` |
| an optional field, sorted | `select([Model(item), Value(maybe)]).sort(maybe)` | `try { $item has tag $m; }; sort $m;` | Coke (none), Pen blue, then the two reds |
| an optional field, counted | `item.step().reduce([], count(maybe))` | `match try { $item has tag $m; }; reduce $c = count($m);` | 3 |
| an optional field, compared | `item.and(maybe == "red").step().count()` | `$m == "red"; try { $item has tag $m; };` | refused by TypeDB (`REP44`), `provider_operation_failed` |

A handle keeps what it read before a write: the same handle used in a
later step is that variable, not a new read. A new handle of the field
(`thing.field(attribute)` called again) first read after a write reads the
written value. With B's score `s` (1), `plan([b.set(score = s + 10),
k.set(score = s), c.set(score = b.field(score))])` leaves B at 11, K at 1
(the `s` read before the raise) and C at 11 (B's score read after it).

The dearer items' condition reads their price through `dearer_price`.
Setting every dearer price to 1 and summing that handle adds the prices
the condition compared, 5 + 19 + 19 = 43; summing a new handle of the
price reads the written ones, 3 (`$price` is the 1 here, `$price_2` the
10 of "cheap"):

<!-- rows-example: kept-prices -->
```rust
dearer.set(price = 1).reduce(sum dearer_price)
```

```typeql
given $price: integer, $price_2: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price_2;
  let $item_price_2 = $price;
update $item has price == $item_price_2;
reduce $sum_item_price = sum($item_price); select $sum_item_price;
```

<!-- rows-example: new-prices -->
```rust
dearer.set(price = 1).reduce(sum dearer.field(price))
```

```typeql
given $price: integer, $price_2: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price_2;
  let $item_price_2 = $price;
update $item has price == $item_price_2;
match $item has price $item_price_3;
reduce $sum_item_price_3 = sum($item_price_3); select $sum_item_price_3;
```

A write's answer can carry both. The items have 3 (Pen), 4 (Mug) and 9
(Coke) in stock; selling one of each answers every item with `old`, the
stock the set read, and a new handle's stock, the one it left: Pen 3 and
2, Mug 4 and 3, Coke 9 and 8.

<!-- rows-example: sell-one -->
```rust
plan(&[items.set(stock = old - 1), select(vec![Column::Model(items), Column::Value(old), Column::Value(items.field(stock))])])
```

```typeql
given $stock: integer;
match $item isa item; $item has stock $item_stock;
  let $item_stock_2 = ($item_stock - $stock);
update $item has stock == $item_stock_2;
match try { $item has stock $item_stock_3; };
select $item, $item_stock, $item_stock_3;
```

So a check belongs before the first write. A purchase that matches the
buyer who can pay first writes nothing for a buyer who cannot; written
after the stock update, the buyer's match runs after the stock is taken
and the update stays.

### `select` and `distinct`

For a [shop example](../guide/shop-queries.md#one-write-per-drink),
run `select(dearer).distinct()` in Python or TypeScript or
`select((&dearer,)).distinct()` in Rust. In C, pass the step from
`type_bridge_plan_step_select` to `type_bridge_plan_step_distinct`.

`select(columns)` before another step keeps the named handles and binds a
value column with a required `has`, so a row without the value drops. A
later `match` sees rows equal on the kept handles once, as TypeDB runs it
on the rows left (below); a `reduce` right after the `select` counts every
row. `distinct` removes equal rows: equal on every handle in
scope or, after a `select`, on the selected ones. A `select` followed only
by `distinct` and windows written on it is the statement's answer and
follows [the selection rule](#result-shapes): a value column it keeps is
read in a `try`, so a row without the value stays.
`select([dearer]).distinct()` goes on once per item:

<!-- rows-example: dearer-once -->
```rust
plan(&[dearer.step(), select(vec![Column::Model(dearer.clone())]).distinct()]).count()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
select $item; distinct;
reduce $PlanCount = count;
```

The count is 2 (3 without the `distinct`). A value a `select` keeps is that
binding afterwards: on the person family `select([score]).distinct()`
answers 1 and 2, a count after it 2 and a sum 3, and no person is matched
again.

A handle that `select` or `delete` dropped and a later step names again
is matched afresh there, as TypeQL binds the name anew. That later
`match` runs on the rows left, each once: after `select([dearer])` the
rows Mug, Coke, Coke are two rows to the match of `cheap`, which binds
Pen and Mug again, so the count is 2 × 2 = 4. A thing the `select` kept
still satisfies the conditions it was matched with: naming it again with a
further condition matches only that one.

<!-- rows-example: cheap-afresh -->
```rust
plan(&[dearer.step(), select(vec![Column::Model(dearer.clone())]), cheap.step()]).count()
```

```typeql
given $price: integer, $price_2: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
select $item, $price_2;
match $item_3 isa! item; $item_3 has price $item_3_price;
  $item_3_price < $price_2;
reduce $PlanCount = count;
```

### What a model read answers

A read answers one model per row. `dearer.step()` answers Coke, Coke and
Mug; after `select([dearer]).distinct()`, Coke and Mug.

<!-- rows-example: dearer-read -->
```rust
dearer.step()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
limit 100001;
select $item;
```

`first()` is `limit 1` and answers the first row, in TypeDB's order
unless a sort fixes it. `one()` is `limit 2`
and fails with `query_model_exactly_one` when two rows arrive, also when
one thing fills both: an `unset` of a person's two tags and then `one()` fails
and rolls it back, while `first()` answers the person once. Write
`select([x]).distinct()` before `one()` to answer each thing once.

### What a write does with repeated rows

Every write runs once per row that reaches it, and a count after it
counts those rows. On the dearer rows, where Coke fills two:

| Write | Per row | Count | Stored |
|---|---|---|---|
| `insert` (`note`) | inserts | 3 | Mug 1 note, Coke 2 |
| `insert` after `select([dearer]).distinct()` | inserts | 2 | Mug 1, Coke 1 |
| `put` (`put_note`) | puts; it finds what was stored before its stage, not what it put for an earlier row | 3 | Mug 1 note, Coke 2 |
| `set` | updates; the last row's value stays | 3 | Mug 2; Coke 5 (its row with Mug came last on TypeDB 3.16) |
| `delete` | deletes; a thing in two rows is deleted once | 3 | Pen only |
| `unset` | deletes each old value; a value in two rows is deleted once | 3 | Mug and Coke without a price |

<!-- rows-example: notes -->
```rust
plan(&[dearer.step(), note]).count()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
insert $restock_note isa restock-note, links (noted: $item);
reduce $PlanCount = count;
```

<!-- rows-example: put-notes -->
```rust
plan(&[dearer.step(), put_note]).count()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
put $restock_note isa restock-note, links (noted: $item);
reduce $PlanCount = count;
```

<!-- rows-example: set-price -->
```rust
dearer.set(vec![(price, cheap.field(price))]).count()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_2 has price $item_2_price_3; $item_price > $item_2_price_2;
  $item_2_price_3 < $price;
update $item has price == $item_2_price;
reduce $PlanCount = count;
```

A `set` whose value differs between a thing's rows leaves the value of
whichever row TypeDB runs last; to write one chosen value, match one row
per thing.

<!-- rows-example: delete-dearer -->
```rust
dearer.delete().count()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
delete $item;
reduce $PlanCount = count;
```

<!-- rows-example: unset-price -->
```rust
dearer.unset(vec![price]).count()
```

```typeql
given $price: integer;
match $item isa! item; $item_2 isa! item; $item has price $item_price;
  $item_2 has price $item_2_price; $item_2 has price $item_2_price_2;
  $item_price > $item_2_price; $item_2_price_2 < $price;
match try { $item has price $PlanHas1x0; $PlanHas1x0 isa! price; };
delete if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $item; };
reduce $PlanCount = count;
```

Clearing a field binds each old value in a `try`, so a field with several
values gives one row per old value: a person with tags x and y is two
rows after `unset` of the tags, and a write after it runs twice.
Clearing two such fields multiplies: two tags and two nicknames are four
rows. This holds for the plan's `unset`; the SDKs clear only a single-valued
field, and `set` refuses a many-valued one with
`query_plan_update_cardinality`. Remove such values with raw TypeQL, or delete
their owner. `link` and unlink run per row too: linking a note to every person
as a peer is one row per person, and a relation that loses two peers is
two rows.

### Counts

A count counts the rows that reach it, after the last write if there is
one: the dearer match counts 3, and with `select([dearer]).distinct()`
before the count, 2. To count things, select them and write `distinct`
first.

A `match` after a `delete` runs on the rows left, each once, as after a
`select`. Deleting each account's orders leaves the rows Danial, Jack,
Jack and Mina over the accounts alone; a later match of the three items runs on
three of them, so the count is 3 × 3 = 9, not 12:

<!-- rows-example: delete-orders -->
```rust
plan(&[order.step(), order.delete(), Thing::exact(item).step()]).count()
```

```typeql
match $account isa! account; $order isa! order, links (buyer: $account);
delete $order;
match $item isa! item;
reduce $PlanCount = count;
```

### Sort, answer columns and lookups

A sort key binds its field as `has` where the sort is written, as a
condition does: a thing without the field is not a row after the sort.
An answer column reads its field optionally: a missing value leaves the
cell absent and keeps the row. A sort written on a selection by one of
its columns sorts by that column's cell instead
([the selection rule](#result-shapes)).

<!-- rows-example: score-column -->
```rust
select(vec![Column::Value(persons.field(score))])
```

```typeql
match $person isa person;
limit 100001;
match try { $person has score $person_score; };
select $person_score;
```

<!-- rows-example: score-sorted -->
```rust
select(vec![Column::Value(persons.field(score))]).sort(score asc)
```

```typeql
match $person isa person; try { $person has score $person_score; };
sort $person_score asc;
limit 100001;
select $person_score;
```

The column answers three rows, A's cell absent. Sorted by that column it
answers the same three: A's absent cell first, then B's 1 and C's 2. A
score that is not a column, as in `select(vec![Column::Model(persons)])
.sort(score asc)`, is bound where the sort is: it answers B and C, and A
is not a row.

A thing read only by an answer value or a sort key is matched like any
other thing, a key lookup too. A lookup that finds nothing leaves no
rows, so this read answers none (a count 0):

<!-- rows-example: missing-lookup -->
```rust
select(vec![Column::Model(persons), Column::Value(company("NOPE").field(score))])
```

```typeql
given $cid: string;
match $person isa person; $company isa company;
  $company has cid $company_cid; $company_cid == $cid;
limit 100001;
match try { $company has score $company_score; };
select $person, $company_score;
```

To keep the rows, write the thing as an optional column, which reads it
in a `try`.

## Statements as steps

`query_steps` writes a statement as a list of immutable step values that
record through the plan builder, so a statement built from steps is a
plan like any other:

- A `Thing` is one TypeQL variable of one type. Its identity is its root
  constructor. Use `Thing::exact`, `Thing::subtypes`, `Thing::get`,
  `Thing::get_exact`, or the thing bound by `insert`, `put` or
  `put_exact`. `Thing::get` matches the type and its
  subtypes where a field equals the supplied value, and answers every
  match, as TypeQL's `has` does: one thing by a key, each thing of that
  value by any other field. `Thing::get_exact` excludes subtypes.
  Generated code names the key attribute.
  `thing.and(condition)` is the same
  thing with one more condition, so every refinement a statement mentions
  adds its conditions to the one variable; two roots are two variables.
  A thing reads a field any type it can be owns, as TypeDB types it:
  a parent reads a field its subtypes own, with or without `is`. A field no such type owns is
  `query_plan_undeclared_owns`, where TypeDB refuses it (`INF11`). A
  generated parent binding exposes only its model's fields, so bind the
  subtype to read a subtype-only field there.
- A `Value` is a field (`thing.field(attribute)`, bound with `has`, or
  `thing.optional_field(attribute)`, bound in a `try` of its own), an IID, a literal,
  arithmetic, a builtin, a schema function result, a reduce's output or
  `value.required()` (below); `value.compare(..)`,
  `relation.links(role, player)`, `has`, `lacks`, `is`, `Condition::all`,
  `any`, `not` and `reachable` are conditions. `Value::thing(thing)` is
  the thing itself, valid only as a schema function's argument, where it
  reads the thing's binding (`let $v = f($x);`); elsewhere it is
  `query_plan_step_thing_value`. A thing's IID equal to a string literal
  is recorded as the thing's IID pattern (`$x iid 0x...`), a lookup; the
  text must be an IID as TypeDB writes it, `0x` and 22 lower-case
  hexadecimal digits, else it is `query_plan_invalid_iid`.
- A `Step` is a stage or the result a statement ends with: `sort`,
  `offset`, `limit`, `set`, `unset` (field deletes that keep the thing;
  the SDKs spell it `set(field=None)`), `delete`, `link` (or unlink),
  `insert`, `put`, `select`, `cross`, `first`, `one`, `count`, `exists`,
  `distinct`, `reduce` and `tie_break`. `plan(steps)` joins steps: their
  stages run in order and the last step is the result. `optional(step)`
  is the step with its write items optional (below).
- A window keeps TypeDB's order of the rows it cuts. Where a sort leaves
  ties, `sort(..).tie_break()` appends the IID of every thing in scope
  that no sort term identifies, no key or IID condition pins (one at the
  top of a match, not in an `or` branch or a `try`) and no delete
  removed, then every value a row can hold several of (a duration has no order in
  TypeDB and is left out), as the sort's last ascending terms; the IIDs
  are bound by one match right before the sort, an optional thing's in a
  `try`, where an absent one sorts first. `items.sort(price).tie_break()
  .limit(2)` ends in `match let $item_iid = iid($item); sort $item_price
  asc, $item_iid asc; limit 2;`. The step is written right after a
  `sort` (`query_plan_step_tie_break_without_sort` otherwise). A window
  whose cut rows are not fixed by its sort reports `lint_window_order`
  ([Lints](#lints)), and the caller chooses: keep TypeDB's order, write
  `tie_break()`, or sort by a key or by `thing.iid()`. A window right
  after `sort(..).tie_break()` does not lint.
- `select(columns)` with nothing but a window after it is the answer's
  columns, and a `count`, `exists` or `reduce` of it is over the rows it
  answers. As the answer it leaves the match's handles in place, so a sort
  key or a count, exists or reduce input may read a thing the columns leave
  out, from the same match: over the dearer rows, `plan([dearer.step(),
  select([dearer])])` reduced to the sum of the cheap prices is 9. Before
  another step, or `distinct`, it is TypeQL's `select`: it keeps every row
  and only the named handles, and later steps see only those, so a thing
  it leaves out is matched afresh (with `.distinct()` the same sum is 14).
  `step.distinct()` is TypeQL's `distinct`: it removes equal rows, equal
  on every handle in scope or, after a `select`, on the selected ones. It
  can follow any step, a write too. Items dearer than some cheap
  item are three rows over two items: `plan([dearer.step(),
  select([dearer]).distinct()])` answers each item once, and a count after
  it counts 2.
- `reduce(groups, reducers)` and `count()` as the last step answer the
  groups and outputs, or the number of rows; grouped by a thing, the
  groups are rows with the thing as its model, capped as a read after a
  reduce is ([Result shapes](#result-shapes)). Before another step each is
  TypeQL's `reduce` stage: the rows after it are its groups and its
  outputs. A group is a value, or a thing as `Value::thing(thing)`, which
  stays matched for later steps. `step.outputs()` gives the outputs, one
  per reducer (a count has one): each is a handle, the variable its
  reducer assigns, read by a later step as any value is, in a sort, a
  condition or a write. Every other handle ends at the reduce, as TypeQL
  drops its variable: read again it is read afresh, and a thing that is
  not a group is matched afresh where a later step names it. An output
  read outside the steps after its reduce is refused
  (`query_plan_reduce_dropped_binding`). B-bay's sold-out shelf, its
  listings grouped with the cheapest price of their item, the two
  cheapest deleted:

  ```rust
  let shelf = listing.step().reduce(vec![Value::thing(&listing)], vec![(Min, Some(item.field(price)))]);
  let cheapest = shelf.outputs()[0].clone();
  shelf.sort(vec![(cheapest, Ascending)]).limit(2).delete(&listing)
  ```

  ```typeql
  match ...; reduce $min_item_price = min($item_price) groupby $listing;
  sort $min_item_price asc; limit 2; delete $listing;
  ```

  It deletes the iced-tea and Paperback listings. A reducer reads its
  input in a `try`, so the listing requires its item's price
  (`item.has(price)`): without it the gift card's listing, with no price,
  would form a group whose minimum is absent and sorts first.
- `insert_many(type, rows)`, `put_many(type, rows)` and
  `put_exact_many(type, rows)` take rows of literal
  fields and, for a relation, the players the single insert takes, any
  binding. A relation's rows are each recorded as that insert, and
  consecutive rows whose plans differ only in their given rows are one
  statement over all of them, as TypeQL runs `given` rows: Danial 15,
  nobody 3 and Jack 7, each naming its buyer by code, are one `given $code,
  $total; match $account isa account, has code == $code; insert $order isa
  order, links (buyer: $account), has total == $total;` that writes and
  counts 2. What TypeDB does with equal given rows is TypeDB's ([How often
  a write runs](#how-often-a-write-runs)). The statements keep the rows'
  order, so each row sees what the rows before it wrote, as the rows run
  one by one: put rows of Danial 1, Alice with no total and Alice 2 are
  three statements and write two Alice orders. A player pinned by IID
  stays a literal `$x iid 0x..;` (TypeQL takes no IID as a given value,
  `TQL0`), so rows naming players by IID are a statement each, except
  consecutive rows naming the same IIDs with given fields. Each statement
  counts against the proxy's limit of 64 statements a call
  (`query_remote_plan_limit`): 70 holdings naming 70 accounts by IID are
  70 statements, written directly and refused over the proxy, while the
  same rows naming the accounts by code are one. They answer the
  relations each statement wrote, in statement order and TypeDB's order.
  An entity's rows insert one model per input row, answered in order. A
  put runs
  every row as TypeDB runs `given ..; put ..;`: its put does not see what
  it put for an earlier row, so equal rows that match nothing insert one
  thing each (two new memos for `7, 7`; `CNT9` when they share a new
  key). Its models are read by a `match` after the put, and TypeDB's
  match keeps one of equal rows: with Pen stored, rows `Pen, Pen, Ink`
  answer Pen and the new Ink, and count 3, as raw `given ..; put ..;
  match $item isa! $t; select $item;` and `.. reduce $n = count;`
  answer. Both run one statement per run of consecutive rows of one
  field shape, in chunks of at most 4096 rows, listed by `explain()`. `count()`
  answers the rows written instead of their models: each statement ends
  in `reduce $PlanCount = count;`, as TypeDB counts the rows of `given
  ..; insert ..;`, and the counts of the statements add up (Ink and Pad
  with a price and Cup without one are two statements counting 2 and 1,
  3 in all; no rows count 0 and send nothing). `exists()` is that sum
  above zero. Joining either with another step, narrowing it or reading
  its count in a later step raises `query_plan_step_rows_alone`. A nonliteral field raises
  `query_plan_step_rows_literal`. A row with an invalid
  zone offset fails the whole write in either input order. Different zones
  at one instant remain distinct in both the put and its answer. TypeDB also stores `0.0` and
  `-0.0` separately. An empty input answers no models without provider work.

A reduce's `min`, `max`, `mean`, `median` and `std` outputs are absent
for a group with no input value, as in TypeDB; `count` and `sum` are
always set. A later step reads an absent output as any optional value: a
comparison drops its row and an ascending sort puts it first. An unguarded
write of that output fails at plan build (`query_plan_write_optional_operand`)
or in TypeDB (`REP252`). Arithmetic is allowed. The `let` that computes
`smallest + 1` drops rows with an absent input, so the write stores
Danial 31 and Jack 13 and skips Mina. Calling `required()` adds nothing here.

There are two ways to write the output itself. `value.required()` keeps
only rows with a value. After the reduce, `match isset $value; let $v = $value;`
binds it for a plain write. Reading it in
the match that binds it in a `try` fails with TypeDB `REP44` or
`query_plan_expression_binding` at plan build.

`optional(write)` makes each write item optional. It runs only in rows
where the values and things it
reads are set, and the other rows go on unwritten. A `set` is an
optional update, an `unset` and an unlink optional deletions, a `link` an
optional attach, an `insert` attaches its fields after it, each in
an optional item, and so a player that may be absent. A relation whose
only player may be absent is inserted in every row, as TypeDB inserts
it; TypeDB drops one left without players at commit. Every write of an
optional column's thing (a `set`, `unset`, `link`, unlink or `delete` of
it, or an `insert` with it as a player) writes it as it is bound, only
where it is present (`update try { $o has total 0; };`, `delete try {
$o; };`); plain, it is refused, as TypeDB refuses each such write of an
optional `$o` with `REP252`. That holds however the write is spelled:
on the rows (`rows.set(&order, ..)`), or as a later step that names the
thing (`plan(&[rows, order.set(..)])`), whose naming does not match it
again. A write that filters that thing further
(`set(order.and(total < 20), ..)`, a filtered delete) or reads a field of
it the `select` did not keep (`total + 1`) would match it again after
its `try`; it is refused the same way, plainly and under `optional(..)`,
before anything is sent. TypeQL reads the filter or the field in the
thing's `try`, and so do the two spellings that run: put the filter in
the optional column (`Optional(order.and(..))`), or read the field as a
value column of the `select` (`Value(order.field(total))`, read in the
column's `try`; a later `let` on it drops the rows where it is absent,
as TypeDB does). A delete's rows answer is refused too,
since a deletion snapshot needs a present thing: count it. A `put` has
no optional form: one with an optional column's thing as a player is
refused, plainly and under `optional(..)`, as TypeDB refuses `put $l isa
line, links (order: $o);` of an optional `$o` (`REP252`). The ORM guards the item
with `if { isset $m; } then { .. }`. On the shop,
each account's smallest order total (Danial 30, Jack 12; Mina's order
has no total, so her `min` is absent), kept as its `smallest-total`, with
`per_account = order.step().reduce(vec![Value::thing(&account)],
vec![(Min, Some(order.field(total)))])` and `smallest` its output:

<!-- rows-example: smallest-optional -->
```rust
optional(&per_account.set(&account, vec![(smallest_total, smallest)])).count()
```

```typeql
match $account isa! account; $order isa! order, links (buyer: $account);
try { $order has total $order_total; };
reduce $min_order_total = min($order_total) groupby $account;
update if { isset $min_order_total; } then {
  $account has smallest-total == $min_order_total; };
reduce $PlanCount = count;
```

writes Danial and Jack and counts three rows, Mina's unwritten;

<!-- rows-example: smallest-required -->
```rust
per_account.set(&account, vec![(smallest_total, smallest.required())]).count()
```

```typeql
match $account isa! account; $order isa! order, links (buyer: $account);
try { $order has total $order_total; };
reduce $min_order_total = min($order_total) groupby $account;
match isset $min_order_total;
let $min_order_total_required = $min_order_total;
update $account has smallest-total == $min_order_total_required;
reduce $PlanCount = count;
```

writes the same two and counts two rows. Both store the same on
TypeDB 3.16 (`an_absent_output_is_written_only_where_it_is_set`).

The steps fix the rows. Their model columns (including optional models),
stage targets and players, conditions, and the owners of value reads
supply the row bindings. Earlier steps keep their row sources when a later
step replaces the answer. A key lookup is matched like any other thing,
also when only an answer value or sort key reads it: on a miss the
statement has no rows, so a selection answers none and a count 0. Only an
optional column keeps its thing in a `try`.
A condition that reads only another thing pinned by key keeps every row
of a read or write if it holds and none otherwise.

A reduction counts the rows of its input step, so purchases grouped by
account count purchases. Bindings follow first mention in the statement. Using a created
thing before its `insert` or `put` is `query_plan_step_not_created`.
A constant, or a value computed from constants, read as a column, a sort
key, a group key or a reducer input is bound with `let` where it is first
read (`match let $value = 1; select $value;`), and a statement that binds
nothing before its answer makes that one row.

### How often a write runs

A writing statement runs its stages in order, then answers; [Rows](#rows)
shows each rule with a measured example.

1. A thing, a refinement's conditions and a write's values are matched
   where a step first mentions them. A step after a write opens a later
   match, which runs on every row so far and sees what the write stored.
   A window (`sort`, `offset`, `limit`) before the first write shapes
   the rows the write sees; a window after the last write shapes the
   answer.
2. Each write stage runs once per row that reaches it. A match that
   relates a thing to several others repeats it in several rows; write
   `select([x]).distinct()` before the write to run it once per thing.
3. A field read by a `set`, `insert` or `put` value is bound in the
   match before that write, as TypeQL's `has`: a thing that lacks the
   field is not a row, so no write runs for it, and a multi-valued field
   binds one row per value, so the write runs once per value (a set of
   one field from two tags runs twice and keeps the value of the last
   row).
4. A `put` matches every existing instance of the named type or a
   subtype with the supplied fields and players. `put_exact` matches
   the named type alone. Both insert the named type on a miss.
   A put finds what was stored before its stage, so
   two rows that put equal values insert twice. `set(stock=3,
   price=None)` sets stock and then clears price.
5. A write answers one row per row that reaches its end, with the
   columns its `select` names, models or values. It can narrow that
   answer with `first` or `one`, [count its rows](#write-counts), or
   reduce over single values. A relation with several players of one role includes
   those players in the same model.
6. Rows given to a statement (`insert_many`, `put_many`) are TypeQL's
   `given` rows, and what TypeDB does with equal ones is TypeDB's. On
   TypeDB 3.16.0-rc0, equal given rows behind a `match` are written once
   per 64-row batch TypeDB reads: 2 or 64 equal order rows write 1 order,
   65 or 128 write 2, 129 write 3 and 5000 write 79. Two equal given rows
   with no match before the insert write two orders.

Only an `exists` must be the last step: before another step it is refused
(`query_plan_step_result_early`). A
refinement read only inside a `not`, an `any` branch or an optional
column joins the scope that matches its thing, as the union rule says; a
refinement of a thing matched in an enclosing `not` or `any` but read in
a deeper one is refused (`query_plan_step_refinement_scope`).

### Write counts

`.count()` on a writing statement counts the rows that reach its end,
after the final window; every write before it ran once per row.

- Clearing a person's two tags counts 2, a row per old tag.
- Unlinking two peers from one relation counts 2.
- A put that matched two notes counts 2.
- A note inserted per dearer row counts 3; with
  `select([dearer]).distinct()` before the insert, 2.

### Result shapes

The last step decides what the statement answers (`StepResult`):

| Last step | Recorded terminal | Result |
|---|---|---|
| a thing, `select`, `cross` (read) | `returning` the columns; without a limit of its own (an offset alone is not one), `limit 100001` | `Rows`; more than 100000 rows is `query_model_complete_rows_exceeded` |
| `select` with a collected column | the window over the other columns, the members' later match, `returning` the columns | `Rows`, each collected column a list per row |
| `.first()` | `limit 1` | `Optional` |
| `.one()` | `limit 2` | `One`; zero or two rows is `query_model_exactly_one` |
| `.count()` | a read count or, for a writing statement, a [write count](#write-counts) (`Write { Matched }`) | `Count` |
| `.exists()` | a read exists or, for a writing statement, its write count above zero | `Exists` |
| `.reduce(groups, reducers)` | `reduce`, returning groups then reducers | `Values`; with a thing among the groups, `Rows`, a group thing as its model, as `plan([reduce, select(groups and outputs)])` answers |
| `.count()` or `.reduce(..)` before another step | the `reduce` stage, then the later steps over its groups and outputs | the later steps' |
| `set`, `unset`, `delete`, `link` | the write, then a fetch of the written thing (a snapshot before a delete) | `Rows` of its model |
| `insert` or `put` | the write and its fetch | `Rows` of its model |
| a literal `insert` behind a match | the write, once per row, and its fetch | `Rows` of its model, one per row |
| a write, then `select` of just the created model | an in-place fetch | `Rows` |
| a write, then `select` of several columns | the write answering its columns as rows, then each model column's models by literal IID | `Rows` of the columns |

Only the caller's `.first()` and `.one()` narrow. Every other statement
answers a list with one entry per row, a pinned model lookup included: a
key that matches nothing answers an empty list.

`first` and `one` narrow only the last step of a plan; before another
step they are refused (`query_plan_step_narrowed_early`), and `limit`
narrows before a write instead (`sort; limit 1; update`). On a `set`,
`link`, `insert` or `put` they narrow the models it answers, not the rows
it writes: `set(..).first()` updates every match and answers one, so
`sort(..).limit(1).set(..)` is the way to update one. The row count is
proved before the provider commits, so `set(..).one()` over another
number of rows is rolled back (`query_model_exactly_one`): with the
models on a direct or borrowed target, and by the server over a proxy,
whose staged entry carries the row range (`answer_rows`).

On a grouped `.reduce(..)` they are a `limit` after the reduce, and keep
the groups TypeDB chooses, as every window does: `reduce $n = count
groupby $item_tag; limit 1;` answers one group, TypeDB's choice. A sort
written there orders the groups by its keys, and the tie-break step after
it orders tied groups by the IIDs of the things they hold, a group thing
included. Without groups a reduce answers one row, which a window leaves
as it is.

A deleting statement answers its count or, when it ends on the delete, its
deleted models: `p.delete()` answers a snapshot of each, including its IID,
fields and players. Only the root is marked deleted. The snapshot requires a
read-only prefix (`query_plan_fetch_delete_prefix`), the library's limit:
TypeDB answers a count after a write and a delete, but not the deleted
thing in the same pipeline, and a capture of its own would run the write
again.
A window before deletion limits which things are deleted; the capture and
the delete cut the same rows because the snapshot orders that window by
IID after the caller's sort, and it still lints unless the caller orders
it totally (`sort(price).tie_break().limit(2).delete()`). A limit alone
after deletion bounds the returned snapshots while all matched things are deleted,
and lints like any window unless a sort before the delete orders it totally.
A delete drops its thing from the rows: a later step that names it matches
the name afresh, as TypeQL does. `plan([b.delete(), b.step()])` and
`plan([b.delete(), select([Model(b)])])` answer no rows and count 0, and
`plan([b.delete(), persons.step()])` counts and sums the persons left; the
delete's own count, `b.delete().count()`, counts the rows it ran on. A
delete does not end a handle ([Stages run in order](#stages-run-in-order)):
a field of the deleted thing read before the delete keeps what it read, as
a TypeQL variable bound before `delete $item;` does. A sort by price, the
delete of every item, then a price sum answers 26 on the shop (2 + 5 + 19).
A reduce input, a column or a sort key that first reads a field of the
deleted thing after its delete names it again, so it is matched afresh:
with every person deleted, `persons.delete().reduce([], [Count,
Sum(persons.score)])` answers 0 and 0 while `persons.delete().count()`
answers 3. A sort after
the deletion reads in a match of its own, after which the snapshot is out
of place (`query_plan_fetch_not_last`).

A write's `select` answers what its rows bind, as TypeDB does: a model or
a value column, where a thing or value the answer names first is matched
after the write ([Stages run in order](#stages-run-in-order)).
A single model is fetched in place. The role lists cover the matching
concrete relation types, including roles a child adds. Returning models
through an abstract relation still fails with
`plan_returning_models_after_write`.
For several columns, each model column is hydrated by literal IID in the
same transaction. This requires `query.stage.hydration-v1` over a proxy
(`staged_proxy_unsupported`).

A condition or a write value reads the value as stored where it is first
used: before a write, the old value; first read after it, the written one.
A value bound earlier (the same `Value` used again) keeps what it read
while it is live, also as an answer column, a reducer input, a group key or
a sort key: a sum
of `score` after `set(score = score + 1)` adds the scores the set read, and
a value a `select` kept is not read through its dropped owner again. An
answer value not bound in scope is read after the last write.

A select of only optional, collected or constant columns answers the
rows its `try` blocks make, as TypeDB does: `select([Optional(item)])`
over no item answers one row with the item absent. A column is a model, an optional model (TypeQL `try`, absent in rows
where it does not match), a value or a collected list. An optional
column's refinements of required things stay outside its `try`, and a
thing the plan also requires is reported as required. In a `select` that
another step follows an optional column stays in its `try`; a later step
that names its thing requires it there, as a later TypeQL `match` of it
does. A created thing is
there, not matched: an optional column of one is
`query_plan_step_optional_created`.

One trailing re-match supplies the answer's scalar columns and reducer
inputs not bound in scope, and the collected members, after the rows are fixed, including on a read without
a window and after the last write or its answer window. A field of a present
owner is read directly when the schema or a mandatory condition guarantees
it. An expression over guaranteed inputs is also direct. Other scalar reads
use `try`. A missing field or function result preserves the row and gives
a null cell. A scalar function cell reports `optional: true`, also when
the call is bound in scope (a sort key or a condition, say), since TypeDB
answers a `max`-style function that finds nothing as an absent cell; an
expression over a nullable input reports it unless the same value is
already bound in scope, where it is present in every row. A multi-valued field as a
selected column or a reducer input binds one row per value in its `try`:
a person with the tags 4 and 5 is two rows, and one without tags one
row with the cell absent. The window follows the match of a multi-valued
column, so it counts those rows, ordered after the IIDs by the value:
`select([Model(item), Value(tag)]).limit(2)` is `match try { $item has
tag $t; }; sort $k asc, $t asc; limit 2;`, Pen blue and Pen red on the
shop, where a window before that match would answer three rows. A
collected column's members still follow the window: the selection's
other columns are read before the window, so it bounds their rows, and
the members in the match after it, joined to each row's own things. A
count or exists of a selection reads its columns as the rows do, so it
counts the same windowed rows.

A read or a sort before the first write binds its sort keys in the leading
match. A sort after the last write binds them in a match before that sort.
The answer's values and collection members share the trailing re-match.

The window and re-match run in one TypeQL pipeline and consume one provider
statement. Its complete answer is metered normally. In a step selection
such as `select(p, p.score).sort(p.code).limit(2)`, the selected rows
supply the value cells and the IIDs used to hydrate the models in the same
transaction. The response preserves window order and a missing score gives
a null cell.

Group keys are required in the trailing match. A missing key contributes
no group. A multi-valued key binds one row per value, so each value
contributes to its group, and two multi-valued keys group every pair of
values, after the window and writes have consumed their rows.

A step's sort key is bound with `has` in the match where the sort is
written, as a condition's value is: a thing without the field is not a row
after that sort (`match $p isa person, has score $s; sort $s;`). A sort key
that reads an optional column's thing is read in that column's `try`, in
every sort before the answer's window, so the row stays and an absent key
sorts first ascending and last descending; written after a `select`
stage, such a key is read in a `try` of its own and keeps the rows the
same way. A key written as `thing.optional_field(attribute)` is read in
a `try` too: `match $p isa person; try { $p has score $s; }; sort $s;`
answers A without a score first, then B and C. A multi-valued key binds
one row per value. This holds for the rows, a
count, an exists and a reduce of the read: `select([account,
Optional(item)]).sort(item.stock)` over two accounts and three items, one
without a stock, answers six rows, and its count is 6. Row
IIDs break ties after the authored keys. An optional model supplies its IID inside its own `try`.
A limit counts rows even when that model is absent.

A collected column (`Column::Collect(thing)`) gives each row of the other
columns the distinct models of `thing` that match with it, in IID order,
and an empty list when none does: it neither filters nor multiplies rows,
so the window, `first`, `one`, a count and a `select` that another step
follows see the rows of the other columns; only the answer reads it.

A selection answers its rows by one rule. It applies to a `select` that
ends the statement, alone or followed only by `distinct`, `sort`,
`offset` and `limit` written on the selection:

- **Things in scope.** The things the statement matched before the
  `select`, shown by a column or not. They decide the rows. An optional
  column's owner is in scope only when a step or another column matches
  it: a selection of only optional columns with nothing else in scope
  answers the rows its `try` blocks make, as TypeDB does (above), so one
  row with the cell absent when nothing matches.
- **A row.** The match gives one answer per combination of the things in
  scope. Each answer is one row, times each value of a multi-valued value
  column, times each member of an optional column. A thing without the
  value, or an optional column without a member, still gives one row with
  that cell absent. A collected column adds and removes no row.
- **A collected column.** Its members *join* the things in scope that the
  collected thing's conditions name; the members decide nothing else. For
  each row the column holds the distinct models of its thing that match
  with the things that row's answer joins, in IID order, or an empty
  list: two rows with equal values and different joined things each
  carry their own members. A condition that reads a value already bound
  in the row (the same handle as, for example, a column, a group key, a
  reduce's output, a sort key, a value an intermediate `select` kept or
  a value an earlier `where` read) compares with that row's value; a
  fresh read of the field reads it from its thing. Rust shares a handle
  by cloning its `Value`; Python and TypeScript read a field afresh on
  each access. A value bound in no row that two collected columns read
  is read in each one's `try`.
- **A sort key that is a column.** A sort written on the selection whose
  key is one of its value columns (the same field of the same thing)
  sorts by that column's cell. It reads nothing more and adds or drops no
  row. An absent cell sorts first ascending and last descending.
- **A sort key that is not a column.** It follows the
  [general sort rule](#sort-answer-columns-and-lookups): it is bound with
  `has` where the sort is written, as a condition's value is, so a row
  whose thing lacks it is not a row after the sort, and a multi-valued key
  gives a row per value. A key on an optional column's thing is read
  inside that column's `try` instead, so every row stays, its key absent
  where the thing or its value is. This is the one way a window changes
  which rows exist, and `count()` and `exists()` count those rows too.
- **`offset` and `limit`.** They bound the rows in their order. A row's
  collected list is never cut.
- **`distinct`.** It merges rows equal on every column, in the order its
  stages are written: a sort before it orders the rows it keeps, and a
  sort after it orders, and by a key that is not a column multiplies, the
  merged rows. Rows equal on the columns must then have equal lists and
  sort keys, so everything the members read from the row must be shown:
  each thing they join by a model or optional column, each row value they
  compare with by a value column. `distinct` is refused when built
  (`query_plan_step_collect_scope`) when a collected column's members
  join, or a sort key that is not a column reads, a thing no model or
  optional column of the selection shows, or when the members compare
  with a row value no value column shows, such as a value a sort written
  after `distinct` reads. The message names the thing by its type and
  variable, such as ``person `$person_2` ``, or, for a thing an earlier
  `select`, `delete` or `reduce` dropped, by its type and that stage, such
  as "person (dropped by an earlier select)". Select
  that thing or value as a column, or sort by a column.
- **`count()` and `exists()`.** They answer the number of those rows,
  and whether there is one, after the windows and `distinct`. The
  `distinct` refusals above (`query_plan_step_collect_scope`) refuse them
  too. They read no collected column's members, so a refusal that
  concerns only how the members are read does not stop them: where the
  rows are refused with `query_plan_try_body_unsupported`,
  `query_plan_try_binding_shared` or `query_plan_expression_binding`, or
  with `query_plan_step_collect_scope` for a collected thing also read
  outside its own column (such as one collected twice, also selected as
  a column, joined by an earlier step's or a column's `where`, or read
  by a sort key), they answer the number of rows the selection would
  have.
- **An intermediate `select`.** A `select` followed by any other step
  keeps its meaning ([above](#select-and-distinct)): it keeps the named
  handles and binds a value column with a required `has`, so a row
  without the value drops, and a later `match` sees rows equal on the
  kept handles once.
- **Only collected columns.** A selection of only collected columns has
  no row to hold the members. It is refused when built
  (`query_plan_step_collect_scope`), and its `count()` and `exists()`
  with `query_plan_binding_limit`.

For a read, the step records the window over the row's columns, then a later match with
each collected thing (and what only its conditions reach) in a `try` of
its own, then `select` of the row's columns and members, `distinct`:

```typeql
match $account isa! account; $account has account-id $account_account_id;
let $account_iid = iid($account);
select $account, $account_account_id, $account_iid; distinct;
sort $account_account_id asc, $account_iid asc; limit 2;
match try { $purchase isa! purchase, links (buyer: $account); };
select $account, $purchase; distinct;
```

The [store inventory](../guide/shop-queries.md#stores-and-their-buyers)
sorts store and optional product rows by store name and price.
The sale connects each collected buyer to **both** models. A store
without a listed product still gets a row with an absent product and
no buyers.

Members are not windowed. Every cell the statement's plans answer,
members included, counts against the `collection_members` budget
(1,000,000 directly and 65,536 over a proxy by default); beyond it the
statement is refused (`collected_concept_limit`). The
collected thing is read by its column alone: another column, a sort, an
earlier step, or a member's join to a thing the window drops is refused
(`query_plan_step_collect_scope`). A row can contain just scalar values
and a list, for example an account code and its purchases.

A write returns member identities in nested fetches. Each occurrence of
the outer row keeps its own list. The runtime then reads the models by IID
in the same transaction. For example, a query can change the balance that
qualified an account and return its purchases. The balance condition runs
once. An account with no purchases still returns a row.

```typeql
match $a isa account, has account-id $code, has balance $old;
$old >= 10;
let $new = $old - 10;
update $a has balance == $new;
fetch {
    "account": $code,
    "purchases": [
        match $p isa purchase, links (buyer: $a);
        $p isa! $kind;
        fetch { "_iid": iid($p), "_type": label($kind) };
    ]
};
```

Use `one()` on the selection to require exactly one outer row. In Python
the result is a tuple even for a single column. Use `first()` for the
first tuple or `None`. A collection in that tuple can be empty.

If `one()` fails or the result exceeds the transaction's answer budget,
the write rolls back. The provider checks nested lists as it reads the
document (`document_member_limit`). The plan then counts all cells and
members (`collected_concept_limit`). A proxy must advertise
`query.fetch.collections`.

Two handles of a multi-valued field are two of its values; one handle
compared twice is one value. B has the tags 1 and 2 and C the tag 1:
with one handle `t`, `t == 1` and `t == 2` hold for no row, and `t == 1`
and `not (t == 2)` hold for B's tag-1 row and C's, as `$p has tag $t; $t
== 1; not { $t == 2; };` does; with a second handle `u`, `t == 1` and
`u == 2` hold for B, and `t == 1` and `not (u == 2)` for C alone. Written
in the other order, `not (t == 2)` before `t == 1` is the same one
variable and answers the same two rows. A thing read only inside `not` or
`any` is matched there,
so "items with no purchase" needs no cross join. Overlapping refinements
add each condition once.

### Utilities and their expansions

A statement's rows are TypeDB's rows ([Rows](#rows)). The utilities below
shape how an answer is read. A collected column on a read adds `distinct`
to its member selection. A write keeps every outer row.

| Utility | Expansion |
|---|---|
| a model answer | the answer's `select`, which keeps every row (`... limit 100001; select $item;`), then the rows' things fetched by IID in the same transaction, one model per row (`fetch { "_iid": iid($item), ... }`, or a literal-IID fetch per column for several) |
| a collected column on a read | after the window, each collected thing in a `try` of its own, then `select` of the row's columns and members and `distinct`: `match try { $purchase isa! purchase, links (buyer: $account); }; select $account, $purchase; distinct;` |
| a collected column on a write | a nested fetch of member IIDs and their exact types per row, followed by hydration by IID |
| a value column | read where first named, in a `try` when the field may be absent: `match try { $p has score $s; }; select $p, $s;` |
| `thing.optional_field(attribute)` | `try { $p has score $s; };` where the handle rule binds it |
| a read without a limit of its own | `limit 100001;`, and more than 100000 rows is `query_model_complete_rows_exceeded`; after a `reduce` too, in TypeDB's order where its rows hold no thing: `reduce $n = count; limit 100001; select $n;` |
| `.first()` | `limit 1;`, answering at most one row |
| `.one()` | `limit 2;`, answering exactly one row or `query_model_exactly_one` |
| `.count()` | `reduce $n = count;`; a writing statement answers the rows its pipeline produced; before another step the same `reduce` is a stage, its output `$n` read through `outputs()` |
| `.exists()` | a read's exists; a writing statement's count above zero |
| `value.required()` | `let $v = $value;` at the top level of a match after the stage that may leave the value absent, keeping the rows where it is set |
| `optional(write)` | each write item in TypeQL's write block, `update if { isset $m; } then { .. };`; an insert's fields, and a player that may be absent, attached after it, one block each |
| a delete that answers its models | the capture of the deleted things (`fetch`) over a read-only prefix, then the delete, in one transaction |
| a constant value | `let $value = 1;` where it is first read; constants alone are bound in the leading match, so a count, exists or window runs on the one row they make (`match let $value = 1; select $value; limit 1;`) |
| `insert_many`, `put_many` | one `insert` or `put` per row of literals, one statement per run of consecutive rows of one field shape and chunk; a relation's rows, players and all, one statement per run of consecutive plans that differ only in their given rows |

### Programs

The ORM builds a recorded statement into a `StepProgram`: under a model
registry (`StepProgram::new`), its plan and, when it answers models, the
statements that fetch them; under a plan authority alone
(`StepProgram::without_models`), a statement that answers no models. A
read matches its selection once, as a typed read does: each model column
then hydrates by literal IID from its column of the selection (a
collected column's members from their own plan), and a proxy without
`query.stage.hydration-v1` gets the static fetch stack instead.
`StepProgram::explain()` needs no connection. Staging emits the program
chosen for its target in the `type_bridge.plan.program` TRACE event.
`stage(transaction, limits)` queues it on a direct or proxy transaction;
models over `limits` refuse the commit (the proof runs before the
provider commits directly, and inside the atomic reply on a proxy). A
statement's outcome as positional rows (`step_rows::step_rows`, the wire
the native layers answer) gives each row's cells in column order: a model
`[label, iid, deleted, field.., role..]`, a value, or a collected column's
list of model cells in IID order.
`Database::read_step` and `write_step` run one statement in its own
transaction. `execute(context, ..)` runs it in a `TransactionContext` its
caller owns and commits, such as a migration callback's; a read context
refuses a writing statement (`query_plan_read_only`),
`insert_many`/`put_many` rows need a staged transaction
(`plan_batch_requires_staging`), and a writing statement whose answer
fails its proof or rows leaves the context rollback-only. Further calls and
commit return the first failure until a successful rollback clears it.
`ExecutionProgramExplanation::text()`
prints the program's provider statements in dispatch order, separated by
a blank line, with a hydration as its `{hydration_iids}` template; the
native layers return the same text.

## Lints

The library refuses only what TypeDB refuses. A lint names a statement
TypeDB runs whose answer the caller may not mean. Each lint is a code of
the error table, found in the built plan without reading data or the
server, with a level the caller sets:

| Level | When the statement is staged |
| --- | --- |
| `allow` | nothing |
| `warn` (default) | one `type_bridge.plan.lint` warning per lint on the `type_bridge.plan` target, with `code`, `stage` (the plan stage it was found at) and `reason` |
| `deny` | refused with the first denied lint's code before any statement is sent |

Rust builds levels with `LintLevels::new(level)` (every lint) and
`.with(code, level)` (one code; a code that names no lint is
`unknown_lint_code`), from `type_bridge_contract::query_plan::lint`.
`Database::with_lints(levels)` derives a handle whose statements are
staged under them; `TransactionOptions::with_lints(levels)` sets them for
one transaction, which otherwise takes its database's. Python, TypeScript
and C have no level setting yet: their statements stage at `warn`.

A warning reaches the host logger as other plan events do: Python
`logging` under `type_bridge.plan`, the Node debug listener, the C debug
listener; a Rust host's own `tracing` subscriber
([Debugging plans](../guide/debugging.md#send-traces-to-the-host-logger)).

Every staged plan is linted where it is staged, whatever built it: steps,
the plan builder or a decoded wire plan; a statement that stages several
plans (model fetches, bulk chunks) reports its lints once. A wire plan
cannot say which things it crosses, so an unconnected match sent as plan
bytes reports `lint_disconnected`. A proxy server stages a client's plans
at `allow`: the client applied its own levels, so a lint is reported
once. Lints are not part of plan bytes or fingerprints.

`explain` lists every lint, whatever the level: the program explanation's
`lints` member (Rust, Python and TypeScript), one `{code, stage,
message}` each and absent when there are none. Its text, which the C
`type_bridge_plan_step_explain` returns, ends with one
`# lint <code> at stage <n>: <message>` line per lint.

| Code | Situation | Example |
| --- | --- | --- |
| `lint_window_order` | a `limit` or `offset` cuts rows whose order is not fixed: no `sort` since the last match or reduce, or a sort that can tie. A window the library writes itself (`one()`'s `limit 2`, the `limit 100001` cap) is not judged | `match $i isa item, has price $p; sort $p; limit 2;` with two items at one price |
| `lint_set_values` | an update writes a value or role player that can differ between two rows of the same thing: TypeDB writes each row in turn and the last row's value stays | `match $a isa account; $p isa purchase, links (buyer: $a, item: $i); $i has price $c; update $a has balance $c;` for an account with two purchases |
| `lint_write_per_row` | an insert or put after a match reads nothing the matched rows differ by: it writes the same once per row | `match $p isa purchase; insert $i isa item, has item-id "gift";` (the second row's key fails the commit) |
| `lint_disconnected` | things of the leading match that no pattern connects: TypeDB answers every combination of their matches. `cross(left, right)` says the product is meant and silences it | `match $payer isa account; $payee isa account;` |
| `lint_deleted_value` | a value of a deleted thing is first read after its delete: TypeDB answers the value the match read before the delete | `match $i isa item, has price $p; delete $i; select $p;` |
| `lint_clear_product` | a statement clears two fields or roles of one thing that it can own or play several of: the rows after the clears are a row per combination of their values, and every later write runs once per row. A reduce, or a `distinct` after a `select`, makes the rows one per thing again and starts the count anew | `match $i isa item, has tag $t, has colour $c; delete has $t of $i; has $c of $i;` |

## IID scalar expressions

`{"kind":"iid","value":{"binding":0}}` reads the canonical provider IID
of a present, schema-typed entity or relation binding and has string type. It
requires `query.expr.iid`. An optional model can supply its IID in the
`try` that establishes it. A root assignment requires a present thing
(`query_plan_iid_untyped_thing`).

Assign it with `let` and compare the scalar inside ordinary boolean scopes.
Caller IID values stay in `given` rows; the expression adds no inlined value.
It lowers through the shared AST's `iid($thing)` builtin.

## TypeQL lowering

An optional calculation lowers in its lexical scope, for example
`try { $p has score $s; let $v = $s + 1; };` or
`try { let $b = bonus($p); };`.

Plain plans lower their stages into one pipeline. Opt-in deletion snapshots
lower to a capture statement followed by a deletion statement in the same
write transaction. A snapshot charges one read and one write statement to the
staged request budgets. Both use the same read-only prefix and given rows.
In a native snapshot plan a sort, offset or limit after the delete applies
only to the capture. Capture is bounded and schema-validated before deletion; any failure aborts the staged
stack or makes a borrowed transaction rollback-only. Snapshot role expansion
uses optional matches so it cannot silently remove a deletion target; required
role evidence is still validated before mutation.

Generate hygienic variables, resolve labels through checked identities and bind
values. The forms below describe the shared Rust lowering.

| Construct | TypeQL form |
| --- | --- |
| isa / has / links | `$x isa account;` / `$x has score $s;` / `$r links (member: $x);` |
| exact ownership | `$s isa! score;` follows `has` only when `score` has declared subtypes in the authority (an out-of-band subtype is then also matched) |
| links of one relation | Edges of the same relation variable in one conjunction share one `$r isa! T, links (a: $x, b: $y);` (`isa T` with `include_subtypes`), which also replaces a standalone `$r isa! T;` or `$r isa T;` it implies there; a repeated role, or two roles related by `relates b as a`, stays split |
| value | `$s >= $minimum;` and corresponding comparator symbols |
| string pattern from a given column | `$s like "^P.*";`; with several distinct values, `{ $input == "P"; $s like "^P.*"; } or { ... };` keeps each rendering on its row |
| or / not / try | `{ ... } or { ... };` / `not { ... };` / `try { ... };` |
| unread optional | A `try { has ... }` whose bindings a following `select; distinct;` drops and no other pattern reads is omitted from that stage |
| input after a select | `select $person, $name;` names the given variable when a later stage reads the column |
| typed-read rematch | Rematches the selected window only for hidden bindings and witnesses; conjuncts that mention only selected bindings and their own values were proven by the window and are omitted |
| let | `let $next = $stock - $one;` |
| iid | `$x iid 0x1e00000000000000000001;` |
| arithmetic | Parenthesized `+`, `-`, `*`, `/`, `%`, `^` expressions |
| builtins | Same names except length becomes `len($text)` |
| insert / put | `insert $o isa order, has order-id $id;` / `put $o isa order, has order-id $id;` (use `isa!` for `put_exact`) |
| field / role update | `update $x has score == $next;` / `update $r links (member: $new);` |
| attach | `insert $x has tag == $value;` / `insert $r links (member: $p);` over bound variables |
| delete thing / ownership / link | `delete $x;` / `delete has $old_score of $x;` / `delete links (member: $old) of $r;` |
| fetch then delete | Execute `<prefix>; <fetch>;` followed by `<prefix>; delete $x;`, retaining the validated capture as the answer. |
| delete players | `try { $r links (member: $p); };` then `delete if { isset $p; } then { links (member: $p) of $r; };` |
| optional write item | `if { isset $a; ... } then { ... };` over the optional bindings it reads, the plain statement when it reads none |
| select / require / distinct | `select $x;` / `require $x;` / `distinct;`; a pipeline ending in `select $x; distinct;` gets no repeated output `select` |
| fetch | Each role adds a list subquery to the fetch object, such as `"_role_0_players": [ match $x links (member: $P0); $P0 isa! $P0T; fetch { "_iid": iid($P0), "_type": label($P0T), "attributes": { $P0.* } }; ]`. |
| optional read | A match block that reads an optional binding or input column starts with `isset $a, $b;`, and a presence check is `isset $in;` |
| reduce | `reduce $n = count($x) groupby $group;` |
| sort / offset / limit | `sort $x asc;` / `offset 10;` / `limit 10;`; a step sort ends in IID terms only where the tie-break step is written. A typed-query stable window adds `iid()` tie-breakers only for selected bindings not already ordered by one of their present unique fields of a string, integer, boolean, date, datetime or decimal type; the authority's `@key`/`@unique` is trusted, so duplicates in the data make that order arbitrary |
| output / operation | Resolve the declared rows, documents, count, presence or write result from that pipeline |

The exact-ownership and tie-break rows trust the declared schema; see
[Schema changes](../guide/typed-queries.md#schema-changes-fail-then-catch).

Ownership deletion first binds every value of the ownership (for example,
`$x has score $old_score`) in a preceding optional (`try`) match of that same
pipeline, then deletes that ownership using the attribute variable inside an
optional delete. It does not render a field label as a deletable. Owners
without a value keep their row, so later stages and `matched` still see them;
each additional value of a multi-valued ownership adds one row. A players
deletion binds and deletes every player of the role the same way.

Bounded reachability uses a checked local function over declared roles; function
calls use checked let assignments and definitions. Given rows seed that same
pipeline. A touch assigns the matched value back to its field, retaining a
write conflict edge. Relation reassignment deletes the old role link before
assigning the new player. Write-row projection follows mutation in that same
pipeline. The ORM executor (`type-bridge-core/crates/orm/src/query_plan_exec.rs`)
implements this lowering. Its deletion and fetch helper variables
(`PlanHas{stage}x{index}`, `PlanPlayers{stage}x{index}`, `PlanFetchType`,
`PlanFetchLabel`, `PlanFetchRole{N}`) start uppercase, so they cannot collide
with validated lowercase plan variables.

## Versioning

Construct native staged plans with `QueryPlan::new` or the shared `PlanBuilder`.
Legacy plans cannot be lifted into staged. The decoder rejects a `compatibility`
member, including `null`. Bind invocation rows and choose count/exists on a
native template explicitly as needed.

`query-plan/v3` is the one format of the 3.0 release. After it, new constructs
may extend `query-plan/v3` in place when each is fenced by a required
capability. Plans that do not use an added construct retain their
canonical bytes and fingerprints. A receiver lacking that capability refuses
admission; unknown syntax is rejected during decoding. Changes to existing
construct semantics, canonical encoding or numeric promotion still require a
new format and canonicalization version.

## Worked canonical examples

The following are exact files from `tests/contracts/plan`, without the
Markdown line terminator. A Rust test validates them under the separate
`schema.json`, compares fixture bytes and recomputes the displayed fingerprints.
Their managed fingerprint identifies fixture authority, not a production schema.

### purchase

Match one item and buyer, check stock and balance, compute decrements, update both and insert the purchase relation with buyer and item players, then return it.

<!-- plan-example: purchase.json -->

```json
{"bindings":[{"id":0,"variable":"item"},{"id":1,"variable":"buyer"},{"id":2,"variable":"stock"},{"id":3,"variable":"balance"},{"id":4,"variable":"price"},{"id":5,"variable":"next_stock"},{"id":6,"variable":"next_balance"},{"id":7,"variable":"purchase"},{"id":8,"variable":"item_key"},{"id":9,"variable":"buyer_key"}],"format":"typebridge.query-plan/v3","functions":[],"given_rows":[[{"kind":"string","value":"purchase-1"},{"kind":"string","value":"item-1"},{"kind":"string","value":"buyer-1"}]],"inputs":[{"id":0,"optional":false,"public_name":"new_purchase_id","value_type":"string"},{"id":1,"optional":false,"public_name":"expected_item_id","value_type":"string"},{"id":2,"optional":false,"public_name":"expected_buyer_id","value_type":"string"}],"managed_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"4cafd679447c7f0dd1a99a702ebb9e7bf2b70c2eb3f44ab5ad5fac6e7b858a07","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"operation":{"kind":"write","returns":"rows"},"output":{"columns":[7],"kind":"rows"},"pipeline":[{"kind":"match","patterns":[{"binding":0,"include_subtypes":false,"kind":"isa","type_id":{"kind":"entity","label":"item"}},{"binding":1,"include_subtypes":false,"kind":"isa","type_id":{"kind":"entity","label":"account"}},{"attribute":2,"attribute_id":"stock","kind":"has","owner":0},{"attribute":3,"attribute_id":"balance","kind":"has","owner":1},{"attribute":4,"attribute_id":"price","kind":"has","owner":0},{"attribute":8,"attribute_id":"item-id","kind":"has","owner":0},{"attribute":9,"attribute_id":"id","kind":"has","owner":1},{"comparator":"equal","kind":"value","left":{"binding":8,"kind":"binding"},"right":{"column":1,"kind":"input"}},{"comparator":"equal","kind":"value","left":{"binding":9,"kind":"binding"},"right":{"column":2,"kind":"input"}},{"comparator":"greater","kind":"value","left":{"binding":2,"kind":"binding"},"right":{"kind":"literal","value":{"kind":"long","value":"0"}}},{"comparator":"greater_or_equal","kind":"value","left":{"binding":3,"kind":"binding"},"right":{"binding":4,"kind":"binding"}},{"binding":5,"expr":{"kind":"arith","value":{"lhs":{"kind":"operand","value":{"binding":2,"kind":"binding"}},"op":"sub","rhs":{"kind":"operand","value":{"kind":"literal","value":{"kind":"long","value":"1"}}}}},"kind":"let"},{"binding":6,"expr":{"kind":"arith","value":{"lhs":{"kind":"operand","value":{"binding":3,"kind":"binding"}},"op":"sub","rhs":{"kind":"operand","value":{"binding":4,"kind":"binding"}}}},"kind":"let"}]},{"kind":"update","sets":[{"field":{"attribute":"stock","owner":{"kind":"entity","label":"item"}},"kind":"field","operand":{"binding":5,"kind":"binding"},"owner":0},{"field":{"attribute":"balance","owner":{"kind":"entity","label":"account"}},"kind":"field","operand":{"binding":6,"kind":"binding"},"owner":1}]},{"kind":"insert","things":[{"binding":7,"fields":[[{"attribute":"purchase-id","owner":{"kind":"relation","label":"purchase"}},{"column":0,"kind":"input"}]],"players":[[{"declaring_relation":"purchase","label":"buyer"},1],[{"declaring_relation":"purchase","label":"item"},0]],"type_id":{"kind":"relation","label":"purchase"}}]}],"required_capabilities":["query.expr.sub","query.input.columns","query.input.given-rows","query.let","query.output.rows","query.pattern.has","query.pattern.isa","query.pattern.value","query.plan","query.plan.v3","query.write.insert","query.write.update"]}
```

Fingerprint: `ceeed10049398f899726749f1f28beb547d93201d04d3f3799790c49cdb81c09`.

### touch

Match a doctor and its on-call value, then assign that value back and return the doctor.

<!-- plan-example: touch.json -->

```json
{"bindings":[{"id":0,"variable":"account"},{"id":1,"variable":"peer"},{"id":2,"variable":"total"}],"format":"typebridge.query-plan/v3","functions":[],"inputs":[],"managed_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"4cafd679447c7f0dd1a99a702ebb9e7bf2b70c2eb3f44ab5ad5fac6e7b858a07","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"operation":{"kind":"write","returns":"rows"},"output":{"columns":[0],"kind":"rows"},"pipeline":[{"kind":"match","patterns":[{"binding":0,"include_subtypes":false,"kind":"isa","type_id":{"kind":"entity","label":"doctor"}},{"attribute":1,"attribute_id":"on-call","kind":"has","owner":0}]},{"kind":"update","sets":[{"field":{"attribute":"on-call","owner":{"kind":"entity","label":"doctor"}},"kind":"field","operand":{"binding":1,"kind":"binding"},"owner":0}]}],"required_capabilities":["query.output.rows","query.pattern.has","query.pattern.isa","query.plan","query.plan.v3","query.write.update"]}
```

Fingerprint: `820cec8799b567f4a182d52014290ae2b00edab1d671be36592c7ea71d08166e`.

### relation_assign

Remove the old member link and assign the new account in the same pipeline.

<!-- plan-example: relation_assign.json -->

```json
{"bindings":[{"id":0,"variable":"account"},{"id":1,"variable":"peer"},{"id":2,"variable":"total"}],"format":"typebridge.query-plan/v3","functions":[],"inputs":[],"managed_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"4cafd679447c7f0dd1a99a702ebb9e7bf2b70c2eb3f44ab5ad5fac6e7b858a07","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"operation":{"kind":"write","returns":"rows"},"output":{"columns":[1],"kind":"rows"},"pipeline":[{"kind":"match","patterns":[{"binding":0,"include_subtypes":false,"kind":"isa","type_id":{"kind":"entity","label":"account"}},{"binding":1,"include_subtypes":false,"kind":"isa","type_id":{"kind":"relation","label":"membership"}},{"binding":2,"include_subtypes":false,"kind":"isa","type_id":{"kind":"entity","label":"account"}}]},{"items":[{"kind":"links","player":0,"relation":1,"role":{"declaring_relation":"membership","label":"member"}}],"kind":"delete"},{"kind":"update","sets":[{"kind":"link","player":2,"relation":1,"role":{"declaring_relation":"membership","label":"member"}}]}],"required_capabilities":["query.output.rows","query.pattern.isa","query.plan","query.plan.v3","query.write.delete","query.write.update"]}
```

Fingerprint: `0d0f3e56c870c31aa254c8819235eef9a9bb96196c7d5a167cd000691bc20117`.

### batch

Two given rows insert accounts using typed ID and score columns, returning matched rows.

<!-- plan-example: batch.json -->

```json
{"bindings":[{"id":0,"variable":"account"},{"id":1,"variable":"peer"},{"id":2,"variable":"total"}],"format":"typebridge.query-plan/v3","functions":[],"given_rows":[[{"kind":"string","value":"account-1"},{"kind":"long","value":"1"}],[{"kind":"string","value":"account-2"},{"kind":"long","value":"2"}]],"inputs":[{"id":0,"optional":false,"public_name":"new_id","value_type":"string"},{"id":1,"optional":false,"public_name":"new_score","value_type":"long"}],"managed_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"4cafd679447c7f0dd1a99a702ebb9e7bf2b70c2eb3f44ab5ad5fac6e7b858a07","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"operation":{"kind":"write","returns":"matched"},"output":{"columns":[],"kind":"rows"},"pipeline":[{"kind":"insert","things":[{"binding":0,"fields":[[{"attribute":"id","owner":{"kind":"entity","label":"account"}},{"column":0,"kind":"input"}],[{"attribute":"score","owner":{"kind":"entity","label":"account"}},{"column":1,"kind":"input"}]],"players":[],"type_id":{"kind":"entity","label":"account"}}]}],"required_capabilities":["query.input.columns","query.input.given-rows","query.output.rows","query.plan","query.plan.v3","query.write.insert"]}
```

Fingerprint: `c3a2e9bc496a9807ae6a32cb73c43f1f1601e066deec384dee1470369a89e5c0`.

## Staged remote envelope

A staged transaction uses `typebridge.query-remote-request/v3`, independently
of the plan version. Requests remain unsigned. Write execution requires an
authenticated transport identity or explicit server policy; possessing an
advertisement or reply-signing public key does not authorize a write. This
section defines the codec. The standalone server executes it at
`POST /v3/staged` and advertises the staged capabilities at
`GET /v3/capabilities`; requests bind to that advertisement. A write
transaction opens only when an interceptor vouches for the caller
(`Interceptor::on_write_authority` answers
`StagedWriteAuthority::Authenticated`) or `[staged]` sets
`allow_unauthenticated_staged_writes = true`; otherwise the signed reply fails
with `staged_write_not_authorized`. Before each plan stages,
`Interceptor::on_plan` sees its index, required capabilities, touched
types and operation, but no row values unless the policy returns `true` from
`wants_plan_rows`; a refusal fails the signed reply with
`query_remote_policy_rejected`, stages nothing further and commits nothing.
Once the outcome is known, the observe-only `Interceptor::on_commit` sees
`committed`, the diagnostic code, the commit certainty and the typed provider
failure (such as an `STC2` conflict). Staged replies carry fetch documents with the same
shape as direct answers. Rust validates exact types, inherited ownership,
attribute value domains and cardinalities, and the complete role lists
before commit and again when verifying the signed reply. Unknown keys, types,
attributes, values and roles fail with `query_remote_document_key`,
`query_remote_document_type`, `query_remote_document_attribute`,
`query_remote_document_value` and `query_remote_document_role`.

A plan entry may add a `result_refs` array under capability
`query.stage.result_ref`. Each reference names `input` (a later string input
column), `source_plan` (an earlier stack index), `source_column` (a selected
thing column), and `expected_types` (the input's nonempty, sorted type allow-set, with each
entry admitting its subtypes). The source must answer entity or relation IIDs compatible with that
type. Scalar columns, document roots, forward references, duplicate target
columns, and references to different sources in one plan are refused before
provider dispatch. Entries without references keep their existing bytes.

A referenced plan embeds its unbound canonical program and ordinary given-row
templates. Every referenced cell is absent in the template; future IIDs are
never encoded into the request. One source row broadcasts to all template
rows. One fixed template row inherits every row from its single IID source,
retaining its ordinary fixed values for each root. With several template rows,
more than one source row zips by index only when its count equals the template
count. Several columns from that same source zip together. An empty
source or absent source cell supplies absence only to an optional input; a
required input refuses with `query_stage_result_ref_missing`. Its integer
`source_plan`, `source_column`, and `input_column` details identify the failed
reference; an absent cell also carries `source_row`. Other row-count
mismatches refuse with `query_stage_result_ref_rows`. Binding validates the
resulting input rows under the plan's captured limits before that plan runs;
a failure aborts the transaction. No cross product is implied.

The C authoring surface accompanies ABI 3.0.

Connection options accept the full existing `QueryLimits`, with independent
binding, Boolean-term, input-row, codec, and other ceilings. Python uses
`Database(query_limits=limits)`, generated `DirectConnectionPolicy(query_limits=limits)`,
and `connect_proxy(..., query_limits=limits)`. TypeScript uses `queryLimits` in
`Database.connect`, generated `DirectConnectionPolicy`, and generated
`connectProxy` options. Rust policies expose `.query_limits(limits)?`.
Proxy connections intersect every dimension with the staged advertisement;
TypeScript `connection.queryLimits` reports that effective policy after the
advertisement is pinned or fetched. Before then it reports the requested policy.

A connection's `QueryLimits`, raised or lowered, bound every plan it fires:
its reads, writes and transactions, and the `tx` of a migration callback. For
example, one relation of 90 players needs a `boolean_terms` ceiling above the
default 256; past it the plan is refused with `query_plan_write_term_limit`
before anything is sent. A connection without them uses the defaults, with
`selected_slots` 16. A server refuses what exceeds its own ceiling whatever
the client asks. `explain()` and `plan_bytes()` have no connection and use
the defaults, so a plan only raised limits admit fires but is not explained.
In Python use `db.with_limits(QueryExecutionResourceLimits(...))` to tighten
step execution limits on an existing handle.

Staged byte and item budgets default to 32 MiB and 65,536; explicit values may
raise them to the shared answer-policy maxima, subject to the caller, session
and advertised ceilings. Canonical envelope and collection hard caps still apply
independently, so a raised budget does not promise a larger encodable answer.

Typed model reads fetch only selected bindings. Concrete types with identical
owned-attribute and role shapes share one Fetch under an exact concrete
allow-set; subtypes that add roles or attributes get separate partitions.
Non-baseline partitions group by the target IID with a discarded Count after
that exact server window, before Fetch. On TypeDB 3.16.0-rc0, a second
Select/Distinct after a bounded given-row window returned four documents
for two IIDs. Grouping returned two documents without another query.
Mapping keeps the complete correlated IID/scalar-witness tuple.
Hidden bindings carry IID/type and same-row tuple correlation. Hidden field
predicates add only the required scalar operand columns to the mapping plan,
including explicit absence, and the client re-evaluates them. Missing operand
columns or evidence that contradicts a selected model refuse the whole result.
Role edges are rechecked on the client only from a selected relation's hydrated
roles; other edges rest on the native match row and IID/type correlation.

Typed reductions over root or group-key fields use bounded native aggregate
plans; a global reduction needs no group key. Long SUM and MEAN split values into high and low 32-bit halves and
aggregate both halves with a count in the same Reduce. Rust recombines the
partials in `i128`: SUM checked-converts to `i64` (`reduction_overflow` outside
that domain), while MEAN computes `total as f64 / count as f64`. More than 2^31
numeric inputs in one group fails with `reduction_input_bound` before
recombination. SUM and MEAN share their partials when both are requested.

Long MEDIAN and STD run on one shared binary64 projection of the input, as in
2.x, preventing native integer intermediate wrap. MIN and MAX retain the
original Long values. Double inputs keep native evaluation; native floating
aggregate results can differ from 2.x client reduction in the last bit.
Witness-dependent inputs on other bindings still use the bounded Rust reducer,
choosing the minimum witness IID for each root/group and retaining that
reducer's floating evaluation. No path adds a query or returns all numeric
inputs solely to reproduce floating rounding.

Proxy `stage_match` computes one fieldwise minimum across all staged typed
programs and the connection and transaction bounds; a refusal identifies the
limit and the program or bound that constrained it. Every typed projection must
validate before any pending handle is published; a projection failure after an
authenticated commit leaves every pending outcome unknown.

Wire attributes are nested `RemoteFieldValue::Document` maps; each attribute
contains a canonical scalar or list according to its ownership cardinality
and collection mode. SDK documents expose ordinary
nested values. Optional players may omit their triple or carry three explicit
absences. Partial triples are refused. Execution charges each row/document
against the shared `AnswerLimits` policy while reading, tightened by the
request's `max_items`, `max_bytes` and deadline. Item and byte overflows report
`processed_item_limit` and `response_byte_limit` on direct and staged paths. Request bytes use `request_byte_limit`, and statement counts use `statement_count_limit`.
Once admitted, a request
finishes in a detached task: a client that disconnects mid-commit still has
its outcome committed and observed.

### Request

| Member | Wire shape |
| --- | --- |
| `format` | `typebridge.query-remote-request/v3` |
| `advertisement` | Lowercase 64-hex digest of the exact executor advertisement |
| `prepared_at_unix_ms` | Unsigned Unix millisecond timestamp |
| `expires_at_unix_ms` | Preparation time plus the selected deadline |
| `nonce` | 16..128 ASCII letters, digits, hyphens or underscores |
| `kind` | Optional `read`, `write` or `schema` |
| `limits` | Complete budget object below |
| `plans` | Nonempty ordered array of `{"plan_bytes":"...","rows":[...]}` |

Omit an absent `kind`; explicit null is not canonical. Each
`plan_bytes` is the lowercase hexadecimal encoding of exact canonical staged plan
bytes. It is opaque bytes, not TypeQL or a host-reserialized plan object. Rows
are positional canonical scalar/null arrays under that plan's input columns.
A bound plan's rows must exactly equal the envelope rows. For an unbound
template, the envelope rows must satisfy its declared columns. A plan without
columns has `rows:[]`. Execution materializes the same validated values through
`given`, except for the escaped literal regex terms described above.

Kind defaults to write if any plan writes, otherwise read. Explicit read
refuses writes; explicit write permits reads. Schema refuses query plans. The
request is a stack, not an open transaction or a collection of separately
committed requests. Its answers resolve together after the transaction outcome.

Every request requires `query.remote.envelope-v3`, and every writing stack
adds `query.remote.write`.
The union of all plan capabilities is also required. The receiver checks every
plan under its own schema and the minimum of its query limits and the advertised
query limits. Sender metadata cannot widen receiver limits.

`deadline_ms` is explicitly `null` for no execution deadline or a positive
integer duration. Constructors default to 60,000 ms; zero, negative, fractional
and missing values are refused as noncanonical. There is no 24-hour maximum.

`expires_at_unix_ms` remains a mandatory finite integer. It equals preparation
plus `admission_window_milliseconds` with checked arithmetic. The admission
window defaults to 60,000 ms and is omitted at that value; a configured value
must be positive and cannot exceed the executor advertisement's window. The
client intersects its configured window with the server ceiling. This window
covers delivery only, never execution. Admission rejects expired requests even
when `deadline_ms` is null, and preparation more than 60,000 ms in the future.
Archival decoding is separate from the wall-clock freshness check.

### Aggregate budgets

Direct and proxy execution charge each canonical answer to one transaction-wide
`max_items` budget before provider commit. A scalar costs one item, rows count
individually, and documents include each root and its collected player documents.
Both routes apply the connection ceiling. An effective item or byte budget of
zero is refused with `query_remote_limits` before any provider transaction opens.
Both routes check the complete signed success reply size against `max_bytes` before provider commit.

The complete `limits` object always includes these fields, including defaults:

| Member | Default | Supported range |
| --- | --- | --- |
| `deadline_ms` | 60,000 | null, or a positive u64 millisecond duration |
| `max_bytes` | 33,554,432 | 1..33,554,432 signed successful reply bytes |
| `max_items` | 65,536 | 1..65,536 aggregate answer items |
| `max_staged_plans` | 64 | 1..64 |
| `max_read_statements` | 192 | 1..4,096 |
| `max_write_statements` | 256 | 1..4,096 |

Optional `max_graph_nodes`, `max_attribute_values`, `max_collection_members`
and `max_role_players` tighten the receiver's semantic answer ceilings. Zero
refuses any evidence in that dimension; omission keeps the receiver's policy
and is omitted from canonical bytes. Any present dimension requires
`query.remote.answer-dimensions`; older receivers refuse the unknown fields.
Execution and signed-reply verification charge these dimensions across the
entire stack. Local execution uses the same semantic counters.


A staged entry answering rows or documents can carry `answer_rows: {min,
max}`: the executor fails the transaction with `query_model_exactly_one`
before it commits when the entry's answer has another number of rows (or
documents). Over a proxy, a statement narrowed by `.one()` carries
`{min: 1, max: 1}` and one narrowed by `.first()` carries
`{min: 0, max: 1}`; no other statement carries a range. The field is
omitted when absent, so other requests' bytes and fingerprints do not
change; client and server run one release, so no capability announces it.
A range whose `min` exceeds its `max`, or on another answer, is
`query_remote_answer_rows`.

A staged read entry can carry `hydration: {source_plan, source_column, provider_bytes}`
when the executor advertises `query.stage.hydration-v1`. The zero-based indices
identify a thing column in an earlier row selection in the same request. The
entry fetches documents for those identities in bounded chunks. Older peers
receive the static fetch stack.

| Byte budget | Scope |
| --- | --- |
| `hydration.provider_bytes` | Optional u64, including zero. Provider request and reply bytes accumulate across chunks and partitions of one source selection. The server caps this at `[staged].provider_bytes` (default 64 MiB). |
| `limits.max_bytes` | Signed successful reply and bounded answers |
| `remote_request_bytes` | Incoming encoded request envelope |

The wire limits on reads and writes are independent. In the SDKs an
explicit `statements` limit applies to the whole transaction. Each TypeDB
statement counts, including plain counts, mutation captures and each
nonempty chunk used to fetch models by IID. The tightest connection,
transaction or step limit applies. An unset static read budget covers
at least three statements or the complete static stack. Deferred reads
use the supported maximum of 4,096, subject to enclosing limits.

For example, with a limit of two a counted write and an empty model lookup
fit. If the lookup finds a model and needs a third call to fetch it, the
transaction fails with `statement_count_limit` before that call. The
write rolls back and no pending result is published.

The request and signed reply retain the 32 MiB envelope ceiling. Embedded plans
retain their independent canonical plan ceilings, and each row batch retains
its 4,096-row/4 MiB input ceiling. Opaque plan-byte hex strings may use the
envelope budget; decoded plan strings and scalar values still retain their own
1 MiB ceiling. Hex framing consumes envelope bytes: a plan near its standalone
limit may not fit in an envelope. One answer row/document counts as an item;
count, exists and matched answers each count as one. A failed
reply does not consume the successful-data byte budget, allowing a small caller
budget to receive a diagnostic. Diagnostics remain capped at 65,536 bytes.

### Replies and failure vocabulary

Before admission establishes a request binding, the server returns a signed
`typebridge.query-remote-failure/v3` payload with structured `category`, `code`,
`message`, `path`, and typed `details`. Its `request` is null; `nonce` is null or
uses the staged nonce grammar. `decode_signed_staged_failure` verifies the
advertisement and signing key before decoding this bounded refusal. It cannot
be used as a request-bound execution outcome.

The unsigned payload has required `format`, `nonce`, `request`, `outcome` and
`answers`. Its format is `typebridge.query-remote-response/v3`; `request` is the
exact request fingerprint digest, and the nonce must equal that request's. A successful outcome is
`{"kind":"committed"}`. A failed outcome is
`{"kind":"failed","diagnostic":SDK_DIAGNOSTIC_JSON}` and has `answers:[]`.
No partial answers escape a rejected or indeterminate transaction. A successful
read transaction is closed, with `committed` denoting a final successful stack;
execution does not try to commit a TypeDB read transaction.
Opening a read or write transaction on a missing database reports
`database_not_found` on both direct and proxy routes.

The public authoring outcome is non-exhaustive and uses the existing
`SdkExecutionDiagnostic`, not a second failure model. Failure details follow the
SDK diagnostic vocabulary: version, category (the code's table category),
code, message, path and typed details. Typed failure details (`retry_safe`,
`phase`, `provider_code`, `rejection`, `lock_kind`, `annotation`, and the staged index in
the path) join this same vocabulary when present; the released codes stay as
they are. The C ABI carries the same typed failure details. The client rebuilds the typed failure from these signed details
only when they name a complete, consistent failure in the closed vocabulary, so
a refusal over the proxy is typed exactly as the same direct commit would be.
`commit_outcome_unknown` remains indeterminate; a failed outcome alone never
implies a safe retry. `retry_safe` means repeating the whole transaction cannot
duplicate a commit. Safe to retry does not mean likely to succeed: deterministic
type-inference, validation, and constraint rejections fail again unchanged. SDK messages stay implementation-owned static text during
authoring. Authentication precedes interpretation of their bounded host-JSON
wire projection, which does not weaken the in-memory SDK diagnostic contract.

Committed answers have exactly one entry per plan, in stack order:

| Answer | Shape |
| --- | --- |
| rows | `{"kind":"rows","rows":[[REMOTE_VALUE,...],...]}` |
| documents | `{"kind":"documents","documents":[{"field":REMOTE_FIELD_VALUE},...]}` |
| count | `{"kind":"count","value":1}` |
| exists | `{"kind":"exists","value":true}` |
| matched | `{"kind":"matched","value":2}` |

Read rows and write/rows select rows or documents according to their output;
count/exists require their corresponding answer. Write/matched requires matched.
Widths, document keys, instance identity/type shape, total items and byte budgets
are checked against the stack. Remote values retain V1's tagged thing
(`iid`, `type_id`), attribute (`type_id`, `value`), value (`value`) and absent
forms. Remote field values are tagged scalar (`value`), list (`values`) or
absent. Successful byte and failed-diagnostic byte ceilings are checked using
borrowed authenticated payload fragments before allocating owned evidence.

### Fingerprint and signature

The request uses the same framed SHA-256 algorithm as plan fingerprints, with
domain `typebridge.query.remote-request`, canonicalization
`typebridge.query-remote-request/v3`, no semantic profile and the complete
canonical request bytes. This binds all plans, rows, limits, times, kind,
advertisement and nonce.

Replies use the unchanged `typebridge.query-remote-signed-reply/v1` outer object:
`advertisement`, `format`, `key`, `key_id`, `payload`, `signature`. Advertisement
is its digest; key is 32-byte Ed25519 public-key hex; signature is 64-byte hex.
Key ID is SHA-256 of `UTF8("typebridge.query.remote-reply-key-id/v1")`, a zero
byte and the raw public key. Let U be the canonical outer object with signature
omitted, including the complete staged payload. Sign the 32-byte SHA-256 digest of
`UTF8("typebridge.query.remote-reply-signature/v1") || 0x00 || U` using Ed25519.
The receiver supplies the trusted public key, checks its advertisement binding,
authenticates the outer envelope and only then interprets/correlates the staged
payload. Unknown fields/tags and noncanonical reconstruction are refused.

Rust's genuine Ed25519 golden fixtures are in
`type-bridge-core/crates/contract/tests/fixtures/query-remote/`: advertisement,
request, request fingerprint, committed reply and failed reply. Archived envelope and plan fixtures remain byte-for-byte unchanged.

### Replays and unknown outcomes

The server keeps no replies. `POST /v3/staged` authenticates the transport,
decodes against the advertisement, checks freshness, authorizes the write and
runs plan policy; it then reserves the request's nonce for the request's whole
lifetime, executes once, signs and replies. The same bytes again never execute
again: a read is refused with `query_remote_replay`, and a write answers
`commit_outcome_unknown`, because its first copy may have committed. Every
other signed refusal applied nothing.

A lost or unverifiable write reply leaves the commit outcome unknown. The
application reconciles by reading the database, as after a lost direct commit.
For a read, the same transport failure reports `provider_operation_failed`.
A server restart forgets spent nonces, and its executor epoch and
advertisement change, so a request bound to the old advertisement is refused.
TypeBridge reports the outcome; retries, locks and concurrency limits are the
application's policy.


## Explaining a plan

Python model steps return an `ExecutionProgramExplanation` from
`plan.explain()`. Its text includes provider statements and hydration
templates in dispatch order. A TypeScript plan's `explain()` also returns an
`ExecutionProgramExplanation`, with a `PlanExplanation` for each bound step.
Rust describes an individual plan with a typed `PlanExplanation`. The C ABI
explains a statement of steps with `type_bridge_plan_step_explain`. It
returns the core's text as owned UTF-8 bytes, with provider statements in
dispatch order separated by blank lines. A hydration template stands in for
the IIDs obtained at execution. All four use the execution lowerer and
renderer, without provider IO. A plan with declared inputs needs bound rows.
Explanation can fail with the same lowering or resource-limit diagnostic as
staging.

Given payload cells are omitted. Regex literals and correlation guards inlined
from those cells use `<input:column>` placeholders. Embedded plan
constants are shown exactly as execution sends them. In `PlanExplanation`, the
`fingerprint` is a shape fingerprint: it uses the same canonical encoding
with `given_rows` omitted, domain `typebridge.query.plan-shape`,
canonicalization `typebridge.query-plan-c14n/v3`, SHA-256 and no outer
semantic profile.
It omits Given payload values, while retaining embedded literal operands, and differs from the real plan fingerprint
used to identify and verify invocations. `given` exposes counts only.

| Member | Shape and meaning |
| --- | --- |
| `fingerprint` | Plan-shape fingerprint excluding Given payloads and retaining embedded literals: `algorithm`, `canonicalization`, `domain`, `digest` |
| `format` | `typebridge.query-plan/v3` |
| `required_capabilities` | Sorted syntax-derived capability strings the receiver must advertise |
| `operation` | Plan terminal object (`rows`, `count`, `exists`, or `write` with `returns`) |
| `bindings` | Dense `id`, provider `variable`, and sorted `possible_types` (`kind`, `label`); scalar bindings have no possible thing types |
| `inputs` | Public declarations: `public_name`, canonical `value_type`, `optional` |
| `given` | `row_count` and `canonical_bytes` of transported rows, including internal snapshot inputs; both zero without inputs |
| `statements` | Complete TypeQL pipelines in provider execution order |
| `read_statements` | Number of provider read statements |
| `write_statements` | Number of provider write statements |

In a step program's bound plan, `statements` shows sort inputs before
the sort and answer reads in their trailing match, including scoped `let`
and function calls. A delete snapshot shows the capture read followed by
the delete pipeline.
These are two statements even though they belong to one plan. Statement counts
reflect execution, so each capture read also consumes the request's read
budget. `given.canonical_bytes` uses the bounded canonical JSON encoder over
the native transported row array; it includes no TypeQL text or column header.
The complete explanation uses that same bounded encoder for its canonical JSON.

The core purchase fixture is `tests/contracts/plan/explain/purchase.json`.
The SDK purchase program has profile-specific `purchase-sdk.*.json` fixtures
beside it, compared exactly in the writes suite. See
[Debugging plans](../guide/debugging.md) for the four SDK examples, host logger
setup and event names.

Model materialization preserves one row per fetch document. Rows with the
same root IID share identity. Conflicting types, attributes or players
cause the whole result to fail before publication. Relation
fetches must list every effective role of the concrete model. Empty ordered
roles can materialize in reads and complete authored write/fetch plans. Writes
validate model evidence before commit. Any populated ordered role is refused with
`query_plan_hydration_ordered_role`, because the current fetch shape carries
neither stored order nor repeated-player ordinals. This limit lifts when a
provider-admitted ordered fetch shape supplies those witnesses.


### Explaining an execution program

The ORM core's `ExecutionProgram` retains an ordered slice of bound plans or
staged plan templates with typed references to preceding answers. Direct and
staged execution consume this same representation. `explain_stack` covers all
selection and hydration plans of a model fetch; `explain_match` uses the typed
terminal's execution adapter. These are core inspection entry points; the
individual-plan explanation remains available through `plan_explain::explain`.
`ProjectedManagerFilterExecutor::explain_on_target` covers all, first, count and
exists, including empty selections and the single-IID fetch path. Its
`explain_compatibility_on_target` counterpart preserves keyword-based manager
reads and subtype/IID associations through their existing read builders.
`ProjectedBatchExecutor::explain_on_target` covers insert, put, update, delete
and returning delete through the same native/proxy preparation owners.
`ProjectedCrudExecutor::explain_single_write_on_target` retains the single-write
inline compiler and its normal batch fallback. Filtered replacement/deletion
use `explain_update_on_target` / `explain_delete_on_target` on the filter
executor. When an explicit statement ceiling lies inside the range of
statements a program can take, so that only some executions exceed it, the
explanation records that ceiling in `possible_statement_limit_refusal`.
A ceiling below the minimum refuses inspection immediately. At or above the
maximum, or with an unset ceiling, the field is absent.
These entry points use already captured target policy without fetching capabilities
or opening a transaction. Before a proxy's staged advertisement is cached,
the program includes `provisional.assumed_query_limits`, a map using the
canonical `QueryLimits::FIELDS` names. These are the requested limits used to
compile this inspection; execution can negotiate a stricter server ceiling.
The limits and their negotiation status are captured together. Once the server
policy is pinned, `provisional` is absent. This status does not enter the program
shape fingerprint. Native returning deletes capture every chunk before
mutating; proxy execution retains its existing capture/delete pairs per chunk.

For a local single-thing delete built with a caller-supplied root IID,
the inspection statement uses `{root_iid_0}` where the provider receives
the checked IID literal. The capture and delete steps share this parameter.
The name also appears in `inlined_inputs`. Changing its value preserves
the inspection shape fingerprint.

Returning deletion by a list of distinct, canonical lowercase IIDs uses the
same literal membership predicate in capture and delete. Inspection uses `{root_iids}` for the whole membership predicate. Narrow
branch-width ceilings group the literal alternatives inside the same statement.
A query that observes an ordinal or another input column keeps its row
correlation. Bound role-player IID predicates inside negation stay inside
their original branch when lowered.

A staged server receives the exact executable plan. In its own traces it
numbers bindable literals and IIDs in statement traversal order, using
`{value_N}` and `{iid_N}`, even when a client sends unmarked values.
A plan constructed directly from a specification or decoded from canonical
bytes has unknown literal origins. Its local explain text, inspection
fingerprint and provider traces apply the same blanket redaction. Locally
built manager plans retain named parameters. Each mark must still resolve
to its original typed operand when inspected. A mismatch switches the whole
statement to blanket redaction.

The separate program JSON has `format` equal to
`typebridge.execution-program-explanation/v1`, a shape `fingerprint`, ordered
`steps`, `read_statements` / `write_statements` ranges, and the
statement's `lints` when it has any ([Lints](#lints)). A range is
`{"min":0,"max":2}`; a null maximum means no static upper bound. The ranges
describe the statements sent on successful calls through declared control flow.
An execution error may stop earlier; error prefixes are outside these bounds.
Single and filtered mutations share their initial request/statement admission
with execution. Returning deletion also shares selection and capture admission.
Inspection does not predict provider answers or later conditional, cancellation,
deadline or response-budget failures.
A bound step contains the existing per-plan explanation, including exact
rendered statements and value-free input sizes. `statement_kinds` identifies each
physical read/write in that list. Its snapshot capture precedes
its mutation.

A bound or physical-provider step lists the names of inlined Given columns and
local caller parameters in `inlined_inputs`. Explanation and provider TRACE
display a placeholder at the typed position where execution emits each value.
A comparison or write value supplied through Given stays in its original cell.
A literal-transport comparison, write field or reference key uses a local
parameter. A fixed root, probe or player IID uses a local parameter on either
transport. Changing any of these caller values preserves the inspection
fingerprint. Authored constants remain visible in client-side explanations.
The signed request carries the exact values required for execution.

A split typed-model or manager read can include a `deferred_program` step
whose `template.kind` is `iid_hydration`. Its `source_plan` and
`source_column` identify an earlier selection. The `{hydration_iids}`
placeholder stands for the match stage that restricts one fetch to its
selected IIDs. Each partition has a read range of `{"min":0,"max":null}`.
Empty partitions skip the fetch. A larger selection can require several
bounded reads in the same transaction. The fingerprint and TRACE template
stay stable across changes to the selected IIDs and their count.
A cached proxy advertisement determines whether inspection shows these
templates or the peer's static fetch program.

A `result_template` contains the trusted unbound plan and typed source-slot
references. Runtime `given.row_count` and `given.canonical_bytes` are null,
with the authored `template_rows` reported separately. It does not claim that
runtime IIDs, transport expansion or concrete TypeQL are known before the
source answer. Binding and rendering use the existing staged input binder and
execution renderer. Given payload cells and substituted dummy provider answers
are not inserted into the template; embedded literal operands remain as above.

Native CRUD programs retain their existing control-flow owner. `guard` steps
validate evidence before further dispatch. `conditional` steps contain both
possible branches and a `known` field: null means provider evidence is needed,
so those statements **may** be sent. A `scope` gives nested result references
local zero-based identities. A `deferred_program` describes the native write
builder's field/type/reference shape and statement bounds when lookup evidence
must arrive before that builder can choose its plans. Its body is not rendered
using invented IIDs. The `type_bridge.plan.program` TRACE event uses this same
inspection. Each prepared execution call emits one complete program, including
guards and conditional diagnostics. Inspection itself emits no trace events.
Given payload values are omitted as described above; inspection failures do not
change execution outcomes.

Native returning manager deletion shares preparation and phase splitting with
inspection: all capture reads
precede every mutation, with capture proof validation between those phases.
Each `provider_statement` identifies its physical `statement_kind` (`read` or
`write`) and carries the source plan's metadata with just that dispatch's text
and input sizes. The source plan's terminal can still be a returning write when
the physical statement is its capture read. The returning executor and the
explanation share the phase splitter; treating these chunks as independent
snapshot/delete pairs would describe a different order.

Program fingerprints cover the concrete ordered plan and dependency/control-flow
layout. They exclude Given payload values and measured transport sizes, but
retain embedded literals, the number and order of chunks, per-row ordinal and
field/type layouts, reference locations, and the `target_iid_present` /
`iid_present` flags in deferred reference builders. Batch size, IID presence,
key/reference shape and policy-dependent splitting can therefore change the
fingerprint; payload sizes can also change it when they force a different
split. It is a
fingerprint of the prepared program layout, not a batch-size-independent query
family identifier. This retains the distinctions needed to describe the actual
builder and schedule rather than collapsing different programs. They use
`typebridge.execution-program-shape` with
`typebridge.canonical-json/v1`. They are distinct from invocation fingerprints
and do not replace any existing canonical plan, request or reply identity.

The structured JSON values inside steps use these discriminators:

| Member / `kind` | Fields and meaning |
| --- | --- |
| condition: `reference_identity_evidence` | `on_failure` requires refusal before further dispatch. |
| condition: `references_resolved_exactly_once` | `source_steps` identifies the required reference lookups. |
| condition: `candidate_intersection_empty` | `source_steps` identifies full-match probes; true chooses allocation, false uses their common candidates. |
| condition: `target_identity_present` | `source_step` identifies an optional identity source; absent identity skips its dependent target pieces. |
| dependency: `target_identity` | `source_step` and `input` identify the source identity and receiving IID input. |
| dependency: `candidate_intersection_iids` | `source_steps` and `input` identify candidate probes and the receiving input. |
| template: `resolved_reference_write` | `operation`, type/field/key/role shape, per-row presence/type layout, `lookup_outputs` and `reference_locations` describe the builder after reference resolution. |

Step identities are zero-based within their enclosing scope. A result template's
read/write counts describe one valid instantiation. Binding an empty required
source refuses with `query_stage_result_ref_missing` before dispatch. This error
prefix is outside successful-call counts; unresolved references alone do not
lower the template's statement minimum.
Native target pieces whose absence is an allowed no-op use an explicit
conditional; required target pieces remain unconditional on successful paths.

### Plan bytes of a statement

A built statement also gives the canonical bytes of each plan it runs, in
execution order, without a connection: Python `plan.plan_bytes()` and
TypeScript `plan.planBytes()` return one byte string per plan, Rust
`IntoPlan::plan_bytes` returns `Vec<Vec<u8>>`, and C
`type_bridge_plan_step_plan_bytes(p, steps, count, result, &bytes, &d)`
returns one plan per line, each line ending in a newline. Each plan is the
bounded canonical JSON of `typebridge.query-plan/v3`, caller values
included. The same statement with the same values gives the same bytes in
every SDK. They are the bytes a plan capture build (the test-only
`--cfg type_bridge_test_plan_capture`) records for each plan it
dispatches. The writes suite compares each SDK's bytes for the shop
scenarios against the core's recordings.

The number of plans a statement runs and their shapes are not a stable
contract between releases: a later release may split a read into other
plans, change a fetch or its row cap, or record other digests and
capabilities. Use the bytes to compare two builds of the same library, for
example one SDK against another or a statement against its recording, not
to pin a statement's plans across an upgrade.


## Registry-backed ORM managers

Rust dynamic and handwritten entity/relation managers expose `from_registry`
constructors. They retain the registry and descriptor `Arc`s and build native
plans under installed schema authority. Missing authority refuses with
`manager_plan_authority_unavailable` before provider work. Projected CRUD caches
its private manager registry once per installation; schema-less installations
reconstruct authority there, while their public typed-read registry continues
to refuse with `schema_authority_required`.

Handwritten `delete_returning` and `delete_many_returning` use the same internal
capture/delete/proof orchestration as projected and dynamic managers. They
materialize models before commit, preserve input order, omit missing IIDs and
run lifecycle hooks after commit. A failure leaves an owned operation rolled
back or a borrowed transaction rollback-only.

Native batches keep one sparse event matrix and one transaction. Relation
insert misses are grouped only by first role and concrete player type, so each
skeleton has a resolved player. Relation Put uses its existing key prerequisite:
hits retain their IIDs and replace players; misses insert with their players.
Entity Put and homogeneous relation hit/miss batches retain their statement
counts. A mixed relation Put adds one mutation group, plus any additional first
role/type miss groups, within the same client request and transaction.

A manager or projected batch runs in one transaction but can take several
statements:

- A batch whose rows name more than 64 IIDs (their own and their players')
  runs at most 64 rows to a statement, and a batch past another limit of one
  statement is cut into several. A row too wide for one statement runs in
  pieces.
- A replacement batch of a Rust dynamic manager (`update_many_and_get_exact`)
  runs one statement per row when a row changes an `@unique` value, two rows
  name one IID, or a row refers to a thing of its own type.
- In the same replacement batches, rows that give different keys run in
  separate statements. Rows are grouped only into consecutive runs: rows
  that give, omit, then give a key are three statements; ordered give, give,
  omit they are two.
- A partial update batch of a Rust manager (`EntityManager::update_many`)
  that mixes rows named by IID and by key, changes an `@unique` value, or
  names one IID twice runs its rows one after another, as stages of one
  statement while they fit.

None of the key splitting applies to SDK (projected) batches: their update
keys are empty, so only the size limits of the first item split them.

TypeDB checks `@key` and `@unique` after each write stage, not at commit,
and refuses a clash with `CNT9`; the whole batch then rolls back. Two rows
that swap values in one stage succeed. Across stages or statements a row can
take a value only after the row holding it has given it up, so a swap meets
`CNT9`: rows 0 and 129 of a 130-row batch, an `@unique` swap in a Rust
manager batch, or a key swap with a row that omits its key between the two
rows. Moving b to a fresh value and then a to b's old one succeeds only in
that order. So a swap's outcome can depend on row order. The caller chooses
the batch.

Nonliteral IID predicates nested under negation additionally require
`query.pattern.negated-given-iid`. The frozen `typedb-3.13.6/v1` profile
admits this capability. Providers without it refuse the plan with
`query_plan_negated_given_iid_unsupported` before dispatch. Positive and optional IID predicates,
and canonical literal IID filters used by managers, retain their lowering.

The shared `PlanBuilder::by_iid_input` matches a thing using a declared IID
input. `PlanBuilder::build_staged` finalizes the ordinary plan with invocation
templates and `StagedResultRef` metadata. Referenced cells are absent in those
templates; validating the complete stack proves their earlier source columns.

### Execution budget scopes

| Scope | Measurement | Execution path |
| --- | --- | --- |
| `answer_stream` | Provider answers consumed | Native stream or staged answers |
| `assertion_evidence` | Diagnostic evidence retained | Migration assertions |
| `authenticated_snapshot` | Authenticated response bytes | C remote query |
| `batch_execution` | Cumulative usage across the batch, including request and reply bytes on one ledger | Projected batch executor |
| `batch_input` | Logical batch admission | Projected batch |
| `caller_reply` | Signed reply bytes under a caller-specific ceiling | Proxy client |
| `crud_execution` | Cumulative projected CRUD usage | Projected CRUD executor |
| `deletion_request` | Encoded deletion request | Returning manager |
| `embedded_plan_hex` | Hexadecimal plan bytes before decoding | Staged plan decoder |
| `fetch_documents` | Fetched documents used for hydration | Native result hydration |
| `filter_input` | Encoded filter request | Projected manager |
| `http_reply` | HTTP response body | Proxy client |
| `http_request` | HTTP request body, including framing | Staged or raw HTTP collector |
| `model_fetch_group` | Statements for a group of model fetches | Staged model execution |
| `provider_connection` | Provider connection and version evidence | Native connection |
| `provider_request` | Encoded provider request | Native manager |
| `provider_statement` | Provider statement dispatches | Native or staged execution |
| `raw_reply` | Encoded raw answer bytes | Raw executor or proxy |
| `read_statements` | Read statement admission | Staged decoder |
| `signed_reply` | Encoded signed reply | Staged transport |
| `staged_model_stack` | Nested model execution | Staged model executor |
| `staged_request` | Encoded staged request | Staged decoder |
| `statement_split` | Rows or bytes of one indivisible unit or plan | Batch splitter |
| `write_statements` | Write statement admission | Staged decoder |

A positive correlated Given IID uses `{input_iid_N}`, where `input` is the
public column name and `N` is its zero-based distinct branch index.
`inlined_inputs` lists the expanded placeholder names. Negated Given IID
predicates keep the original scoped comparison to the Given column. Their
statement size is independent of the number of supplied identities.
