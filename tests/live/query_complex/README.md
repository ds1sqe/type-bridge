# Complex generated-query fixture

The query joins twelve bindings across a chain and a star: person (including
employee subtypes), company, department, project, task, office, and six keyless
relations. Conditions cover separate witnesses on a multi-valued field,
optional scalar presence, ordering, string matching, disjunction, and negation.
The fixture also checks abstract reads and canonical manager filters. All four SDKs use explicit subtype bindings for polymorphic reads.

```mermaid
graph LR
  e{Employment} -- worker --> p[Person / Employee]
  e -- employer --> c[Company]
  m{Membership} -- member --> p
  m -- department --> d[Department]
  l{Located} -- department --> d
  l -- office --> o[Office]
  z{CompanyOffice} -- company --> c
  z -- office --> o
  a{Assignment} -- worker --> p
  a -- project --> j[Project]
  x{ProjectTask} -- project --> j
  x -- task --> t[Task]
```

`fixture.py` owns the size-parameterized data generator, independent known
answers, and raw TypeQL oracle. The scaling suite can import `seed_queries(size)`
and `expected_rows(size)`. Every generated SDK runs against the same seeded
database, compares its complete selected values, and checks first/count/exists.
The runner applies the generated migration and deletes both the exact database
and its journal on success or failure after its fresh read probe. It never starts or reconfigures TypeDB.

Install the repository Python/dev dependencies and Node development dependencies
as described in `DEVELOPMENT.md`. Rebuild the editable Python core after Rust
changes. Use a disk-backed `TMPDIR` and the existing Cargo target directory:

```bash
TMPDIR="$HOME/.cache/type-bridge-complex/tmp" \
CARGO_TARGET_DIR="$PWD/target" \
CARGO_BUILD_JOBS=24 RUSTUP_TOOLCHAIN=1.94.1 \
uv run --no-sync python tests/live/query_complex/run.py \
  --server '3.16.0-rc1,127.0.0.1:1730,8001' \
  --database-prefix type_bridge_complex_ \
  --size 16 --output tmp/complex-query
```

Server arguments are `version,address,http-port`; replace the example endpoints
with the existing servers. The local fixture uses `admin`/`password`. Output must
be a fresh directory. `--sdk python|node|rust|c` can restrict an iteration; omit it
for acceptance. Size 16 returns `P0002/job-0002` and `P0008/job-0008`; size 1
exercises empty matches. List iteration may require the explicit upstream capability skip described below.

Evidence includes native/consumer build logs, emitted packages, raw answers,
and each SDK's observed JSON. A command failure identifies its evidence log.

The runner preserves the original `select; distinct; sort;` raw statement byte for byte, and measures it alongside the current sorted statement and the equivalent fetch-only oracle. Each runs in a separate
process with a 20 second client timeout; `oracles.json` records its outcome and
elapsed time. SDK consumers have a 60 second timeout. Before deleting a database,
the runner waits and opens and closes a fresh read transaction on that database.
A failed probe retains the database and journal and reports their exact names.
Python provider statements are captured in `python-statements.jsonl` for shape
comparison with both raw statements. The fetch-only answer is the comparison
oracle for SDK results; the sorted oracle must agree whenever it completes.

The root Pyright configuration excludes `python.py` because its generated
package exists only in a staged run. The runner checks that consumer with the
staged package on its import path before opening a database.

The generated programs also exercise 2/4/6/8/10 binding prefixes. Every width
has independent known answers, rows, first, count/exists, offset/limit, root
pagination with total, and grouped counts. The size parameter controls the
ordinary P-prefixed data; twelve fixed W/X-prefixed records each fail exactly
one filter. The generator asserts that property. The live runner drops each
filter in turn at every width where it applies and requires the raw row count
to change: 53 independent exclusion checks, plus six baseline checks per server.
This prevents another condition from masking a filter regression.

The identifier disjunction admits P/W prefixes and rejects X. A negated
cross-note prefix and a separate note-presence predicate have separate witnesses;
a positive note-prefix predicate would imply presence and make that test vacuous.
Company prefix, blocked department, office site, priority, and cross-field score
comparison each have their own witness. The twelve-binding cross-field witness
passes the task condition, so that condition cannot mask the comparison. P0004
still demonstrates the smaller-join boundary; the added witness proves it at
the widest join too. Both present and missing nicknames occur in answers.

The historical original sorted statement is retained byte for byte with its
own known answer. On size16 the current full query returns P0002/P0008, while
the historical predicate set also admits three witnesses. The current sorted
and fetch forms have the same predicates and must agree; the historical form
is separate evidence and does not claim equivalent filtering or performance.

There is a public surface gap: structural optional branches and arbitrary field
list membership have no typed-query or generic-Plan builder. The typed fixture
uses disjunction and captures the `try` blocks used for optional attribute
hydration. Finite OR-of-equalities remains available as shown in the surface
table; arbitrary list membership still has no typed builder. Separate raw programs use
real optional branches and real `let ... in [...]` list iteration through each
SDK's `execute_query`/`executeQuery` entry point. TypeDB versions that reject
lists with `REP254` are recorded explicitly; optional-branch checks still run.
The internal Rust plan fixture proves `QueryPattern::Try` lowering at four and
ten bindings. The current contract IR has no list operand or membership node.

The supported condition shapes are summarized below. “Finite OR” means explicit
OR-of-equalities, not a list operator. “Hydration” means existing optional field
loading, not a user-authored optional structural branch. Manager filters below
refer to the canonical filter unless the compatibility lookup is named.

