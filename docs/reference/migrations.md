# Migration history and journal format

A migration history is a directed acyclic graph of immutable canonical
manifests stored as files in one directory. Each manifest moves the managed
schema from an exact source state to an exact target state. A companion
TypeDB database, the journal, records which manifests a database applied.
Every reader replays and re-encodes every manifest; nothing is trusted from
bytes alone. This document specifies the manifest formats, the history rules,
the three-way merge, merge and rebase of divergent histories, the journal and
the semantics of the `type-bridge migration` commands, precisely enough for
another implementation to read and write compatible manifests, histories,
bundles and journals. [Interoperability](#interoperability) lists what only
the reference engine defines.

Canonical JSON, fingerprints and the type, attribute and role spellings are
those of the [query-plan wire format](query-plan.md#canonicalization-and-fingerprint).
Identifiers in `code` are exact. A refusal is named by its stable diagnostic
code.

| Term | Meaning |
| --- | --- |
| declared schema | The set of atomic schema facts compiled from Split-YAML. |
| managed state | The fingerprints that identify one declared schema in one managed scope under one semantic profile. |
| genesis | The declared schema every parentless manifest starts from: the empty schema, or the adopted genesis. |
| head | A manifest with no children. |
| applied set | The manifests a database's ledger records as applied and not rolled back. |
| frontier | The maximal elements of the applied set. |
| arm | A single-parent migration that brings one head to the merged schema. |
| join | A step-free v2 manifest whose parents are a merge's arms (or heads). |

## Files and layout

- The history directory is the workspace's `migrations.directory`, relative
  to the workspace root and confined to it.
- A manifest is a regular file `<name>.tbmigration.json` directly in that
  directory, where `<name>` equals the manifest's `id.name`
  (`migration_discovery_filename_manifest_mismatch`; an empty stem is
  `migration_discovery_empty_stem`).
- Discovery reads entries in file-name order and refuses a subdirectory
  (`migration_discovery_nested_authority`), any non-regular entry
  (`migration_discovery_non_regular_entry`) and a non-UTF-8 file name
  (`migration_discovery_non_utf8_filename`). Other file names are ignored.
- Files that are not manifests: `<name>.typeql` previews (see
  [Previews](#previews)), `adopted-genesis.typeql`, the authoring lock
  `.typebridge-authoring.lock`, and authoring inputs such as backfill and
  data-step intents. Manifests never name a file.
- Ceilings: 16 MiB per manifest (`migration_discovery_file_oversized`),
  65,536 directory entries (`migration_discovery_entry_limit`), 256 MiB of
  manifest bytes per history (`migration_discovery_history_limit`).

## Manifest v1

### Root object

A manifest is canonical JSON. Unknown members, duplicate keys and missing
required members are refused.

| Member | Shape |
| --- | --- |
| `format` | Exactly `"typebridge.migration/v1"`. |
| `id` | `{"app_label":L,"name":N}`. |
| `parents` | Identities, sorted, duplicate-free; may be empty. |
| `contract` | Codec, canonicalization, delta IR and the two profile bindings. |
| `fingerprints` | `{"plan":F,"source":STATE,"target":STATE}`. |
| `managed_scope` | `{"id":S,"profile":{"fingerprint":F,"id":"typebridge.managed-scope/exclusive/v1"}}`. |
| `required_capabilities` | Sorted strings: the union of the steps' and the source schema's capabilities. |
| `resources` | Exactly `[]`. |
| `safety` | `{"classification":C,"reversible":B}`. |
| `steps` | Ordered step array; empty only for bridges (and joins, v2). |
| `legacy_parents`, `legacy_applied_set` | Only on the legacy-frontier bridge. |
| `profile_bridge` | Only on the profile bridge. |

The bridge members are omitted when absent; every other member is present
even when empty.

### Identity, names and ordinals

- Identity is the pair `(app_label, name)`, never joined by a delimiter. Both
  are 1 to 255 bytes of `[a-z0-9_-]`; `app_label` starts with `[a-z]`, `name`
  with `[a-z0-9]` (`invalid_migration_identity_component`). Identities order
  by `app_label`, then `name`, bytewise. Text renders an identity as
  `app_label/name`.
- Identity is not derived from content. A history with one identity twice is
  refused (`migration_discovery_duplicate_id`); a journal detects changed
  bytes under a known identity by its checksum.
- Authoring refuses a history holding another application's identity
  (`migration_generation_foreign_app_label`).
- Authored names are `NNNN_<base>`: four or more decimal digits, `_`, then
  the base name. `NNNN` is one more than the largest leading ordinal of any
  manifest in the history; names without a `digits_` prefix do not count.
  Ordinals never decide execution order.

### Contract and profile bindings

```json
{"canonicalization":"typebridge.schema-c14n/v2","codec":"typebridge.canonical-json/v1","delta_ir":"typebridge.schema-delta/v1","lowering_profile":{"fingerprint":F,"id":"typedb-3.13.6-schema-lowering/v1"},"semantic_profile":{"fingerprint":F,"id":"typedb-3.13.6/v1"}}
```

- The three version strings are exact (`migration_manifest_contract_mismatch`).
- `semantic_profile` is the TypeDB semantic profile the manifest was verified
  under; `lowering_profile` is its provider lowering profile. Known profiles:
  `typedb-3.13.6/v1` and the retired `typedb-3.12.1/v1`, which is replayed only
  as an ancestor of a profile bridge. A reader replays each manifest under the
  profile it names.
- Readers recompute both binding fingerprints; a different binding fails the
  byte comparison of [Canonical bytes](#canonical-bytes-and-checksum).

### Fingerprints and states

Every fingerprint is `{"algorithm":"sha256","canonicalization":C,"digest":H,"domain":D}`,
plus `"semantic_profile":P` exactly when a profile is bound; `H` is 64
lowercase hex digits of

```text
SHA-256( UTF8("typebridge.fingerprint/v1") || 0x00
       || frame(UTF8(D)) || frame(UTF8(C))
       || (0x01 || frame(UTF8(P)))   when a profile is bound, else 0x00
       || frame(BYTES) )
frame(x) = u64be(byte length of x) || x
```

where `BYTES` is the canonical JSON of the object below.

| Fingerprint | `D` | `C` | `P` | `BYTES` |
| --- | --- | --- | --- | --- |
| `declared_identity` = STATE `managed_declared_identity` | `typebridge.schema.managed-declared-identity` | `typebridge.managed-declared/v1` | none | `{"facts":[FACT…],"format_version":1,"managed_scope":SCOPE,"required_capabilities":CAPS}` |
| `resolution_identity` = STATE `declared_identity` | `typebridge.schema.declared-identity` | `typebridge.schema-canonical-json/v1` | none | `{"facts":[FACT…],"format_version":1,"required_capabilities":CAPS}` |
| `semantics` = STATE `managed_semantic_schema` = step `source_semantics`/`target_semantics` | `typebridge.schema.managed-semantic` | `typebridge.managed-semantic/v1` | the semantic profile | the semantic view below |
| `fingerprints.plan` | `typebridge.migration.plan` | `typebridge.migration-plan/v1` | none | `{"steps":STEPS}`, exactly the manifest's `steps` |
| step `delta_fingerprint` | `typebridge.migration.schema-delta` | `typebridge.schema-delta/v1` | none | the step's `delta` |
| assertion `plan_fingerprint` | `typebridge.query.migration-assertion` | `typebridge.migration-assertion/v1` | none | the step's `plan` |
| backfill `plan_fingerprint` | `typebridge.migration.backfill` | `typebridge.migration-backfill/v1` | the plan's `managed_semantics` profile | the step's `plan` |
| `contract.semantic_profile.fingerprint` | `typebridge.schema.semantic-profile` | `typebridge.semantic-profile/v1` | none | `{"id":P,"key_owns_default":CARD(1,1),"owns_default":CARD(0,1),"plays_default":CARD(0,unbounded),"relates_default":CARD(0,1)}` |
| `contract.lowering_profile.fingerprint` | `typebridge.schema.lowering-profile` | `typebridge.schema-lowering-profile/v1` | the lowering profile id | the frozen lowering-registry document |
| `managed_scope.profile.fingerprint` | `typebridge.schema.managed-scope-profile` | `typebridge.managed-scope-profile/v1` | none | `{"internal_facts":"excluded","non_internal_facts":"managed","profile_id":"typebridge.managed-scope/exclusive/v1"}` |

`FACT…` is every fact of the declared schema in [fact-identity
order](#facts); the exclusive scope manages every declared fact. `CAPS` is
the declared schema's `required_capabilities`, `SCOPE` the manifest's
`managed_scope`, and `CARD(n,m)` is `{"kind":"cardinality","max":"m","min":"n"}`
with `"unbounded"` for no maximum.

The **semantic view** is

```json
{"facts":[{"id":FACT_ID,"value":SV}…],"format_version":1,"managed_scope":SCOPE,"required_capabilities":CAPS,"semantic_profile":P,"semantic_profile_fingerprint":F,"timezone_policy":"typedb-iana-2024a/v1"}
```

with `F` the semantic-profile binding fingerprint and entries in `FACT_ID`
order. Each declared fact gives one entry:

- a `card` annotation on owns, relates or plays equal to the subject's
  effective default (owns `0..1`, owns with `key` `1..1`, relates `0..1`,
  plays `0..unbounded`) is `{"kind":"materialized_cardinality","value":{"cardinality":CARD,"subject":SUBJ}}`;
- a `range` with `datetime_tz` bounds is `{"kind":"time_zone_range","value":{"lower_utc_nanoseconds":K|null,"subject":SUBJ,"upper_utc_nanoseconds":K|null}}`,
  and `values` of `datetime_tz` is `{"kind":"time_zone_values","value":{"subject":SUBJ,"utc_nanoseconds":[K…]}}`
  (`K` sorted numerically, duplicates kept);
- any other fact is `{"kind":"direct","value":FACT}`.

Every owns, relates or plays fact with no `card` annotation adds an entry
with id `{"kind":"annotation","value":{"kind":{"kind":"card"},"subject":SUBJ}}`
and a `materialized_cardinality` value holding the effective default. `K` is
a decimal `i128` string of nanoseconds since 0000-03-01T00:00:00Z: the
proleptic day count of the local date (1970-01-01 is day 719468) times
86,400×10⁹, plus the local time of day in nanoseconds, minus
`effective_offset_seconds`×10⁹.

The binding fingerprints are constants per profile:

| Binding | Digest |
| --- | --- |
| managed scope `typebridge.managed-scope/exclusive/v1` | `833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74` |
| semantic `typedb-3.13.6/v1` | `4c6420b8f04f41f45e0f22157037ebdc1fbff65400e6e8294fb25da0780d1ec6` |
| semantic `typedb-3.12.1/v1` | `ac7e4d41e9123690a302ca8d25ae20dd6fb44a6cde078d2ac155d2b2056d7308` |
| lowering `typedb-3.13.6-schema-lowering/v1` | `ca44485552f75206a9acb6ea8620dd2c3e0b93a3ade797a5557f0f94076906e7` |
| lowering `typedb-3.12.1-schema-lowering/v1` | `ef069661a00d66d3804d7440fa867d8d8c08f6c2f9bbc1bdd7a0505684e249d2` |

The lowering-registry document itself is pinned, for 3.12.1, in
`type-bridge-core/crates/schema-migration/tests/fixtures/typedb-3.12.1-schema-lowering-v1.json`;
the 3.13.6 document differs only in `id`, `semantic_profile` and
`provider_version`. A writer may treat the lowering digests as constants.

A parentless manifest starts at the genesis state; any other at its first
parent's target state. The target is the state after every step. Declared
schemas are not stored: a reader rebuilds a manifest's source schema by
replaying the history, so one manifest cannot be verified alone.

### Steps

Each step has a closed `kind`: `schema_delta`, `assertion`, `backfill` or
`data` (`migration_manifest_unknown_step_kind`). Step identities are unique
within a manifest and follow the identity grammar with a leading letter.
Every step `contract` except a data step's is derived from its body; a reader
rebuilds it and refuses a difference (`migration_manifest_step_contract_mismatch`
and the per-kind codes). Common contract members: `id`, `recovery`
(`"operator_required"`), `retry` (`"never"`), `required_capabilities`,
`source_semantics`, `target_semantics`.

**schema_delta** is `{"contract":{...,"delta_fingerprint":F,"reverse":DELTA?},"delta":DELTA,"kind":"schema_delta"}`.
`delta_fingerprint` has domain `typebridge.migration.schema-delta` and
canonicalization `typebridge.schema-delta/v1`. A `reverse` must be exactly the
operation-wise inverse of `delta`: operations reversed, each inverted, source
and target swapped (`schema_delta_step_inverse_mismatch`).

A `DELTA` is `{"format":1,"operations":[...],"required_capabilities":[...],"source":STATE,"target":STATE}`,
with `STATE` = `{"declared_identity":F,"format":1,"managed_declared_identity":F,"managed_semantic_schema":F,"required_capabilities":[...],"scope":SCOPE,"selection":[...]}`.

| Operation | Shape | Inverse |
| --- | --- | --- |
| define | `{"facts":[FACT,...],"kind":"define"}`, nonempty, sorted by fact identity | undefine each fact, last first |
| redefine | `{"expected":FACT,"kind":"redefine","replacement":FACT}`, same identity, different payload | redefine back |
| undefine | `{"fact":FACT,"kind":"undefine"}` | define the fact |

A `FACT` is `{"kind":K,"value":P}`; its exact members are in [Facts](#facts).

Only `value`, `owns`, `relates`, `annotation`, `function` and `struct` facts
can be redefined. A delta cannot express struct changes, a function
redefinition (remove it in one migration and add it in the next), function
metadata changes, or undefining and redefining one identity at once. The
operations of every schema step must equal the [canonical dependency
plan](#dependency-plan) the reader computes from the step's source and
target (`migration_manifest_dependency_plan_mismatch`). A STATE's
`selection` lists the identities (`FACT_ID`) of every fact of the declared
schema at that state, in fact-identity order; the exclusive scope selects
every declared fact, so the empty schema selects `[]`.

**assertion** is `{"contract":{...,"plan_fingerprint":F},"expected":"no_rows","kind":"assertion","plan":ASSERTION_PLAN}`.
Assertions guard conditional schema work and immediately precede the schema
step they cover (`migration_manifest_orphan_assertion`,
`migration_manifest_assertion_before_data`,
`migration_manifest_assertion_before_backfill`). Their number and plans equal
the verifier-derived requirement exactly (`migration_manifest_missing_assertion`,
`migration_manifest_extra_assertion`, `migration_manifest_assertion_plan_mismatch`).
The contract adds capability `migration.conditional-resolution`; source and
target semantics are equal. See [Assertion derivation](#assertion-derivation).

**backfill** is `{"contract":{...,"plan_fingerprint":F,"reverse":R?},"kind":"backfill","plan":BACKFILL_PLAN}`.
The plan is a closed copy-attribute program (owner, source, destination,
partition key, batch rows, conflict rule, mode, optional reverse) bound to the
managed semantics of the intermediate schema it runs at
(`migration_manifest_backfill_schema_mismatch`). Its owner and attributes
exist and are owned there and the partition attribute is a key. New plans use
plan format 2; format 1 is historical only.

**data** is `{"kind":"data","step":{"forward":PROGRAM,"id":ID,"reverse":PROGRAM}}`,
with `reverse` omitted when there is none and no `contract`. A `PROGRAM` is
`{"kind":"plan","plan":QUERY_PLAN_V3}` (no invocation inputs; it decodes
against the intermediate schema and binds its managed semantics,
`migration_data_plan_schema_mismatch`), `{"kind":"typeql","text":T}`
(nonempty) or `{"kind":"user","step_id":ID}`. TypeQL text is covered by the
checksum; a user program names a registration and its code is not covered.

Backfill and data steps never change the schema. Each schema step chains from
the previous step's target (`migration_manifest_step_chain_mismatch`).

### Facts

Shared shapes: `T` = `{"kind":"entity"|"relation"|"attribute","label":L}`,
`R` = `{"declaring_relation":L,"label":L}`, `A` (attribute) and `NAME`
(function or struct) are bare label strings, and `VT` is one of `string`,
`long`, `double`, `boolean`, `date`, `datetime`, `datetime_tz`, `decimal`,
`duration`.

| `K` | `P` |
| --- | --- |
| `type` | `{"id":T}` |
| `sub` | `{"id":{"subtype":T,"supertype":T}}` |
| `value` | `{"id":A,"value_type":VT}` |
| `owns` | `{"collection_mode":"ordered_list","id":{"attribute":A,"owner":T}}`; `collection_mode` is omitted when unordered |
| `relates` | `{"collection_mode":"ordered_list","id":{"relation":T,"role":R},"specializes":R}`; `specializes` always present, `null` when the role specializes none; `collection_mode` as for owns |
| `plays` | `{"id":{"player":T,"role":R}}` |
| `annotation` | `{"id":{"kind":AK,"subject":SUBJ},"value":AV}` |
| `function` | `{"body":S,"id":NAME,"signature":{"parameters":[{"name":L,"type_ref":TR}…],"returns":RET}}` |
| `struct` | `{"fields":[{"name":L,"optional":B,"value_type":VT}…],"id":NAME}` |

`TR` is `{"kind":"value","value":VT}` or `{"kind":"schema","value":L}` (a
`VT` spelling is always the value form). `RET` is `{"elements":EL,"kind":"scalar"}`
(one element object), `{"elements":[EL,EL,…],"kind":"tuple"}` (two or more) or
`{"elements":[EL,…],"kind":"stream"}`, with `EL` = `{"optional":B,"type_ref":TR}`.
Parameters, return elements and struct fields keep declaration order; `body`
is the function's TypeQL body verbatim (non-empty, not trimmed). `SUBJ` is
`{"kind":"type"|"sub"|"value"|"owns"|"relates"|"plays"|"function","value":ID}`
with `ID` that fact's identity.

| Annotation | `AK` | `AV` | Subjects |
| --- | --- | --- | --- |
| abstract | `{"kind":"abstract"}` | `{"kind":"presence"}` | type, relates |
| independent | `{"kind":"independent"}` | presence | attribute type |
| key, unique | `{"kind":"key"}`, `{"kind":"unique"}` | presence | owns |
| distinct | `{"kind":"distinct"}` | presence | owns, relates |
| card | `{"kind":"card"}` | `{"kind":"cardinality","value":{"kind":"cardinality","max":M,"min":N}}` | owns, relates, plays |
| regex | `{"kind":"regex"}` | `{"kind":"regex","value":S}` | value, owns |
| range | `{"kind":"range"}` | `{"kind":"range","value":{"lower":CV,"upper":CV}}`, an absent bound `null` | value, owns |
| values | `{"kind":"values"}` | `{"kind":"values","value":[CV…]}` | value, owns |
| doc | `{"kind":"doc"}` | `{"kind":"doc","value":S}` | type, sub, owns, relates, plays, function |
| meta | `{"key":L,"kind":"meta"}` | `{"kind":"meta","value":{"kind":"string","value":S}}` | as doc |

`N` and `M` are canonical decimal `u64` strings, `M` `"unbounded"` without a
maximum, `M ≥ N` and `M ≠ 0`. `CV` is a query-plan scalar. A range has at
least one bound, one domain other than `duration`, and lower < upper;
`values` is non-empty, single-domain and duplicate-free; regex, doc and meta
strings are non-empty. `values` members are ordered by value: strings and
decimals (canonical text) bytewise; longs numerically; doubles by the
unsigned 64-bit pattern; `false < true`; dates by (year, month, day);
datetimes by (date, hour, minute, second, nanosecond); `datetime_tz` by
(local, zone with `utc` < offsets by seconds < named zones bytewise,
effective offset); durations by (negative, months, days, seconds,
nanoseconds).

**Fact-identity order** (`define`, `selection` and every fingerprint view):
first the kind (`type < sub < value < owns < relates < plays < annotation <
function < struct`), then a key tuple compared left to right (not the JSON
member order):

| Kind | Key |
| --- | --- |
| type | (type kind `entity < relation < attribute`, label) |
| sub | (subtype, supertype) |
| value | (attribute label) |
| owns | (owner, attribute) |
| relates | (relation, role) |
| plays | (player, role) |
| annotation | (subject, annotation kind) |
| function, struct | (name) |

A type compares as (kind, label), a role as (declaring relation, label),
labels bytewise, a subject by kind (`type < sub < value < owns < relates <
plays < function`) then key, and an annotation kind by `abstract <
independent < key < unique < distinct < card < regex < range < values < doc <
meta` (meta by key). A `FACT_ID` is `{"kind":K,"value":ID}`.

### Dependency plan

From the step's source `S` and target `G`, refusing differing struct facts
(`unsupported_struct_migration`), a changed annotation on a function present
on both sides (`unsupported_function_metadata_migration`) and a changed
function (`unsupported_function_migration`):

1. `added` = ids(`G`) − ids(`S`), `removed` = ids(`S`) − ids(`G`),
   `redefined` = ids in both whose facts differ.
2. In one schema, fact F requires: sub, its two types; value, its attribute
   type; owns, its owner and attribute types and the attribute's value fact,
   or, when the attribute declares none, every sub fact up to the nearest
   ancestor with a value fact and that value fact; relates, its relation
   type and, when it specializes `R′`, the relates fact of `R′` and every sub
   fact from the relation up to `R′`'s declaring relation; plays, its player
   type and the role's relates fact; an annotation, its subject; a function,
   the type or struct of every schema label in its signature and its body
   references.
3. `order(graph, N)`: restrict to `N` (edges leaving `N` are ignored), take
   strongly connected components each sorted by identity, key a component
   by its smallest member, and emit prerequisite-first, choosing the ready
   component with the smallest key each time.
4. Emit: for each component of `order(graph(G), added)` one `define` of its
   facts, folding into a component holding a function every added annotation
   whose subject is that function (an emptied component emits nothing); then
   for each component of `order(graph(G), redefined)`, each member ascending,
   a `redefine` (`expected` from `S`, `replacement` from `G`); then, over the
   reversed `order(graph(S), removed)`, each member descending, an `undefine`
   of the fact from `S`.

### Assertion derivation

For one schema step (source `S`, target `G`), conditions are derived per
operation `i` in delta order; every condition of a `conditional` operation
is one assertion, in derivation order, and all of a step's assertions
immediately precede it. A conditional `unresolvable` condition refuses
(`migration_manifest_unresolvable_conditional_assertion`). The verifier also
accepts that set interleaved with the resolvable conditions of `destructive`
operations; `make` writes the first. Ids are `<prefix>assert-<i>-<n>`, `n`
counting from 0 within operation `i`: `make` uses no prefix, merge and rebase
the authored delta's id and `-` (`t2-schema-delta-assert-0-0`).

Conditions, by operation:

- define: an annotation whose anchor (the type; the subtype of a sub; the
  attribute of a value; the owner of owns; the relation of relates; the
  player of plays) cannot have source instances (it is neither a source type
  nor a target supertype of one; for `@abstract`, not a source type) yields
  none, any other follows the transitions below; a `sub` whose subtype
  exists in `S` is `unresolvable(subtype_transition_requires_backfill)`; a
  specializing `relates` whose relation exists in both is
  `no_instances(relation, subtypes)`.
- redefine: an annotation follows the transitions; a `value` whose type
  changed is `unresolvable(value_type_conversion_requires_backfill)`; a
  `relates` is `no_instances(old relation, subtypes)`.
- undefine: an annotation whose subject is gone from `G` yields none; a
  `type` is `no_instances(type, subtypes)`; a specializing `relates` as for
  define.
- Transitions: `abstract` added is `no_instances(type, exact)`;
  `independent` removed is `no_orphan_attributes(attribute)`; `key` or
  `unique` added is `unresolvable(key_requires_distinct_owners)` or
  `unresolvable(unique_requires_distinct_owners)`; `card` compares the
  effective cardinalities: on owns a higher minimum is `owns_minimum(1)` when
  it becomes 1, else `unresolvable(owns_minimum_requires_distinct_attributes)`,
  then a lower maximum is `owns_maximum(new max)`; on relates or plays it is
  one `unresolvable(...requires_distinct_...)`; `range` with a new side gives
  `range_lower(subject, lower)` when the lower bound narrows, then
  `range_upper(subject, upper)`; `values` with a new side gives
  `values_narrowed(subject, new set)` when a member was removed or there was
  no set; `regex` with a new side is
  `unresolvable(regex_narrowing_requires_value_regex)`. A conditional
  operation with no condition that is not proven condition-free is
  `unresolvable(conditional_transition_requires_backfill)`.

Each plan is `{"bindings":[{"id":k,"variable":V}…],"expectation":"no_rows","format":1,"managed_semantics":SRC,"outputs":[…],"patterns":[…],"required_capabilities":[…],"witnesses":[…]}`
with `SRC` the step source's managed semantics and sorted outputs and
witnesses. Patterns are `{"binding":k,"include_subtypes":B,"kind":"isa","type_id":T}`,
`{"attribute":k,"attribute_id":A,"kind":"has","owner":k}`,
`{"comparator":C,"kind":"value","left":OP,"right":OP}` (`OP` is
`{"binding":k,"kind":"binding"}` or `{"kind":"literal","value":CV}`) and
`{"kind":"not","patterns":[…]}`.

| Condition | Bindings | Patterns | Outputs / witnesses |
| --- | --- | --- | --- |
| `no_instances(T, s)` | 0 `instance` | isa(0, s, T) | [0] / [] |
| `owns_minimum(O, 1)` | 0 `owner`, 1 `attribute` | isa(0, subtypes, owner); not[has(1, A, 0)] | [0] / [1] |
| `owns_maximum(O, m)` | 0 `owner`, `attribute_0`…`attribute_m` as 1…m+1 | isa(0, subtypes, owner); has(j, A, 0) each j; value(not_equal, i, j) each i < j | [0] / [1…m+1] |
| `no_orphan_attributes(A)` | 0 `attribute`, 1 `owner` | isa(0, subtypes, A); not[has(0, A, 1)] | [0] / [1] |

The scalar conditions start from a value subject (binding 0 `attribute`,
isa(0, subtypes, A); outputs [0]; compared value binding 0) or an owns
subject (0 `owner`, 1 `attribute`, isa then has(1, A, 0); outputs [0],
witnesses [1]; compared value binding 1) and append `less(v, lower)`
(`range_lower`), `greater(v, upper)` (`range_upper`) or one
`not_equal(v, a)` per allowed `a` (`values_narrowed`). A plan's
`required_capabilities` are `query.migration-assertion` and, per pattern
(recursing into `not`), `query.pattern.isa` (and `query.pattern.isa-subtypes`
when including subtypes), `query.pattern.has`, `query.pattern.value` and
`query.pattern.negation`.

### Safety and reversibility

`safety.classification` is one of, in order: `formal_only < schema_metadata <
additive < conditional < backfill_required < destructive < opaque <
unsupported` (`migration_manifest_unknown_safety`). The manifest class is the
maximum over its steps: a schema step contributes its verifier-effective
class (verified conditional or empty-domain backfill work contributes
`conditional`; unresolved `backfill_required`, `opaque` or `unsupported`
schema work is `migration_manifest_unresolved_safety`), a backfill
`backfill_required`, a data step `opaque`.

A schema operation's class: a `define` takes the maximum over its facts; a
`redefine` or `undefine` its fact's; undefining an annotation whose subject
is a function absent from the target is `schema_metadata`.

| Fact | define | redefine | undefine |
| --- | --- | --- | --- |
| type | additive | unsupported | destructive |
| sub | conditional | conditional | destructive |
| value | additive | destructive | destructive |
| owns, plays | additive | unsupported | destructive |
| relates without `specializes` | additive | see below | destructive |
| relates with `specializes` | conditional | see below | conditional |
| function | additive | opaque | destructive |
| struct | unsupported | unsupported | unsupported |

A relates redefinition is unsupported when its collection mode changed,
otherwise conditional when `specializes` changed (any other is unsupported).
An annotation is unsupported outside these subject/kind pairs: type —
abstract, independent, doc, meta; sub — doc, meta; value — regex, range,
values, doc, meta; owns — key, unique, distinct, card, regex, range, values,
doc, meta; relates — abstract, distinct, card, doc, meta; plays — card, doc,
meta; function — only doc and meta defined with their function, which are
`schema_metadata`. Otherwise an annotation on a `sub` subject, and any `doc`
or `meta`, is `schema_metadata`, and the rest are:

| Kind | add | change | remove |
| --- | --- | --- | --- |
| abstract | conditional | unsupported | additive |
| independent | additive | unsupported | destructive |
| key, unique | backfill_required | unsupported | additive |
| distinct | unsupported | unsupported | unsupported |
| regex, range, values | conditional | conditional | additive |
| card | card rule | card rule | card rule |

The card rule compares `from` with `to` (add: default to new; change: old
to new; remove: old to default; the default is `0..1` for owns and relates
and `0..unbounded` for plays, regardless of `@key`): equal is `formal_only`,
`to ⊇ from` is `additive`, `to ⊆ from` with a higher minimum is
`backfill_required`, anything else `conditional`. A conditional operation
with its assertions, or a conditional or `backfill_required` one proven
condition-free, counts as `conditional`.

`safety.reversible` is true when every schema step carries `reverse`, every
backfill and data step carries a reverse program, and the manifest is not a
profile bridge. An author records a reverse only when the verifier accepts it
as a real rollback.

### Bridges

Only two other step-free v1 shapes exist; any other is
`migration_manifest_empty_program`, including a step-free v1 manifest with
several parents.

- **Legacy-frontier bridge**: no `parents`, no steps, nonempty sorted
  `legacy_parents` (`{"app_label":S,"checksum":{"algorithm":"python-source-sha256/16","value":H16},"name":S}`)
  and `legacy_applied_set` (`{"algorithm":"sha256","canonicalization":"typebridge.legacy-applied-set/v1","digest":H64}`).
  Its source and target are the adopted genesis. At most one per history and,
  when present, the only root. The digest is SHA-256 over
  `UTF8("typebridge.legacy-applied-set/v1") || 0x00 || u64be(n)` followed, for
  each reference in identity order, by `frame(app_label) || frame(name) ||
  frame(checksum)`.
- **Profile bridge**: one parent, no steps, and `profile_bridge`
  (`{"from_lowering_profile":B,"from_semantic_profile":B}`) naming a strictly
  older profile (`migration_manifest_profile_bridge_not_upgrade`). Its source
  is the parent's target under the old profile, its target the same declared
  schema under the new one. Never reversible.

### Canonical bytes and checksum

- The codec is the query plan's canonical JSON: compact UTF-8, sorted keys, no
  insignificant whitespace, no final newline, required members never omitted.
  Ceilings: 16 MiB per artifact, 65,536 members per collection.
- A reader decodes, replays (below), re-encodes the verified result and
  requires byte equality (`migration_manifest_verification_mismatch`). Every
  derived claim is therefore checked.
- The **checksum** is the raw SHA-256 of the exact file bytes, as 64
  lowercase hex digits, with no domain prefix. It is stored outside the
  manifest, in journal records and history bundles.

### Verification

Given its declared source schema, a reader:

1. checks the header (`format`, the contract strings, empty `resources`, a
   known safety class);
2. rebuilds every step from its body under the current intermediate schema;
3. replays each schema step, recomputes its dependency plan, derives its
   safety conditions and checks the preceding assertions, and replays a
   claimed reverse back to the exact source; checks each backfill and data
   step's binding to the intermediate schema;
4. derives capabilities, safety, reversibility, the plan fingerprint and both
   endpoint states, and requires every capability to be available;
5. re-encodes and compares bytes.

### Example

`0001_person` defines `entity person` from the empty genesis in app `example`,
scope `example-schema`. The file is one line:

<!-- migration-example: manifest-v1.json -->

```json
{"contract":{"canonicalization":"typebridge.schema-c14n/v2","codec":"typebridge.canonical-json/v1","delta_ir":"typebridge.schema-delta/v1","lowering_profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.schema-lowering-profile/v1","digest":"ca44485552f75206a9acb6ea8620dd2c3e0b93a3ade797a5557f0f94076906e7","domain":"typebridge.schema.lowering-profile","semantic_profile":"typedb-3.13.6-schema-lowering/v1"},"id":"typedb-3.13.6-schema-lowering/v1"},"semantic_profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.semantic-profile/v1","digest":"4c6420b8f04f41f45e0f22157037ebdc1fbff65400e6e8294fb25da0780d1ec6","domain":"typebridge.schema.semantic-profile"},"id":"typedb-3.13.6/v1"}},"fingerprints":{"plan":{"algorithm":"sha256","canonicalization":"typebridge.migration-plan/v1","digest":"8149a915a6bccdef7836954f1f2a332678256c3ba30387ddd04132fbb7b202e0","domain":"typebridge.migration.plan"},"source":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"622aeeca886bd659a588032a736a4a46d84d6765ddc4baaad2ab6e71b6468079","domain":"typebridge.schema.managed-declared-identity"},"resolution_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"c1a9722a133070c7852ce583ea7622417654bba5352706623d0332b4ebd1fe98","domain":"typebridge.schema.declared-identity"},"semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"98ae07f610ca9e05e49c349f1b7fa0c1cb67b806e2923e10fc765b23be454958","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}},"target":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"7cb0058ce4bc5b85e2c6d69084bc9dd9cf5110f0453ce5be52b2019f773cbbe4","domain":"typebridge.schema.managed-declared-identity"},"resolution_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"6fc5a546b6700b950a932ffa8c2f179bf8b3b09c70751702bfbcc00f2cd69057","domain":"typebridge.schema.declared-identity"},"semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}}},"format":"typebridge.migration/v1","id":{"app_label":"example","name":"0001_person"},"managed_scope":{"id":"example-schema","profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.managed-scope-profile/v1","digest":"833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74","domain":"typebridge.schema.managed-scope-profile"},"id":"typebridge.managed-scope/exclusive/v1"}},"parents":[],"required_capabilities":[],"resources":[],"safety":{"classification":"additive","reversible":true},"steps":[{"contract":{"delta_fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.schema-delta/v1","digest":"2745fdada677b1619e544af04916b3615da38415089f6fb8caba7c780464ed2c","domain":"typebridge.migration.schema-delta"},"id":"schema-delta","recovery":"operator_required","required_capabilities":[],"retry":"never","reverse":{"format":1,"operations":[{"fact":{"kind":"type","value":{"id":{"kind":"entity","label":"person"}}},"kind":"undefine"}],"required_capabilities":[],"source":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"6fc5a546b6700b950a932ffa8c2f179bf8b3b09c70751702bfbcc00f2cd69057","domain":"typebridge.schema.declared-identity"},"format":1,"managed_declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"7cb0058ce4bc5b85e2c6d69084bc9dd9cf5110f0453ce5be52b2019f773cbbe4","domain":"typebridge.schema.managed-declared-identity"},"managed_semantic_schema":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"required_capabilities":[],"scope":{"id":"example-schema","profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.managed-scope-profile/v1","digest":"833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74","domain":"typebridge.schema.managed-scope-profile"},"id":"typebridge.managed-scope/exclusive/v1"}},"selection":[{"kind":"type","value":{"kind":"entity","label":"person"}}]},"target":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"c1a9722a133070c7852ce583ea7622417654bba5352706623d0332b4ebd1fe98","domain":"typebridge.schema.declared-identity"},"format":1,"managed_declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"622aeeca886bd659a588032a736a4a46d84d6765ddc4baaad2ab6e71b6468079","domain":"typebridge.schema.managed-declared-identity"},"managed_semantic_schema":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"98ae07f610ca9e05e49c349f1b7fa0c1cb67b806e2923e10fc765b23be454958","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"required_capabilities":[],"scope":{"id":"example-schema","profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.managed-scope-profile/v1","digest":"833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74","domain":"typebridge.schema.managed-scope-profile"},"id":"typebridge.managed-scope/exclusive/v1"}},"selection":[]}},"source_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"98ae07f610ca9e05e49c349f1b7fa0c1cb67b806e2923e10fc765b23be454958","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"target_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}},"delta":{"format":1,"operations":[{"facts":[{"kind":"type","value":{"id":{"kind":"entity","label":"person"}}}],"kind":"define"}],"required_capabilities":[],"source":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"c1a9722a133070c7852ce583ea7622417654bba5352706623d0332b4ebd1fe98","domain":"typebridge.schema.declared-identity"},"format":1,"managed_declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"622aeeca886bd659a588032a736a4a46d84d6765ddc4baaad2ab6e71b6468079","domain":"typebridge.schema.managed-declared-identity"},"managed_semantic_schema":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"98ae07f610ca9e05e49c349f1b7fa0c1cb67b806e2923e10fc765b23be454958","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"required_capabilities":[],"scope":{"id":"example-schema","profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.managed-scope-profile/v1","digest":"833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74","domain":"typebridge.schema.managed-scope-profile"},"id":"typebridge.managed-scope/exclusive/v1"}},"selection":[]},"target":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"6fc5a546b6700b950a932ffa8c2f179bf8b3b09c70751702bfbcc00f2cd69057","domain":"typebridge.schema.declared-identity"},"format":1,"managed_declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"7cb0058ce4bc5b85e2c6d69084bc9dd9cf5110f0453ce5be52b2019f773cbbe4","domain":"typebridge.schema.managed-declared-identity"},"managed_semantic_schema":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"required_capabilities":[],"scope":{"id":"example-schema","profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.managed-scope-profile/v1","digest":"833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74","domain":"typebridge.schema.managed-scope-profile"},"id":"typebridge.managed-scope/exclusive/v1"}},"selection":[{"kind":"type","value":{"kind":"entity","label":"person"}}]}},"kind":"schema_delta"}]}
```

Checksum: `2039faac28e775a38447a8fbdcc0ee5cf8469dc6dea0a77f56d343082a4b7f19`

## Join manifest (v2)

A join has the v1 members with these differences, and admits no other shape
(`migration_manifest_join_shape`):

| Member | Rule |
| --- | --- |
| `format` | `"typebridge.migration/v2"` |
| `parents` | At least two identities, sorted, duplicate-free. |
| `steps` | Exactly `[]`. |
| `fingerprints` | `source` and `target` are both the parents' common target state; `plan` is the plan fingerprint of `{"steps":[]}`. |
| `safety` | `{"classification":"formal_only","reversible":true}` |
| `required_capabilities` | The common target schema's capabilities. |
| `contract`, `managed_scope` | Equal to every parent's. |
| bridge members | Absent. |

A join's source schema is its first (smallest) parent's target schema; every
parent must reach that state (`migration_discovery_divergent_merge_sources`
in directory discovery, `migration_history_parent_state_mismatch` in the
graph). A join is never a root or a bridge. Identity, file name, ordinal and
checksum rules are those of v1. A reader that does not know v2 refuses a
history containing one (`migration_discovery_unknown_format`, or
`unsupported_migration_format` with the `supported` list when decoding).

Merge generates a [v3 arm](#merge-arm-manifest-v3) for each head that
needs steps. A head that needs none is itself a parent of the join. V1 arms
from early 3.0 pre-release builds follow the same apply and rollback rules.

`0003_sync` joins the two arms of the merge of `0002_company` and
`0002_team` (both branches of `0001_person` above):

<!-- migration-example: join-v2.json -->

```json
{"contract":{"canonicalization":"typebridge.schema-c14n/v2","codec":"typebridge.canonical-json/v1","delta_ir":"typebridge.schema-delta/v1","lowering_profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.schema-lowering-profile/v1","digest":"ca44485552f75206a9acb6ea8620dd2c3e0b93a3ade797a5557f0f94076906e7","domain":"typebridge.schema.lowering-profile","semantic_profile":"typedb-3.13.6-schema-lowering/v1"},"id":"typedb-3.13.6-schema-lowering/v1"},"semantic_profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.semantic-profile/v1","digest":"4c6420b8f04f41f45e0f22157037ebdc1fbff65400e6e8294fb25da0780d1ec6","domain":"typebridge.schema.semantic-profile"},"id":"typedb-3.13.6/v1"}},"fingerprints":{"plan":{"algorithm":"sha256","canonicalization":"typebridge.migration-plan/v1","digest":"b0b5986e5e35ff131b40bd99632ffb5e92c90728008c1c3b94d0af9a34d6462e","domain":"typebridge.migration.plan"},"source":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"26a10fe86cb4be3895e5be10561b6f969c8c6afd49bcdc1c7bfda34a67e8f39c","domain":"typebridge.schema.managed-declared-identity"},"resolution_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"8070a1fb93aaf5c66441e76ea168861cdefb34025315a3dcb8d715831554ff51","domain":"typebridge.schema.declared-identity"},"semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"1bc944001d1e5052ed8dfbaa55c34f11dfb4112b285f240ce1c858f9dd2598d0","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}},"target":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"26a10fe86cb4be3895e5be10561b6f969c8c6afd49bcdc1c7bfda34a67e8f39c","domain":"typebridge.schema.managed-declared-identity"},"resolution_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"8070a1fb93aaf5c66441e76ea168861cdefb34025315a3dcb8d715831554ff51","domain":"typebridge.schema.declared-identity"},"semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"1bc944001d1e5052ed8dfbaa55c34f11dfb4112b285f240ce1c858f9dd2598d0","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}}},"format":"typebridge.migration/v2","id":{"app_label":"example","name":"0003_sync"},"managed_scope":{"id":"example-schema","profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.managed-scope-profile/v1","digest":"833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74","domain":"typebridge.schema.managed-scope-profile"},"id":"typebridge.managed-scope/exclusive/v1"}},"parents":[{"app_label":"example","name":"0003_sync-arm-1"},{"app_label":"example","name":"0003_sync-arm-2"}],"required_capabilities":[],"resources":[],"safety":{"classification":"formal_only","reversible":true},"steps":[]}
```

Checksum: `16e2f655babc60867b6c35f4f4fc6fa48226038c19d388daf61e156537663789`

## Merge arm manifest (v3)

An arm records the source of each copied step and the schema state at each
donor boundary. A later merge uses these records to prove which data steps
and backfills each entry has run and where it can safely split an arm.

A v3 arm executes as an ordinary migration from exactly one parent. It
has at least one step, the ordinary v1 members, no bridge members, and
one required object, `arm_provenance`. Its `format` is
`"typebridge.migration/v3"`. A v1 manifest or v2 join carrying this
object, or a v3 manifest missing it or violating the single-parent,
nonempty arm shape, is refused (`migration_manifest_arm_shape`).

- `segments` lists donors in replay order. Each segment has `donor` (a
  migration identity), `end` (exclusive offset into the arm's steps) and
  `state_after` (the receiver's state there).
- `step_sources` has one record per physical step, in execution order.

The first segment starts at zero and each subsequent segment starts at the
preceding end. Equal offsets record donors that produced no steps, including
at zero. Ends must lie within the step array, in nondecreasing order. An
assertion and the delta it guards belong to one group. Ending between them
or inside a group of assertions is `migration_manifest_arm_boundary`.

Each `state_after` has exactly three lowercase SHA-256 hex strings,
`declared_identity`, `resolution_identity` and `semantics`, with the
[endpoint meanings](#fingerprints-and-states) in the arm's scope and
profile. Starting from the verified parent target, replay the physical
steps. Compare all three digests at every segment end, including repeated
ends (`migration_manifest_arm_boundary_state`). Check the final target
and re-encode the complete manifest byte for byte.

A copied step has `{"donor_step":D,"origin":{"migration_id":ID,"step_id":S}}`.
`donor_step` names the step in this segment's donor. The origin names the
ordinary migration and step that first defined it, including through
nested arms. A derived step has exactly `{"derived":"assertion"}` for an
assertion or `{"derived":"resolution"}` for a schema delta. Every data
step and backfill requires a copy record. After the last segment, only
the arm's own final resolution and its preceding derived assertions may
appear. A resolution-only arm may have empty `segments`. A source count
or step-kind mismatch, or an invalid tail, is
`migration_manifest_arm_step_source`. Discovery checks local records.
Checking the donor schedule and original effects on both routes requires
the history of the two merge inputs.

All objects are closed. Migration and step IDs have the ordinary spelling
and 255-byte limit. Both arrays have the canonical 65,536-member ceiling
(`canonical_collection_too_large`). Malformed fields, tags or digest
strings are `invalid_canonical_value`. The external checksum includes the
provenance. The plan fingerprint still covers only the ordered steps.

This arm copies the `seed` insert from `example/0002_seed` onto
`example/0001_person`. The insert leaves the schema at the parent's state.

<!-- migration-example: arm-v3.json -->

```json
{"arm_provenance":{"segments":[{"donor":{"app_label":"example","name":"0002_seed"},"end":1,"state_after":{"declared_identity":"7cb0058ce4bc5b85e2c6d69084bc9dd9cf5110f0453ce5be52b2019f773cbbe4","resolution_identity":"6fc5a546b6700b950a932ffa8c2f179bf8b3b09c70751702bfbcc00f2cd69057","semantics":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9"}}],"step_sources":[{"donor_step":"seed","origin":{"migration_id":{"app_label":"example","name":"0002_seed"},"step_id":"seed"}}]},"contract":{"canonicalization":"typebridge.schema-c14n/v2","codec":"typebridge.canonical-json/v1","delta_ir":"typebridge.schema-delta/v1","lowering_profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.schema-lowering-profile/v1","digest":"ca44485552f75206a9acb6ea8620dd2c3e0b93a3ade797a5557f0f94076906e7","domain":"typebridge.schema.lowering-profile","semantic_profile":"typedb-3.13.6-schema-lowering/v1"},"id":"typedb-3.13.6-schema-lowering/v1"},"semantic_profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.semantic-profile/v1","digest":"4c6420b8f04f41f45e0f22157037ebdc1fbff65400e6e8294fb25da0780d1ec6","domain":"typebridge.schema.semantic-profile"},"id":"typedb-3.13.6/v1"}},"fingerprints":{"plan":{"algorithm":"sha256","canonicalization":"typebridge.migration-plan/v1","digest":"0455836842b5ad100fd614a7209246a8ade2d92361b98aa76f530a64306c9329","domain":"typebridge.migration.plan"},"source":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"7cb0058ce4bc5b85e2c6d69084bc9dd9cf5110f0453ce5be52b2019f773cbbe4","domain":"typebridge.schema.managed-declared-identity"},"resolution_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"6fc5a546b6700b950a932ffa8c2f179bf8b3b09c70751702bfbcc00f2cd69057","domain":"typebridge.schema.declared-identity"},"semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}},"target":{"declared_identity":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"7cb0058ce4bc5b85e2c6d69084bc9dd9cf5110f0453ce5be52b2019f773cbbe4","domain":"typebridge.schema.managed-declared-identity"},"resolution_identity":{"algorithm":"sha256","canonicalization":"typebridge.schema-canonical-json/v1","digest":"6fc5a546b6700b950a932ffa8c2f179bf8b3b09c70751702bfbcc00f2cd69057","domain":"typebridge.schema.declared-identity"},"semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}}},"format":"typebridge.migration/v3","id":{"app_label":"example","name":"0003_sync-arm-1"},"managed_scope":{"id":"example-schema","profile":{"fingerprint":{"algorithm":"sha256","canonicalization":"typebridge.managed-scope-profile/v1","digest":"833c78025a775fdad6803a4f399a9edc4c7dd6b79fdb2efd3f48b6e1f751cf74","domain":"typebridge.schema.managed-scope-profile"},"id":"typebridge.managed-scope/exclusive/v1"}},"parents":[{"app_label":"example","name":"0001_person"}],"required_capabilities":[],"resources":[],"safety":{"classification":"opaque","reversible":false},"steps":[{"kind":"data","step":{"forward":{"kind":"typeql","text":"insert $p isa person;"},"id":"t1-seed"}}]}
```

Checksum: `268f5604193262e388cdec24a757491c62cbeec1edc9833d4e1e1e0b34dced80`

## Previews

`<name>.typeql` is a review-only rendering of a verified manifest, written
beside it and never read by discovery. Previews are derived files of the
reference engine and not part of interoperability. Schema steps lower to provider TypeQL
statements, blank-line separated. A backfill renders as two comment lines
naming the migration and embedding the canonical plan. A data step renders
`-- atomic data step <id> (reverse declared | IRREVERSIBLE: no reverse declared)`
followed by its TypeQL text, or a comment for plan and user programs. A
join's preview is comments only:

```text
-- join app/J: no steps; a database applies one parent, then the join
-- base: app/B
-- ours: app/H1
-- theirs: app/H2
-- arm app/J-arm-1 brings app/H1 to the merged schema
-- head app/H2 is already at the merged schema
```

`base:` is `genesis` without a common ancestor, and the line is left out when
history does not determine one base. A parent named `J-arm-<n>` with one
parent is an arm whose parent is a merged head; any other parent is itself a
merged head. The `base`, `ours` and `theirs` lines appear with two merged
heads (ours the smaller identity); the parent lines follow in the join's
parent order. A preview ends with one newline. The join preview reads only
what history records and never re-runs the merge classification: the merge
report is printed by `migration merge`, not stored. `migration plan` and
`migration regenerate-previews` re-render
every preview and refuse a missing, stale or edited one
(`workspace_migration_preview_mismatch`).

An author publishes the preview first and the manifest last, each by a
no-replace link from a flushed temporary, under the directory's authoring
lock; an existing manifest name is `migration_generation_write_conflict`.

## History rules

### Discovery

1. Collect candidates and require `format` to be `typebridge.migration/v1`,
   `typebridge.migration/v2` or `typebridge.migration/v3`. Other formats
   are `migration_discovery_unknown_format`.
2. Read each untrusted header (`id`, `parents`): an identity twice is
   `migration_discovery_duplicate_id`, a parent not in the directory
   `migration_discovery_unknown_parent`.
3. Order candidates topologically; among ready candidates the smallest
   identity goes first. A cycle is `migration_history_cycle`.
4. Decode each candidate in that order under its own semantic profile: a
   parentless manifest from the genesis, any other from its first parent's
   verified target. Require the file-name binding; a v1 multi-parent manifest
   or a join whose parents reach different states is
   `migration_discovery_divergent_merge_sources`. Replay each
   [v3 arm](#merge-arm-manifest-v3) and verify its recorded boundaries.
5. Build and validate the graph, then require every head to be on the
   workspace profile.

### Graph validation

A graph of verified manifests refuses: a duplicate identity
(`migration_history_duplicate_id`), a self-parent
(`migration_history_self_parent`), a missing parent
(`migration_history_missing_parent`), a cycle, more than one legacy bridge
(`migration_history_multiple_legacy_bridges`), another root beside the legacy
bridge (`migration_history_root_beside_legacy_bridge`), an edge whose child
does not start at its parent's target state
(`migration_history_parent_state_mismatch`; the profile bridge's edge is
checked by the profile rules instead) and the profile lineage rules below.
Directory discovery and history bundles share this validation.

### Profile bridges in a history

A history crosses at most one profile bridge
(`migration_history_multiple_profile_bridges`). Each edge keeps its parent's
profiles unless the child is the bridge
(`migration_history_profile_change_without_bridge`); the bridge's `from_*`
bindings equal its parent's (`migration_history_profile_bridge_parent_mismatch`)
and its source is the parent's target
(`migration_history_profile_bridge_state_mismatch`). Every manifest is the
bridge, an ancestor on the old profile or a descendant on the new one
(`migration_history_root_beside_profile_bridge`,
`migration_history_old_profile_not_bridge_ancestor`). A head on an older,
unbridged profile is `migration_history_profile_upgrade_required` (with a
`hint`), on another profile `migration_history_profile_not_workspace`.

### Adopted genesis

A workspace that adopted a pre-3.0 database stores the reconstructed legacy
head as `adopted-genesis.typeql`; that schema is the genesis. It and exactly
one legacy-frontier bridge are present together
(`migration_adoption_authority_incomplete`). Otherwise the genesis is the
empty schema.

### Heads and the default head

Heads are the manifests without children, in identity order. The default head
is the sole head, none for an empty history; several heads are
`migration_history_ambiguous_default_head` with details `heads` (the heads as
`app/name`) and `hint`: "join the heads with `type-bridge migration merge
--name <name>`, or move an unpublished branch with `type-bridge migration
rebase --onto <head>`". `migration make` (every form), `migration plan`, CLI
`migration apply` and `migration verify` (offline, before any connection) and
an SDK `preview_apply` without targets use the default head.

### Applied, covered and frontier sets

- An applied set holds only history identities
  (`migration_history_unknown_applied_id`). Every applied non-join has all its
  parents applied (`migration_history_applied_not_downward_closed`); every
  applied join has at least one applied parent
  (`migration_history_join_without_applied_parent`).
- The covered set is the applied set and every ancestor of it. A covered
  manifest that is not applied lies on a branch an applied join superseded and
  is never planned. Without joins the covered set is the applied set.
- The frontier contains each applied manifest with no applied descendant.
  Ancestry follows every parent edge, including paths through unapplied
  arms. The frontier members must reach one state
  (`migration_apply_divergent_frontier`).

### Apply

To bring applied set `A` to targets `T`, walk down from each target:

- at a manifest in `A`, stop;
- at a manifest covered but not in `A`, refuse
  (`migration_apply_target_superseded`);
- at an unapplied join with a parent in `A`, require every frontier member
  to be an ancestor of the join. Take the smallest applied parent as it
  stands. The join adds no arm, even if the frontier spans both inputs.
  A frontier outside the join is `migration_apply_join_unreachable`;
- at an unapplied join with no applied parent, take the smallest parent
  whose ancestry (including itself) contains the **whole** frontier. With
  two frontier members, the same parent must continue both. If they lie
  on separate entries, refuse with `migration_apply_join_unreachable`.
  An empty frontier admits every parent;
- at any other manifest, continue through every parent.

The visited manifests not in `A` run in the deterministic topological order
of discovery. A target outside history is
`migration_history_unknown_apply_target`. Before any I/O the planner chains
states: the first planned manifest starts at the frontier's state (or
genesis), each next one at the previous target
(`migration_apply_state_chain_mismatch`, `migration_apply_schema_chain_mismatch`).
An unapplied arm must continue the whole frontier even when requested as
an explicit target or through an ordinary child. Otherwise copying its
steps could repeat work the database already holds
(`migration_apply_join_unreachable`). Apply executes the physical steps on
the selected route.
The same walk serves `verify`'s pending check and SDK authorization; during
`verify` a walk refusal is an applied-ledger finding.

### Rollback

Every removal is in history (`migration_history_unknown_rollback_target`)
and applied (`migration_history_rollback_not_applied`), and no applied child
outside the removals may remain
(`migration_history_remaining_applied_descendant`). Removals run children
first, ties by identity. Rolling back a join leaves its applied parent as the
frontier; a merge is undone in a database that came from head 1 by removing
the join and arm 1, if it exists. A database that entered directly
removes just the join.

If a database already held both input heads and applied only the join,
removing just the join restores its previous two-head frontier.

The offline rollback preview assumes, without a ledger, the apply path from
an empty database of every head that is or descends from a removal, where a
join takes its smallest parent that is or descends from a removal, else its
smallest parent. For one head and no joins that is the whole history.

### History bundles

Generated packages embed the verified history as
`typebridge/migration-history.json`:

```json
{"content":{"entries":[{"manifest":MANIFEST,"manifest_digest":H,"source_schema":DECLARED,"target_schema":DECLARED}],"heads":[ID]},"fingerprint":F,"format":"typebridge.migration-history-bundle/v1"}
```

`MANIFEST` is the manifest's canonical JSON, `H` its checksum, `ID`
`{"app_label":S,"name":S}`, and `DECLARED` a declared schema
`{"declared_identity":F,"facts":[FACT…],"format_version":1,"required_capabilities":CAPS}`
(`F` the resolution identity). Entries are in topological order, heads in
identity order. The fingerprint
has domain `typebridge.migration.history-bundle` and canonicalization
`typebridge.migration-history-bundle/v1` over the canonical `content` bytes.
Ceiling 16 MiB. Decoding checks the format
(`unsupported_migration_history_bundle_format`), the fingerprint and each
checksum, replays each manifest under its own profile, checks each target,
checks [v3 arm boundaries](#merge-arm-manifest-v3), validates the graph
and re-encodes byte for byte. A bundle carries its declared schemas, so it
is self-contained.

## Three-way merge

Merging heads `H1` and `H2` (`H1` the smaller identity, called ours; `H2`
theirs) compares base `B`, their target schemas `O` and `T`, and the
workspace's declared schema `W`, all under one semantic profile and scope.
`W` is the developer's resolution; the merge never computes the result, it
checks `W` key by key and reports.

### Base

Follow every parent edge from both heads, including the heads themselves.
Take the maximal common ancestors (the common tips). With no common tip,
`B` is genesis. With one, `B` is its target schema. With two, recursively
find their base (their fork), then combine their targets key by key. Keep
an agreed value or the only changed value, including a removal. When the
tips disagree and both changed, mark the key disputed and use the fork
value. If the combination fails schema validation, use the entire fork,
mark the discarded changes disputed and report the validation diagnostic.
A combined base is a comparison schema. It adds no migration to history.

More than two common tips at any level is
`migration_merge_common_cut_unproven`.
The real-node base query used by rebase and join previews chooses the
smallest maximal ancestor when all have the same declared identity.
Different identities are `migration_merge_ambiguous_base`. An unknown
head is `migration_merge_unknown_head`.

### Keys

Facts and required capabilities are compared per key; a key is absent on a
side with no item under it. Values compare structurally (source spans
ignored, no semantic normalization: an explicit default annotation differs
from its absence).

| Key | Item | Compared value |
| --- | --- | --- |
| declaration (label) | the `type` or `struct` fact with that label | the declaration |
| sub (subtype) | the subtype's `sub` fact | its supertype |
| fact (fact identity) | every `value`, `owns`, `relates`, `plays`, `annotation` and `function` fact | its payload |
| capability (id) | a required schema capability | presence |

Types and structs share one label namespace, so one label declared with two
kinds is one key, and one type given two supertypes is one key. A schema
holding two items under one key is `migration_merge_ambiguous_key`. A type
kind change moves every fact about the type to new keys. Keys order by kind in
the table's order, then identity.

### Per-key change

For base value `b`, ours `o` and theirs `t`:

| Condition | Change | Merged value |
| --- | --- | --- |
| `o = t = b` | unchanged | `b` |
| `o = t ≠ b` | changed by both | `o` |
| `o = b ≠ t` | changed by theirs | `t` |
| `t = b ≠ o` | changed by ours | `o` |
| `b` absent, `o ≠ t` both present | conflict `add_add` | `W`'s |
| `b`, `o`, `t` present, all different | conflict `modify_modify` | `W`'s |
| `b` present, one side absent, the other changed | conflict `modify_delete` | `W`'s |

### Workspace check

Compare the same heads and workspace against `B` and, for a combined
base, every tip and fork consulted in constructing it. Compare identical
declared schemas once and retain all their labels. A key that blocks in
any comparison must be resolved or explicitly accepted, even when another
comparison keeps it.

| Change | `W`'s value | Outcome |
| --- | --- | --- |
| changed | the merged value | `kept` (side) |
| changed | `b` | a drop candidate: `dropped` (side), `structural` or `undecided` (side, cause) |
| changed | another value | `overridden` (side) |
| conflict | `b` | `unresolved` (kind) |
| conflict | any other | `conflict` (kind) |
| unchanged | not `b` | `workspace_only` |

Unchanged keys are not reported. `W` must validate under the same pipeline as
any candidate below, else the merge is a contract error with that validator's
diagnostic.

The normative rule: a merge or rebase never succeeds while a dropped or
conflicting change that `W` did not keep is unaccepted, unless the
infeasibility rule proves it impossible. A drop candidate is a changed key
`W` left at `b`; it is tried by re-applying it, with a set of other drop
candidates (of either head), to `W` and validating the result. Validation
runs, in order: the fact assembler and declared-schema checks; the managed
state (capabilities, scope, resolver); dependency completeness; function-body
references. Outcomes:

- **structural** (reported, not blocking): the infeasibility rule proves the
  change cannot be kept. This is the only way to lose a change without an
  accept.
- **dropped** (blocking): a tried set validates, so that workspace keeps the
  change.
- **undecided** (blocking): neither.
- **unresolved** (blocking): a conflict `W` left at `b`, keeping neither
  head's change. A conflict `W` resolves with one side's or a third value is
  `conflict` and does not block.

The cause of a structural or undecided entry is the code of its connected
set's validation.

A candidate's **connected set** is the candidate and, transitively, the
candidates it needs: the prerequisites of its changed fact in its side's head
(function-body references included) and the dependents of a replaced base
fact in the base, restricted to candidates of its side or of both heads (any
candidate when both heads made the root change). Its **reduced connected
set** leaves out the value changes of facts `W` already holds, which a
prerequisite edge pulls in by identity alone. An **intrinsic prerequisite** is
one every schema requires: every dependency edge except an ownership's
value-type path, a specialization's subtype path and function references.

**Infeasibility rule.** Over the drop candidates of both heads, remove to a
fixed point every candidate that is unsupported: an intrinsic prerequisite of
its changed fact (in its head) is neither in `W` with the same fact identity,
nor the changed fact of a remaining candidate, nor at an unresolved key; or
`W` keeps an intrinsic dependent of the fact it removes that is not at an
unresolved key and that no remaining candidate removes or changes to a value
whose prerequisites, in that candidate's head, no longer include the removed
fact (a `relates` redefinition can drop `as`). An unresolved key counts as
able to hold any value, since the developer may resolve it either way. A
candidate removed this way is structural: no workspace formed by re-applying
drop candidates, with any resolution of the unresolved conflicts, can keep
it. A change that depends on an unresolved conflict is therefore never
structural: accepting the conflict leaves it blocking under its own key.

**Search** (it only tells dropped from undecided, for the report), per
remaining candidate:

1. Its connected set validates: dropped.
2. Its reduced connected set, or all remaining candidates together,
   validate: dropped.
3. The candidate with every candidate whose connected set lies within the
   remaining candidates and validates; then all remaining candidates less one
   failing candidate (not in the root's reduced connected set) and every
   candidate whose reduced connected set holds it. Any valid set: dropped;
   otherwise undecided.

For `N` candidates the classification validates at most `4N + 2` schemas. A
workspace equal to the base, beside another head equal to the base, reports
every candidate dropped.

**Blocking and accepting.** Dropped, undecided and unresolved entries block:
the merge refuses with `migration_merge_dropped_change` (details `dropped`,
`undecided` and `unresolved`, the counts) and the full report, unless each of
them is accepted. A developer who loses a change on purpose names its key,
exactly as the text report prints it, with `--accept-drop <key>`
(repeatable; `migration merge` and `migration rebase`); the entry is
reported as `accepted`, holding the outcome it had, and no longer blocks. A
key that names no blocking entry is `migration_merge_unknown_accepted_drop`.
There is no way to accept every entry at once. Kept, overridden, conflict,
structural, accepted and workspace-only entries never block; they are
reported, never applied silently.

Typical causes of structural and undecided entries (the set is not closed): `unknown_schema_fact_reference`
(one side removed a type, role, value or annotation subject the other's
addition uses), `schema_delta_missing_dependency` (an ownership's value type
or a specialization's subtype path), `schema_inheritance_cycle`,
`invalid_role_specialization`, `incompatible_specialization_cardinality`,
`inherited_owns_collection_mode_conflict`,
`specialized_role_collection_mode_conflict`,
`distinct_requires_ordered_collection`, `key_annotation_conflict`,
`invalid_annotation_value_domain`, `unknown_annotation_value_domain` (a side
moved or removed the value type an ownership constraint added on the other
needs), `owns_constraint_not_narrowing`,
`schema_delta_missing_function_reference`.

Not detected: renames (two different renames of one attribute keep both new
attributes), function bodies relying on an ownership or role the other side
removed while the labels survive (TypeDB rejects the define when applied),
and changed meaning of user callbacks.

### Report encoding

The `entries` array in a [merge report](#merge) is in key order. With a
combined base a key can occur in several comparisons. Each entry is
`{"base":ITEM,"key":KEY,"key_text":S,"ours":ITEM,"outcome":OUTCOME,"theirs":ITEM,"workspace":ITEM}`,
an absent value being `null`. `KEY` is `{"kind":"declaration"|"sub"|"fact"|"capability","value":V}`
(a label, a type, a fact identity or a capability id) and `key_text` its
[text spelling](#key-spelling); `ITEM` is
`{"kind":"fact","value":FACT}` or `{"kind":"capability","value":ID}`;
`OUTCOME` is `{"kind":"kept"|"dropped"|"overridden","value":SIDE}`,
`{"kind":"structural"|"undecided","value":{"cause":CODE,"side":SIDE}}`,
`{"kind":"conflict"|"unresolved","value":"add_add"|"modify_modify"|"modify_delete"}`,
`{"kind":"accepted","value":OUTCOME}` (the outcome it was accepted from) or
`{"kind":"workspace_only"}`, with `SIDE` `ours`, `theirs` or `both`.

The text form prints each entry as `OUTCOME_TEXT: KEY_TEXT`, then four lines
`  base: V`, `  ours: V`, `  theirs: V` and `  workspace: V`, where `V` is
`absent`, the fact's canonical JSON, or `required` for a capability.
Entries are separated by one newline. `OUTCOME_TEXT` is `kept SIDE`,
`dropped SIDE`, `overridden SIDE`, `structural SIDE (CODE)`,
`undecided SIDE (CODE)`, `conflict KIND`, `unresolved KIND`,
`accepted OUTCOME_TEXT` or `workspace_only`, and `KEY_TEXT` is the key's
text spelling. Text output groups entries under `report:` for one base or
`comparison:` for each distinct comparison of a combined base. The latter
also lists the blocking keys, base fallbacks and earlier resolution choices.

### Key spelling

Every merge key has one text spelling. The text report prints it, the JSON
report carries it as `key_text`, and `--accept-drop` takes it and nothing
else:

```text
KEY        = "declaration " LABEL | "sub " TYPE | "capability " CAPABILITY
           | "annotation " SUBJECT " @" ANNOTATION | FACT
FACT       = "value " LABEL | "owns " TYPE "." LABEL | "relates " LABEL ":" LABEL
           | "plays " TYPE " " LABEL ":" LABEL | "function " LABEL
SUBJECT    = "type " TYPE | "sub " TYPE " " LABEL | FACT
TYPE       = ("entity" | "relation" | "attribute" | "struct") " " LABEL
ANNOTATION = "abstract" | "independent" | "key" | "unique" | "distinct" | "card"
           | "regex" | "range" | "values" | "doc" | "meta(" LABEL ")"
```

`declaration` names a type or struct label, `sub` a subtype (its supertype
is the value), `value` an attribute, `owns` an owner and attribute,
`relates` a relation and its role, `plays` a player and a role's declaring
relation and label, and a `sub` subject a subtype and its supertype (same
kind). The type kind is spelled where a key could otherwise name two types
(an owner or player may be an entity or a relation). Labels admit no space,
`.`, `:`, `@` or parenthesis, so no spelling needs escaping; each parses
back to the same key. Examples: `declaration company`, `sub entity
employee`, `value name`, `owns entity person.nickname`, `relates
employment:employee`, `plays entity person employment:employee`, `function
count`, `annotation owns entity person.nickname @card`, `annotation value age
@range`, `annotation type entity person @abstract`, `annotation sub entity
employee person @meta(owner)`, `capability schema.doc-meta`. A key that does
not parse, or names no blocking entry, is
`migration_merge_unknown_accepted_drop`, with a `hint` quoting the nearest
blocking keys.

## Transplanting a branch

For a merge, determine what the receiving head still needs before copying
steps. An effect is a data step or backfill, identified by the ordinary
migration and step that first defined it. An ordinary step supplies its own
origin. A copied step in a v3 arm keeps that origin through every copy.

1. Prove earlier joins required by the unshared histories, ancestors first.
   On **each** entry the input and its arm together must supply the union of
   both inputs' effects exactly once. A direct entry adds no effects.
   Check the arm's donor segments, immediate step IDs and ordinary origins
   against its replay path. Missing effects must be supplied in donor order.
   An ordinary migration requiring several parents may count overlapping
   work once only if their routes require the same execution. A missing
   record, mismatched donor or missing, extra, repeated or out-of-order
   effect is `migration_merge_join_provenance_unverified`.
2. With at most one common tip, replay the donor's apply path from the
   common history. With two tips, find the earlier donor join and its
   ordinary follow-ups. If its inputs together cover exactly the common
   work, skip its arms. For a partly shared input, try entries in input
   identity order. The entry and its recorded prefix must cover exactly
   the common migrations and effects, and the boundary's three state
   digests must equal `B`'s. Replay only the suffix of that arm. A direct
   entry at the same state can also cover the common work with no suffix.
3. After skipping or splitting, project the earlier join's verified target
   onto the receiver, then replay its follow-ups in order. This carries
   the join's resolution even if neither input contained it. A projection
   may emit no steps. A missing safe boundary, an arm exposed outside its
   join, or a two-tip projection that temporarily changes a receiver fact
   retained by `W` is `migration_merge_common_cut_unproven`.

For each selected step, merge and rebase use the receiving head's target
`X0`, the base `B`, the workspace `W` and the keys classified structural or
accepted. Start `current` at `X0`. Let `Y` be the donor schema after this
step, obtained by replay from its own source (including any skipped prefix).

- **schema_delta**: let `Z` be the per-key merge of `B`, `X0` and `Y`, where a
  conflicting, structural or accepted key takes `W`'s value. A merge also
  takes `W` for disputed base keys on which the heads disagree. An invalid
  intermediate is skipped. In a merge it must be resolved before any data
  step or backfill (`migration_merge_step_unbindable`). If `Z`'s managed state
  differs from `current`'s, author `current -> Z` as `make` would:
  verifier-derived assertions, then the delta, with its reverse when the
  verifier accepts it (decided per delta). Then `current = Z`.
- **assertion**: dropped; every authored delta derives its own.
- **backfill**: re-bound to `current` (same owner, source, destination,
  partition, mode and reverse; `current`'s managed semantics; a format-1 plan
  becomes format 2 with mode `isa`) and validated as any backfill.
- **data**: a `plan` program is re-bound to `current`; `typeql` and `user`
  programs are copied verbatim and reported as opaque transplants.

In a generated arm, each replayed donor contributes one
[v3 segment](#merge-arm-manifest-v3), even if it emits no steps. A projected
join target names the join as donor. Rebase writes ordinary v1 migrations.

A step that cannot be re-bound is `migration_merge_step_unbindable`; a move
no delta can express (a function redefinition, function metadata, structs,
collection-mode or `@distinct` transitions) is
`migration_merge_arm_unrepresentable`. Both carry `head`, `step` and `cause`,
with `migration_id` for a donor step. Heads on a different semantic profile
from the workspace are `migration_merge_profile_divergence`.

## Merge

`type-bridge migration merge --name N [--head app/name --head app/name] [--accept-drop KEY ...] [--output text|json]`
is offline:

1. Under the authoring lock, discover. The heads are the two given with
   `--head` (given twice or not at all) or the history's two heads: at most
   one head is `migration_merge_not_divergent`; more than two heads without
   `--head`, a named migration that is not a head, or one head twice is
   `migration_merge_heads_required` (with `heads`); an identity outside
   history is `migration_merge_unknown_head`.
2. Prove the required earlier routes and check `W` against the
   [comparison bases](#base). A dropped, undecided or unresolved entry
   whose key was not accepted refuses the merge.
3. Allocate one `NNNN`, as `make` does. In head identity order,
   [transplant the missing work](#transplanting-a-branch) onto each head,
   then author any final `current -> W` delta as `resolve-schema-delta`.
   Steps from donor number `k` (from zero) use the prefix `t<k>-`.
   A delta's assertions are `<delta id>-assert-<operation>-<n>`.
   A nonempty result becomes a v3 arm `NNNN_N-arm-<i>` with head `i`
   as parent (from one). Verify that it supplies exactly the donor effects
   the receiver lacks, once each and in replay order.
4. Construct a step-free v2 join `NNNN_N` with one parent per head, its arm if
   present or the head itself. Before publication, validate the graph and
   preview from empty to each head. Extending each preview must apply just
   its arm (if any) and the join and reach the exact workspace state. A
   fresh apply must follow one complete entry to that state.
5. Publish under the same lock: each arm's preview and manifest, then the
   join's. A failed write withdraws the files this run published and names
   any it could not remove (`leftover`, with a hint). After a hard crash,
   remove any unpublished arms left without their join before rerunning.
6. Print the report. On text success, name each head and the migrations
   its database will apply, in order.

**Known limit.** A merge needs at most two common tips at each comparison
and a provable entry and split for every earlier join it crosses. More
than two tips, an earlier join requiring a split that has no safe boundary,
or an exposed arm is `migration_merge_common_cut_unproven`. A needed v1 arm
lacks the origin records for the proof
(`migration_merge_join_provenance_unverified`).

Regenerate an unpublished recordless merge. For a refused applied history,
keep one join and re-author the other join's follow-ups there only after
rolling back the discarded work everywhere it was applied. Use
`migration rollback --environment E --remove app/name --execute`, repeating
`--remove` for the applied descendants, join and applied arm, with any
required approvals. Keep both histories and their files if a removal is
irreversible.

Arms are ordinary manifests for approval: an arm carrying the other side's
destructive, backfill or data steps is approved by its own identity in every
environment that applies it. The journal is unchanged by a merge; the join's
`applied` record has source equal to target.

With genesis or one common tip, `--output json` emits
`typebridge.migration-merge-report/v1`. Here the workspace keeps both
`0002_company` and `0002_team`:

<!-- migration-example: merge-report.json -->

```json
{"arms":[{"id":"example/0003_sync-arm-1","parent":"example/0002_company","reversible":true,"safety":"additive"},{"id":"example/0003_sync-arm-2","parent":"example/0002_team","reversible":true,"safety":"additive"}],"base":"example/0001_person","entries":[{"base":null,"key":{"kind":"declaration","value":"company"},"key_text":"declaration company","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}},"outcome":{"kind":"kept","value":"ours"},"theirs":null,"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}}},{"base":null,"key":{"kind":"declaration","value":"team"},"key_text":"declaration team","ours":null,"outcome":{"kind":"kept","value":"theirs"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}}}],"format":"typebridge.migration-merge-report/v1","heads":["example/0002_company","example/0002_team"],"join":"example/0003_sync","opaque_transplants":[],"status":"merged"}
```

In v1, genesis has `base: null`; a single tip has its migration ID.
On workspace refusal `join` is `null` and `arms` is empty. `status` is
`merged` or `refused`; `arms` are `{id,parent,reversible,safety}`;
`opaque_transplants` are `{arm,step}`. A refusal prints the report, then fails
with `migration_merge_dropped_change`.

A merge with two maximal common tips emits
`typebridge.migration-merge-report/v2` on success and on workspace refusal.
It keeps the v1 heads, arms, join, entries, opaque transplants and status.
The comparisons are those used to admit or refuse the workspace.

- `base` is a label with `kind` (`genesis`, `migration` or `combined`) and
  `sources` (zero, one or two sorted IDs). The top-level v2 base is combined.
- Each item in `comparisons` lists the labels for one schema in `bases`
  and zero-based indices into the top-level `entries` array in `entries`.
- `blocking_keys` lists each still-blocking key once, in merge-key order.
  Its dropped, undecided or unresolved entries identify the comparisons
  that blocked it.
- `base_fallbacks` lists the validation diagnostics for discarded
  combinations. Each names the attempted `sources` and the `fork_sources`
  used instead.
- Each item in `resolutions` names a historical `join`, its `key`, both
  logical `inputs` and their values, the `recorded` choice and the proposed
  `workspace` value. Null means absent. The sorted `overrides` list names
  the first migration on each path toward the heads that changed the choice.

Here the company/team joins independently added office and league. Both
choices survive at the new join.

<!-- migration-example: merge-report-v2.json -->

```json
{"arms":[{"id":"example/0004_sync-arm-1","parent":"example/0003_x","reversible":true,"safety":"additive"},{"id":"example/0004_sync-arm-2","parent":"example/0003_y","reversible":true,"safety":"additive"}],"base":{"kind":"combined","sources":["example/0002_company","example/0002_team"]},"base_fallbacks":[],"blocking_keys":[],"comparisons":[{"bases":[{"kind":"migration","sources":["example/0001_person"]}],"entries":[0,2,6,10]},{"bases":[{"kind":"migration","sources":["example/0002_company"]}],"entries":[3,7,11]},{"bases":[{"kind":"migration","sources":["example/0002_team"]}],"entries":[1,4,8]},{"bases":[{"kind":"combined","sources":["example/0002_company","example/0002_team"]}],"entries":[5,9]}],"entries":[{"base":null,"key":{"kind":"declaration","value":"company"},"key_text":"declaration company","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}},"outcome":{"kind":"kept","value":"both"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}}},{"base":null,"key":{"kind":"declaration","value":"company"},"key_text":"declaration company","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}},"outcome":{"kind":"kept","value":"both"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}}},{"base":null,"key":{"kind":"declaration","value":"league"},"key_text":"declaration league","ours":null,"outcome":{"kind":"kept","value":"theirs"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}}},{"base":null,"key":{"kind":"declaration","value":"league"},"key_text":"declaration league","ours":null,"outcome":{"kind":"kept","value":"theirs"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}}},{"base":null,"key":{"kind":"declaration","value":"league"},"key_text":"declaration league","ours":null,"outcome":{"kind":"kept","value":"theirs"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}}},{"base":null,"key":{"kind":"declaration","value":"league"},"key_text":"declaration league","ours":null,"outcome":{"kind":"kept","value":"theirs"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}}},{"base":null,"key":{"kind":"declaration","value":"office"},"key_text":"declaration office","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}},"outcome":{"kind":"kept","value":"ours"},"theirs":null,"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}}},{"base":null,"key":{"kind":"declaration","value":"office"},"key_text":"declaration office","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}},"outcome":{"kind":"kept","value":"ours"},"theirs":null,"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}}},{"base":null,"key":{"kind":"declaration","value":"office"},"key_text":"declaration office","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}},"outcome":{"kind":"kept","value":"ours"},"theirs":null,"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}}},{"base":null,"key":{"kind":"declaration","value":"office"},"key_text":"declaration office","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}},"outcome":{"kind":"kept","value":"ours"},"theirs":null,"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}}},{"base":null,"key":{"kind":"declaration","value":"team"},"key_text":"declaration team","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}},"outcome":{"kind":"kept","value":"both"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}}},{"base":null,"key":{"kind":"declaration","value":"team"},"key_text":"declaration team","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}},"outcome":{"kind":"kept","value":"both"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}}}],"format":"typebridge.migration-merge-report/v2","heads":["example/0003_x","example/0003_y"],"join":"example/0004_sync","opaque_transplants":[],"resolutions":[{"inputs":[{"input":"example/0002_company","value":null},{"input":"example/0002_team","value":null}],"join":"example/0003_x","key":{"kind":"declaration","value":"office"},"overrides":[],"recorded":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"office"}}}}},{"inputs":[{"input":"example/0002_company","value":null},{"input":"example/0002_team","value":null}],"join":"example/0003_y","key":{"kind":"declaration","value":"league"},"overrides":[],"recorded":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"league"}}}}}],"status":"merged"}
```

## Rebase

`type-bridge migration rebase --onto app/name [--branch app/name] --environment E [--environment ...] [--accept-drop KEY ...] [--output text|json]`
rewrites an unpublished branch as new migrations on top of another head.

1. `--onto` and the branch must be distinct heads; `--branch` defaults to the
   only other head (`migration_rebase_unknown_migration` for an identity
   outside history, `migration_rebase_heads_required` otherwise). These are
   checked offline before any connection.
2. Before any file is written, each named environment is read as `verify`
   reads it: the database pair is connected without creating either; an
   absent journal database holds nothing; otherwise one read transaction
   checks the journal owner, control schema and import completeness and
   decodes the applied and rolled-back rows against the current history.
   The migrations an open apply or rollback plan names count as held. At
   least one environment is required.
3. Under the authoring lock, discover. The branch `R` is the branch head and
   its ancestors that are not `--onto` or its ancestors, in topological order;
   it must be a chain of single-parent ordinary migrations
   (`migration_rebase_nonlinear_branch`, with `migration_id`). A held branch
   migration refuses (`migration_rebase_branch_applied`, with `environment`,
   `migrations` and `hint`).
4. `B` is the fork point; `W` is checked with ours = `--onto`'s target and
   theirs = the branch head's target. A dropped, undecided or unresolved entry that no
   `--accept-drop` names refuses.
5. Each `r` in `R` is transplanted alone, in order, with `X0` fixed at
   `--onto`'s target and `current` continuing; its steps keep their ids. The
   rebased `r'` has parent the previous `r'` (the first: `--onto`) and name
   `NNNN_<base>`, `<base>` being `r`'s name without its `digits_` prefix and
   `NNNN` allocated in order after the largest ordinal of the whole history,
   so no removed identity returns. An `r'` with no step is skipped. There is
   no resolution step: when the rebased head does not reach `W`,
   `reaches_workspace` is false and `migration make` authors the rest.
