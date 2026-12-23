# Writes suite

Each staged program is written in Python, TypeScript, Rust and C. The suite
compares their plan bytes, answers and resulting database state directly
and over the proxy.

`purchase/` holds the program contract:

- `typebridge.yaml` and `schema/`: the workspace every binding generates its
  package from. It is the schema of the SDK golden purchase plan; like the
  schema the live fixture defines, it has no keys or cardinalities.
- `program.json`: the steps and their data. `seed` inserts one item, account
  and doctor. `program` stages the purchase, a touch of every doctor's on-call
  value and a batch insert of 50 orders (given rows) in one transaction. `read`
  counts the state back in a read transaction. `journeys` then stages, in one
  transaction, a put (doctor D2, created since none matches), an update
  that returns D2 on call, an insert of purchase R1 with the item and
  account the same write inserts, and a delete of O1. `read_back` then fetches
  R1 and checks its exact type, order ID and both players' identifiers
  on the returned model. `after` checks the remaining state. `rollback`
  discards the staged doctor D3 and commits only D4.
- `expected.json`: the canonical bytes of every plan (hex), every answer as
  `[kind, value]` (`count` for counted writes and reads, `rows` for the
  number of models, `exists` for 0 or 1), the provider state and the
  proxy's commit outcomes.

`constraints/` inserts a doctor twice; the key rejects the second commit with
a typed failure.

`subtypes/` is the purchase schema plus `rush sub purchase`. The fixture
seeds purchase O1 bought by A1 and rush R1 bought by A2, and its state checks
answer each read in raw TypeQL. One read transaction counts the buyers of
`subtypes(purchase)` through `links` (O1 and the rush: 2), the same for A2
alone (the rush: 1), and of `exact(purchase)` (O1: 1).

`shop/` is the checkout example of `docs/guide/checkout.md`: a whole cart (its
stock checks, total, balance check, stock and balance updates and order lines)
is one plan. Every shop statement ends in `count()`. `program.json` checks out
a cart, then a cart with a sold-out line and a cart over the balance (both count
0, nothing written), two carts in one transaction (the second sees the first's
charge), and a `race` step: eight buyers commit the same checkout of the last
lamp at once, each retrying a retry-safe conflict, and the step answers the sum
of their counts (1).
The live fixture leaves out of its proxy commit log the attempts that lost the
race (STC2), since their number depends on timing.

The purchase, constraints and subtypes programs are
`examples/purchase/{python,ts,rust,c}/`; the shop programs are
`examples/shop/{python,ts,rust,c}/`. Every program writes step statements and
reports the canonical plan bytes from its SDK. In `purchase`, `constraints`
and `subtypes`, each statement has a list of hex strings in execution order.
For example, `read_back` has two plans, one to select purchases and one to
fetch the models with their players. The shop uses one hex string per
statement, which the comparer reads as a list of one.

Python, TypeScript and Rust also report the purchase program explanation,
while C omits it because its step `explain` returns TypeQL text.

The Rust purchase program builds the constraints and subtypes suites with
the feature of that name. Each program prints one JSON report. With
`TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE` and
`TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT` set it also runs the program on both
transports.

```bash
# Offline plan checks for every writes program, the shop scenarios included
uv run python scripts/ci/run_sdk_conformance.py writes --offline \
    --semantic-profile typedb-3.13.6/v1 --output <new directory>
# Plan bytes, answers and state on a live TypeDB 3.16
uv run python scripts/ci/run_sdk_conformance.py writes \
    --semantic-profile typedb-3.13.6/v1 --expected-server-version <version> \
    --address <host:port> --http-port <port> \
    --output <new directory>
```

The runner generates the four packages, builds the programs, and for a live
run serves the server crate's `sdk_writes_fixture_serves_until_stopped`
fixture. Each binding gets fresh direct and proxy databases with the program's
schema and seed. The runner publishes `<program>/<binding>.json`
(`typebridge.sdk-writes-report/v1`) and `<program>/comparison.json`. Live
reports and summaries include the server version observed by the fixture.
`sdk_writes_compare.py` requires every report to equal `expected.json`, which
`schema-codegen`'s `rust_plan_builder` tests tie to the hand-built golden
purchase.