| SDK and surface | Equality/range | String match | Finite membership | NOT / OR | Optional branch | Cross-field comparison | Order / offset / page / group |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Python typed query | Yes | Yes | Finite OR; IID set | Yes / Yes | Hydration only | Yes | Yes |
| C typed query | Yes | Yes | Finite OR; IID set | Yes / Yes | Hydration only | Yes | Yes |
| Python manager filter | Yes | No; compatibility string lookups only | Compatibility `__in` lookup | No / No | No | No | No |
| C manager filter | Yes | No | No | No / No | No | No | No |
| Python generic Plan | Yes | Yes in context DSL | No | No / No | No | Yes | No |
| C generic Plan | Yes | No | No | No / No | No | Yes | No |
| Python raw TypeQL | Yes | Yes | Server capability | Yes / Yes | Yes | Yes | Yes |
| Node raw TypeQL | Yes | Yes | Server capability | Yes / Yes | Yes | Yes | Yes |
| Rust raw TypeQL | Yes | Yes | Server capability | Yes / Yes | Yes | Yes | Yes |
| C raw TypeQL | Yes | Yes | Server capability | Yes / Yes | Yes | Yes | Yes |

Abstract managers and subtype bindings read descendants. Generic PlanBuilder reads
require `subtypes` explicitly; `exact` on an abstract type fails at build with
`query_plan_abstract_exact_read`. Rust generates no `exact()` and C generates
no `<m>_exact` for an abstract model.
The step programs read abstract models through their subtype bindings.

| Comparison shape | Typed query | Canonical manager | Generic Plan | Raw TypeQL |
| --- | --- | --- | --- | --- |
| Cross-numeric-type comparison | No | No | Yes; TypeDB semantics | Yes; TypeDB semantics |

Typed queries and managers require the same scalar value type, including numeric
types. Plan and raw comparisons are passed to TypeDB without client predicate
evidence comparison. TypeDB 3.16.0-rc0 compares integer
`9007199254740993` equal to double `9007199254740992.0` and reports decimal
`-0.10000000000000001dec` greater than double `-0.1` (a probable upstream ordering
bug). Cross-type results can also depend on query shape; Plan follows its exact
emitted TypeQL statement. See the comparison section of the typed-query guide before using this
escape hatch.

The abstract-read matrix uses abstract entity `Party`, abstract relation
`Association` (concrete `Friendship`), and both types as role players
(`Friendship.participant` and `Relay.edge`). Each SDK runs a table of cases:

| Read position | Python / Node | Rust | C |
| --- | --- | --- | --- |
| Standalone binding, rows / first / one / count / exists | Subtypes | Subtype family | Subtypes |
| Role player and selected links peer | Subtypes | Subtype family | Subtypes |
| Nested role-player hydration | Both model kinds | Both model kinds | Both model kinds |
| Field and non-root model group keys | Both model kinds | Both model kinds | Both model kinds |
| Sort key, page with total, collected page | Both model kinds | Both model kinds | Both model kinds |
| Filtered reads / IID lookup | Both model kinds | Both model kinds | Filtered reads; C has no IID condition yet |

Grouping a root by that same binding remains an intentional contract refusal;
the model-group test groups selected relation roots by their abstract player.
All four SDKs check abstract exact reads statically.

The fixture is registered as an ordinary integration test in
`tests/integration/schema/test_query_complex_live.py`. The CI schema integration
job runs its size16 case through all four SDKs alongside generated projection
acceptance. See the testing guide for the pytest command. Larger size values
remain available to the scaling plan through the standalone runner/data generator.

The correctness programs read through step values: `step_queries.ts`,
`step_queries.py`, `step_queries.rs` and the `step_join` of `c.c` build the
same join, and the scaling runner reads `step_queries.ts` too.
`queries.py` and `queries.ts` keep the legacy session for perf scaling (and
its 2.3.3 comparison). In Python the legacy session also serves the
reads with no step spelling yet, each named where the program uses it: sorted
tuple rows, counting the distinct models of one tuple column, grouping by a
model, collecting the players of a row's relation, a statement limit and the
hydration trace. The Node program reads everything through steps: it collects
players with `collect`, counts the join's root rows, shows a statement limit
of one refusing a tuple read of two models (`statement_count_limit`), and
traces that read: the bound selection, then one hydration per model column,
sent only when rows came back. It groups friendships by party and relays
by association with `edge.groupBy(root)`.
C keeps three such reads (counting the distinct models of
one tuple column, grouping by a model, collecting the players of a row's
relation) in `c_legacy.c`, compiled with the legacy layers beside `c.c`. The Python files require a staged generated package; the runner explicitly
invokes Pyright on `python.py` in its staged project. The Node and Rust
runners copy their helpers alongside the program.

Rust uses read steps throughout the join. It sorts the joined rows by person
identifier and employment note before selecting the pair. Each matching
person contributes one tuple, so counting the roots gives the distinct person
count for this fixture. The abstract cases group relations by their player
and stage a page of relations with collected players alongside a count of
the relations in the same read transaction.

At widths 2 and 10 the Rust program checks the executed tuple read against
its explanation. One bound selection runs first. Each model column then
needs IID hydration when the selection returns rows. An empty selection
sends no hydration statements. At size 16 and width 2 a statement limit of
one refuses the read with `statement_count_limit`.