6. Publish the rebased migrations with their previews, then delete each
   removed manifest and preview from the branch tip down; every intermediate
   directory is a valid history. A failed publication withdraws its files.
   A failed deletion (`workspace_migration_rebase_remove_failed`) names the
   failing file and every branch file still present (`leftover`): delete
   them by hand and do not rerun the rebase, which would transplant the
   branch again onto history that already holds it.

The environment read is not a lease: an environment that applies the branch
between the read and the deletion is not detected. An environment that
applied the branch but is not named fails closed afterwards
(`migration_typedb_record_identity_mismatch`). To recover it, restore the
old manifests from version control, roll the branch back there with
`migration rollback`, delete the old manifests again, and apply the rebased
history.

Rebased migrations take ordinals after every removed one, so no later
allocation returns a removed identity. When every branch migration is
skipped, nothing is written and the history's largest ordinal can fall below
the removed ones. `make` is offline and cannot know them: a later `make` with
a rebased-away migration's base name can allocate that migration's identity
again, and a journal that holds its retired pair then refuses
(`migration_typedb_record_identity_mismatch`), since the identity is in
history with another checksum. Do not reuse the base names of rebased-away
migrations. If it happened and no environment has applied the new migration,
delete its files and rerun `make` with another name.

The JSON form, for `0002_team` rebased onto `0002_company`, checked against
environment `staging`:

