# SDK queries

This suite compares real Python, Node, Rust, and C typed-query producers
against one canonical set of 35 selected observations on each supported
TypeDB profile. It includes the former three-binding smoke rows in the
four-binding query journey.

Its 18 transition cases are accepted live across all four bindings.
The G05, G06, G08, and G13 rows are evidence-only within this suite; their
broader cross-slice acceptance belongs to the artifacts suite.

The contract consists of:

- `catalog.json`: source identities, projection fingerprints, binding map,
  the exact selected proof ledger, and the strict subset of cases eligible for
  manifest transition;
- `journey.json`: deterministic authored records, operation order, cleanup
  order, canonical observations, and `binding_gaps`. Each gap names an
  observation, a JSON pointer to one of its fields (`""` for the whole
  observation), the bindings that cannot yet express it, and why. Those
  bindings omit the field and every other binding reports it in full;
  each report is checked against that, and the four reports and the oracle
  answers are then compared on what all four report;
- `report-schema.json`: the closed four-binding, 35-result report shape; and
- `proof-fragment-schema.json`: the closed same-run artifact used only when
  a selected fact requires a deterministic recording backend or authenticated
  hostile reply that a real TypeDB journey cannot produce; and
- `proof-fragment-allowlist.json`: the exact producer IDs, source-path sets,
  test IDs, and three deterministic observation lanes accepted from each
  binding; and
- `scripts/ci/sdk_queries_compare.py`: the fail-closed comparator.

C11 compares a single model field to an integer in six ways. It treats
`foo__bar` and `score__gte` as literal schema labels. Only Ada matches
both equalities. Interpreting the latter as `score >= 40` would lose Ada.
A second conjunction asks whether the person with `foo__bar` equal to 145
also has `score__gte` equal to 45. Dana's `score` is 45, her `score__gte`
is 40. This catches omitting the second field.
Each SDK lists the matching people, reads the first match in identifier
order and stages a count and a separate existence check in one read
transaction. The comparator evaluates both new route answers against the
authored records. The 33 earlier answers still come from the original
capture. The old manager's identity requirement for `first` no longer
applies. A borrowed read reused for a second filter is replaced by two
statements staged in one read.

The refusals are test gates in the generated callers, not selected
evidence in this suite. Python refuses a foreign package, a field of
another model, a string operand, a field of another value type and a
duration ordering at runtime. TypeScript refuses the foreign package, the
other model's field and the duration ordering at runtime. Rust refuses
another model's field, an unordered comparison, a wrong value and another
package's value at compile time. C refuses a field accessor given another
model's handle and a mismatched scalar at compile time, on the
plan-idioms fixture. At runtime it refuses a field from another plan
builder and a duration ordering. No C caller checks a foreign package.

Each live runner owns its output path through
`TYPE_BRIDGE_SDK_QUERIES_REPORT`. The parent directory must already exist, the
destination must not exist, and publication is one canonical atomic write only
after every selected observation and cleanup assertion succeeds.

Observations contain only stable authored identities and normalized semantic
values. They exclude TypeDB IIDs, cursors, ports, nonces, database names,
timestamps, process identities, provider text, and other run-specific data.
Direct and remote rows sharing an observation reference must be identical.
Cancellation and limit rows deliberately use lane-specific references where
provider effects differ; all four bindings must still agree within each lane.

## Deterministic proof fragments

A report producer may obtain a complete selected observation from a
deterministic binding-local test only when the live public provider cannot
honestly produce that condition, such as a latched in-flight cancellation or a
signed hostile remote reply. The test writes a fragment conforming to
`proof-fragment-schema.json`; it computes the observation from the exercised
API and must never copy `journey.json`'s expected object into the fragment.

The report job creates one fresh 64-hex-character run nonce and passes it to
both the fragment emitters and the final report runner through
`TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE`. Each emitter receives one
create-new destination through `TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT`; a
report runner receives the resulting one-or-more paths through
`TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS`, encoded with the platform path-list
separator. Every fragment binds that nonce, the exact journey, allowlist, and
fragment-schema digests, its binding, its stable producer/test identity, and
the raw digests of all producer source files. Emitters write compact canonical
JSON with one terminal LF and no timestamps or machine identity. The final
runner accepts only regular non-symlink files no larger than 64 KiB, rejects
duplicate `(observation_ref, proof_kind)` lanes across fragments, recomputes
every bound source digest from the repository, and requires every committed
producer exactly once with its exact source-path set, test IDs, and complete
lane set. A missing, stale, foreign-binding, wrong-nonce, wrong-producer,
wrong-source, wrong-test, extra, or duplicate fragment prevents report
publication.

Fragments carry whole normalized observations, not JSON patches. A live check
may additionally gate the same semantics, but it cannot fill an expected field
that the fragment's named test did not observe. The report remains the only
published conformance artifact; fragments are task-owned intermediate evidence
and do not change the 35-row wire contract.

The suite checks 18 manifest transitions. The accepted-live
subset is C02, C04, C06, C11, C13-C23, C28, C31, and G02, assigned through one
dedicated four-live binding profile. In particular, C31 accepts remote reducers
and grouping and G02 accepts generated schema-function invocation from immutable
typed queries. The accepted checkpoint requires all four reports against the
transitioned manifest digest and an empty `pending_manifest_promotions` list.

The G05, G06, G08, and G13 selected rows remain query-scoped evidence for
cancellation, limits, structured diagnostics, and a remote reply that answers
its own request only. They
do not transition the broader runtime capabilities, which remain manifest gaps
until their connection, transaction, non-query, and native-resource lifecycle
scope is complete. No unselected or evidence-only case can use the query
transition path. C package and distribution checks are separate gates
described in the [C guide](../../../../docs/guide/c.md).

The comparator is evidence selection, not evidence inference. Compiler
positive/negative matrices, hostile ABI cases, package/install probes, and the
broader manifest proof ledger remain required even though they are not repeated
as report rows.