For a shared local server, `TB_SDK_WRITES_DATABASE_PREFIX` selects the fixture's
owned database prefix (the runner's `--database-prefix P` sets it to `P_writes`,
and names every other suite's databases `P_<suite>_...`) and
`TB_STAGED_PROXY_PORT_RANGE=first-last` gives the
fixture an inclusive range for its four proxy ports. The fixture drops its
databases on exit.

## Shop scenarios

`scenarios/scenarios.json` holds the common seed and names each story’s
statement, cast, extra givens, expected answer and state. The four statements
files in `examples/shop/scenarios/` use generated model steps. The runner builds
each package once and starts the fixture afresh for each executable story.
Before and after each statement the fixture reads the model IIDs and their shop
keys in raw TypeQL for each database. The comparer uses these keys to check
returned models, including the ones a statement inserts, and role players. The fixture reads the resulting state in raw TypeQL after the write.
C’s printer reads each returned model type through its generated view because
the C ABI has no generic model view.

`scenarios/expected.json` holds the core’s canonical plans for each actor
in each recorded story. Offline, each program prints the plan bytes of its
statements through its SDK's plan bytes accessor, one `["plans", [...]]` line,
without a connection (`<statement> <actor> plans`), for every recorded actor.
The comparer checks every actor’s bytes, including input values, against that
actor’s recording. The plans a program fires are the accessor’s, because
firing a statement and the accessor build it through one function:
`Plan._program` in `type_bridge/_step_results.py` (Python), `StepPlan.program`
in `type-bridge-core/crates/node/typescript/steps.ts` (TypeScript), `program` in
`type-bridge-core/crates/rust/src/step/fire.rs` (Rust) and `build_statement` in
`type-bridge-core/crates/c/src/plan_builder/steps.rs` (C). So a live run checks answers and
stored state, not the plans again. Direct and proxy answers are checked
independently. Model answers carry the type, IID, fields, deleted flag and
role-player IIDs.

Danial and Jack each buy a Coke. In the last-Coke race, eight buyers compete
for one. In the staged checkout, the same eight buyers pay first, take the last
unit and write an order in one transaction. Only one buyer keeps the charge
and gets an order. The other seven payments roll back when taking the unit
returns `query_model_exactly_one`. Each race runs 14 rounds per route. Each round
starts a fresh pair of databases and rotates the cast across SDKs. The runner’s
monotonic clock must place the last release before the first complete answer,
including the first claim in a packer’s loop. For purchases the comparer
reconciles orders, stock and charges against the fixture’s raw reads.

On the direct route, the comparer reads participation from each racer’s own
process trace and takes the binding’s word for the conflict code. No server
attests to either. Each provider result, including a zero-row write, must
carry the expected statement’s fingerprint. A refused checkout attempt sends
exactly the payment and the take: it rolls back before the order is written.
On each retry the direct trace must
show a failed commit followed by a fresh execution. The highest retry number
plus one gives the peak attempts per claim (one with no retries), bounded at 21.
The proxy logs the outcome of each write transaction it executes. Subtracting
conflicts from the round total must leave one terminal exchange per buyer,
or one per open order plus one final empty claim per packer. A dropped answer
leaves its order unanswered and fails the round.

For each race and route, each SDK must contend in at least half the rounds it
enters, with a conflict from one of its own racers or, in a two-racer round,
from either racer. In every proxy round the racers’ conflict counts must add
up to the proxy log’s `STC2` count. Requiring every round would fail healthy runs because an SDK’s racers
can all win or be refused without a conflict, as happened in about 1 in 6,000
SDK-rounds across 16 healthy runs. When an SDK has two racers in a round, the
rule is per SDK, so one of the two may not conflict in that round.

Eight packers each claim the oldest open order until an empty answer.
The first claim waits for release. In a valid round each
returned model matches a distinct raw order, each packer’s orders rise in
placement time, all twenty orders are gone, and balances and stock are
unchanged.

All four SDKs run B-bay’s shelf delete, which answers its two cheapest
sold-out listings, and Noor’s unstocked Item delete. Each checks the
catalog and the answers, including the volume of a Drink and the author
of a Book.

Noor reads every store’s inventory under 25 with each product’s buyers.
The application makes one read, recorded as six plans. It groups adjacent
rows by store IID to display the inventory. B-bay has a paperback with
no buyers and a Coke with Jack. Night Owl has no items. An iced tea
at exactly 25 is excluded. The `inventory` answer keeps this order.
For `read_only` stories compare raw state and key-to-IID assignments
before and after, then compare with the expected shop state.

Four stories state TypeDB’s rows. Night Owl lists, at stock 0, each drink
dearer than a drink under 10. Water (2), iced tea (5) and Coke (19) give three
rows, so the insert runs three times and Coke is listed twice. In the same
story with the dearer drinks selected and made distinct first, each drink is
listed once. All four SDKs run both statements. Night Owl puts a Coke
listing while it already lists Coke twice: the put answers both listings and
inserts none. B-bay adds 5 to the balance of the account opened first. The sort
key binds the opening date, so Alice’s account, which has none, is not a row,
and Danial gets the bonus.

The table reports each SDK and route.

### Adding a scenario

In `scenarios/scenarios.json`, name the `statement` and `cast`. Tell the story in
`given`, `when` and `then`. Say what it proves in `claim` and what would disprove
it in `fails_if`. Put extra setup queries in `givens`, or use `setup_from` to
reuse another story's cast and givens. Put expectations in `answer`
and `state`. Models from a statement without a sort have no defined order,
so they are compared as a set. Use `race: true` for concurrent actors. The packers set
`repeat_until_empty` to true so each packer keeps claiming orders until none
comes back. The checkout’s `answer.refusal` gives the error code its drivers may
accept. Use `waiting` for a current limitation: `scenario`, with today’s
`answer` and `state`, for a story the core cannot record yet (it fails with
`now passes; remove waiting` once it passes), or `<sdk>.statement` for an SDK
that cannot spell the statement.

Add one function taking the actor’s name in each SDK’s statements file under
`examples/shop/scenarios/{python,node,rust,c}`. Return one statement or the
statements to stage together, with the last supplying the answer. C and Rust
also need one name-to-function registration line each. Record the core plan
bytes from the `schema-codegen` crate’s `rust_plan_builder` test under the
story and actor names in `scenarios/expected.json`. Add a faulty report row to
`tests/unit/compat/test_sdk_writes_compare.py`. Its failure must name the scenario, SDK and route.