<!-- migration-example: rebase-report.json -->

```json
{"base":"example/0001_person","branch":"example/0002_team","entries":[{"base":null,"key":{"kind":"declaration","value":"company"},"key_text":"declaration company","ours":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}},"outcome":{"kind":"kept","value":"ours"},"theirs":null,"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"company"}}}}},{"base":null,"key":{"kind":"declaration","value":"team"},"key_text":"declaration team","ours":null,"outcome":{"kind":"kept","value":"theirs"},"theirs":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}},"workspace":{"kind":"fact","value":{"kind":"type","value":{"id":{"kind":"entity","label":"team"}}}}}],"environments":["staging"],"format":"typebridge.migration-rebase-report/v1","migrations":[{"id":"example/0003_team","parent":"example/0002_company","replaces":"example/0002_team","reversible":true,"safety":"additive"}],"onto":"example/0002_company","opaque_transplants":[],"reaches_workspace":true,"removed":["example/0002_team"],"skipped":[],"status":"rebased"}
```

`migrations` are `{id,parent,replaces,reversible,safety}`; `removed` lists the
branch in order; `skipped` the migrations with nothing to replay;
`reaches_workspace` is `null` for a refusal.

## Unbundle

`type-bridge migration unbundle --bundle FILE` recovers a history from a
generated package's history bundle. The bundle is decoded and replay-verified
under the workspace context, every manifest is written in history order with
a re-rendered preview, and the directory is discovered as ordinary history.
The configured migration directory may hold nothing but the authoring lock
(`workspace_migration_unbundle_directory_not_empty`). Every migration must
carry the workspace's application label
(`migration_generation_foreign_app_label`). A history that starts at
a legacy-frontier bridge is refused
(`workspace_migration_unbundle_adopted_history`): a bundle has no
adopted-genesis TypeQL. A journal cannot recover a history: it stores
identities, checksums and fingerprints only.

