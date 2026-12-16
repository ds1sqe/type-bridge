# Query plan twins

The private conformance build records the native plans each SDK dispatches
for a selected step statement. The runner writes one witness per SDK from that
trace. The witness groups plans by call label and preserves their order,
including plans recorded in separate trace frames for the same call.

Each twin contains the ordered plans for one call. An entry retains the
plan, its `given_rows` as `rows` (empty by default), and any hydration
dependency on an earlier plan. The runner checks the calls against
`coverage.json`, compares the participating bindings with each other,
and compares the result with the committed bytes. The transport envelope
is outside this comparison. Answer observations must still agree with
`journey.json` and the frozen oracle answers.

Each profile has its own directory. TypeDB 3.16.0-rc1 uses
`typedb-3.13.6/v1`. The shared server/profile selector requires exactly that
measured pair.

## Allowed substitutions

- A value equal to an actual IID recorded for a named journey record becomes
  `@record/<journey-name>`. Recreated records can retain several recorded
  IIDs. Every unknown IID-shaped value fails, including values under a
  caller-input field. Schema identities, operators and other caller values
  stay unchanged.
- Binding names are local to each plan. References are visited in canonical
  object-key order and original array order, before declarations. The first
  distinct referenced binding becomes 0, then 1, and so on. Unreferenced
  declarations follow. References and declaration names change bijectively,
  and declarations are listed by the resulting ID. Duplicate IDs, duplicate
  names and undeclared references fail. Input columns, scalar values, local
  schema-function bodies and all statement order stay unchanged.

The runner compares the rest of the plan byte for byte, including
`managed_semantics`, required capabilities, input values, predicates,
stages, windows, fetches and output shape. Local fixture authorities share
`schema-codegen-acceptance`. Foreign packages keep distinct authority
scopes for refusal tests.