## Journal

### The database pair

The journal of managed database `NAME` is the TypeDB database
`NAME__tb_journal` on the same connection. The suffix is reserved; the pair
is one backup, restore, clone and delete unit. Binding refuses a journal on
another connection authority (`migration_typedb_database_authority_mismatch`),
the same name for both (`migration_typedb_database_pair_alias`) and any other
name (`migration_typedb_journal_database_name_mismatch`). The journal is
created by the first lease or write; read paths never create it, and a read
of an empty journal schema is `migration_typedb_journal_control_schema_absent`.
The pre-3.0 journal `NAME__tbv2_journal` is read only by the one-time import.

### Control schema

The journal contains exactly this schema, one owner row, one control row per
scope and journal rows; any other fact is
`migration_typedb_journal_database_not_exclusive`. The installed schema is
compared by declared identity (`migration_typedb_control_schema_mismatch`).
There is no version attribute: the labels are the version.

<!-- migration-control-schema: journal -->
```typeql
define
attribute typebridge-internal-journal-owner-key, value string;
attribute typebridge-internal-journal-owner-managed-database, value string;
attribute typebridge-internal-journal-owner-managed-scope, value string;
attribute typebridge-internal-control-scope, value string;
attribute typebridge-internal-lease-holder, value string;
attribute typebridge-internal-lease-fence, value string;
attribute typebridge-internal-lease-state, value string;
attribute typebridge-internal-next-sequence, value string;
attribute typebridge-internal-record-key, value string;
attribute typebridge-internal-record-sequence, value string;
attribute typebridge-internal-record-kind, value string;
attribute typebridge-internal-record-payload, value string;
attribute typebridge-internal-record-payload-digest, value string;
entity typebridge-internal-journal-owner,
    owns typebridge-internal-journal-owner-key @key,
    owns typebridge-internal-journal-owner-managed-database @card(1..1),
    owns typebridge-internal-journal-owner-managed-scope @card(1..1);
entity typebridge-internal-migration-control,
    owns typebridge-internal-control-scope @key,
    owns typebridge-internal-lease-holder @card(0..1),
    owns typebridge-internal-lease-fence @card(1..1),
    owns typebridge-internal-lease-state @card(1..1),
    owns typebridge-internal-next-sequence @card(1..1);
entity typebridge-internal-migration-journal,
    owns typebridge-internal-record-key @key,
    owns typebridge-internal-control-scope @card(1..1),
    owns typebridge-internal-record-sequence @card(1..1),
    owns typebridge-internal-record-kind @card(1..1),
    owns typebridge-internal-record-payload @card(1..1),
    owns typebridge-internal-record-payload-digest @card(1..1);
```

Fences and sequences are canonical decimal strings of nonzero `u64`; lease
state is `held` or `free`. The owner row has key `typebridge-journal-owner/v1`
and names the managed database and scope
(`migration_typedb_journal_owner_mismatch`). The managed database carries its
own reserved partition: a fence mirror, the legacy-cutover anchor and
data-step completion markers. When any reserved fact is present, the
partition must equal exactly:

<!-- migration-control-schema: managed -->
```typeql
define
attribute typebridge-internal-control-scope, value string;
attribute typebridge-internal-lease-holder, value string;
attribute typebridge-internal-lease-fence, value string;
attribute typebridge-internal-lease-state, value string;
attribute typebridge-internal-legacy-cutover-key, value string;
attribute typebridge-internal-legacy-cutover-scope, value string;
attribute typebridge-internal-legacy-cutover-fingerprint, value string;
entity typebridge-internal-migration-control,
    owns typebridge-internal-control-scope @key,
    owns typebridge-internal-lease-holder @card(0..1),
    owns typebridge-internal-lease-fence @card(1..1),
    owns typebridge-internal-lease-state @card(1..1);
entity typebridge-internal-legacy-cutover,
    owns typebridge-internal-legacy-cutover-key @key,
    owns typebridge-internal-legacy-cutover-scope @card(1..1),
    owns typebridge-internal-legacy-cutover-fingerprint @card(1..1);
attribute typebridge-internal-data-step-key, value string;
attribute typebridge-internal-data-step-scope, value string;
attribute typebridge-internal-data-step-migration, value string;
attribute typebridge-internal-data-step-id, value string;
entity typebridge-internal-data-step,
    owns typebridge-internal-data-step-key @key,
    owns typebridge-internal-data-step-scope @card(1..1),
    owns typebridge-internal-data-step-migration @card(1..1),
    owns typebridge-internal-data-step-id @card(1..1);
```

### Rows

A journal row is one record: `record-key` `"<scope>#<sequence>"`,
`control-scope`, `record-sequence`, `record-kind`, `record-payload` (the
record's canonical JSON) and `record-payload-digest` (lowercase hex SHA-256 of
the payload, checked on read: `migration_typedb_payload_digest_mismatch`).
Kinds: `plan`, `event`, `backfill-event`, `data-step-event`, `applied`,
`rollback-plan`, `rollback-event`, `rolled-back`, `legacy-import`,
`import-complete` (`migration_typedb_record_kind_unknown` otherwise).

Appending is one write transaction that compare-and-sets the scope's control
row (scope, holder, fence, `held`, sequence `N`), rewrites it with `N + 1` and
inserts the row with sequence `N + 1`; a mismatch is
`migration_execution_stale_fence`. `next-sequence` holds the last assigned
sequence. Every payload has `format` `typebridge.migration-execution-record/v1`,
a `kind` equal to the row kind, the `scope` and the `fence`, under canonical
JSON with a 1 MiB, depth-16 ceiling.

### Ledger records

`applied` is `{"fence","format","kind":"applied","manifest_digest","migration_id","scope","source_declared","source_semantics","target_declared","target_semantics"}`:
the checksum and the manifest's endpoint `declared_identity` and `semantics`.
`rolled-back` has the same members with source and target swapped. The
`applied` record of the v1 example at fence 1:

<!-- migration-example: applied-record.json -->

```json
{"fence":1,"format":"typebridge.migration-execution-record/v1","kind":"applied","manifest_digest":"2039faac28e775a38447a8fbdcc0ee5cf8469dc6dea0a77f56d343082a4b7f19","migration_id":{"app_label":"example","name":"0001_person"},"scope":"example-schema","source_declared":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"622aeeca886bd659a588032a736a4a46d84d6765ddc4baaad2ab6e71b6468079","domain":"typebridge.schema.managed-declared-identity"},"source_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"98ae07f610ca9e05e49c349f1b7fa0c1cb67b806e2923e10fc765b23be454958","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"},"target_declared":{"algorithm":"sha256","canonicalization":"typebridge.managed-declared/v1","digest":"7cb0058ce4bc5b85e2c6d69084bc9dd9cf5110f0453ce5be52b2019f773cbbe4","domain":"typebridge.schema.managed-declared-identity"},"target_semantics":{"algorithm":"sha256","canonicalization":"typebridge.managed-semantic/v1","digest":"f3db4f70427ba8bef62c2f65ee96f2a914d3b311dcac931eecb655726fc4e0a9","domain":"typebridge.schema.managed-semantic","semantic_profile":"typedb-3.13.6/v1"}}
```

The applied set is computed in sequence order: each `rolled-back` record
retires the latest earlier unretired `applied` record with the same identity
and checksum (`migration_execution_unmatched_retirement` otherwise). Records
are append-only.

Records are decoded against manifests: for each `applied` and `rolled-back`
row the reader rebuilds the expected record from every manifest of the history
at the row's fence and requires exactly one byte-identical match. Several
matches, or a row that matches none and is not part of a retired pair, refuse
the ledger with `migration_typedb_record_identity_mismatch`.

**Retired pairs.** A row that matches no manifest is accepted only when:

1. no manifest of the history has its identity, at any checksum;
2. it is a well-formed record of this scope: canonical JSON with exactly the
   record's members, format v1, its kind, a nonzero fence, a valid identity,
   a 64-hex checksum and four fingerprints of the managed declared-identity
   and managed-semantic domains;
3. in sequence order, each such `rolled-back` row retires the latest earlier
   unpaired such `applied` row with its identity and checksum, and its source
   and target fingerprints are that row's target and source;
4. no such row stays unpaired.

Retired pairs never enter the applied set; `verify` lists them as
information. They let a database that applied and rolled back a branch read
its ledger after a rebase deleted the branch's manifests. Writing `applied`
requires the manifest in history, the record equal to the re-derived one and
the identity and checksum at their position in the open plan; an equal record
under the same fence is idempotent, anything else
`migration_typedb_applied_record_conflict`. `rolled-back` mirrors this against
the open rollback plan (`migration_typedb_retirement_conflict`,
`migration_typedb_foreign_retirement`).

### Plans

`plan` holds `lowering_profile`, `manifest_digests`,
`manifest_plan_fingerprints`, `migration_ids` (aligned, in execution order),
`observed_live_source`, `semantic_profile`, `source_applied`,
`source_declared`, `source_frontier`, `source_semantics`, `target_declared`,
`target_frontier` and `target_semantics`. `rollback-plan` holds
`rollback_ids` (children first) and `remaining_applied` instead of the
frontiers. A plan is built only from an exact verified plan whose observed
applied set and live schema equal its source
(`migration_execution_stale_applied_set`,
`migration_execution_stale_source_state`), with one scope and profile except
across one profile bridge (`migration_execution_plan_binding_mismatch`). On
read it is re-derived and compared byte for byte. At most one plan is open per
scope (`migration_typedb_open_plan_exists`,
`migration_typedb_multiple_open_plans`); completion deletes the plan and its
events. `verify` reports an open plan as `migration_typedb_open_plan` with its
identities, read without manifests.

### Events and recovery

| Kind | Members besides the header |
| --- | --- |
| `event` | `migration_id`, `manifest_digest`, `group_ordinal`, `first_step_index`, `schema_delta_step_index`, `end_step_index`, `event_kind`, `observed_target` |
| `rollback-event` | `migration_id`, `manifest_digest`, `step_ordinal`, `event_kind`, `observed_target` |
| `backfill-event` | `migration_id`, `manifest_digest`, `operation_ordinal`, `manifest_step_index`, `plan_fingerprint`, `direction`, `event_kind`, `completion` |
| `data-step-event` | `migration_id`, `manifest_digest`, `step_id`, `direction`, `event_kind` |

`event_kind` is `before_commit`, `committed`, `commit_outcome_unknown`,
`definitely_aborted` or `formal_only_advanced`. Each event names an identity
and checksum at its position in the open plan. Recovery compares a group's last
event with the observed live state: run from the source, repair the
checkpoint when the target is observed after `committed`, `before_commit` or
`commit_outcome_unknown`, and otherwise require operator recovery
(`migration_execution_ambiguous_group_state`). A data step's truth is the
managed-database marker keyed `[scope, app_label, name, step_id]`, committed
with its program.

### Leases and ownership

A lease is (scope, holder, fence). The holder is 1 to 128 bytes of
`[A-Za-z0-9._-]` (the CLI uses `type-bridge-cli`); the fence increases on every
acquisition and a new acquisition takes over. Every journal operation
re-checks the control row and every managed-database write the fence mirror.
The owner row binds the journal to one managed database and scope
(`migration_typedb_journal_owner_scope_mismatch`); manifests used against a
journal match its scope and profiles (`migration_typedb_manifest_*_mismatch`).

### Import and legacy ledgers

At the first lease, a journal without `import-complete` imports the pre-3.0
journal verbatim, then appends `legacy-import` and `import-complete`
(`typebridge.migration-journal-import/v1`). A legacy-frontier bridge is
recorded by import, cannot be applied (`migration_legacy_import_required`) and
cannot be rolled back (`migration_rollback_legacy_bridge_permanent`).

## Commands

`type-bridge [--manifest typebridge.yaml] migration` has the subcommands
`make`, `plan`, `regenerate-previews`, `merge`, `rebase`, `unbundle`,
`apply`, `verify`, `abandon-plan`, `rollback` and `upgrade-profile`. A failure
prints `error: ...` (with a `hint:` line when the diagnostic has one) and
exits 1; an argument error exits 2.

Connected commands resolve one named environment, require `migrate: true`
(except `verify` and the environment reads of `rebase`), require a supported
workspace profile, discover the history and bind approvals offline before
connecting. `verify`, `abandon-plan` and `upgrade-profile` require the pair
to exist; `apply` and `rollback` create missing databases.

- **make** `--name N`, or with `--backfill-intent F` or repeated
  `--data-step F`: source = the default head's target (genesis when empty),
  target = the workspace schema; equal states print "history already reaches
  the desired schema". Backfill and data forms require the workspace to equal
  the head (`migration_backfill_generation_schema_drift`,
  `migration_data_generation_schema_drift`). The candidate is regenerated under
  the lock and compared (`workspace_generated_migration_stale`).
- **plan** checks every preview, then prints the default head's path from an
  empty database as `app/name  safety=<class>  reversible=<bool>`, and under
  each join every parent as `  join parent app/name  safety=<class>
  reversible=<bool>`.
- **regenerate-previews** `[--check]` re-renders every preview; `--check`
  lists differences and exits 1. A stale profile-bridge preview is refused;
  `migration upgrade-profile` rewrites it.
- **apply** `--environment E [--approve app/name ...]` targets the default
  head: validate registered user steps (`migration_user_step_unregistered`),
  bootstrap or import the journal, load the applied set, check the live
  schema against the frontier, then plan and execute under a lease. Policy:
  `formal_only`, `schema_metadata`, `additive` and `conditional` run;
  `backfill_required`, `destructive` and `opaque` need an approval;
  `unsupported` is rejected. `migrations.destructive: reject` tightens only
  `destructive`. An approval binds the exact transition and never authorizes a
  rollback (`migration_apply_approval_required`,
  `migration_apply_safety_policy_rejected`).
- **verify** `--environment E` is read-only: applied ledger, live semantics
  against the frontier, workspace against the default head, pending work and
  capabilities. A clean run prints "migration state is coherent", the frontier
  and the retired migrations; findings print as `drift: ...` and exit 1.
- **rollback** `--environment E --remove app/name ... [--approve ...] [--execute] [--output text|json]`
  prints the offline preview (`typebridge.migration-rollback-preview/v1`) and,
  with `--execute`, re-plans against the ledger. Refusals include
  `migration_rollback_irreversible`, `migration_rollback_irreversible_data`,
  `migration_rollback_irreversible_backfill`, `migration_rollback_profile_bridge`
  and `migration_rollback_approval_required`.
- **abandon-plan** `--environment E` clears one open plan at a completed
  manifest boundary (`migration_typedb_abandon_plan_unsafe` otherwise); the
  ledger is kept.
- **upgrade-profile** `--environment E --to P [--name N]` authors or reuses
  the profile bridge from the single head
  (`migration_upgrade_profile_divergent_heads` with the two-head hint) and
  records it in the moved environment
  (`migration_upgrade_profile_live_drift`).
- **merge**, **rebase**, **unbundle**: see above.

Generated packages embed the history bundle and run the same planner,
coordinator and journal through `MigrationCatalog`: the caller supplies the
applied set, the policy is always the default policy, `verify` takes no
desired schema, and an empty plan is `migration_execution_empty_plan`.

## Interoperability

Manifests, joins, history bundles and journal records are defined above to
the byte. Previews (`.typeql` files) are derived files of the reference
engine, for review only: no reader trusts them, they are not part of
interoperability, and another implementation may render its own. These are
defined only by the reference engine (paths under `type-bridge-core/crates/`):

- reverse acceptance: a `reverse` is recorded only when the manifest
  verifies with it, the inverse replays to the exact source and needs no
  assertion (`schema-migration/src/manifest.rs` `rebuild_verified_manifest`,
  `generate.rs` `REVERSE_REJECTION_CODES`);
- function-body references, which are dependency edges
  (`schema-migration/src/function_dependencies.rs` `references`);
- schema validation and resolution, which decide whether a state exists
  (`contract/src/schema.rs` `DeclaredSchema::from_facts`,
  `schema/src/resolve.rs`);
- Split-YAML compilation, the source of `make`'s target schema
  (`schema/src/normalize.rs`, `schema/src/assembler.rs`);
- semantic value comparison for range narrowing
  (`contract/src/value.rs` `semantic_cmp_same_domain`) and named time-zone
  validation against `typedb-iana-2024a/v1` (`schema/src/timezone.rs`);
- the backfill plan members and their checks
  (`contract/src/migration_backfill.rs` `AttributeBackfillPlan`) and
  data-step capabilities (`contract/src/migration_data.rs` `DataStep::new`);
- journal records other than `applied` (plans, events, backfill events,
  rollback plans and events, `rolled_back`;
  `schema-migration-typedb/src/wire.rs`);
- the lowering-registry document beyond the pinned fixture, and provider
  TypeQL lowering (`schema-migration/src/lowering.rs`);
- legacy-bridge inputs: the `python-source-sha256/16` checksum and the
  adopted-genesis parser (`schema-migration/src/legacy.rs`).

## Compatibility

- v1 ordinary migrations and bridges, and v2 joins, retain their wire
  formats. Only early 3.0 pre-release builds wrote v1 arms. These arms
  still discover, apply and roll back under the ordinary reversibility
  rules. A later merge needing their origins
  refuses with `migration_merge_join_provenance_unverified`. A shared
  join alone does not require proving its old arms again.
  A v1/v2-only directory reader refuses a [v3 arm](#merge-arm-manifest-v3)
  with `migration_discovery_unknown_format`.
- The journal format is unchanged by merge and rebase; the retired-pair rule
  only accepts rows an older reader refuses.
- The history-bundle format stays `typebridge.migration-history-bundle/v1`;
  its entries may include v2 joins and v3 arms.
- A history crossing a profile bridge on one branch only cannot be merged
  (the unbridged head is refused by discovery); bridge both branches first.
- Two branches that allocate one `NNNN_<base>` cannot coexist in one history;
  rebase one of them.

## Examples

The examples above are the exact files of `tests/contracts/migration`, without
the Markdown line terminator. Engine tests re-derive each of them and check
that this page embeds their bytes and manifest checksums. The merge examples
include a v2 join, a v3 arm with its original seed step, and v1 and v2
reports for the single-base and combined-base cases.
