# Changelog

All notable changes to TypeBridge will be documented in this file.

## [3.0.0] - Unreleased

See [Upgrading to 3.0](docs/guide/upgrade-3.0.md) for replacements and migration steps.

### Breaking

<!-- --8<-- [start:breaking-3-0] -->

- Relation inserts and puts accept keyed player models and compact JSON
  records. A player uses its current key match even when the model carries
  an IID. Use an explicit binding to match a stored identity. Regenerate
  models and update the C runtime for the new record entry point.
- A full Python relation document now includes and requires `"$type"`
  on players where the role accepts multiple types. This preserves the
  type used for lookup even when a parent and child have identical fields.
- Python and TypeScript selections now type possibly absent fields and
  function results as nullable, including expressions that use them.
  In Python a scan and a key lookup expose the same per-row field types.
- Plain `put` on a step or plan builder now matches subtypes (TypeQL
  `isa`). A matched subtype keeps its concrete type and IID. Use
  `put_exact` (`putExact` in TypeScript) to match only the named type.
  The same choice applies to keyed reads and type tests. Rust parent
  puts now return the generated family. Regenerate model packages.
  The C entry point `type_bridge_plan_step_thing_key` takes the match
  mode after the builder. Rebuild C callers with the matching runtime.
- Python, TypeScript, Rust and C can select handles and remove duplicate
  rows before a write. `distinct()` compares the handles in scope.
  The C entry point is `type_bridge_plan_step_distinct`.
- Step comparisons inside a disjunction or negation can compute
  a value from a field that is bound only in that branch. A row
  missing the field can still match through another branch.
- Queries preserve the order of `or` alternatives. Reordering them can
  change how many matching rows TypeDB returns for a multivalued field.
- Relation fetches preserve input rows and return a list of players for
  each requested role, including an empty list when no player is present.
  Pass role IDs or tokens directly to `fetch`. Replace `required` with
  an explicit `links` match and remove `collect`. Rebuild saved plans
  and upgrade the proxy for `query.fetch.role-lists`.
- TypeBridge 3.0 embeds typedb-driver 3.16.0-rc0 (protocol 8.3) and
  supports TypeDB 3.16 only, from 3.16.0-rc0; a TypeDB 3.14 or 3.15
  server is refused at connect with a typed version error. CI and SDK
  conformance test TypeDB 3.16.0-rc1; the minimum server and the
  embedded driver stay 3.16.0-rc0. Every query
  uses TypeDB 3.16's `isset`/`if` spelling. Removed: `Feature`,
  `check_feature_supported` and `Database::check_schema_annotation_support`
  (Rust and Python). `MIN_SUPPORTED` is a `const` again
  (`Version::pre` is `Option<Cow<'static, str>>`). Upgrade: finish every
  2.3.x step on TypeDB 3.14, move the database and its
  `<database>__tbv2_journal` to TypeDB 3.16 (3.16 imports a 3.14 export
  and opens a 3.14 data directory in place), then install 3.0; its
  first `migration apply` imports the old journal.
- A step that writes an optional column's thing (a `set`, `unset`,
  `link`, unlink or `delete` of it, or an `insert` with it as a
  player) writes it as it is bound. Under `optional(..)` it runs only
  in the rows where the thing is present (`update try { .. };` before
  TypeDB 3.15, `update if { isset $o; } then { .. };` from 3.15), and
  an optional insert attaches such a player after it in an optional
  `links` item. Plain, the write is refused with
  `query_plan_write_unbound_target`, as TypeDB refuses each such write
  of an optional `$o` (`REP252`, `WCP14` before 3.15); a `put` with
  such a player is refused plainly and under `optional(..)` alike. A
  write that filters that thing further, or reads a field of it the
  `select` did not keep, is refused the same way before anything is
  sent: put the filter in the optional column, or read the field as a
  value column. Before, such writes matched the thing again after the
  `select` and dropped the rows where it was absent.
- A `limit` or `offset` the caller writes keeps TypeDB's order. The
  library no longer adds IID sort terms to a sort or to an unsorted
  window, and `query_plan_unordered_truncation` is gone;
  `lint_window_order` warns when the cut rows are not fixed. Write
  `Step::tie_break()` right after `sort` to order tied rows by the IIDs
  of the row's things, or sort by a key or an IID yourself. A delete's
  snapshot window is still ordered by IID so the delete answers what
  it deleted. The `query.order.stable-*` capabilities are removed.
- Matched things that no pattern connects are no longer refused
  (`query_plan_disconnected` in plans, `disconnected_plan` in typed
  match requests, `migration_assertion_disconnected_topology` in
  migration assertions). The statement runs as TypeDB runs it,
  answering every combination of the things' matches, and reports
  `lint_disconnected`; `cross(left, right)` says the product is meant
  and silences it. The three codes are removed.
- C: `type_bridge_plan_step_insert_rows` takes each row's role
  players: `(builder, type, put, fields, field_count, values, roles,
  role_count, players, row_count, out_step)`. Pass `NULL` and `0`
  roles for an entity. A relation's generated `<m>_insert_many` and
  `<m>_put_many` fill them from each row's players.
- C: a role whose one concrete player has an abstract ancestor whose
  concrete subtypes all play the role takes the role's union
  `<rel>_plan_<role>_player_t` in `<rel>_link_t`, `<rel>_values_t` and
  link calls, as a role with several players does: write
  `.member = {.person = person}`, or `{.actor = actor}` for the
  ancestor's binding. `<rel>_links_<role>` takes
  `<rel>_plan_<role>_match_t` where a condition admits more models
  than a write.

- Every statement answers a list with one entry per answer row, as
  TypeDB answers rows. Only the caller's `.first()` (one or none) and
  `.one()` (exactly one, else `query_model_exactly_one`) narrow it. A
  key lookup answers a list of none or one, and a literal insert or
  put answers a list of its models, also behind a match; a put that
  equals several stored things answers each of them. Python:
  generated `get(..)`, `insert(..)` and `put(..)` read as `list[M]`,
  and `select(..)` of a key lookup as a list of tuples. TypeScript:
  they answer `M[]`. Rust: they answer `Vec<M>`. C:
  `TYPE_BRIDGE_PLAN_STEP_ROWS` answers every row of a key lookup or
  an insert; `_FIRST` and `_ONE` narrow. Write `.one()` where one
  model is meant.

- A step statement's rows are TypeDB's rows, stage for stage. The
  library adds no `select`, `distinct` or merge of its own, and the
  "Rows" section of the query-plan reference states what a row is and
  what each step does with repeated rows, with measured examples.
  - Stages run in order. A thing, a condition and a write's value are
    matched where a step first mentions them, so a step after a write
    opens a later match: `plan([persons.set(score=7),
    get(person, "NOPE").step()]).count()` writes every score and
    answers 0. Put the steps that check (a buyer who can pay) before the
    first write. A write's value reads what earlier writes stored,
    and the same value used again keeps what it first read. A match
    stage sees each distinct incoming row once, as TypeDB's does.
  - Every write runs once per row that reaches it. A match that
    relates a thing to several others repeats it in several rows, so
    an insert behind it inserts once per row.
  - `select(columns)` is a stage. As the last step it is the answer,
    as before, and a count, exists or reduce of it is over the rows
    it answers; before another step it is TypeQL's `select`, keeping
    every row and only the named handles, and it is no longer
    `query_plan_step_result_early`. `step.distinct()` is TypeQL's
    `distinct`, after any step. Write `select([x]).distinct()` to
    read, count or write once per thing.
  - A count counts the rows that reach it, with no `select` or
    `distinct` added before `reduce $PlanCount = count;`: a count
    over a join counts every row of the join.
  - Clearing a field answers TypeDB's rows: one row per old value of
    a field that holds several, so `.one()` on an update that
    replaces a two-valued list field fails. Clearing two such fields
    or roles in one statement reads the product of their old values,
    and each later write runs once per row.
  - After a `select` or a `delete`, a dropped thing named again is
    matched afresh, and the handles its own conditions read are read
    afresh on the new thing: `plan([b.delete(), b.step()])` answers
    no rows where it answered the deleted snapshot, and `b.delete()`
    alone still answers it. Any other value read before a `delete`
    keeps what it read, as TypeDB keeps the variable: the deleted
    items' prices answer 5 and 19, and their sum 26.
  - A write's answer can hold value columns and things its steps did
    not touch, as TypeDB answers them: selling one of each item and
    selecting the stock read before the write beside a new read of
    it answers Pen 3 and 2, Mug 4 and 3, Coke 9 and 8.
    `query_plan_step_write_value` is removed.
  - A value handle is one TypeQL variable, bound in the innermost
    block that holds every read of it while it is live. Read only
    inside one `not`, `or` branch or column `try`, it is bound there;
    read anywhere else too, it is bound at the top level of the first
    match that reads it, whatever order the conditions are written
    in. Read by a condition and used again (a reducer, an answer
    column, a sort key, a write's value) it keeps what the condition
    read: setting the dearer items' price to 1 and summing the
    condition's handle answers 43, the old prices, and a new handle
    of the field answers 3. A handle lives until a `select` drops it
    or a `reduce` ends it, and reading it never names its thing
    again. Two handles of one field are two variables everywhere,
    as group keys, columns, sort keys and write values included.
    The reference's "Stages run in order" lists each shape beside
    the TypeQL it sends and TypeDB's answer.
  - `Thing::optional_field(attribute)` reads a field in TypeQL's
    `try`: the row keeps its place with the value absent, as a sort
    key, an answer cell, a group key or a reducer's input. A sort on
    an optional column's thing after a `select` stage keeps the rows
    without the thing.
  - A multi-valued field binds one row per value wherever a step
    reads it: as a sort key, a group key, a reducer's input or a
    write's value (the last row wins, as in TypeDB).
    `query_plan_step_write_multiplies` is removed, and step sorts
    and groups no longer refuse a multi-valued field.
  - A select of only optional or constant columns answers the rows
    its `try` makes. A constant is bound with `let`, and a select of
    constants alone answers count, exists, first, one, distinct and
    windows. `query_plan_step_required_thing` is removed. A write's
    `exists()` is its count above zero.
  - A `select` keeps the plan inputs later stages read, an optional
    input included, as TypeDB does. `query_plan_input_after_select`
    is now `query_plan_input_after_reduce` and refuses only an input
    read after a reduce; `plan_returning_models_optional_input` is
    removed.
  - A `count()` or `reduce()` followed by another step is TypeQL's
    `reduce` stage: the rows after it are its groups and outputs.
    Outputs come from `Step::outputs()` and are values later steps
    read (a condition, a sort, a write, another reduce); a group may
    be a thing (`Value::thing`), and a group thing of an optional
    column keeps its `try`, so an absent group is a row. Every other
    handle ends at the reduce and is read afresh if read again. A
    `select` or `distinct` after it runs as TypeDB runs it. Only
    `exists` must end a statement (`query_plan_step_result_early`);
    an output read outside the steps after its reduce is
    `query_plan_reduce_dropped_binding`. A later step that names a
    group thing again keeps its conditions whatever ends the
    statement, and a bare later step makes an optional group thing
    required, as a later TypeQL `match` does. `first()` and `one()`
    on a grouped reduce are a `limit` after it and need a sort
    written after the reduce; a caller's own `limit` or `offset`
    after a reduce with no sort is still refused.
  - A reducer refuses an input of a value type TypeDB refuses
    (`query_plan_reduce_input_type`, TypeDB's `QUA15`): `sum`,
    `mean`, `median` and `std` take integer, double or decimal;
    `min` and `max` also take string, date, datetime and
    datetime-tz; `count` takes any input.
  - Two columns may read one binding (`select $x, $x`), for example a
    model and an optional refinement of the same matched thing.
  - A thing read only by an answer value or a sort key, a `get`
    lookup included, is matched like any other thing: a missing key
    leaves no rows, so a selection answers `[]` and a count 0. Write
    the thing as an optional column to keep the rows.
  - A sort key binds its field as TypeQL's `has` does where the sort
    is written: a thing without the field is not a row after the sort
    (it used to sort first). A key read through an optional column
    still sorts absent first.
  - A value already bound in the statement (by a read, a write's
    input, a `select` or a sort) is that binding when read again: a
    sum after `set(score = score + 1)` adds the old scores, and
    `select([score]).distinct()` answers each score once. An optional
    column in a `select` that another step follows stays optional,
    and a collected column there does not filter rows.
  - The one exception left: a list put (`put_many`) still puts equal
    rows once.
  - Removed: the error codes `put_ambiguous_match` and
    `query_plan_step_optional_value`; in the Rust contract crate,
    `BuiltPlans::bulk_aliases` and
    `QueryPlan::validate_single_row_put_answer`.

- Generated Python packages are Pydantic models with typed steps. A
  statement is built from a model and fired on a connection:
  `db.read(Person.where(Person.code == "p1").first())`,
  `db.write(Person.insert(code="p1"))`, `target.set(n=3)`,
  `target.delete()`, `select(...)` for tuples, `plan(...)` for several
  stages, and `with db.write() as tx` to stage several statements in
  one transaction. Reads and key lookups include subtypes and return
  the concrete class; `Model.exact()` reads one concrete type. The 2.x
  per-model managers (`Model.manager(db)` and their keyword filters,
  `get_by_iid`, `insert_many`, `put_many`, `update_with`), query
  sessions (`Model.query(db)`, `QuerySession`, `match`, `require`,
  `page_by`), manager hooks (`CrudEvent`, `CrudHook`) and the plain
  model constructors are removed from the public Python surface. So
  are the recorder `type_bridge.Plan` (`with Plan()`, `Plan.builder()`,
  `Plan.template()`), `PlanExplanation`, `StagedPlan`,
  `StagedResultRef`, `TransactionContext`, `Connection`, `WriteResult`,
  `BatchWriteResult`, `Database.transaction()` and
  `Database.staged_transaction()`; a step plan is annotated with
  `type_bridge.steps.Plan[T]`. The package requires
  `pydantic>=2.14.4,<3`. The Python table in the "Upgrading to 3.0"
  guide lists what replaces each of them. Other
  Python entries in this section that describe managers or sessions
  predate this change.

- Generated C packages write statements as steps. `<pkg>_plan_open`
  opens a plan; the generated calls in `<pkg>/models.h` name things,
  conditions and writes on it (`<m>_all`, `<m>_get`, `<m>_where`,
  `<m>_set`, `<m>_delete`, `<m>_insert`, `<m>_put`, `<m>_insert_many`,
  `<m>_put_many`, `<rel>_link_<role>`, `<m>_rows`), and each write
  gives a `tb_step_t` that belongs to its plan. A statement is the
  array of steps passed to `type_bridge_database_read` or
  `type_bridge_database_write`, whose `result` argument says how it
  answers; rows are read with `<m>_at` and `<m>_collect_at`. Reads
  include subtypes: a row's view carries a `kind` tag and a union of
  the concrete models of its subtree, and `<m>_exact` reads one
  concrete type. A step of another plan, a NULL string and an empty
  `all` or `any` are refused as argument errors. The 2.x C surface is
  removed: managers, exact CRUD, projected batches, eager read and
  write transactions, the query session, the recording plan builder,
  and pending, document and row answers. The runtime ABI is 419
  exported functions. `type_bridge.h` no longer has
  `type_bridge_matched_plan_t`, `type_bridge_count_plan_t`,
  `type_bridge_exists_plan_t`, `type_bridge_rows_plan_t`,
  `type_bridge_plan_column_t`, `type_bridge_value_kind_t`, or the
  `TYPE_BRIDGE_VALUE_*`, `TYPE_BRIDGE_PLAN_OPERAND_*`,
  `TYPE_BRIDGE_PLAN_ARITH_*`, `TYPE_BRIDGE_PLAN_CALL_*`,
  `TYPE_BRIDGE_PLAN_THING_ENTITY` and
  `TYPE_BRIDGE_PLAN_THING_RELATION` constants;
  `TYPE_BRIDGE_GENERATED_INPUT_*` loses kinds 6, 18-36, 46 and 47,
  whose numbers stay refused. Generated packages no longer emit
  `<pkg>/legacy.h` (seven members), and `models.h` no longer declares
  the 2.x query types. The "C statements of steps" section of the "Upgrading to 3.0" guide
  lists the replacements. Other C entries in this section that
  describe the 2.x calls predate this change.

- Rust plans are typed step values. Generated models give the steps
  (`Item::get("I1")`, `Item::all()`, `Item::exact()`, `where_`,
  `Item::insert("M1").price(3)`, `Item::put`, `Item::insert_many`,
  `item.set(Item::STOCK, item.stock() - 1)`, `item.delete()`),
  `select((&a, &b))` answers tuples of models or scalar field values,
  and `db.read(plan)`, `db.write(plan)` or a typed transaction block
  (`db.write_transaction()`, `tx.stage(plan)?`) fire them. Reads
  include subtypes; `Item::exact()` reads one concrete type and
  `Item::subtypes()` is gone. A standalone `Item::put(..)` answers
  `Vec<Item>`; `.one()` requires exactly one. The entity and relation
  managers (`db.entities::<Item>()`), the query session (`db.query()`),
  recorded plans (`Plan::build`), the staged `Transaction` and
  `Pending` answers, lifecycle hooks (`EntityManager::add_hook`) and
  `#[derive(SelectedRow)]` are removed, along with the
  `type-bridge-orm-derive` crate (the Rust release set is 14 crates).
  The "Rust plans as step values" section of the "Upgrading to
  3.0" guide lists the replacements. Other Rust entries in this
  section that describe managers, sessions or recorded plans predate
  this change.

- Generated TypeScript packages build plans as step values. A model is
  a value that builds plans and a type, the row a read answers:
  `db.read(Person.where(Person.age.ge(18n)).limit(100))`,
  `db.write(Person.get("ada").set({ age: 37n }))`,
  `Item.insert({ .. })`, `Item.put({ .. })`, `binding.delete()`,
  `select(..)` for tuples, `cross(a, b)`, `plan(..)` for several
  stages, and `db.write((tx) => [tx.stage(p), tx.stage(q)])` to stage
  several plans in one transaction. `where` and `all` include
  subtypes; `Item.exact()` reads one concrete type. Field values are
  plain values typed by the field (a `bigint` for an integer). The 2.x
  managers (`Item.manager(db)`, `filter`, `getByIid`, `insertMany`,
  `putMany`, `update`, `deleteReturning`), the query session
  (`query(db)`, `QuerySession`, `pageBy`), plan recording
  (`Plan.build`, `PlanBuilder`, `Plan.template`), staged transactions
  (`db.stagedTransaction()`, `Pending`, `StagedTransaction`),
  `ExchangeConnection`, the typed literal helpers (`integer64`,
  `double64`, `decimal`, ...) and the
  `@type-bridge/node/runtime-projection` and `@type-bridge/node/steps`
  imports are removed from the public TypeScript surface;
  `connectProxy` and `db.withLimits(..)` replace the connection and
  option forms. Generated packages no longer emit `legacy.ts`, and
  `@type-bridge/node/internal` exports only what generated packages
  use. The "TypeScript plans as step values" section of the
  "Upgrading to 3.0" guide lists the replacements. Other TypeScript
  and Node entries in this section that describe managers, sessions or
  recorded plans predate this change.

- Step statements behave the same on the direct and the proxy route in
  more places. A keyed `get` matches the named type and its subtypes
  in every SDK, so C's key lookups build the same plan as the others.
  A list put (`put_many`, C `insert_rows` with put) answers each
  distinct thing it matched or inserted once, as TypeDB's put does,
  and a row that matches several stored things is no longer refused.
  An item budget is one budget for a staged
  transaction, a reply over its byte ceiling is refused before commit
  (`response_byte_limit`), a zero item or byte budget is refused
  before any I/O (`query_remote_limits`), and a direct connection's
  byte, statement and semantic ceilings now apply to its
  transactions. Opening a missing database reports
  `database_not_found` instead of `transaction_state_invalid`. A
  statement TypeDB refuses reports its own operation (`read` or
  `write`) and path on both routes. A `select` with no columns is
  refused (`query_plan_output_limit`). TypeScript's `lt`, `le`, `gt`
  and `ge` no longer accept boolean or duration fields.
- `QueryPattern::Links` gains `include_subtypes: bool`. Rust code that
  builds the variant with a struct literal sets it (`false` keeps the
  exact meaning), and a match on the variant without `..` names it. In
  plan JSON the member is `"include_subtypes": true` and is left out when
  false, so exact plans keep their bytes.

- One error type and one category set in every SDK. Python and
  TypeScript raise `TypeBridgeError` (Python subclasses `Exception`, not
  `ValueError`), with `CommitRejected`, `CommitConflict`,
  `CommitOutcomeUnknown` and `RawQueryError` under it; Rust returns one
  `type_bridge::Error` (`category()`, `code() -> ErrorCode`, typed
  `path()`, `details()`, `failure()`, `commit_failure()`, `retry_safe()`);
  C reports the same categories (values 1-8 unchanged, 9-13 added) and
  commit statuses `COMMIT_REJECTED` (9) and `COMMIT_CONFLICT` (10). Every
  code has one category and one message in a shared table
  (`tests/contracts/error-codes.json`); Python and TypeScript type `code`
  as a literal union, Rust as `ErrorCode` constants. The 13 categories are
  `invalid_input`, `invalid_plan`, `invalid_contract`, `cardinality`,
  `unsupported_capability`, `stale_schema`, `resource_limit`, `integrity`,
  `result_decode`, `provider`, `transaction`, `cancelled` and `internal`.
  Removed: Python `PlanError`, `MatchRequestError`,
  `UnknownEnumValueError`, `ProjectedCardinalityError`,
  `InvalidQueryRequestError` and `type_bridge.failure`; TypeScript
  `PlanError`, `ProviderFailure`, `sdkCategory`, `queryCategory`,
  `diagnosticMessage`; Rust `sdk_category()`, the public `CommitError`,
  `PendingError` and `RawQueryError`, and the 2.x code renames; C's
  `query_category` detail. `query_plan_*` plan-validation codes are
  `invalid_plan`. A commit outcome is classified once, so direct, staged
  and proxy commits raise the same class; `retry_safe` is false only for
  an unknown outcome. A value read from the database that breaks a schema
  rule is `stored_value_constraint_violation` (`integrity`) with the rule
  in a `rule` detail. A raw query failure is `provider_operation_failed`
  with TypeDB's code in `provider_code`; a rejected raw commit is
  `commit_definitely_aborted`; a raw query or rollback after an unknown
  commit is `raw_transaction_closed`. Python errors pickle and copy, and
  Python `Failure` is a named tuple. The 3.0
  upgrade guide's "One error type" section has the migration.
- A typed failure's diagnostic names TypeDB's code `provider_code`, kind
  `text`, as raw failures and refused database operations do. It was
  detail `code`, kind `query_identity`, in a staged reply's signed
  diagnostic and `SdkExecutionDiagnostic::host_json()`. SDK `details`,
  the C ABI 1.6 detail set, `failure.code` and the C ABI 1.7 failure
  record are unchanged.
- Every refusal is built from an `ErrorCode`, and its category is that
  code's table category. Removed from `type_bridge_contract`:
  `DiagnosticCategory`, `DiagnosticCode`, `SdkDiagnosticCategory`,
  `SdkDiagnosticCode`, `SdkQueryDiagnosticCategory` and the per-category
  `SdkExecutionDiagnostic` constructors (`Diagnostic::new(code, message)`,
  `SdkExecutionDiagnostic::new(code, message)` and `from_code(code)`
  remain); from `type_bridge_orm`: `MatchErrorCategory` and
  `MatchErrorCode` (`MatchError::category()` returns `ErrorCategory`,
  `code()` an `ErrorCode`). Generated Rust validation errors carry an
  `ErrorCode` (`ValidationError::code()`); regenerate Rust packages. The
  SDK diagnostic host JSON and signed staged replies drop `sdk_category`
  and `query_category`, and a remote diagnostic carries its code's table
  category, so client and server must run the same release. A server code
  this release does not know is `remote_code_unknown`, with the received
  code in detail `remote_code`, in every SDK. C and Node statuses follow
  the table category: `invalid_plan`, `cardinality` and
  `invalid_contract` are invalid arguments, `stale_schema` and
  `result_decode` execution failures, so a code whose table category
  differs from the one its call site chose changes status
  (`tls_native_roots_unavailable` is `UNSUPPORTED`).

- The C ABI is 3.0.0, numbered like the product and a breaking line: it
  replaces ABI 1.x (2.3.x) and the unreleased ABI 2.0. Regenerate every C
  package and rebuild every consumer against the ABI 3.0 runtime archive
  (`type-bridge-c-runtime-3.0.0-abi-3.0-<target>.tar.gz`), requiring
  `find_package(TypeBridge 3.0.0 EXACT CONFIG REQUIRED)` or
  `type-bridge = 3.0.0`. A runtime admits packages of its own ABI major
  whose minor is not newer than its own; any other package is refused
  before I/O with `c_schema_descriptor_abi_unsupported`, whose cause names
  both versions (`descriptor_abi`, `runtime_abi` details). Generated
  pkg-config metadata requires `type-bridge-abi >= 3.0.0, type-bridge-abi <
  4.0.0`. `type_bridge_c_abi_major()` returns 3;
  `type_bridge_runtime_version()` still reports the product version.

- The generated C release example uses `tb_sdk` / `TB_SDK` in place of
  `tb_sdkv3` / `TB_SDKV3`. Regenerate C consumers and update includes,
  symbols and package names for the ABI 3.0 runtime.

- Migrations write the companion suffix `__tb_journal` and
  `typebridge-internal-*` labels in place of `__tbv2_journal` and
  `typebridge-internal-v2-*`. Stop all 2.x migration runners before the first
  3.0 apply, rollback, or profile upgrade. That operation imports the owned old
  journal and verified legacy partition once; old rows remain untouched.
  Read-only verification reports `migration_journal_import_pending` until then.
  Changes to the old journal afterward fail with `migration_old_writer_after_import`.
  Pair inspection exposes `ManagedDatabasePairState::ImportPending` /
  `import_pending` (`TYPE_BRIDGE_DATABASE_PAIR_IMPORT_PENDING` in C); pair
  deletion also
  removes the exact owner-verified old companion to prevent later resurrection.
  A foreign or mismatched reserved `<db>__tbv2_journal` fails pair administration
  closed with `migration_journal_import_invalid`, including for 3.0 pairs.
- Persisted-name constants retain their Rust names but now contain the new
  suffix and label values. `TYPEBRIDGE_INTERNAL_PREFIX` reserves the full
  `typebridge-internal-` namespace, including the retained old control labels.
  Changed values include `TYPEBRIDGE_JOURNAL_DATABASE_SUFFIX`,
  `MANAGED_CONTROL_ENTITY`, `MANAGED_CONTROL_SCOPE`,
  `MANAGED_CONTROL_LEASE_HOLDER`, `MANAGED_CONTROL_LEASE_FENCE`,
  `MANAGED_CONTROL_LEASE_STATE`, `LEGACY_CUTOVER_ANCHOR_ENTITY`,
  `LEGACY_CUTOVER_ANCHOR_KEY`, `LEGACY_CUTOVER_ANCHOR_SCOPE`, and
  `LEGACY_CUTOVER_ANCHOR_FINGERPRINT`.
  `JOURNAL_CONTROL_SCHEMA_TYPEQL` and `MANAGED_FENCE_SCHEMA_TYPEQL` change
  their schema values to the new labels (and data-step declarations), now come
  from `type_bridge_contract::reserved`, and remain re-exported by their existing modules.
- `type_bridge_contract::reserved` adds grouped data-step (`DATA_STEP_*`),
  journal (`JOURNAL_*`), record (`RECORD_*`, `*_RECORD_KIND`), control/lease
  (`CONTROL_*`, `LEASE_*`, `NEXT_SEQUENCE`), cutover (`LEGACY_CUTOVER_*`),
  and frozen import (`IMPORT_LEGACY_*`) constants. The public
  `type_bridge_contract::migration_data` module defines the data-step contracts.
- `WorkspaceLockError::Stale` now carries `{ field }`, naming the lock claim
  that differs from the freshly derived workspace identity; its error code
  remains `Stale`.
- `MigrationStep` gains `Data(DataStep)`, with `DataProgram::{Plan, Typeql, User}`
  forward and optional reverse programs. `MigrationStepKind` gains `Data` too;
  exhaustive matches must handle both `MigrationStep::Data` and
  `MigrationStepKind::Data`. `VerifiedMigrationApplyStep::Data` and
  `VerifiedMigrationRollbackOperation::Data` also extend their public enums.
  Data steps without a reverse are irreversible and rollback refuses them before
  writes. `migration make --data-step` consumes
  `typebridge.migration-data-step-intent/v1` YAML; each program has exactly one
  `user`, `typeql`, or `plan-file` key. Plan paths resolve beside the intent.
- Workspace `MigrationV2Directory` and `migration_v2_directory` accessors/builders
  become `MigrationDirectory` and `migration_directory`. History defaults to
  `migrations/`; explicit confined directories no longer need a `v2` suffix.
  Unconfigured `migrations/v2` is refused with a move hint. Regenerate workspace
  locks because the resolved-config identity field also changes. The removed
  `InvalidMigrationV2Directory` restriction is replaced by ordinary
  `PathNotConfined` checks and `LegacyMigrationDirectory` for the old default.
  `migration_v2_absolute_path()` becomes `migration_absolute_path()`.
- Node migration `MigrationPlan.execute()` and `executeControlled()` now return
  Promises. Await them, including schema-only migrations. Ordinary manager and
  transaction methods keep their existing return types.
- Generated SDK migration catalogs register process-local user data callbacks.
  Callbacks use engine-owned write transactions; lifecycle calls are refused and
  retained handles become unusable after callback completion.
  Python and Node expose `MigrationCatalog.register()` and
  `MigrationTransaction`; Rust adds `register()`, `register_with_reverse()`, and
  `MigrationTransaction<S>`. C adds `type_bridge_migration_catalog_register()`
  with `type_bridge_migration_callback_t` (`TypeBridgeMigrationCallback` in
  the Rust implementation), and `type_bridge_migration_transaction_execute_query()`, using
  `type_bridge_execution_diagnostics_t` errors so callbacks can forward failures.
  C retains callback context pointers until the catalog and every retained plan
  close; the database refuses close while callbacks retain it. Callback failures
  preserve the original error text as diagnostic cause evidence.
- Core data-step APIs include `MigrationStep::as_data()`,
  `generate_data_migration()`, `author_data_migration_in()`,
  `data_step_indices()`, `data_steps()`, `DataStepDirection`,
  `DataStepEventRecord`, and journal `from_store_with_data_events()` /
  `data_events()`. Provider/store traits add `validate_data_step()`,
  `observe_data_step()`, `execute_data_step()`, and `record_data_event()`;
  their defaults refuse unsupported data execution. Providers and runners accept
  `MigrationUserSteps` through
  `with_user_steps()`; controlled catalog executors add
  `execute_catalog_apply_plan_controlled_with_user_steps()` and
  `execute_catalog_rollback_plan_controlled_with_user_steps()`.
  The ORM's `BorrowedTransactionContext` is entered through
  `borrow_migration_context()`, which verifies the held migration fence using
  the supplied cancellation signal and absolute execution deadline.
  Compatibility inspection adds `derived_legacy_journal_database()`,
  `verify_import_pending_query_control_scope()`,
  `import_legacy_fence_schema_presence()`, `without_import_control()`, and
  live-authority `import_control_present()` / `current_control_present()`.
- Removed legacy test helpers `MockEvent`, `EventLog`, `MockMigrationBackend`,
  `with_responses`, `with_legacy_cutover`, `with_recorded_guards`,
  `with_legacy_cutover_responses`, `with_state_read_responses`,
  `with_state_read_and_close_failure`, `with_partial_state_schema`,
  `with_commit_failure`, and `with_definitely_aborted_commit_failure`.
  Use canonical migration-store/provider fixtures and ORM backend mocks.

- Removed the `type-bridge-migration` crate; it is not published for 3.0.
  Use canonical `schema-migration` manifests and SDK migration catalogs or
  `type-bridge migration` commands. The removed public API families map as follows:
  - Authoring/planning: `MigrationDependencySpec`, `MigrationSpec`,
    `MigrationGraph`, `OperationSpec` (including `CopyAttribute`, `RunPlan`,
    `RunTypeql`), `NativeDataStep`, `StepKind`, `OperationKind`, `ExecutionStep`,
    `MigrationAction`, `MigrationExecution`, `ExecutionPlan`, `plan`,
    `render_operation_typeql_steps`, `copy_attribute_typeql` and
    `OperationSpec::normalized` are replaced by canonical manifests, catalog
    previews and declarative backfill intents.
  - Validation/checksums: `ValidationCode`, `MigrationValidationError`,
    `validate_graph`, `ChecksumDrift`, `migration_file_checksum`,
    `checksum_drift_errors`, `check_checksum_drift`, `MigrationError` and
    the crate's `Result` alias are replaced by canonical history verification,
    manifest fingerprints and typed migration diagnostics.
  - Execution: `BackfillResult`, `execute_backfill`, `MigrationResult`,
    `execute_plan`, `execute_plan_with_run_log` and `execute_migration` are
    replaced by catalog apply/rollback and their execution reports.
  - Recovery: `RecoveryFuture`, `ExecutionStepId`, `CheckedMigrationIdentity`,
    `CheckedExecutionStep`, `CheckedMigrationExecution`, `CheckedExecutionPlan`,
    `plan_recovery`, `prepare_recovery_plan`, `PendingProof`,
    `StepRecoveryDecision`, `StepRecoveryEventKind`, `StepRecoveryEvent`,
    `StepRecoveryController`, `StepExecutionResult`, `StepExecutionOutcome`,
    `RecoveryMigrationStatus`, `RecoveryMigrationResult`, `RecoveryPlanStatus`,
    `RecoveryExecutionResult` and `execute_recovery_plan` are replaced by the
    canonical fenced runner and journal recovery. Their constructors and
    accessors (`as_str`, `ordered_steps`, `program`, `has_reverse`) leave with
    their owning types.
  - State stores: `MigrationStateStore`, `TypeDbStateStore`, `InMemoryStateStore`,
    `MigrationExecutorInfo`, `MigrationRunRecord`, `migration_timestamp_now`,
    `collect_executor_info`, `started_run_record`, `finished_run_record`,
    `parse_applied_documents`, `parse_run_documents`, `load_applied_archival`,
    `load_runs_archival`, `load_applied_in_transaction`,
    `load_verified_legacy_partition_in_transaction`,
    `insert_legacy_cutover_sentinel_in_transaction`, `LegacyCutoverSentinelError`,
    `LegacyCutoverSentinelExpectation` and `VerifiedLegacyAppliedPartition`
    (including `applied`, `into_applied`, `sentinel_fingerprint`,
    `is_contract_violation`) are replaced by canonical journal state and its
    read-only legacy importer. Store `new`, `ensure_schema`, `load_applied`,
    `load_runs`, `record_applied`, `record_unapplied` and `record_run` are no
    longer application-owned migration lifecycle APIs.
  - `AppliedMigrationRecord`, `MigrationStateSchemaKind`,
    `migration_state_schema`, `applied_migration_entity_label` and
    `is_migration_state_type` move to `type-bridge-schema-migration-typedb`.
    Python's existing state-label helpers retain their frozen legacy meanings.
    `require_legacy_writer_open` and `require_legacy_writer_open_in_transaction`
    are removed with ORM schema sync (below).
    `LEGACY_CUTOVER_SENTINEL_APP_LABEL`, `LEGACY_CUTOVER_SENTINEL_APPLIED_AT`,
    `LEGACY_CUTOVER_SENTINEL_MIGRATION_ID`, `LEGACY_CUTOVER_SENTINEL_NAME` and
    `LEGACY_WRITER_CUTOVER_MESSAGE` remain in `contract::reserved`; the
    first four name the frozen sentinel that import reads, and the message is
    the text released 2.x writers emit, which nothing in 3.0 reads.
- Legacy `CopyAttribute` rollback, which removed every destination ownership,
  is removed. Canonical backfill reverse removes only destination values equal
  to the source and preserves other pre-existing destination values.

- The Python native CLI bridge `type_bridge_core.run_v2_cli` is renamed to
  `type_bridge_core.run_cli`. The `type-bridge` console command is unchanged.

- Staged answer conversion and runtime limit names are unversioned:

| Removed name | Replacement |
| --- | --- |
| `to_staged_v3` | `to_staged` |
| `from_staged_v3` | `from_staged` |
| `QueryV2RuntimeAnswerLimits` | `QueryRuntimeAnswerLimits` |

- Plan authoring uses Python `PlanBuilder.where` and `PlanBuilder.let` in place of
  `where_` and `let_`. Rust typed `Bound.filter` and generated
  `<Model>Handle.filter` become `where_`; manager
  filters retain their existing meaning. TypeScript `PendingPlanAnswer` becomes
  `Pending`, and its duplicate `get()` method is removed in favor of `result()`.
  Rust `Pending.get()` retains its distinct borrowed-result behavior.

- Python, TypeScript and Rust query/grouped-query `aggregate(...)` terminals
  are renamed to `reduce(...)`. Aggregate constructors and type namespaces
  (such as `aggregate.count()`) keep their names. Generated C explicit-root
  terminal factories `*_query_page`, `*_query_count` and `*_query_exists`
  become `*_query_page_by`, `*_query_count_by` and `*_query_exists_by`.
  Manager `count`/`exists` methods and C result-owner/accessor names are unchanged.

- Role-edge predicates use `links`, matching the TypeQL pattern they lower to.
  Additional query bindings use `match` (Rust `matching`) and are not added to
  the selected output.

| Removed query API | Replacement |
| --- | --- |
| Python `BoundRole.connects` / `BoundRole.is_` | `BoundRole.links` |
| TypeScript `BoundRole.connects` / `BoundRole.is` | `BoundRole.links` |
| Rust query role `connects` | `links` |
| Rust `Query::match_` | `Query::matching` |
| C `type_bridge_query_role_connects` and generated `*_query_role_connects` | `type_bridge_query_role_links` / `*_query_role_links` |
| C `type_bridge_query_add_hidden` and generated `*_query_add_hidden` | `type_bridge_query_match` / `*_query_match` |

- Typed query sorting uses `sort` in every SDK. Regenerate projections and
  update source calls and option names; ordering behavior and plan bytes are
  unchanged.

| Removed sorting API | Replacement |
| --- | --- |
| Python `Collected.order_by`; `Query.first`, `rows` and `page_by` keyword `order_by` | `Collected.sort`; keyword `sort` |
| TypeScript `Collected.orderBy`; query option `orderBy` | `Collected.sort`; option `sort` |
| Rust `Collected::order_by`, `RowsOptions::order_by`, `PageOptions::order_by` | `sort` on each type |
| C `type_bridge_query_selection_descriptor_v1_t.orders` / `.order_count` | `.sorts` / `.sort_count` |
| C `type_bridge_query_terminal_descriptor_v1_t.orders` / `.order_count` | `.sorts` / `.sort_count` |

- The C descriptor field order, sizes and offsets are unchanged. Generated C
  sorting-array parameter names follow `sorts` / `sort_count`.

- Typed comparison methods use `ne`, `le`, `ge` and `like` consistently.
  Manager lookup tokens (`lte`, `gte`, `regex`, and keyword suffixes such as
  `field__gte`) remain the existing lookup protocol.

| Removed comparison API | Replacement |
| --- | --- |
| Python query `neq`, `neq_field`, `neq_value`, `neq_call` | `ne`, `ne_field`, `ne_value`, `ne_call` |
| Python query `lte`, `lte_field`, `lte_value`, `lte_call` | `le`, `le_field`, `le_value`, `le_call` |
| Python query `gte`, `gte_field`, `gte_value`, `gte_call` | `ge`, `ge_field`, `ge_value`, `ge_call` |
| TypeScript query `lte`, `lteField`, `lteValue`, `lteCall` | `le`, `leField`, `leValue`, `leCall` |
| TypeScript query `gte`, `gteField`, `gteValue`, `gteCall` | `ge`, `geField`, `geValue`, `geCall` |
| Python, TypeScript and Rust typed query `regex` | `like` |
| Generated C manager `*_manager_filter_*_lte` / `*_manager_filter_*_gte` | `*_manager_filter_*_le` / `*_manager_filter_*_ge` |
| Generated C schema-function comparison `equal`, `not_equal`, `less_than`, `less_than_or_equal`, `greater_than`, `greater_than_or_equal` (all field/value/call variants) | `eq`, `ne`, `lt`, `le`, `gt`, `ge` in the same function names |
| C `TYPE_BRIDGE_QUERY_COMPARE_REGEX` | `TYPE_BRIDGE_QUERY_COMPARE_LIKE` (numeric value 10 unchanged) |

- Active `query_remote_v2_*` / `query_remote_v3_*` diagnostics become
  `query_remote_*`; `query_v2_model_*` and `query_v2_adapter_*` become
  `query_model_*` and `query_adapter_*`. Remaining versioned query diagnostic
  codes also lose the version. The 3.0 upgrade guide lists every exact code
  replacement; typed categories, paths and details are preserved.

- `query_remote_v3_failure_binding` → `query_remote_failure_binding`.
- `query_remote_v3_failure_unexpected_binding` → `query_remote_failure_unexpected_binding`.
- `query_remote_v3_failure_wire_mismatch` → `query_remote_failure_wire_mismatch`.

- Server interceptors use the single staged policy path. `supports_v3`,
  `InterceptorChain::ensure_v3_coverage` and `QueryPipeline::validate_v3_coverage`
  are removed; implement the policy hooks directly. Authentication, write
  authority, plan validation and outcome hooks retain their execution order.
  `QueryPipeline::v3_request_context` becomes infallible `request_context`;
  remove the former result handling at that call.

| Removed server API | Replacement |
| --- | --- |
| `V3CommitOutcome` | `CommitOutcome` |
| `V3PolicyOutcome` | `PolicyOutcome` |
| `V3PolicyPlan` | `PolicyPlan` |
| `authorize_v3_plan` | `authorize_plan` |
| `authorize_v3_raw` | `authorize_raw` |
| `authorize_v3_write` | `authorize_write` |
| `begin_v3_request` | `begin_request` |
| `create_v3_router` | `create_router` |
| `execute_v3_commit` | `execute_commit` |
| `execute_v3_plan` | `execute_plan` |
| `execute_v3_raw` | `execute_raw` |
| `execute_v3_response` | `execute_response` |
| `execute_v3_transport` | `execute_transport` |
| `execute_v3_write_authority` | `execute_write_authority` |
| `finish_v3_request` | `finish_request` |
| `observe_v3_commit` | `observe_commit` |
| `on_v3_commit` | `on_commit` |
| `on_v3_plan` | `on_plan` |
| `on_v3_raw` | `on_raw` |
| `on_v3_response` | `on_response` |
| `on_v3_transport` | `on_transport` |
| `on_v3_write_authority` | `on_write_authority` |
| `transport::v3` | `transport::staged` |
| `v3_endpoint` | `endpoint` |
| `v3_request_context` | `request_context` |
| `wants_v3_plan_rows` | `wants_plan_rows` |

- The active plan and staged-envelope contract uses one unversioned Rust API.
  Wire discriminators, capability strings, canonical bytes and `/v3/*` routes
  retain their existing versions. Update imports and calls as follows:

| Removed API | Replacement |
| --- | --- |
| `CAP_QUERY_REMOTE_STAGED_V3` | `CAP_QUERY_REMOTE_STAGED` |
| `CAP_QUERY_REMOTE_WRITE_V3` | `CAP_QUERY_REMOTE_WRITE` |
| `DEFAULT_STAGED_READ_STATEMENTS_V3` | `DEFAULT_STAGED_READ_STATEMENTS` |
| `DEFAULT_STAGED_WRITE_STATEMENTS_V3` | `DEFAULT_STAGED_WRITE_STATEMENTS` |
| `MAX_STAGED_ITEMS_V3` | `MAX_STAGED_ITEMS` |
| `MAX_STAGED_PLANS_V3` | `MAX_STAGED_PLANS` |
| `MAX_STAGED_STATEMENTS_V3` | `MAX_STAGED_STATEMENTS` |
| `QUERY_PLAN_CANONICALIZATION_V3` | `QUERY_PLAN_CANONICALIZATION` |
| `QUERY_PLAN_FORMAT_V3` | `QUERY_PLAN_FORMAT` |
| `QUERY_REMOTE_FAILURE_FORMAT_V3` | `QUERY_REMOTE_FAILURE_FORMAT` |
| `QUERY_REMOTE_REPLY_FORMAT_V3` | `QUERY_REMOTE_REPLY_FORMAT` |
| `QUERY_REMOTE_REQUEST_FORMAT_V3` | `QUERY_REMOTE_REQUEST_FORMAT` |
| `QueryLimits::V3` | `QueryLimits::PLAN` |
| `QueryLimits::validate_v3` | `QueryLimits::validate_plan` |
| `QueryPlanV3` | `QueryPlan` |
| `QueryPlanV3Encoding` | `QueryPlanEncoding` |
| `STAGED_REMOTE_CODEC_LIMITS_V3` | `STAGED_REMOTE_CODEC_LIMITS` |
| `SdkDiagnosticProjectionV3` | `SdkDiagnosticProjection` |
| `StagedAnswerV3` | `StagedAnswer` |
| `StagedFailureV3` | `StagedFailure` |
| `StagedKindV3` | `StagedKind` |
| `StagedLimitsV3` | `StagedLimits` |
| `StagedOutcomeV3` | `StagedOutcome` |
| `StagedPlanV3` | `StagedPlan` |
| `StagedReplyV3` | `StagedReply` |
| `StagedRequestSpecV3` | `StagedRequestSpec` |
| `StagedRequestV3` | `StagedRequest` |
| `StagedResultRefV3` | `StagedResultRef` |
| `VerifiedStagedReplyV3` | `VerifiedStagedReply` |
| `_query_plan_v3_round_trip` | `_query_plan_round_trip` |
| `decode_query_plan_v3` | `decode_query_plan` |
| `decode_query_plan_v3_with_limits` | `decode_query_plan_with_limits` |
| `query_plan::v3` | `query_plan` |
| `query_plan_v3_capability_vocabulary` | `query_plan_capability_vocabulary` |
| `query_remote_v3` | `query_remote` |
| `validate_staged_result_refs_v3` | `validate_staged_result_refs` |

- Legacy caller-owned query ASTs are removed. Build queries through generated
  models and typed plan builders; raw TypeQL goes through the explicit raw
  transaction API. Rust engine callers retain `QueryCompiler::compile_typed_*`
  and `prepare_typed_*` for canonical typed operations.

| Removed API | Replacement |
| --- | --- |
| Rust `ast::{Value, LiteralValue, FunctionCallValue, ArithmeticValue, RolePlayer, Constraint, Pattern, Statement, Clause, LetAssignment, FetchItem, QueryNode, SortField, ReduceAssignment}` | Canonical typed query operations and plan builders |
| Rust `QueryCompiler::{compile, compile_node, compile_clause, compile_pattern, compile_statement, compile_constraint, compile_value, try_compile, try_compile_node}` | `compile_typed_*` / `prepare_typed_*` |
| Rust `query_parser::{parse_typeql_query, parse_typeql_query_checked, QueryParseError}` | Official TypeQL parsing for parser integrations; explicit raw transactions for execution |
| Python `QueryCompiler` (including `compile`, `compile_dicts`, `compile_node`, `compile_clause_body`, `parse` and private `_compile_query`, `_compile_batch`, `_compile_fetch_items`, `_compile_node`, `_compile_clause_body`) and `parse_typeql_query` | Generated queries and typed plan builders |
| Rust and Python `ValidationEngine::{validate_pattern, validate_statement, validate_query}`; Python `_ArchivedTypeSchema.validate_query` | Typed query/plan validation; identifier and custom entity-rule validation remain available |
| Rust `_parser::parse_typeql`, `_schema::TypeSchema::from_typeql`; Python `_ArchivedTypeSchema.from_typeql` | Split-YAML schema authority and checked schema adapters |
| Rust `AttributeValue::to_ast_value`, `Expr::to_patterns`, `Agg::to_reduce_assignment` | Pass values and expressions directly to native plan builders |

- The Python wrappers for the removed AST vocabulary are also removed:
  `LiteralValue`, `FunctionCallValue`, `ArithmeticValue`, `RolePlayer`, `IidConstraint`,
  `HasConstraint`, `IsaConstraint`, `EntityPattern`, `RelationPattern`, `SubTypePattern`,
  `AttributePattern`, `HasPattern`, `ValueComparisonPattern`, `NotPattern`, `OrPattern`,
  `IidPattern`, `RawPattern`, `HasStatement`, `IsaStatement`, `RelationStatement`,
  `DeleteThingStatement`, `RawStatement`, `MatchClause`, `MatchLetClause`, `LetAssignment`,
  `InsertClause`, `DeleteClause`, `UpdateClause`, `FetchAttribute`, `FetchVariable`,
  `FetchAttributeList`, `FetchFunction`, `FetchWildcard`, `FetchNestedWildcard`, `FetchClause`,
  `AggregateExpr`, `ReduceAssignment`, `ReduceClause`.

- The old generated-query `update_with(func)` and direct-driver
  `type_bridge.session.Transaction` are gone; use manager filter `update` and
  the staged `Transaction` API. Deprecated Rust `RemoteDatabase`,
  `RemoteQueryTransport`, `RemoteConnectionOptions::{generated, new}` and
  `RemoteQueryLimits` have also been removed. Their replacements are
  `ProxyDatabase`, `ProxyExchange`, `ProxyConnectionPolicy` and
  `QueryExecutionResourceLimits`, respectively.

- The generated Python and TypeScript compatibility query aliases are removed:

| Removed generated API | Replacement |
| --- | --- |
| `RemoteQuery` | `Query` |
| `RemoteGroupedQuery` | `GroupedQuery` |
| `RemoteQueryLimits` | `QueryExecutionResourceLimits` |
| `RemoteQuerySession` | `QuerySession` with an `ExchangeConnection` |
| TypeScript `RemoteQueryExchange` | The exchange callback accepted by `ExchangeConnection` |

- Pass limits through `resources` when constructing `QuerySession`. Rename the
  legacy limit fields to the current resource names, including `deadline_ms` to
  `timeout_milliseconds` in Python and `deadlineMs` to `timeoutMilliseconds` in
  TypeScript.

- Remove `DriverBackend::open_schema_fenced_read_transaction` and its public
  `SchemaFencedReadTransaction` return wrapper (`new`, `into_parts`). Backend
  implementations use `open_with_options`; fenced reads retain Write mode,
  deadlines, never-commit behavior, and close on schema-export failure.

- The deprecated Rust aliases and implicit-profile/string helpers are removed.

| Removed Rust API | Replacement |
| --- | --- |
| `DirectTls` | TlsPolicy |
| `MAX_QUERY_ITEMS` | DEFAULT_PROXY_QUERY_ITEMS |
| `MAX_QUERY_BYTES` | DEFAULT_PROXY_QUERY_BYTES |
| `MAX_QUERY_GRAPH_NODES` | DEFAULT_PROXY_QUERY_GRAPH_NODES |
| `MAX_QUERY_ATTRIBUTE_VALUES` | DEFAULT_PROXY_QUERY_ATTRIBUTE_VALUES |
| `MAX_QUERY_COLLECTION_MEMBERS` | DEFAULT_PROXY_QUERY_COLLECTION_MEMBERS |
| `MAX_QUERY_ROLE_PLAYERS` | DEFAULT_PROXY_QUERY_ROLE_PLAYERS |
| `type_bridge_orm::Transaction; type_bridge_orm::session::Transaction (eager alias)` | OwnedTransaction for eager calls; Transaction now stages plans |
| `SchemaLoweringProfileFingerprint::compute(bytes)` | compute_for_profile(profile, bytes) |
| `SchemaLoweringBinding::current(capabilities)` | for_semantic_profile(profile, capabilities) or for_context(context) |
| `require_supported_migration_server(database)` | require_supported_migration_server_for_profile(database, profile) |
| `generate_define_block(info)` | try_generate_define_block(info), handling its Result |
| `card_annotation(min, max)` | checked tql::schema_card plus render_schema_annotations |
| `attribute_definition(attribute)` | attribute_node(attribute, true) plus tql::render_schema_definition |
| `attribute_constraint_definition(attribute)` | attribute_node(attribute, false) plus tql::render_schema_definition |

- The C CRUD policy-aware names below are consolidated; old unsuffixed calls
  add the limits argument described in the upgrade guide.

| Removed C symbol | Replacement |
| --- | --- |
| `type_bridge_database_entity_count_v2` | `type_bridge_database_entity_count` |
| `type_bridge_database_entity_delete_by_iid_v2` | `type_bridge_database_entity_delete_by_iid` |
| `type_bridge_database_entity_get_by_iid_v2` | `type_bridge_database_entity_get_by_iid` |
| `type_bridge_database_entity_insert_v2` | `type_bridge_database_entity_insert` |
| `type_bridge_database_entity_put_v2` | `type_bridge_database_entity_put` |
| `type_bridge_database_entity_update_v2` | `type_bridge_database_entity_update` |
| `type_bridge_database_relation_count_v2` | `type_bridge_database_relation_count` |
| `type_bridge_database_relation_delete_by_iid_v2` | `type_bridge_database_relation_delete_by_iid` |
| `type_bridge_database_relation_get_by_iid_v2` | `type_bridge_database_relation_get_by_iid` |
| `type_bridge_database_relation_insert_v2` | `type_bridge_database_relation_insert` |
| `type_bridge_database_relation_put_v2` | `type_bridge_database_relation_put` |
| `type_bridge_database_relation_update_v2` | `type_bridge_database_relation_update` |
| `type_bridge_read_transaction_entity_count_v2` | `type_bridge_read_transaction_entity_count` |
| `type_bridge_read_transaction_entity_get_by_iid_v2` | `type_bridge_read_transaction_entity_get_by_iid` |
| `type_bridge_read_transaction_relation_count_v2` | `type_bridge_read_transaction_relation_count` |
| `type_bridge_read_transaction_relation_get_by_iid_v2` | `type_bridge_read_transaction_relation_get_by_iid` |
| `type_bridge_write_transaction_entity_count_v2` | `type_bridge_write_transaction_entity_count` |
| `type_bridge_write_transaction_entity_delete_by_iid_v2` | `type_bridge_write_transaction_entity_delete_by_iid` |
| `type_bridge_write_transaction_entity_get_by_iid_v2` | `type_bridge_write_transaction_entity_get_by_iid` |
| `type_bridge_write_transaction_entity_insert_v2` | `type_bridge_write_transaction_entity_insert` |
| `type_bridge_write_transaction_entity_put_v2` | `type_bridge_write_transaction_entity_put` |
| `type_bridge_write_transaction_entity_update_v2` | `type_bridge_write_transaction_entity_update` |
| `type_bridge_write_transaction_relation_count_v2` | `type_bridge_write_transaction_relation_count` |
| `type_bridge_write_transaction_relation_delete_by_iid_v2` | `type_bridge_write_transaction_relation_delete_by_iid` |
| `type_bridge_write_transaction_relation_get_by_iid_v2` | `type_bridge_write_transaction_relation_get_by_iid` |
| `type_bridge_write_transaction_relation_insert_v2` | `type_bridge_write_transaction_relation_insert` |
| `type_bridge_write_transaction_relation_put_v2` | `type_bridge_write_transaction_relation_put` |
| `type_bridge_write_transaction_relation_update_v2` | `type_bridge_write_transaction_relation_update` |

- C entity/relation CRUD now exposes one policy-aware signature: `_v2` names
  become unsuffixed. Old unsuffixed calls add `limits` before `cancellation`
  (use `NULL` for defaults). This covers database/write insert, put, update,
  delete-by-IID, and database/read/write get-by-IID and count. Generated
  wrappers follow the same rule. Default-policy calls now honor in-flight
  cancellation; overlapping outputs remain untouched on preflight refusal.
- C `type_bridge_read_transaction_open`, `type_bridge_write_transaction_open`,
  and `type_bridge_write_transaction_commit` now take `limits` immediately
  after their database/transaction argument. Pass `NULL` for defaults.
  Their `_v2` counterparts become these unsuffixed functions unchanged.
- C package openers and runtime/generated migration-catalog openers use
  execution diagnostics. The V1 package openers are removed; generated
  packages expose one opener. Detail kind 16 retains the exact original
  admission diagnostics JSON; close these handles with
  `type_bridge_execution_diagnostics_close`.
- C removes `type_bridge_database_open_v1` and `type_bridge_database_config_v1_t`;
  use `type_bridge_database_open` with `type_bridge_database_config_t` and
  `TYPE_BRIDGE_DATABASE_CONFIG_VERSION` (layout 2). All-zero embedded policies
  select direct defaults; existing TLS mode values retain their meaning.
- C ABI 3.0 removes version suffixes from package opening and database
  configuration. Signatures and descriptor version values are unchanged:
  - `type_bridge_schema_package_open_v2` → `type_bridge_schema_package_open`.
  - `type_bridge_schema_package_open_chunked_v2` → `type_bridge_schema_package_open_chunked`.
  - `type_bridge_database_config_validate_v2` → `type_bridge_database_config_validate`.
  - `type_bridge_database_open_v2` → `type_bridge_database_open`.
  - `type_bridge_database_open_with_query_limits_v2` → `type_bridge_database_open_with_query_limits`.
  - `type_bridge_database_config_v2_t` → `type_bridge_database_config_t`.
  - `TYPE_BRIDGE_DATABASE_CONFIG_V2_VERSION` → `TYPE_BRIDGE_DATABASE_CONFIG_VERSION`.
  - `*_schema_package_open_v2` → `*_schema_package_open`.
- Regenerated C manager structs store `root_filter` instead of `binding` and
  `root_query`; manager filter references expose `value` instead of `query`.
  Use the generated open/filter/terminal functions and regenerate packages
  for ABI 3.0. Read terminals now include borrowed write and proxy targets.
- `type_bridge_query_binding_iid` accepts `const type_bridge_iid_t *`;
  `type_bridge_query_binding_iid_in` accepts an array of validated IID
  pointers. Generated query binding wrappers use the same argument types.
- C by-IID CRUD arguments now require a validated `type_bridge_iid_t *`.
  Construct it with `type_bridge_iid_open` and release it with
  `type_bridge_iid_close`; generated manager wrappers use the same type.
  This changes the following symbols (their former `_v2` forms are removed):
  - `type_bridge_database_entity_get_by_iid`
  - `type_bridge_database_entity_update`
  - `type_bridge_database_entity_delete_by_iid`
  - `type_bridge_database_relation_get_by_iid`
  - `type_bridge_database_relation_update`
  - `type_bridge_database_relation_delete_by_iid`
  - `type_bridge_read_transaction_entity_get_by_iid`
  - `type_bridge_read_transaction_relation_get_by_iid`
  - `type_bridge_write_transaction_entity_get_by_iid`
  - `type_bridge_write_transaction_entity_update`
  - `type_bridge_write_transaction_entity_delete_by_iid`
  - `type_bridge_write_transaction_relation_get_by_iid`
  - `type_bridge_write_transaction_relation_update`
  - `type_bridge_write_transaction_relation_delete_by_iid`

- C staged and plan options also use unversioned names:
  `type_bridge_database_transaction_with_options_v1` → `type_bridge_database_transaction_with_options`;
  `type_bridge_proxy_connection_transaction_with_options_v1` → `type_bridge_proxy_connection_transaction_with_options`;
  `type_bridge_staged_transaction_options_v1` → `type_bridge_staged_transaction_options`;
  `type_bridge_plan_options_v1` → `type_bridge_plan_options`;
  `TYPE_BRIDGE_STAGED_TRANSACTION_OPTIONS_V1` → `TYPE_BRIDGE_STAGED_TRANSACTION_OPTIONS_VERSION`;
  `TYPE_BRIDGE_PLAN_OPTIONS_V1_INIT` → `TYPE_BRIDGE_PLAN_OPTIONS_VERSION_INIT`;
  `TYPE_BRIDGE_PLAN_OPTIONS_V1` → `TYPE_BRIDGE_PLAN_OPTIONS_VERSION`.
- C ABI 3.0 query and plan exports use unversioned names; regenerate C packages:
  `type_bridge_database_query_execute_v1` → `type_bridge_database_query_execute`;
  `type_bridge_proxy_query_execute_v1` → `type_bridge_proxy_query_execute`;
  `type_bridge_query_binding_iid_in_v1` → `type_bridge_query_binding_iid_in`;
  `type_bridge_query_binding_iid_v1` → `type_bridge_query_binding_iid`;
  `type_bridge_query_binding_open_v1` → `type_bridge_query_binding_open`;
  `type_bridge_query_function_call_open_v1` → `type_bridge_query_function_call_open`;
  `type_bridge_query_open_v1` → `type_bridge_query_open`;
  `type_bridge_query_order_open_v1` → `type_bridge_query_order_open`;
  `type_bridge_query_remote_claim_decode_v1` → `type_bridge_query_remote_claim_decode`;
  `type_bridge_query_remote_context_open_v1` → `type_bridge_query_remote_context_open`;
  `type_bridge_query_remote_prepare_v1` → `type_bridge_query_remote_prepare`;
  `type_bridge_query_result_page_metadata_v1` → `type_bridge_query_result_page_metadata`;
  `type_bridge_query_result_reduction_value_metadata_v1` → `type_bridge_query_result_reduction_value_metadata`;
  `type_bridge_query_selection_open_v1` → `type_bridge_query_selection_open`;
  `type_bridge_query_session_open_with_limits_v1` → `type_bridge_query_session_open_with_limits`;
  `type_bridge_query_terminal_open_v1` → `type_bridge_query_terminal_open`;
  `type_bridge_read_transaction_query_execute_v1` → `type_bridge_read_transaction_query_execute`;
  `type_bridge_plan_v3_canonical_bytes` → `type_bridge_plan_canonical_bytes`;
  `type_bridge_plan_v3_decode` → `type_bridge_plan_decode`.
- C ABI execution limits replace unsigned `timeout_milliseconds` with signed
  milliseconds: use a positive deadline or a nonpositive value for no deadline.
  Omitted C policies use 60 seconds instead of 30 seconds. The limits descriptor
  replaces `reserved0` with `collect_phase_timestamps` (0 or 1).
- Removed Python `Database.execute_with_rows`, `TransactionContext.execute`,
  `TransactionContext.execute_with_rows`, and its transaction view's `execute`;
  removed Node `TransactionContext.query` and native `queryJson`. Use the
  database raw pair or an explicit `raw_transaction` / `rawTransaction` context
  and its `execute_query` / `executeQuery`. Generated bulk managers retain
  typed row transport; raw queries accept only TypeQL text.
- Python `Database.execute_query` returns the complete TypeDB HTTP query-answer
  dictionary instead of a flattened list; use its `answers` member. Raw schema
  text bypasses the annotation gate. Proxy raw contexts refuse a second query
  with `raw_transaction_single_query`, and rollback after a committed write with
  `raw_transaction_already_committed`; use typed staged plans for multi-operation
  proxy atomicity.

- Generated Node model and reference `.iid` properties return retained `Iid`
  objects. Reference constructors, manager IID arguments and filters, query
  `iid`/`iidIn`, and staged `byIid` require `new Iid("0x1234")`, never strings.
  Declare staged identity columns with `input("target", "iid")` or
  `optionalInput`; `byIidInput` and staged result references require those
  nominal columns. Query and staged wire bytes remain unchanged.

- Python native `DynamicExpr.iid` requires a nominal `Iid` value instead of
  a string. Its stored value and query lowering remain unchanged.
  `IidConstraint` and `IidPattern` are removed with the AST wrappers.
- Generated Python model and reference `.iid` properties return `Iid | None`.
  Reference constructors, `attach_runtime_iid`, manager `get_by_iid`, IID
  `delete` arguments, and `iid`/`iid__in` filters require `Iid` values. Construct
  them with `Iid("0x1234")` and use `str(iid)` for text. Malformed string
  lookups no longer return `None`; string arguments are refused before I/O.

- Python `by_iid_input` and the recorder's staged result references require
  `PlanInput[Iid]`. Declare identity columns with `input(name, "iid")` or
  `optional_input(name, "iid")` and bind `Iid` values. The staged wire
  representation remains a string. Both belong to the recorder, which is
  private (above).

- Python query binding `iid`/`iid_in` and generated model `by_iid` authoring
  now require `Iid` values instead of strings. Construct them with
  `Iid("0x1234")`; query plans and staged execution are unchanged.

- Rust query binding `iid`/`iid_in`, `PlanBuilder::by_iid`, and generated model
  `by_iid` authoring take typed `Iid` values. Staged IID input columns and result
  references use `Input<Iid>` instead of `Input<String>`; plan bytes and staged
  execution are unchanged.

- Rust manager `delete_many` and `delete_many_returning` now take `&[Iid]`,
  `delete_returning` takes `&Iid`, and `update_many` takes `Vec<(Iid, Create)>`,
  including transaction forms. `delete_many` permanently redirects to
  `filter()?.iids(iids)?.delete()`. Heterogeneous updates and returning deletes
  retain their ordinal batch results and hooks.

- Rust entity/relation manager `update` and `delete`, including transaction
  forms, now require `&Iid`. They permanently redirect to
  `filter()?.iid(iid)?.update(input)` and `filter()?.iid(iid)?.delete()`.

- Rust entity, relation, subtype, and transaction manager `get_by_iid` methods
  now require `&Iid` instead of `&str`. They permanently redirect to
  `filter()?.iid(iid)?.first()`. Construct identifiers with `Iid::new(...)`.

- Generated Rust model and family `iid()` accessors now return `&Iid`; reference
  accessors return `Option<&Iid>`. Reference `from_iid` constructors accept an
  owned `Iid`. Construct one with `Iid::new(...)` and use `.as_str()` when text
  is required.

- Remove Node `TypedQuery`, `TypedGroupByQuery`, `TypedQueryError`, `QueryExpr`,
  `ComparisonExpr`, `BooleanExpr`, `NotExpr`, `SortExpr`, `AggregateSpec`,
  `QueryGroupField`, and `agg`. Use generated `QuerySession` queries and their
  predicates, ordering, grouping, and reduction methods.

- Remove Rust `RemoteDatabase`, `RemoteQueryTransport`,
  `RemoteConnectionOptions`, and `RemoteQueryLimits`. Use `ProxyDatabase`,
  `ProxyExchange`, `ProxyConnectionPolicy`, and `QueryExecutionResourceLimits`.

- Remove Python `type_bridge.proxy`, `ProxyDatabase`, `ProxyError`,
  `ProxyTransaction`, and `ProxyTransactionContext`. Use the generated package's
  `connect_proxy(...)`, its transaction API, and `type_bridge.Failure`.
  `Connection` now covers the direct facade only; generated proxy connections
  carry their own native type.

- New canonical backfill plans and YAML intents use format 2 and require an
  explicit `isa` or `isa!` mode. Format 1 remains readable for historical
  validation, interrupted recovery and rollback; new application requires
  regeneration. `AttributeBackfillPlan::new` takes the mode explicitly.

- `TypeDbMigrationProvider::new` now takes the verified migration plan's
  `schema_authorities()`. `MigrationAssertionExecutionContext::new` and
  `lower_migration_assertion` require explicit declared schema authority;
  assertions compile to native plans with their existing bounded evidence stream.

- Removed core `_manager::query_builder` and its compiler wrappers; use
  registry-backed `DynamicEntityManager` / `DynamicRelationManager` methods
  or native `PlanBuilder` plans. Removed wrapper functions:
  `build_insert_with_iid`, `build_fetch`, `build_delete`,
  `build_count`, `build_dynamic_entity_insert_with_iid`, `build_dynamic_entity_put`,
  `build_dynamic_entity_update`, `build_dynamic_entity_update_exact`, `build_dynamic_entity_fetch`,
  `build_dynamic_entity_fetch_exact`, `build_dynamic_entity_expr_fetch`, `build_dynamic_entity_expr_fetch_exact`,
  `build_dynamic_has_lookup_query`, `build_dynamic_entity_fetch_by_iid`, `build_dynamic_entity_fetch_by_iid_exact`,
  `build_dynamic_entity_count`, `build_dynamic_entity_count_exact`, `build_dynamic_entity_identity_discovery`,
  `build_dynamic_relation_identity_discovery`, `build_dynamic_relation_count_exact`, `build_dynamic_relation_delete_by_iid_exact`,
  `build_dynamic_entity_exact_key_lookup`, `build_dynamic_entity_expr_count`, `build_dynamic_entity_expr_count_exact`,
  `build_dynamic_entity_expr_exists_exact`, `build_dynamic_entity_expr_aggregate`, `build_dynamic_entity_expr_group_by_aggregate`,
  `build_dynamic_entity_aggregate`, `build_dynamic_entity_group_by_aggregate`, `build_dynamic_entity_delete_by_iid`,
  `build_dynamic_entity_delete_by_iid_exact`, `build_update`, `build_put`,
  `build_relation_insert_with_iid`, `build_relation_fetch`, `build_relation_delete`,
  `build_relation_count`, `build_dynamic_relation_insert_with_iid`, `build_dynamic_relation_exact_key_lookup`,
  `build_dynamic_relation_insert_resolved_with_iid`, `build_dynamic_relation_put`, `build_dynamic_relation_update`,
  `build_dynamic_relation_update_exact`, `build_dynamic_relation_player_lookup`, `build_dynamic_relation_clear_role`,
  `build_dynamic_relation_attach`, `build_dynamic_relation_fetch`, `build_dynamic_relation_fetch_exact`,
  `build_dynamic_relation_fetch_with_role_filters`, `build_dynamic_relation_expr_fetch`, `build_dynamic_relation_expr_fetch_exact`,
  `build_dynamic_relation_fetch_by_iid`, `build_dynamic_relation_fetch_by_iid_exact`, `build_dynamic_relation_count`,
  `build_dynamic_relation_expr_count`, `build_dynamic_relation_expr_count_exact`, `build_dynamic_relation_expr_exists_exact`,
  `build_dynamic_relation_expr_aggregate`, `build_dynamic_relation_expr_group_by_aggregate`, `build_dynamic_relation_aggregate`,
  `build_dynamic_relation_group_by_aggregate`, `build_dynamic_relation_delete_by_iid`, `build_expr_fetch`,
  `build_expr_count`, `build_expr_aggregate`, `build_relation_expr_fetch`,
  `build_relation_expr_count`, `build_relation_expr_aggregate`, `build_expr_group_by_aggregate`,
  `build_relation_group_by_aggregate`.

- Removed `EntityQuery::new`, `RelationQuery::new`,
  `GroupByEntityQuery::new` and `GroupByRelationQuery::new`, which accepted
  a database without schema authority. Use `EntityManager::from_registry`
  or `RelationManager::from_registry`, then `.query()` and `.group_by()`.

- Removed the V1/V2 plan executor: `QueryPlan`, `QueryInvocation`,
  `QueryOperation`, `decode_query_plan`, `decode_query_plan_with_limits`,
  `decode_query_invocation`, `QueryPlanFingerprint::compute`, the V1/V2
  format/canonicalization constants, and the V1/V2 capability-vocabulary
  functions. The native plan now owns the unversioned names: use
  `query_plan::{QueryPlan, PlanSpec, Operation, decode_query_plan,
  query_plan_capability_vocabulary}` and native builders.
  The `query_remote_v2` envelope family is replaced by `query_remote`.
  `ModelQueryV2`, `ModelOutputV2`, `QueryBindingPairV2`, `QueryWindowV2`,
  `QueryRowCardinalityV2`, and `QueryPlanV2Compatibility` are removed;
  generated model queries lower directly to native plans.
- Removed query-crate `ValidatedQuery`, `validate_query_plan`, and
  `validate_query_local_function`, and ORM's `query_v2`, `query_v2_builder`,
  `query_v2_prepared`, `query_v2_remote` APIs and `integration_test_support`.
  Use native plan construction, `plan_explain::explain`, and staged execution;
  native validation replaces the separate legacy validation/execution path.
- Removed `ProxyHttpClient::capabilities` / `exchange` and
  `ProxyHttpTransport::capabilities` / `exchange`. Use `staged_capabilities`
  and `exchange_staged`, carrying the staged protocol.
- Removed Python `type_bridge.query_v2` and Node `@type-bridge/node/query-v2`,
  including `QueryPlanBuilder`, `AuthoredQueryPlan`, `AuthoredQueryInvocation`,
  `PendingQueryV2Remote`, and Node `QueryV2RemoteLimits`. Use `PlanBuilder` /
  `Plan` from `type_bridge.plan` or `@type-bridge/node` and staged transactions.
- Removed Python `query_v2_execute_local`, `query_v2_remote_capabilities`,
  `query_v2_prepare_remote` and Node `queryV2ExecuteLocal`,
  `queryV2RemoteCapabilities`, `queryV2PrepareRemote`. Use native staged plans
  with the direct or proxy connection's transaction.
- Removed `QueryAuthority::from_declared_bytes_query_only`; use
  `QueryAuthority::from_declared_bytes` and native staged execution.
- Removed Python `PlanAuthority.query_only` and `plan_query_only_authority`;
  use normal `PlanAuthority(...)` construction and native staged execution.
- Removed Node `PlanAuthority.queryOnly` and `planQueryOnlyAuthority`;
  use normal `new PlanAuthority(...)` construction and native staged execution.

- Removed `contract::query_plan_v2` symbols: `QueryBindingPairV2`, `QueryWindowV2`,
  `QueryRowCardinalityV2`, `ModelQueryV2`, `ModelOutputV2`, `QueryPlanV2Compatibility`.
  Use native `query_plan` / `query_remote` plans and staged envelopes.
- Removed `contract::query_remote_v2` symbols: `QUERY_REMOTE_REQUEST_FORMAT_V2`,
  `QUERY_REMOTE_RESPONSE_FORMAT_V2`, `QUERY_REMOTE_FAILURE_FORMAT_V2`,
  `QUERY_REMOTE_REQUEST_CANONICALIZATION_V2`, `CAP_QUERY_PLAN_V2`,
  `CAP_QUERY_REMOTE_ENVELOPE_V2`, `CAP_QUERY_REMOTE_STRUCTURED_DIAGNOSTIC`,
  `CAP_QUERY_OUTPUT_HYDRATED`, `CAP_QUERY_SAME_SNAPSHOT_HYDRATION`,
  `CAP_QUERY_REMOTE_STATEMENT_LIMIT`, `query_remote_v2_required_capabilities`,
  `RemoteResultKindV2`, `RemoteQueryRequestV2`, `RemoteRequestFingerprintV2`,
  `RemoteQueryResponseV2`, `RemoteQueryFailureV2`, `RemoteReplyV2`,
  `decode_remote_reply_v2`, `decode_signed_remote_failure_v2`,
  `validate_remote_outcome_v2`. Use native `query_plan` / `query_remote` plans
  and staged envelopes.
- Removed `limits::REMOTE_REQUEST_CODEC_LIMITS` and
  `QueryLimits::remote_request_codec` from `type-bridge-contract`; they framed
  the removed V1 remote request envelope. Staged requests carry plans as
  opaque strings under `STAGED_REMOTE_CODEC_LIMITS`.
- Removed `node::query_v2_builder_runtime` symbols: `NodePlanAuthorityIdentity`,
  `NodeQueryV2BindingHandle`, `NodeQueryV2InputHandle`, `NodeQueryV2OperandHandle`,
  `NodeQueryV2PatternHandle`, `NodeQueryV2OrderHandle`,
  `NodeQueryV2ReduceAssignmentHandle`, `NodeQueryV2LocalReturnHandle`,
  `NodeQueryV2LocalFunctionHandle`, `NodeQueryV2DocumentFieldHandle`,
  `NodeAuthoredQueryInvocation`, `NodeAuthoredQueryPlan`, `NodeQueryPlanBuilder`. Use
  the native package-root `PlanBuilder` and staged transaction API.
- Removed `node::query_v2_runtime` symbols: `NodePendingQueryV2Remote`,
  `DecodeRemoteReplyTask`, `query_v2_execute_local`, `query_v2_remote_capabilities`,
  `query_v2_prepare_remote`. Use the native package-root `PlanBuilder` and staged
  transaction API.
- Removed `orm::query_v2` symbols: `LoweredQuery`, `lower_validated_query`,
  `output_columns`, `QueryRowValue`, `QueryResultRow`, `DocumentFieldValue`,
  `QueryResultDocument`, `QueryV2Outcome`, `execute_validated_query`. Use native
  builders, `plan_explain::explain`, and staged transactions.
- Removed `orm::query_v2_builder` symbols: `QUERY_PLAN_BUILDER_OPERATIONS`,
  `QueryableTypeKind`, `QUERY_BUILDER_TYPE_KINDS`, `query_builder_type_kind_name`,
  `QUERY_BUILDER_LOCAL_RETURNS`, `query_builder_type_kind`, `query_builder_comparator`,
  `query_builder_order_direction`, `query_builder_reducer`,
  `query_builder_boolean_host_type_error`, `query_builder_host_collection_type_error`,
  `query_builder_invocation_row_arity_error`, `query_builder_role_player_limit_error`,
  `query_builder_negation_term_limit_error`,
  `query_builder_disjunction_term_limit_error`, `query_builder_try_term_limit_error`,
  `query_builder_function_argument_limit_error`, `query_builder_binding_limit_error`,
  `query_builder_root_pattern_limit_error`, `query_builder_local_body_limit_error`,
  `query_builder_local_binding_limit_error`, `query_builder_reduce_term_limit_error`,
  `query_builder_sort_term_limit_error`, `query_builder_row_output_limit_error`,
  `query_builder_document_output_limit_error`,
  `query_builder_invocation_row_limit_error`,
  `query_builder_invocation_input_byte_limit_error`, `query_builder_bounded_len`,
  `QueryInvocationRowBudget`, `query_builder_depth`, `query_builder_depth_error`,
  `query_builder_unsigned`, `query_builder_unsigned_error`, `QueryBindingHandle`,
  `QueryInputHandle`, `QueryOperandHandle`, `QueryPatternHandle`, `QueryOrderHandle`,
  `QueryReduceAssignmentHandle`, `QueryLocalReturnHandle`, `QueryLocalFunctionHandle`,
  `QueryFunctionTarget`, `query_builder_function_target`, `query_builder_role_players`,
  `query_builder_local_parameters`, `QueryDocumentFieldHandle`, `AuthoredQueryPlan`,
  `AuthoredQueryInvocation`, `QueryPlanBuilder`. Use native builders,
  `plan_explain::explain`, and staged transactions.
- Removed `orm::query_v2_prepared` symbols: `execute_prepared_local`,
  `PendingRemoteQueryV2`, `ClaimedRemoteReplyV2`, `prepare_remote_query_v2`,
  `prepare_remote_query_v2_with_budget`, `decode_remote_capabilities`. Use native
  builders, `plan_explain::explain`, and staged transactions.
- Removed `orm::query_v2_remote` symbols: `encode_remote_request_v2`,
  `encode_remote_request_v2_at`, `check_advertised_capabilities_v2`,
  `decode_remote_outcome_v2`, `AdmittedRemoteRequestV2`, `RemoteRejectionV2`,
  `encode_unbound_remote_failure_v2`, `preflight_remote_request_v2`,
  `preflight_remote_request_v2_at`, `RemoteReplyExpectation`, `AuditedRemoteReply`,
  `execute_admitted_remote_request_v2`, `remote_outcome_v2`. Use native builders,
  `plan_explain::explain`, and staged transactions.
- Removed `python::query_v2_builder_runtime` symbols: `PyPlanAuthorityIdentity`,
  `PyQueryV2BindingHandle`, `PyQueryV2InputHandle`, `PyQueryV2OperandHandle`,
  `PyQueryV2PatternHandle`, `PyQueryV2OrderHandle`, `PyQueryV2ReduceAssignmentHandle`,
  `PyQueryV2LocalReturnHandle`, `PyQueryV2LocalFunctionHandle`,
  `PyQueryV2DocumentFieldHandle`, `PyAuthoredQueryInvocation`, `PyAuthoredQueryPlan`,
  `PyQueryPlanBuilder`, `register`. Use the native `type_bridge.plan` builder and staged
  transaction API.
- Removed `python::query_v2_runtime` symbols: `PyPendingQueryV2Remote`,
  `query_v2_execute_local`, `query_v2_remote_capabilities`, `query_v2_prepare_remote`,
  `register`. Use the native `type_bridge.plan` builder and staged transaction API.
- Removed `query::query_validation` symbols: `ValidatedQuery`, `validate_query_plan`,
  `validate_query_local_function`. Use native plan validation.

- Python native remote-model entry points `query_v2_prepare_remote_model_*`
  become `plan_prepare_remote_model_*` (rows, page, count, exists, reduce,
  reduce_by_field, and reduce_by_fields), and
  `query_v2_remote_model_context_with_resources` becomes
  `plan_remote_model_context_with_resources`. Node's corresponding
  `queryV2PrepareRemoteModel*` and `queryV2RemoteModelContextWithResources`
  become `planPrepareRemoteModel*` and `planRemoteModelContextWithResources`.
  Regenerate schema packages to use these live native-plan entry points.

- Rust bounded provider methods `query_v2_bounded` and
  `query_v2_with_rows_bounded` become `query_plan_bounded` and
  `query_plan_with_rows_bounded`, including `TransactionOps` implementations.
  `MAX_QUERY_V2_SCHEMA_FENCE_DURATION` becomes `MAX_SCHEMA_FENCE_DURATION`;
  its duration and execution behavior are unchanged.

- Rust shared model vocabulary remains under `query_plan` with native names:
  `CompatibilityValueV2` → `ModelValue`, `ReleasedValueKindV2` → `ModelValueKind`,
  `QueryFieldV2` → `ModelField`, `QueryComparatorV2` → `ModelComparator`,
  `QueryPatternV2` → `ModelPredicate`, `QueryOrderDirectionV2` → `ModelOrderDirection`,
  `QueryMissingOrderV2` → `ModelMissingOrder`, `QueryOrderTermV2` → `ModelOrderTerm`,
  `QueryStableOrderV2` → `ModelStableOrder`, `QueryModelOutputSlotV2` → `ModelOutputSlot`,
  `QueryNamedOutputSlotV2` → `ModelNamedOutputSlot`, `QueryModelOutputV2` → `ModelOutput`,
  `QueryReductionKindV2` → `ModelReductionKind`, `QueryReductionTermV2` → `ModelReductionTerm`,
  `QueryReductionGroupV2` → `ModelReductionKey`. `HydrationFieldV2`, `HydrationPlayerV2`,
  `HydrationRoleV2`, `HydrationDescriptorV2`, `HydrationBindingV2`, and
  `HydrationProjectionV2` drop their `V2` suffix. Their serialized forms stay unchanged.

- Rust hydration evidence moves from `query_remote_v2` to `query_model_evidence`:
  `HydrationNodeIdV2`, `HydrationReferenceV2`, `HydrationAttributeEvidenceV2`,
  `HydrationRoleEvidenceV2`, `HydrationNodeKindV2`, `HydrationNodeV2`,
  `HydrationGraphV2`, `HydrationSlotV2`, and `HydratedRowV2` drop their `V2` suffix.
  `RemoteOutcomeV2`, `RemoteReducedValueV2`, `RemoteReductionGroupV2`, and
  `RemoteReductionRowV2` become `ModelOutcome`, `ModelReducedValue`,
  `ModelReductionGroup`, and `ModelReductionRow`. Their wire shapes are unchanged.

- Rust `query_remote_v2::{RemoteLimitsV2, RemoteReplyDecodeLimitsV2,
  DEFAULT_REMOTE_MAX_STATEMENTS_V2}` move to `query_model_limits` as
  `RemoteModelLimits`, `ModelReplyDecodeLimits`, and `DEFAULT_MODEL_MAX_STATEMENTS`.
  Their budgets, defaults, and serialized fields are unchanged.

- Rust binding scalar helpers move from `query_v2_builder` to `plan_scalar`:
  `QueryBuilderScalarInput` becomes `PlanScalarInput`, `query_builder_scalar`
  becomes `plan_scalar`, `query_builder_value_type` becomes `plan_value_type`,
  and scalar error helper prefixes change from `query_builder_` to `plan_`.
  `query_v2_prepared::query_v2_host_string_{type,unicode}_error` become
  `plan_scalar::host_string_{type,unicode}_error`. Diagnostic codes are unchanged.

- Rust live-authority helpers `acquire_live_authority_rebuild_permit` and
  `verify_managed_query_control_scope` move from `query_v2_prepared` to
  `plan_authority`, shared by native staged execution and the server.

- Staged pre-request refusals now use `typebridge.query-remote-failure/v3`.
  Decode them with `query_remote::decode_signed_staged_failure` and
  `StagedFailure`; servers encode them with
  `remote_signing::encode_unbound_staged_failure` instead of the V2 helpers.
  The signed outer envelope and structured diagnostic fields are unchanged.

- Rust `query_remote_v2::{RemoteDiagnosticV2, RemoteDiagnosticDetailV2,
  RemoteDiagnosticPathSegmentV2}` move to `query_remote_diagnostic` as
  `RemoteDiagnostic`, `RemoteDiagnosticDetail`, and `RemoteDiagnosticPathSegment`.

- Rust `QueryPlan::to_v3`, `QueryPlanV3::compatibility`, and
  `PlanSpec::compatibility` are removed. Construct native plans with
  `QueryPlan::new` or `PlanBuilder`; plan decoding refuses a `compatibility`
  member, including `null`, instead of admitting lifted legacy evidence.

- Python and Node `QueryV2Authority` and `QueryV2Error` are now
  `PlanAuthority` and `PlanError`. Native authority constructors are
  `plan_authority` and `plan_authority_from_schema_authority` in Python, and
  `planAuthority` and `planAuthorityFromSchemaAuthority` in Node.
  Generated packages must be regenerated to use the shared plan names.
  Node `QueryV2ErrorCategory`, `QueryV2ErrorDetail`, and
  `QueryV2ErrorPathSegment` become `PlanErrorCategory`, `PlanErrorDetail`,
  and `PlanErrorPathSegment`.

- Rust `query_v2_prepared::QueryAuthority` and
  `query_v2_builder::QueryAuthorityIdentity` move to `plan_authority`;
  generated reads and staged plans share this schema-authority owner.

- Rust `query_v2::QueryV2ExecutionError` moves to
  `error::PlanExecutionError`, shared by native plan execution and hydration.

- Rust staged model-read APIs drop their obsolete V2 names:
  `RemoteModelQueryV2Error` → `RemoteModelQueryError`,
  `PendingRemoteModelQueryV2` → `PendingRemoteModelQuery`,
  `ClaimedRemoteModelReplyV2` → `ClaimedRemoteModelReply`,
  `prepare_remote_model_query_v2` → `prepare_remote_model_query`, and
  `prepare_remote_model_query_v2_with_budget` →
  `prepare_remote_model_query_with_budget`.

- Rust `query_v2_remote::{RemoteReplySigningKey, Ed25519RemoteReplyVerifier}`
  move to `remote_signing::{RemoteReplySigningKey, Ed25519RemoteReplyVerifier}`;
  staged reply authentication no longer depends on the V2 executor.

- Python and Rust `insert_many`, `put_many`, `update_many`, and
  `delete_many_returning`, and Node `insertMany`, `putMany`, `updateMany`,
  and `deleteManyReturning`, now return `BatchWriteResult`. Read `items`
  (`items()` or `into_items()` in Rust) for models and `input_indexes`
  (`inputIndexes` in Node) for each model's original input row. Missing
  inputs contribute no item; multiple roots repeat their input index.
- Native Node `insertProjected`, `putProjected`, `updateProjected`, and
  `deleteByIidReturning` now return fully hydrated `WriteResult` objects;
  `insertManyProjected`, `putManyProjected`, `updateManyProjected`, and
  `deleteManyReturning` return fully hydrated `BatchWriteResult` objects.
  Regenerate model packages instead of decoding native write envelopes.

- Removed generated Python manager `update_with`; use an authored update
  plan staged in a transaction, or read models and call `update_many` with
  attached IIDs after application-side changes.
- Removed detached-model IID lookup from Python `update`, `update_many`,
  `delete`, `delete_many`, `delete_returning`, and `delete_many_returning`.
  Supply models with attached canonical TypeDB IIDs (or an `Iid` value to
  `delete`). Batch inputs are no longer silently dropped before execution.
- Generated Python manager `delete()` without an instance requires a filter;
  the unfiltered no-argument form refuses. Use `filter(...).delete()` or an
  authored match/delete plan staged in one transaction. Explicit IID
  deletion remains available.
- Removed native Python `PyProjectedModelManager.resolve_iid`; retrieve
  models through manager reads and use their attached IIDs.

- Removed Node native manager `insertJson`, `insertManyJson`, `putJson`,
  `putManyJson`, and `updateJson`; use `insertProjected`,
  `insertManyProjected`, `putProjected`, `putManyProjected`, and
  `updateProjected` through regenerated model managers. Removed
  `getByIidJson` and `filterJson`; use `getByIidProjected` and
  `filterEntriesJson`. Ordered and unordered packages now share the native
  manager surface.

- Generated Python managers now use the native projected runtime for ordered
  and unordered schemas. Regenerate packages that carry the removed V1
  manager resource. Manager write-lowering failures now use
  `MatchRequestError` with the native diagnostic path and details.

- Removed `DynamicEntityManager::new` and `DynamicEntityManager::new_canonical`;
  use `DynamicEntityManager::from_registry`. Removed
  `DynamicEntityManager::with_transaction` and
  `DynamicEntityManager::with_canonical_transaction`; use
  `DynamicEntityManager::with_registry_transaction`.
- Removed `DynamicRelationManager::new` and
  `DynamicRelationManager::new_canonical`; use
  `DynamicRelationManager::from_registry`. Removed
  `DynamicRelationManager::with_transaction` and
  `DynamicRelationManager::with_canonical_transaction`; use
  `DynamicRelationManager::with_registry_transaction`.
- Removed `EntityManager<T>::new` and `RelationManager<R>::new`; use their
  `::from_registry` constructors with installed schema authority.
- Core dynamic single writes return `WriteResult<DynamicEntityRow>` or
  `WriteResult<DynamicRelationRow>`; generic single writes return
  `WriteResult<T>` or `WriteResult<R>`. This includes exact put/update and
  returning deletes. Use `item()` only for one root or iterate `items()`;
  an input's IID is attached only when exactly one root was returned.

- Python single-item manager `insert`, `put`, `update`, and `delete_returning`
  return `WriteResult` with `count`, all hydrated `items`, and `item` only for
  exactly one root. Replace `x = manager.insert(...)` with
  `x = manager.insert(...).item`. Input IID attachment occurs only for one root.
- Node single-item manager `insert`, `put`, `update`, and `deleteReturning`
  return `WriteResult`; use `.item` for the single model or `.items` for all roots.
- Rust single-item manager writes, including transaction forms and
  `delete_returning`, return `WriteResult<M>`; use `item()` or `into_items()`
  instead of consuming the former model or optional snapshot return directly.

- Removed server `schema_source::{SchemaSource,FileSchemaSource,
  InMemorySchemaSource}`, `config::SchemaSection`,
  `ServerConfig::schema`, `RuntimeServerConfig::schema`, and
  `[schema].source_file`. Use `[staged].schema_authority_file` generated by
  the schema tools; staged execution owns schema authority and validation.

- Removed server `TypeDBClient::{connect,connect_secure,connect_prepared_secure,
  execute,execute_classified,database_exists,create_database,delete_database,
  reset_database,is_connected}`, `ExecuteError`, `CommitFailure`, and
  `CommitCertainty`. Use staged plans for checked execution and the explicit
  raw runtime entry point for unchecked TypeQL. Administrative operations
  belong to the shared runtime. `TypeDBClient::prepare_secure_transport`
  remains the captured transport constructor; its prepared identity provides
  `connect_database` and `connect_raw_runtime`.

- Server `CommitOutcome::kind()` now returns `TransactionKind` so raw
  schema commits are distinguishable from data writes; use its `Read`,
  `Write`, and `Schema` variants instead of `StagedKind`.

- Removed the server `v2-query` feature; default builds serve the staged
  transport through `axum-transport`. Server `[v2]` becomes `[staged]`,
  `RuntimeServerConfig::v2` becomes `staged`, `V2Section` becomes
  `StagedSection`, `V2AuthorityMode` becomes `StagedAuthorityMode`, and
  `v2_schema_authority_bytes` becomes `staged_schema_authority_bytes`.
  Staged advertisements no longer include removed V2 capabilities.
  `StagedQueryState::{new,new_query_only}` no longer take the unused
  resolved-schema argument; authority is verified from the declared and
  managed schema.

- Removed server `Interceptor::{on_request,on_response,supports_v2,on_v2_request}`,
  `V2PolicyRequest`, `CrudInterceptor`, `CrudInterceptorAdapter`, `CrudInfo`,
  `CrudOperation`, `interceptor::TypeKind`,
  `interceptor::crud_info::extract_crud_info`, and `RequestContext::crud_info`.
  Use staged `on_plan` / `on_commit` policies.
  `on_v2_transport` / `on_v2_response` become `on_transport` /
  `on_response`; `V2PolicyOutcome` becomes `PolicyOutcome`.
  Pipeline `v2_request_context`, `begin_v2_request`, and `finish_v2_request`
  become `request_context`, `begin_request`, and `finish_request`;
  `validate_v2_coverage` is removed and `authorize_v2_request` is replaced by
  `authorize_plan`. `InterceptorChain::execute_request`, the former
  `execute_response`, `ensure_v2_coverage`, and `execute_v2_request` are
  replaced by the staged chain hooks; `execute_v2_transport` and
  `execute_v2_response` become `execute_transport` and `execute_response`.

- Removed server `QueryExecutor`, `QueryInput`, `QueryOutput`,
  `ValidateInput`, `ValidateOutput`, `ValidationErrorDetail`,
  `QueryPipeline::{execute_query,validate,schema,is_connected,default_database}`,
  and `PipelineBuilder::{with_schema_source,with_crud_interceptor,with_skip_validation}`.
  Use `StagedExecutor` and staged plans; `PipelineBuilder::new()` now builds
  only the policy chain and takes no executor argument.
- Removed `transport::http::create_router` and all V1 transport models
  (`QueryRequest`, `RawQueryRequest`, `ValidateRequest`, `QueryResponse`,
  `ResponseMetadata`, `ValidateResponse`, `HealthResponse`); use
  `transport::staged::create_router` and the staged request/reply types.
  `/health` keeps its body; removed query/schema routes return the
  `route_removed` 404 body naming `/v3/staged`.

- Removed server `transport::v2`, `create_v2_router`,
  `create_router_with_v2`, `/v2/query`, `/v2/capabilities`, and the
  `v2_smoke_server` example; use `transport::staged::create_router` and
  `/v3/staged` or `/v3/capabilities`. `V2QueryState` moves to
  `transport::staged_state::StagedQueryState`. `RemoteReplayStore`,
  `InMemoryReplayStore`, and `ReplayStoreError` move from `transport::v2`
  to `transport::staged_state`.

- Rust manager `insert_many`, `put_many`, `update_many` and `delete_many`
  always execute shared native plans, including managers from older generated
  packages and managers borrowing a write transaction. Regenerate packages
  and handle the shared batch diagnostics: `invalid_iid` becomes
  `noncanonical_iid` with a `rows[index].iid` path, and post-write generated
  materialization failures use `generated_model_materialization_failed`
  instead of the model's private validation code. Separate identity/refetch
  failures `iid_count_mismatch` and `missing_post_write_row` become
  `projected_batch_hydration_missing` for an omitted result ordinal;
  duplicate result ordinals use `projected_batch_hydration_duplicate`
  instead of `ambiguous_provider_row`. Generated input-validation codes
  retain their field suffix beneath the new `rows[index]` path. Duplicate
  create-field and role tokens use `duplicate_field_token` and
  `duplicate_role_token` from shared projected validation instead of
  `duplicate_field_evidence` and `duplicate_role_evidence`.
- Rust managers from older generated packages now share native batch preflight:
  repeated Put keys fail with `duplicate_batch_key`, and repeated Update or
  Delete IIDs fail with `duplicate_batch_target` before provider I/O.
  Earlier Rust loops accepted repeated keys and targets, including repeated
  idempotent deletes. Batch provider failures now use redacted
  `provider_operation_failed` diagnostics instead of an unclassified
  `Error::QueryExecution` carrying provider text.
- Empty Rust manager batches now validate schema and model authority before
  returning without provider work; previously bypassed errors now include
  `schema_not_bound` and `wrong_model_kind`. Rust write-transaction commits
  preserve `commit_definitely_aborted` and `commit_outcome_unknown` for
  dispatched commits. A rollback-only transaction reports the first
  failed write's diagnostic when available.

- Native Python `PyRustDatabase` and `PyRustTransactionContext` are renamed to
  `PyDatabase` and `PyTransactionContext`. Update direct native consumers and
  regenerate Python packages.

- Removed `type_bridge.migration.exceptions.SchemaValidationError` and
  `SchemaConflictError`; replacement: none. Native migration diagnostics carry
  structured validation failures.
- Removed unused native `_QueryDynamicEntityManager`,
  `_QueryDynamicRelationManager`, `_query_build_has_lookup_query`, and
  `_QueryCrudQueryBuilder`; use generated managers and staged plans.
  `_generated_declared_descriptors_json` is removed; use generated package
  schema metadata. Native Python `DynamicSort` and `DynamicSortDir` are also
  removed with those managers; use generated field ordering tokens.
- Removed native `calculate_migration_file_checksum`, `check_migration_drift`,
  `validate_migration_graph`, `normalize_migration_spec`,
  `normalize_migration_graph`, `migration_spec_to_json`,
  `migration_spec_from_json`, `migration_graph_to_json`,
  `migration_graph_from_json`, and `plan_migration_graph`; replacement: none
  for the retired handwritten migration format. Use the canonical workspace
  `migration make`, `migration verify`, and `migration plan` commands.

- TypeScript `RustDatabase`, `RustTransactionContext`, and
  `RustDatabaseConnectOptions` become `Database`, `TransactionContext`, and
  `DatabaseConnectOptions`. Regenerate generated TypeScript packages.
- Python private module `type_bridge._rust_runtime` becomes `_native`;
  `rust_core`, `rust_database_for`, `rust_transaction_for`, and
  `database_from_rust` become `core_module`, `core_database_for`,
  `core_transaction_for`, and `database_from_core`. Regenerate Python packages.
- Python `_backend`, `_rust`, `selected_backend`, `BACKEND_ENV_VAR`,
  `PYTHON_BACKEND`, `RUST_BACKEND`, and `RUST_AVAILABLE` are removed.
  The native engine is always used; `TYPE_BRIDGE_BACKEND` is retired.
  `_native.core_module` imports the required extension or reports its absence.
- The development guide `development/rust-backend.md` moves to
  `development/core-engine.md`.

- The published `type-bridge-toml-transpiler` crate and its `TypeKind`,
  `TranspileError`, and `toml_to_typeql` API are removed. Python
  `type_bridge_core.toml_to_typeql` and Rust
  `schema-compat::{toml_to_declared, toml_to_facts}` and the Python binding
  crate's `transpiler::toml_to_typeql` module/API are also removed.
  Author Split-YAML and use `type-bridge schema check` / `schema generate`.
  Convert historical TOML with TypeBridge 2.3.x before upgrading to 3.0.

- Python compatibility packages `type_bridge.models`, `crud`, `fields`,
  `attribute`, and `expressions` are removed. Use Split-YAML generated
  packages, their model managers, fields, attributes, and typed queries.
- Removed retained Python model names `TypeDBType`, `Entity`, `Relation`,
  `Role`, `ModelRegistry`, and `SchemaScanner`; attribute names `Attribute`,
  `Boolean`, `Date`, `DateTime`, `DateTimeTZ`, `Decimal`, `Double`, `Duration`,
  `Integer`, `NumericAttribute`, `String`, `Doc`, `Meta`, `TypeNameCase`,
  `TypeFlags`, `Card`, `AttributeFlags`, and `Flag`; and `format_type_name`.
  Use generated models, attributes, schema annotations, and package metadata.
- Removed Python field implementation names `FieldRef`, `StringFieldRef`,
  `NumericFieldRef`, `OrderedFieldRef`, `FieldDescriptor`, `RolePlayerFieldRef`,
  `RolePlayerStringFieldRef`, `RolePlayerNumericFieldRef`, `RoleRef`,
  `GeneratedFieldDescriptor`, `GeneratedStringFieldDescriptor`,
  `GeneratedNumericFieldDescriptor`, `GeneratedOrderedFieldDescriptor`, and
  `generated_descriptor_default`. Use generated bound-field and role tokens.
- Removed Python CRUD implementation names `RustTypeDBManager`,
  `RustTypeDBQuery`, `RustTypeDBGroupByQuery`, `HookRunner`, `ModelStrategy`,
  `EntityStrategy`, `RelationStrategy`, `parse_aggregate_results`,
  `parse_grouped_aggregate_results`, `format_value`, `unwrap_attribute`,
  `build_lookup_expression`, `build_entity_match_ast`,
  `build_entity_match_pattern`, `build_relation_match_ast`,
  `build_relation_match_pattern`, `normalize_role_players`,
  `parse_role_lookup_filters`, `build_role_player_match`,
  `resolve_entity_class_from_label`, `build_role_player_fetch_items`,
  `group_results_by_iid`, `extract_relation_attributes`,
  `extract_role_players_from_results`, `wrap_attribute_value`,
  `is_multi_value_attribute`, `build_metadata_fetch`, `hydrate_attributes`, and
  `extract_entity_key`. Use generated managers, projections, and plan codecs.
- Removed Python model/query helpers `attribute_wrapper`, `MatchClauseInfo`,
  `WriteQueryInfo`, `FieldInfo`, `ModelAttrInfo`, `extract_metadata`,
  `get_base_type_for_attribute`, `get_ast_value_type`, `validate_type_name`,
  `validate_iid`, `generate_attr_var`, `generate_has_pattern`,
  `get_reserved_words`, `is_reserved_word`, `ValidationError`,
  `ReservedWordError`, `validate_query_against_schema`, `validate_entity_data`,
  `model_definition`, `attribute_definition`, and `owns_lines`. Use Split-YAML
  schema checks, generated projections, and typed plan validation.
- Removed archive implementation names `AdoptionDirectoryError`,
  `AdoptionDirectoryEntry`, `AdoptionDirectoryAuthority`, `RetainedImportError`,
  `CapturedImportInput`, `CapturedImportDirectory`, `RetainedImportMirror`,
  `retained_import_mirror`, `archive_import_context`, `archive_attribute`,
  `archive_builtins`, `IgnoredMigrationSource`, `compare_schemas`,
  `lower_operation`, `lower_migration`, `lower_loaded_migration`,
  `lower_migration_graph`, `lower_validation_graph`, `lower_execution_migration`,
  `lower_execution_graph`, `Operation`, `ModifyTypeAnnotations`,
  `ModifyRoleAnnotations`, `AddAttribute`, `RemoveAttribute`, `AddEntity`,
  `RemoveEntity`, `AddOwnership`, `RemoveOwnership`, `ModifyOwnership`,
  `AddRelation`, `RemoveRelation`, `AddRole`, `RemoveRole`, `AddRolePlayer`,
  `RemoveRolePlayer`, `RunTypeQL`, `RunPython`, `RenameAttribute`,
  `CopyAttribute`, `EntityRef`, `RelationRef`, and `AttributeRef`. Adopt with
  TypeBridge 2.3.x first, then use canonical workspace migration commands.
- Python `expressions::{Expression, ComparisonExpr, AttributeExistsExpr,
  StringExpr, BooleanExpr, AggregateExpr, FunctionCallExpr, FunctionQuery,
  ReturnType, IidExpr, RolePlayerExpr, BuiltinFunctionExpr, ArithmeticExpr,
  iid, label, abs_, ceil, floor, round_, len_, max_, min_, add, sub, mul, div,
  mod, pow_}` are removed. Use generated bound-field predicates, reductions,
  function queries, and `PlanBuilder` operations.
- Python `Query`, `QueryBuilder`, `type_bridge.query` (including `QueryCompiler`,
  `parse_typeql_query`, and AST nodes), `rules.RuleBuilder`, `validation`,
  `coercion`, and `reserved_words` are removed. Use generated typed queries
  and `PlanBuilder`; execute raw TypeQL text with `Database.execute_query`.
- Python `TypeDBQuery`, `GroupByQuery`, and `has_lookup` are removed; use
  generated query sessions and typed field predicates. `NotFoundError` and
  `HydrationError` are removed; use the generated typed `MatchRequestError`.
- Python `type_bridge.typeql` annotation helpers (`format_card_annotation`,
  `format_type_annotations`, `escape_annotation_string`, and
  `format_doc_meta_annotations`) are removed; author annotations in Split-YAML.
- Removed raw `Query::{match, fetch, delete, insert, limit, offset, sort, build}`,
  `QueryBuilder::{match_entity, insert_entity, match_relation}`, and
  `QueryCompiler::{compile, compile_clause_body, compile_batch}`. Use generated
  query terminals and `PlanBuilder`, or `Database.execute_query` for raw text.
- Removed `type_bridge.query.ast` types `QueryNode`, `Value`,
  `FunctionCallValue`, `LiteralValue`, `ArithmeticValue`, `RolePlayer`,
  `Constraint`, `IidConstraint`, `HasConstraint`, `IsaConstraint`, `Pattern`,
  `EntityPattern`, `RelationPattern`, `SubTypePattern`, `AttributePattern`,
  `HasPattern`, `ValueComparisonPattern`, `NotPattern`, `TryPattern`,
  `OrPattern`, `IidPattern`, `RawPattern`, `Statement`, `RawStatement`,
  `HasStatement`, `IsaStatement`, `RelationStatement`, `DeleteThingStatement`,
  `Clause`, `MatchClause`, `MatchLetClause`, `LetAssignment`, `InsertClause`,
  `DeleteClause`, `UpdateClause`, `FetchItem`, `FetchAttribute`, `FetchVariable`,
  `FetchAttributeList`, `FetchFunction`, `FetchWildcard`, `FetchNestedWildcard`,
  `FetchClause`, `AggregateExpr`, `ReduceAssignment`, and `ReduceClause`.
  Use generated tokens and `PlanBuilder` operations.
- Python root `CrudEvent`, `CrudHook`, and `HookCancelled` exports are removed;
  import the equivalents from the generated package. `EntityNotFoundError`,
  `RelationNotFoundError`, `NotUniqueError`, and `KeyAttributeError` are removed;
  use the generated query's typed `MatchRequestError` refusal.
- Python `session.Transaction` and `ConnectionExecutor` are removed. Use
  `with db.write() as tx` (or `db.read()`) to stage steps in one transaction,
  or `Database.raw_transaction` for explicit native query execution.
- Python frozen migration recovery is removed: `MigrationLoader`,
  `LoadedMigration`, `MigrationLoadError`, `MigrationState`,
  `MigrationStateManager`, `MigrationRecord`, `MigrationRunRecord`,
  `SchemaIntrospector`, `IntrospectedSchema`, `IntrospectedAttribute`,
  `IntrospectedEntity`, `IntrospectedRelation`, `IntrospectedRole`,
  `IntrospectedOwnership`, `SidecarConversionError`, `generate_sidecars`,
  `get_snapshot_metadata`, `type_exists`, and `without_migration_state_schema`.
  Use `type-bridge migration` workspace commands and `Database.get_schema`.
  `SchemaConflictError` and `SchemaValidationError` root exports are removed;
  use `type-bridge schema check` and `migration verify` diagnostics.
  Migration-state label helpers remain in
  `type_bridge.migration.state_schema`.
- Archive and sidecar adoption (`migration adopt --archive-directory`,
  native `import_legacy_frontier`, `import_legacy_frontier_in`,
  `import_verified_legacy_frontier_in`, `load_adoption_history`,
  `reconstruct_legacy_head`, and the `LegacyAdoption*` directory/metadata APIs)
  is removed. Adopt old histories with TypeBridge 2.3.x before upgrading;
  existing canonical adopted histories remain readable and executable.
- Removed `schema-migration-typedb::{extract_legacy_frontier,
  extract_legacy_applied_set_digest, verify_legacy_continuity}` with archive
  import. Adopt with 2.3.x first; canonical histories keep permanent ledger
  verification through `digest_legacy_applied_records` and the runner.
- Legacy Python/JSON migration authoring, the `type-bridge-migration` binary,
  `legacy_cli`, `author`, `map_schema_diff`, `load_sidecar`, `load_dir`, and
  `load_dir_checked` are removed. Use `type-bridge migration` over Split-YAML.
  Native Python archive helpers (`PyMigrationStateReader`,
  `migration_state_reader`, `PyAdoption*`, `load_migration_sidecar`, migration
  spec/graph conversion and planning, and `_render_migration_operation`) are
  removed; use canonical workspace commands and catalogs.
- Legacy model generators `core::_bindgen`, `orm::_codegen`,
  `_ArchivedTypeSchema.render_models_json`, `_render_models_json`,
  `generate_package_with_declared_descriptors`, and `attach_declared_descriptors`
  are removed. Use `type-bridge schema generate` and `schema-codegen` emitters.
- Removed `core::_bindgen::{AnnotationMap, TargetLanguage, PythonRenderMetadata,
  BindgenOptions, GeneratedFile, GeneratedPackage, GeneratedRustModels,
  BindgenPlan, generate_from_typeql, generate_json_from_typeql, python_class_name}`.
  This includes `GeneratedPackage::{to_json, file}`,
  `GeneratedRustModels::into_package`, and
  `BindgenPlan::{from_schema, from_typeql, render, render_rust_models,
  render_rust_inline}`. Use `type-bridge schema generate` or the
  `schema-codegen` emitters.
- Removed `orm::_codegen::generator::{GeneratedModels, generate_from_typeql,
  generate_for_target, generate_rust_models}` and
  `orm::_codegen::naming::{to_pascal_case, to_snake_case}`. Use
  `type-bridge schema generate` and generated package names.
- Removed `migration::author::{MigrationMetadata, SnapshotContext,
  PositionedOperations, AuthoredArtifact, AuthoredMigration,
  AuthorMigrationRequest, author_migration, PythonRenderRequest,
  render_migration_python, migration_class_name, py_repr, SnapshotRenderRequest,
  RenderedSnapshot, render_snapshot, ExistingArtifactPolicy,
  write_authored_migration}`. Use `type-bridge migration make`.
  Removed `migration::legacy_cli::run_cli` and its display helpers
  `print_no_pending`, `print_migration_header`, `print_step`,
  `print_sqlmigrate_forward`, `print_sqlmigrate_reverse`, `print_result`,
  `print_app_label`, and `print_migration_status`; use `type_bridge_cli::run_cli`.
- Removed archive constants `LEGACY_ADOPTION_METADATA_V2`,
  `LEGACY_SIDECAR_ADOPTION_METADATA_V1`, `LEGACY_IGNORED_SOURCE_METADATA_V1`,
  `MAX_LEGACY_DIRECTORY_ENTRIES`, `MAX_LEGACY_ARTIFACT_BYTES`, and
  `MAX_LEGACY_HISTORY_BYTES`, plus `LegacyMetadataRevision`,
  `LegacyDirectoryEntry::{name, revision, is_file, is_directory, is_symlink}`,
  `LegacyDirectoryAuthority::{open_root, directory_revision,
  require_directory_revision, entries_relative, inspect_relative,
  read_relative_bounded, write_atomic_no_replace, validate_publication_name,
  remove_owned_temporary_if_matches, remove_if_matches}`, `LegacySchemaEffect`,
  `LegacyAdoptionMetadata::{new, verify, checksum, source_sha256}`,
  `LegacySidecarAdoptionMetadata::new`,
  `LegacyIgnoredSourceMetadata::{new, verify, name, checksum, source_sha256}`,
  `LegacyAdoptionHistory::{graph, directory, require_unchanged,
  require_unchanged_head}`, and
  `VerifiedLegacyHead::{source_migration, schema_typeql}`. Adopt with 2.3.x
  first, then use canonical workspace histories.

- The supported window is TypeDB 3.14 to 3.16. 3.16 is the tested server;
  3.14 and 3.15 are admitted and not tested. 3.11, 3.12 and 3.13 servers,
  and a pre-release of 3.14.0, are refused at connect with
  `provider_version_unsupported` ("3.14.0 or newer"). Lines newer than 3.16
  are admitted with the existing warning; there is no upper ceiling. The
  semantic profiles `typedb-3.11.5/v1` and `typedb-3.12.1/v1` and the Rust
  constants `TYPEDB_3_11_SEMANTIC_PROFILE_ID` and
  `TYPEDB_3_12_SEMANTIC_PROFILE_ID` are removed; `typedb-3.13.6/v1`
  (`TYPEDB_3_13_SEMANTIC_PROFILE_ID`) is the only profile, and a workspace
  or generated package that names another is refused. The profile id is an
  identifier, not a server requirement: it runs on every admitted server.
  Plan authorities (Python `PlanAuthority`, Node, Rust
  `RemoteBuilder::authority`, C) refuse another profile with
  `unsupported_semantic_profile`; an unknown profile used to give
  `query_prepared_schema_rejected`.
- The connection is the only server version check. Generated packages, the
  C runtime and connected migrations no longer check the server a second
  time against per-line patch floors. Removed Rust items:
  `GeneratedPackageRelease::{servers, server, admits, unsupported_version}`
  and its `Display`, and `migration_server_for_profile`;
  `require_supported_migration_profile` returns `()`. The error code
  `migration_typedb_server_version_unsupported` is retired, and
  `c_database_server_version_not_exact` now only means that no server
  version was detected. A caller-supplied `DriverBackend` makes no
  connection, so the version it reports is not checked against the window.
- A TypeDB version may carry a pre-release suffix (`3.16.0-rc0`). It is
  accepted wherever a version is declared or reported and printed as
  written. Versions order by SemVer precedence: a pre-release sorts below
  its release. For Rust callers, `Version` gains the public field `pre`,
  no longer implements `Copy` or `Deserialize`, and `ConnectOptions` no
  longer implements `Copy`.
- A deployment on the 3.12.1 profile upgrades in 2.3.x first: move the
  database and its journal to TypeDB 3.14, set
  `compatibility.semantic-profile: typedb-3.13.6/v1`, and run the latest
  2.3.x `migration upgrade-profile --environment <env> --to
  typedb-3.13.6/v1` once per environment; then install 3.0. 3.0 verifies,
  replays and records bridges that 2.3.x authored, but refuses to author
  one with `migration_upgrade_profile_retired_history`. Refusals of a
  3.12.1 history or workspace carry a hint with that command.
- The Python `typedb-driver` extra now requires `>=3.14.0,<3.15`;
  upgrade older driver installations before using the extra.
- Removed Rust names: `typedb_3_12_1_profile`, `canonical_profile_bytes`,
  `profile_fingerprint` and `schema_lowering_profile_binding` (use
  `MigrationProfile::Typedb3_13_6` and its `profile`, `canonical_bytes`,
  `fingerprint` and `binding` methods), `SemanticProfileBinding::typedb_3_12_1`
  (use `SemanticProfileBinding::resolve`) and
  `SchemaLoweringProfileId::typedb_3_12_1` (use
  `SchemaLoweringProfileId::typedb_3_13_6`). `MIN_SUPPORTED` and
  `min_supported_version()` are now 3.14.0, `MAX_SUPPORTED_LINE` is
  `(3, 16)`, and
  `TYPEBRIDGE_WORKSPACE_SEMANTIC_PROFILE_IDS` lists `typedb-3.13.6/v1` only.
  Added: `MigrationProfile::is_retired`,
  `MigrationProfile::retired_upgrade_hint` and `WorkspaceConfigError::hint`.
  `type-bridge --version` lists one semantic profile.
- The `band8` Cargo feature is removed from `type-bridge-typedb-runtime`,
  `type-bridge-orm`, `type-bridge-server`, and `type-bridge`; use `band9`.
  The removed `type-bridge-typedb-driver-b8` and
  `type-bridge-typedb-protocol-b8` compatibility packages are replaced in the
  runtime graph by official `typedb-driver` and `typedb-protocol` 3.14.0.
  `PINNED_DRIVER_VERSION` now aliases `PINNED_DRIVER_VERSION_B9`, and
  `embedded_driver_version()` and `embedded_driver_versions()` expose the
  retained band-9 pin.
- The schema diagnostic `ordered_collection_profile_unsupported` is retired
  with the old profile. Unknown and retired profiles now consistently return
  `unsupported_semantic_profile` before schema resolution.
- Failed HTTP version discovery now refuses the connection before constructing
  the gRPC driver. Configure a reachable HTTP version endpoint, or use the
  existing exact `server_version` declaration for gRPC-only connections.
  Generated-package admission still clears that declaration and requires
  authoritative HTTP discovery before checking its profile floor.
- In 2.3.3, ordered role players were written through scalar links without
  list order. Nonempty ordered role and attribute writes now refuse before
  provider IO with `query_plan_ordered_collection_unsupported`; use empty
  lists until TypeDB implements list DML. Batch pre-hooks still observe the
  attempted write before this refusal; post-hooks do not run. Populated
  ordered roles from other clients remain refused at hydration.

- `OrmError::ExecutionDiagnostic` carries canonical execution failures through
  native managers. Exhaustive matches must handle this variant; commit errors
  retain their transaction category and durability outcome.

- Rename Rust `QueryV2AnswerLimits` to `AnswerLimits`, shared by query paths.
  Transaction options and the materialized provider seam use this policy.
  Native runtime answer-limit errors now carry measured `actual` and `maximum`
  counters in `RuntimeError::AnswerLimit`.
- Remove `query_remote_v3_documents_unsupported`: fetch plans now return
  document evidence, with specific document-validation diagnostics.

- Keyless `put` is TypeQL `put` of the whole given pattern on the exact model
  type in every SDK, direct and through the proxy. Single keyless `put` (all
  SDKs) and Rust keyless `put_many` change from insert to match-or-insert: an
  instance of exactly that type holding every given value and role player is
  returned, otherwise the pattern is inserted. Nothing is updated, and a
  subtype instance is not matched. The upgrade guide's "Keyless put" section
  lists the semantics.
- Python, Node and C keyless `put_many` and explicit batch `Put` change from
  refused to match-or-insert in one transaction, with the answers of
  sequential single-row puts in row order; identical rows return the same
  instance (the manager calls; a step `put_many` answers each distinct thing
  once). The `put_requires_projected_key` refusal is removed. Rows of one
  shape (the same fields and player references) share one put statement, so
  distinct rows need one statement whatever their number. A row that may
  match an earlier row's instance (equal values, or a subset of its fields
  and players) runs in a later statement. Through the proxy one call holds at
  most 64 statements (staged plans); a call that needs more is refused with
  `query_remote_plan_limit` before anything runs. A direct call is bounded by
  its effective resource limits; a caller-set `statements` limit is charged
  with the statements the call needs, before anything runs. Exceeding it is
  refused with `projected_batch_statement_limit` when the call executes,
  where a keyless batch used to fail with `batch_statement_limit` when it was
  built.
- A put whose pattern matches several stored things answers each of
  them and inserts nothing, as TypeDB's put does: a step put, the
  manager's single put and `put_many`, and an authored `[Put, Fetch]`
  or `[Match, Put, Fetch]` plan alike. `put_ambiguous_match` is
  removed. A step put, single or over rows, answers the things TypeDB
  answers in TypeDB's order and is not placed at input positions; the
  manager's `put_many` keeps each row's place, with every match of a
  row in it. A single put of an all-scalar entity that matches
  several things no longer fails with `query_remote_document_value`.
  Insert lists keep one model per input row in order.
- ORM schema sync is removed; Split-YAML through reviewed migrations is the
  only way to create or change a schema. Rust
  `type_bridge_orm::_schema::SchemaManager::{sync_schema, register_entity,
  register_relation, schema_info, generate_schema, has_existing_schema}` are
  removed; `SchemaManager::new` and the read-only `introspect` remain, and
  `SchemaError::Sync`, which only sync produced, is removed. The
  2.x writer guard that only sync used is removed with it:
  `require_legacy_writer_open` and `require_legacy_writer_open_in_transaction`
  (crate root and `session`), the `session::legacy_writer` module and the
  `TransactionOps::schema_snapshot` backend hook. The upgrade guide's "ORM
  schema sync" section lists the replacement.
- The resource-limit error code `query_v2_document_member_limit`, raised when
  a fetched document exceeds its member budget, is renamed to
  `document_member_limit`, matching `processed_item_limit` and
  `response_byte_limit`. Update code that matches the old string.
- Rust `ProxyExchange` loses the forwarding `staged_capabilities()` and
  `exchange_staged()` methods. Implement the required `capabilities()`
  (`GET /v3/capabilities`) and `exchange()` (`POST /v3/staged`), which every
  terminal and transaction now calls; move any `staged_*` override into them.
- The server refuses to start from a configuration that relied on default
  TypeDB credentials, and the C ABI refuses an empty password as well as a
  missing or partial pair. Supply an explicit, non-empty username and
  password. The Python, Node and Rust connection options apply the TypeDB
  default pair only when both values are omitted; a partial pair or an empty
  string is refused before any connection.
- A raw transaction stays usable after a query error only while TypeDB keeps
  the transaction open, which it does after a failed `match`. When TypeDB has
  closed it, as after a failed insert or schema definition, further queries
  are refused with `raw_transaction_failed` and commit or context exit
  reports a definite abort.
- The native Python package `type_bridge_core` no longer exports
  `ValidationEngine`, `ValueCoercer`, `coerce_value`, `format_value` or the
  unused schema-render and clear-attribute helpers. Its wildcard export is an
  explicit public list.
- The Node package root no longer exports the unused 2.x types `FilterInput`,
  `AggregateInput`, `AttributeInput` and `RuntimeAttributeValue`, and the
  `type-bridge-orm` crate root no longer exports `Expr` and `EntityQuery`.
- Node rejects a negative `timeoutMilliseconds` everywhere; the staged API
  used to treat a negative value as disabled. Use `0` to disable a timeout.
- The `type-bridge-typedb-runtime` `ConnectOptions` and
  `SecureConnectOptions` structs are `non_exhaustive`. Build them with
  `Default` and assign fields; struct literals no longer compile.
- Python rejects an unknown transaction kind, where a misspelled kind used to
  open a read transaction, and rejects entering a transaction context that is
  already open.
- Missing-value ordering is removed: the `missing=` option of Python and
  Node `asc`/`desc`, Rust `missing_first`/`missing_last`, and the C
  field-order constructor argument. It was always refused. To sort by an
  optional field, filter to the rows where it is present. The C order
  descriptor keeps its layout; the slot is `reserved_missing` and must be
  zero.
- The generic `PlanBuilder` refuses an `exact` read of an abstract type at
  build time with `query_plan_abstract_exact_read`. Use `subtypes`. Managers
  and typed queries read an abstract type through its subtypes.
- Plans refuse an attribute variable compared with itself at build time with
  `query_plan_attribute_self_comparison`, because TypeDB 3.12 to 3.14 crash on
  that statement. Compare two independent bindings instead. Raw TypeQL is not
  guarded.

- Execution budget refusals use one code per limit on every path (native,
  proxy, raw, all four SDKs): `request_byte_limit`, `response_byte_limit`,
  `processed_item_limit` and `statement_count_limit`, plus
  `statement_size_limit` when one indivisible input or plan does not fit in
  a single statement. They replace transport-specific codes such as
  `projected_batch_transport_byte_limit`, `batch_byte_limit`,
  `query_remote_reply_bytes`, `query_remote_answer_items` and
  `batch_statement_limit`. Details carry numeric `actual` and `maximum`, a
  `scope` naming the budget, and `actual_is_lower_bound` when reading stopped
  early. Which calls are refused is unchanged. See the upgrade guide table
  for every old code; a few old codes remain for unrelated causes.

- Python: the package root no longer exports `PlanBuilder`, `TypeDB`,
  `Credentials`, `TransactionType` or `create_driver_options`. Import
  `PlanBuilder` from `type_bridge.plan.core` and the driver names from
  `type_bridge.typedb_driver`. Raw query answers are typed as
  `type_bridge_core.JsonValue`, schema introspection as `SchemaInfo`, and
  the native stubs no longer accept unknown attributes, so misspelled
  imports and attributes are type errors. Low-level plan `literal`,
  `input` and `optional_input` take the declared value-type names.

- One comparison vocabulary: manager comparisons use `ge`/`le` like typed
  queries and plans (`ProjectedManagerComparison.GE`, `"ge"`,
  `ProjectedManagerComparison::Ge`, `TYPE_BRIDGE_QUERY_COMPARE_GE`; the C
  numeric values are unchanged), as do Rust `Expr`/`FieldRef` and Python
  `DynamicExpr`. Keyword filter suffixes such as `age__gte` are unchanged.
  Plan value types are spelled `integer`, as in the schema, instead of
  `long`. TypeScript model fields are tokens on the model itself
  (`Person.age` instead of `Person.fields.age`); a field whose name collides
  with a reserved member (`name`, `length`, `create`, `manager`,
  `toString`, ...) gets a trailing underscore, and generation reports it.

- Comparison operators are gated by the field's value type in Rust, Python
  and TypeScript, on typed queries and plan recording alike. Equality
  works on every value type; text predicates (contains, prefix, suffix,
  `like`) on strings only; ordering (`lt`, `le`, `gt`, `ge`) on integer,
  double, decimal, date, datetime and datetime-tz. A field-to-field
  comparison needs both fields in the same value type. Calls outside the
  table, such as a text predicate on an integer field, ordering on a
  boolean field or an integer field against a date field, now fail type
  checking in Python and TypeScript and compilation in Rust, where plan
  recording values and field tokens gain the bounds typed queries already
  had. Durations are no longer orderable in the SDK types: the core
  already refused duration ranges at plan build with
  `query_plan_duration_range`, so runtime behaviour is unchanged. Booleans
  stay equality-only. Generated Python schema-function input constructors
  require the attribute wrapper of the declared value type. Raw TypeQL is
  not guarded.

- C: generated identifiers are readable and tokens are named. A schema
  label `order-line` generates `tb_shop_order_line` instead of
  `tb_shop_orderzhline`. Names that collide after this mapping, with each
  other or with a generated helper, get a deterministic numeric suffix
  starting at `_2`, and generation reports each one; adding a type can
  therefore rename an existing symbol. An explicit name override is used
  as written and takes precedence. Members that are C or C++ keywords or
  standard-header macros are escaped. Packages expose schema-named token
  objects (`tb_shop_item_model`, `tb_shop_item_sku_field`) in place of
  ordinal tokens (`tb_shop_projected_model_token_N`) and casts. The
  package prefix is the plain snake-cased app label: `my-shop` and
  `my_shop` both give `tb_my_shop` (2.x wrote `tb_my_hshop` and
  `tb_my_ushop`). Labels with a trailing or repeated separator, or longer
  than 60 bytes, take the `tbh_sha256_` digest prefix. Separately
  generated packages can now share symbols; set `bindings.c.prefix` to
  resolve a package-wide clash and `type-names` for a model clash. This is
  C naming policy `typebridge.c/v2`: regenerate C packages; opening a v1
  package reports `c_naming_policy_requires_regeneration`. The token
  values are unchanged.

- Rust: one write input per model. `Item::new("I1", 3).stock(2)` (type
  `ItemNew`) replaces `ItemCreate`, `ItemInsert` and `ItemValues` and
  works in manager, recording and bulk writes. Required fields are
  positional in schema `owns` order, then required roles by role id;
  each generated `new` documents them. A model whose required fields
  share a value type, or whose required roles admit the same player,
  uses named setters instead, and omitting one reports
  `missing_required_member` before anything is sent. A write input
  carries an inferred mode (literal, recording, manager); using it in
  the wrong place is a compile error. Field and role tokens are
  constants on the model (`Item::STOCK` instead of `ItemType::stock`).
  Generated handle methods no longer take the recorder, and a handle
  borrows the recorder that created it.
- Generated packages carry new policy tags: `typebridge.rust/v2`,
  `typebridge.rust.validated-create-input/v2`, `typebridge.python/v2` and
  `typebridge.typescript/v2`. Regenerate packages; opening older
  evidence reports `rust_naming_policy_requires_regeneration`,
  `rust_create_policy_requires_regeneration`,
  `python_naming_policy_requires_regeneration` or
  `typescript_naming_policy_requires_regeneration`.
- Plan explanations report `integer` instead of `long` as the value type
  of an input.
- Typed queries select their roots with `session.select(...)` in Python,
  TypeScript and Rust; `session.query(...)` with a binding is removed.
  Python and TypeScript export `query(db)` to open a session.
- Generated bindings expose each field and role as a typed member, and
  predicates take raw values: `person.name.eq("Ada")`. Rust reaches the
  members through per-model traits; add
  `use <package>::models::query_members::*;`.
- Rust `db.query()`, `tx.query()`, `exact`, `subtypes`, `select`,
  `matching`, `where_` and `allow_cross_join` no longer return `Result`.
  The terminal (`fetch`, `page_by`, `count_by`, `exists_by`, ...) reports
  the first composition error before any provider call.
- Python field comparisons use operators (`person.age >= 18`). Truth
  testing a predicate raises, and `field == None` / `field != None` are
  type errors; use `is_missing()` / `is_present()`.
- Typed queries in every SDK refuse an `exact` binding of an abstract
  type with `query_plan_abstract_exact_read`. C result accessors refuse an
  exact witness for an abstract model with
  `c_query_result_contract_mismatch`; use the subtypes witness.
- Generated member names escape collisions and reserved words across the
  whole model, not only on bindings: a relation that owns and relates `x`
  keeps field `x` and gets role `x_2`, and reserved words gain `_`
  (Python `select_`, `model_`, `is_collection_`; Rust `binding_key_`).
  Generation reports each escape. See the upgrade guide for the lists.

- TypeDB rejections of unknown types, labels or functions and of changed
  value types (INF2, INF3, QUA7, QUA8, REP4, DVL15) report
  `stale_schema` instead of `provider_operation_failed`; the provider code
  stays in the failure details. Rust `Plan::decode` refuses a plan from
  another schema with `query_plan_managed_semantic_mismatch` instead of
  `plan_schema_mismatch` (still used by `brand()`). The typed-query
  contract case `preflight.stale-schema` is now `execution.stale-schema`.

- C and Node integer and double helpers carry their width. C `tb_long_t`
  / `tb_long()` / `tb_long_*` become `tb_integer_64_t` /
  `tb_integer_64()` / `tb_integer_64_*`, `tb_double*` become
  `tb_double_64*`, `type_bridge_plan_long_*` / `type_bridge_plan_double_*`
  become `type_bridge_plan_integer_64_*` / `type_bridge_plan_double_64_*`,
  and every `_long` / `_double` value accessor (row, rows result, document
  attribute, projected value and struct member, reduction value, plan
  builder value) takes `_integer_64` / `_double_64`. Generated reduction
  names follow (`<field>_reduce_sum_integer_64`,
  `<prefix>_query_reduced_double_64_*`). `TYPE_BRIDGE_VALUE_LONG` and
  `TYPE_BRIDGE_QUERY_REDUCED_LONG` become `..._INTEGER`. Node `long()`,
  `longFromNumberUnsafe()` and `double()` become `integer64()`,
  `integer64FromNumberUnsafe()` and `double64()`; the value tag stays
  `"long"`. Struct layouts and the export count are unchanged.

- Query lowering emits less TypeQL, so canonical plan bytes, plan
  fingerprints, explain output and TRACE text change for model reads and
  writes: `isa!` after `has` is dropped unless the attribute type has
  subtypes, a relation variable's roles share one `links` (specialised
  roles stay separate), witness `try` blocks move out of the window, only
  given columns a later stage reads are forwarded, and the IID tie-break is
  dropped when a selection is ordered by its own string, integer, boolean,
  date, datetime or decimal key. Plans that no longer need them drop
  `query.expr.iid` and `query.let` from `required_capabilities`. Recorded
  plans and fingerprints must be refreshed. These rules trust the declared
  schema: an attribute subtype added out of band, or `@key` / `@unique`
  values repeated in the data, can change results.

- Typed-query terminals share one shape in Python, TypeScript and Rust.
  Ordering is a modifier: `q.sort(person.name.asc()).rows(limit=100)`;
  `rows`, `first` and `page_by` no longer take an order (Python `sort=`,
  TypeScript `{ sort }` and `FirstOptions`, Rust `RowsOptions::sort` /
  `PageOptions::sort`). `reduce` takes aggregates that carry their binding
  (`reduce(count(person), sum_(person.score))`; TypeScript `count`, `sum`,
  ...; Rust `aggregate::count(binding)`), and `aggregate` is removed from
  Python and TypeScript. `group_by(*keys).reduce(...)` is variadic and
  attaches an unselected group binding; Rust `group_by_field(s)` is
  removed. Rootless `count()` / `exists()` exist on one-binding selections
  everywhere; a count naming another binding fails with
  `reduce_count_binding_mismatch`. TypeScript limits accept `number |
  bigint`. Rust `Order<S, M>` carries its binding model, so one
  `Vec<Order<_>>` cannot mix models. Python adds `NamedQuery[Row]`. Schema
  functions named like a reducer (`count`, `mean`, `std`, ...) gain a
  trailing `_`. C keeps its explicit sort and root arguments until the typed
  C wrappers. Canonical plans are unchanged.

- Python model JSON follows TypeDB's `fetch`. In JSON mode
  (`model_dump_json()`, `model_dump(mode="json")`) a decimal prints
  as `"1.25dec"` where it printed `"1.25"`, a duration as
  `"P1Y2M3DT4H5M6.789000000S"` where it printed
  `"P14M3DT14706.789S"`, a datetime carries nine fraction digits, and
  a fixed offset prints `+00:00` where it printed `Z`.
  `model_json_schema()` names properties by the schema's labels
  (`in-stock`), and `by_alias=True` output, which FastAPI uses by
  default, prints labels. `model_validate_json` no longer loads
  `"1.25"` as a decimal or a bracketed zone without an offset, and
  `Model.model_validate_json(text)` refuses a document that names a
  key twice (`record_json_malformed`); through a `TypeAdapter`,
  inside another model's JSON or from a dict, pydantic keeps the last
  value as before. Every other text the old version printed loads as
  the same value.

<!-- --8<-- [end:breaking-3-0] -->

### Added

- C entity records load unordered many-valued fields from JSON. The
  generated values struct borrows each array from the loaded record.
  The C runtime adds five typed sequence readers.
- Large C packages can set `bindings.c.projected-models` to `false`
  to omit the external projected-model helpers. Step operations, JSON
  records, views, tokens and ordered package codecs remain available.
  Existing configurations keep the full API.

- Python steps support literal group keys and `count(field)` for the
  number of rows where the field has a value.
- Python and Rust selections take `count()`, and in a read `exists()`,
  as TypeScript rows do. TypeDB counts the rows and no column is fetched.
  A selection that writes stays a write.
- The Rust shop example deletes the cheapest sold-out listings and
  drops unlisted products. Both operations check the returned models
  and the remaining inventory on direct and proxy connections.

- TypeDB 3.16's `vector(N, "float32")` is a value type throughout.
  Split-YAML declares it with its index on the value
  (`value: { type: 'vector(4, "float32")', index: hnsw:cosine }`).
  Migrations define the index with the value type, removing the
  attribute removes its index, a new length redefines the value type,
  and an index-only removal is refused before anything is sent. The
  core carries a vector as a canonical value whose JSON form gives each
  element as the double TypeDB prints; it is written without a `let`
  and a fetched vector is read as one value. Generated packages carry
  it as `Vec<f32>` (Rust), a `Vector` attribute of `tuple[float, ...]`
  (Python), `readonly number[]` (TypeScript) and a `const float *` with
  a length (C, which also gains `type_bridge_record_json_vector` for its
  JSON loader). A vector of another length is a value of another type,
  refused before sending with `wrong_scalar_domain` at its field (at its
  attribute when built alone) in every SDK; Python takes integer
  elements as float32 elements, as TypeDB does. A reducer other than
  `count` over a vector is refused with `query_plan_reduce_input_type`,
  as TypeDB refuses it; a range comparison on a vector is sent and
  answers what TypeDB answers. A vector in a schema function or struct signature is
  still refused with `vector_value_unsupported`.
- Node: step `groupBy` takes several fields and keys each group by a
  tuple of their attributes, as TypeDB groups by several variables.
- `run_sdk_conformance.py --database-prefix P` names every database a
  conformance run creates.
- Node: per-call cancellation as a derived handle, as Python, Rust and
  C spell it: `Database.withCancellation(token)` and
  `ProxyConnection.withCancellation(token)`. The record archive codecs
  are on the package root, as on Python's.
- C: `type_bridge_rows_result_view_snapshot` encodes a step row's model
  view as its canonical snapshot record, the bytes
  `type_bridge_canonical_record_encode_snapshot_v1` gives for the same
  thing.

- A step read whose selection has value columns and a collected
  column, such as `select((workers.identifier(), collect(&links)))` in
  Rust and the same selection in Python, Node and C, answers instead of
  failing with `plan_returning_models_shape`. Each value row carries
  the members TypeDB matches with its values, and the list is empty
  where none match. Two things sharing a value share their members in
  that row, as TypeDB's statement answers.

- Rust: a generated crate's create inputs (`PersonNew`, a relation's
  `XNew` with its players, a role's player union) are exported from the
  crate root and are each model's `Create` type, so `encode_create` and
  `decode_create` take the same value. A model with an ordered member
  has step `insert` and `put`; setting the ordered member is refused
  before IO with `query_plan_ordered_collection_unsupported`, since
  TypeDB has no ordered list write.
- Per-call cancellation as a derived handle in Rust and C, as Python
  spells it: Rust `Database`, `ProxyDatabase` and `Connection` take
  `with_cancellation(token)`; C adds
  `type_bridge_database_with_cancellation` and
  `type_bridge_proxy_connection_with_cancellation`. A statement
  cancelled before it is sent sends nothing; one cancelled while
  TypeDB or the proxy answers answers `provider_cancelled`.
- Rust `group_by` takes a tuple of fields and answers a tuple key per
  group; Rust relation bindings gain `link(role, &player)` and
  `unlink(role, &player)`.
- Rust step expressions take `*`, `/` and `%`, like the Python,
  TypeScript and C step APIs. As in TypeDB, `/` gives a double, and
  `%` gives an integer for two integers and a double otherwise.
- Lints: a statement TypeDB runs but whose answer the caller may not
  mean gets a lint, with a code and a level the caller sets: `allow`,
  `warn` (the default) or `deny`. Rust sets levels with
  `LintLevels::new(..).with(code, level)` on `Database::with_lints` or
  `TransactionOptions::with_lints` (`unknown_lint_code` for a code that
  names no lint); the other SDKs stage at `warn`. Every staged plan is
  linted once, whatever built it (a step, a `PlanBuilder`, a wire
  plan): `deny` refuses before anything is sent, `warn` emits one
  `type_bridge.plan.lint` event with the code, and `explain` lists the
  lints at every level. A proxy server stages its clients' plans at
  `allow`. Lints never change plan bytes. The codes:
  `lint_window_order` (a cut whose rows are not fixed),
  `lint_set_values` (an update whose value or role player differs
  between rows of one thing; TypeDB keeps the last row's),
  `lint_write_per_row` (an insert or put after a match that reads
  nothing from the rows, so it writes once per row),
  `lint_disconnected` (matched things that no pattern connects),
  `lint_deleted_value` (a deleted thing's value first read after its
  delete) and `lint_clear_product` (one statement clearing two
  multi-valued fields or roles of one thing). The query-plan reference
  has a Lints section with an example of each.
- `insert_many` and `put_many` take `count()`. Each statement they run
  ends in `reduce $PlanCount = count;`, as TypeDB counts a given-rows
  insert, and the counts add up; an empty input counts 0 and sends
  nothing. The core and C also take `exists()`. Rust
  `Item::insert_many(..).count()`; Python `Item.insert([..]).count()`
  (a list write is `WriteMany[M]`); TypeScript
  `Item.insert([..]).count()` (`WrittenMany<M>`); C fires an
  `<m>_insert_many` step with `TYPE_BRIDGE_PLAN_STEP_COUNT` or
  `_EXISTS`. `query_plan_step_rows_alone` no longer refuses counting.
  A counted list write is staged as one group: an empty one needs a
  write transaction and answers after commit, and a refused later
  chunk leaves none of the earlier chunks queued.
- `insert_many` and `put_many` of a relation take each row's players
  as the single insert does: Rust
  `Ownership::insert_many([Ownership::insert(&letter, &company)])`,
  Python `Deal.insert([Deal.insert(seller=..)])`, TypeScript
  `Roster.insert([{ member: .. }])`, C `<m>_insert_many`. Rows that
  differ only in their literals are one statement, so a row whose
  player matches nothing writes nothing. They answer the relations
  each statement wrote.
- Steps match things by a set of IIDs, as TypeQL's
  `{ $x iid A; } or { $x iid B; }`: Rust `Binding::where_iids`, Python
  `Model.iid.in_([..])`, TypeScript `Model.iid.in([..])`, C
  `type_bridge_plan_step_iid_in`. An empty set matches nothing, so the
  statement answers no rows (a count of 0) and sends nothing. It is
  refused (`query_plan_step_empty_set`) inside a `try`, after a write,
  or under a reduce without groups, where the statement still runs on
  other rows.
- A step that deletes an optional column's thing deletes it as it is
  bound. Under `optional(..)` it runs only in the rows where the thing
  is present (`delete try { $o; };` before TypeDB 3.15,
  `delete if { isset $o; } then { $o; };` from 3.15). A plain delete
  of it is refused, as TypeDB refuses `delete $o;` of an optional `$o`
  (`REP252`). The plan's thing delete item may carry `optional: true`.
- C migration callbacks fire step statements on the callback's
  transaction: `type_bridge_migration_transaction_read` runs a read
  that sees the callback's earlier writes and refuses a write
  (`query_plan_read_only`); `type_bridge_migration_transaction_write`
  runs any statement, committed with the callback, and refuses
  `insert_many` and `put_many` rows (`plan_batch_requires_staging`),
  as Rust's `MigrationTransaction` does.
- Rust `FieldToken::is_present()` tests in a step condition that a
  thing owns a value of the field, and `!` that it owns none, as
  Python `present()` and TypeScript `isPresent()` do.

- A reduce's `min`, `max`, `mean`, `median` and `std` outputs may be
  absent. `value.required()` reads such a value where it is set (`let
  $v = $m;` in a later match, before any window, so a select's `first`
  and `count` are over the rows it answers), and `optional(write)`
  makes every write item of a step optional (`if { isset .. } then` on
  TypeDB 3.15+, `try` before). A plain write of an absent output stays
  `query_plan_write_optional_operand`; arithmetic over one drops the
  rows where it is absent, as TypeDB does.

- Each SDK gives a built step statement's canonical plan bytes, one
  entry per plan in execution order, without a connection: Python
  `plan.plan_bytes()`, TypeScript `plan.planBytes()`, Rust
  `IntoPlan::plan_bytes()`, and C `type_bridge_plan_step_plan_bytes`
  (one plan's canonical JSON per line). The same statement gives the
  same bytes in every SDK, and they are the bytes a capture build
  records. The number and shapes of a statement's plans are not a
  stable contract between releases: compare bytes of two builds of
  the same library.

- `type_bridge::debug::init()` installs the stderr trace subscriber in a
  Rust application when `RUST_LOG` is set (the whole of `RUST_LOG` is the
  filter).

- Models travel as the JSON TypeDB's `fetch { $x.* }` prints, in all
  four SDKs, read and printed by the core: keys are the schema's
  labels and values are spelled as `fetch` spells them. A feed
  document becomes a model, is put, is read back and prints the same
  document. Loading checks every rule the schema declares and refuses
  a broken document with the core's code before anything is sent
  (new codes `json_value_invalid`, `record_json_malformed`,
  `record_json_unknown_key`). A datetime with a named zone prints its
  offset beside the zone (`...+01:00[Europe/London]`), so both
  instants of a fall-back hour stay apart. Relations are not loaded
  this way yet.
  - Core: `ProjectedCreate::try_from_json` and
    `ProjectedThing::to_json`.
  - Rust: `type_bridge::Create<M>` loads from that JSON
    (`Create::from_json`, or `serde_json`), entity models print it
    with `serde_json` (these serde impls are for `serde_json` only),
    and generated `put_from` / `insert_from` write a loaded value or
    a read model with every field it holds.
  - TypeScript: generated step models gain `fromJson(text)` and
    `toJson(row)`, which keep integers exact, and `insert` / `put`
    of an entity take a loaded value or a read model.
  - Python: generated pydantic models accept labels beside field
    names, and `Item.insert(item)` / `Item.put(item)` write one
    entity model, loaded or read.
  - C: generated packages gain `<m>_values_from_json` (entities whose
    fields each hold one value) and `<m>_view_to_json`; the runtime
    adds `type_bridge_record_json_load_v1`, its four field readers,
    `type_bridge_record_json_close` and
    `type_bridge_rows_result_view_json`. A named-zone datetime in a
    fall-back hour keeps its offset beside the zone in C text
    (`2026-10-25T01:30:00+01:00[Europe/London]`), and C's
    datetime-tz constructors read it.

- The query-plan format accepts stages in any order TypeQL accepts: a
  write after a `reduce`, a match after any stage, `limit` before
  `sort`, repeated sorts, `distinct` without `select`, and grouping by
  an optional binding. The library's own stage-order rules and the
  error code `query_plan_stage_order` are gone; what stays refused
  mirrors a TypeDB refusal, and the reference lists each with its
  reason. An authored `sort` is kept across a `select` before a
  window.
- Reduce outputs follow TypeDB: `min`, `max`, `mean`, `median` and
  `std` may be absent in every reduce, also per group; `sum` and
  `count` never are. At a write, `count` is an integer, `sum`, `min`
  and `max` take their input's type, `mean` and `median` are a double
  (a decimal for a decimal input) and `std` is a double. A write
  reading an output that may be absent outside an optional item fails
  with `query_plan_write_optional_operand`.
- Plan write items may be optional: an update field, an attached
  `has` or `links`, and a deleted `has`, `has` value or `links` take
  `"optional": true` and run only in the rows where the optional
  bindings they read are present. Only an optional item may read an
  optional binding; one that reads none is valid and runs in every
  row.
- Scope after a `reduce` follows TypeDB: a plan input is not readable
  after a reduce (`query_plan_input_after_reduce`; group by a binding
  and read that); a reduce cannot assign a visible binding, and a
  match cannot declare a visible value as a thing
  (`query_plan_reduce_assigned_bound`), nor assign one by a function
  call (`query_plan_let_binding_not_fresh`). A name keeps one category
  for the whole plan: an entity or relation, an attribute, or a value.
  Bound again after it was dropped, an entity or relation may state
  other types and an attribute states the types it had. A name bound
  only inside a negation is local to it.
- Step reads and writes take collected columns (`collect(thing)`). Each row carries
  the distinct models of `thing` that match it, in IID order, or an
  empty list, so the window, `first`, `one` and `count` count the other
  columns' rows. Several collected columns may join the same row. A
  collected thing read outside its column is refused
  (`query_plan_step_collect_scope`). On a write the provider returns
  member identities with the mutation. Hydration reads those models by
  IID. Upgrade proxies for `query.fetch.collections`. Python tuple
  selections now support `first()` and `one()`, including after a write.
  A provider document can hit `document_member_limit` while decoding
  nested lists. Every cell and member also counts against
  `collection_members` (`collected_concept_limit`). An absent
  optional model or one of its fields leaves an empty cell.
  `PlanBuilder::rematch()` starts a
  match stage after the stages so far, and a `select` keeps the plan
  inputs later stages read.
- Staged plan entries may carry `answer_rows: {min, max}`; the server
  refuses an answer with another number of rows before it commits
  (`query_model_exactly_one`), so a step write ending in `.one()` rolls
  back over a proxy as it does directly. An invalid range is
  `query_remote_answer_rows`.
- A statement can be written as a list of immutable steps (`query_steps`
  in the core): things, values, conditions and steps joined by `plan`,
  recorded through the one plan builder. The last step decides the
  result (rows, at most one, exactly one, count, exists, reduced values,
  or the models a write wrote); a step that decides a result anywhere
  else is refused. The ORM builds a step list into a program that
  explains without a connection, traces the same program when staged,
  and runs alike directly and over a proxy. SDK surfaces follow.
- A writing statement runs its stages in order, as TypeQL does. A
  thing, a condition and a write's value are matched where a step
  first mentions them, and each write runs once per row that reaches
  it. A `put` runs among other writes, and a field clear or an unlink
  need not be the last write. A window before the first write shapes
  the rows the write sees; a window after the last shapes the answer.
  `get` matches a `@key` equal to a literal or an input; `get` on a
  field that is not a key is refused (`query_plan_step_get_non_key`).
  A multi-valued field read by a write's value or a sort binds one
  row per value. The
  statement answers one row per row it ran on, with the models it
  wrote, read or created, `first`, `one`, a count (the rows that
  reach its end) or a reduce. Over a proxy every result check that
  can fail on data is proved before commit, so a statement commits,
  refuses and answers the same on both routes.
- Steps gain `insert_many` and `put_many` rows (a list put answers each
  distinct thing it matched or inserted once), `unset` (removes fields and keeps the thing), a write
  ending in a `select` of several models, optional values and optional
  model columns in reads, IID lookups (`query_plan_invalid_iid` for text
  that is not an IID), and a thing as a schema function's argument. A
  step read hydrates each model column by IID. `execute(context, ..)` runs a program in a
  `TransactionContext` its caller owns, such as a migration callback's,
  and `ExecutionProgramExplanation::text()` gives the explanation as
  text; the native layers return the same text. In a raw plan, a
  deletion snapshot may be followed by `sort`, `offset` and `limit`:
  the window shapes the snapshots returned and the delete still removes
  every match (an unsorted truncation is
  `query_plan_unordered_truncation`).
- Plan builders accept read stages (`select`, `require`, `distinct`,
  `sort`, `offset`, `limit`) before a write, with the
  `query.pipeline.write-projection` capability, and `count()` on a write
  plan, which answers the rows it wrote.
- `bindings.c.prefix` in the workspace config overrides the generated C
  package prefix. It must be a valid C symbol prefix of at most 63 bytes,
  and the bundle check honours it.
- The proxy serves its schema authority on demand: `GET /v3/authority`
  returns the canonical authority bytes and `GET /v3/authority/fingerprint`
  returns `{"fingerprint": "<hex>"}`. Python `proxy.schema_authority()` /
  `authority_fingerprint()`, TypeScript `schemaAuthority()` /
  `authorityFingerprint()`, Rust `schema_authority()` /
  `authority_fingerprint()` and C `type_bridge_proxy_connection_*` fetch
  them; `PlanAuthority.from_schema_authority(bytes, fingerprint)`
  (`fromSchemaAuthority`, Rust `SchemaAuthority::from_bytes`, C
  `type_bridge_schema_authority_open`) builds a verified plan authority
  without a generated package. No query path calls them.
  `[staged].publish_authority = false` withholds the authority.

- C held typed selections expose their exact executable plan through
  `type_bridge_plan_builder_selection_plan` for canonical bytes and explain.
- Typed pending plans expose `documents()` in Python, TypeScript, and Rust
  to inspect the raw documents of the same committed execution without
  another query or model hydration.
- Generated C projected batches execute insert, put, update, and delete
  through proxy connections with the same nominal results as direct writes.
- Generated C entity and relation managers expose single and many returning
  deletes with nominal snapshot results and typed IID inputs.
- C managers expose typed-IID `delete_returning` and `delete_many_returning`
  on database, write transaction, and proxy targets. Results retain deleted
  snapshots, omit missing IIDs, and perform no provider I/O for an empty list.
- Generated C managers expose canonical `insert`, `put`, filtered `update`,
  and filtered `delete` methods for database, write transaction, and proxy
  targets, preserving complete write results and exact-model validation.
- Generated C managers expose typed `filter_iid` and `filter_iids` builders.
  IID lists retain empty-list matches-none behavior and fence both the pointer
  array and each IID owner before initializing outputs.
- C manager filters expose exact-model validation against a manager root and
  generated token, rejecting foreign package brands before dispatch.
- C proxy connections execute projected batches and returning delete batches
  through the shared staged path, preserving remote commit diagnostics.
- C canonical manager `insert` and `put` terminals accept database, borrowed
  write, and proxy targets and return complete write results through the
  shared single-write executor.
- C canonical filter `update` and `delete` terminals support database, borrowed
  write, and proxy targets. Updates return every root through the common write
  result; direct result mapping finishes before commit. Empty IID filters
  perform no provider requests.
- C canonical manager `all`, `first`, `count`, and `exists` terminals accept
  database, borrowed read/write, and proxy connection targets. Owned read
  results expose nominal `count`/`at`/`close`; empty IID filters skip provider
  requests, and borrowed provider panics poison the transaction.
- C immutable manager filters expose `type_bridge_manager_filter_open`,
  `_iid`, `_iids`, `_compare`, and `_close`. Predicates use validated IID
  owners and nominal field/value tokens; an empty IID list matches none.
- C `type_bridge_database_projected_batch_delete_returning` and
  `type_bridge_write_transaction_projected_batch_delete_returning` return
  complete deleted roots from entity or relation delete batches, omitting
  missing IIDs. The common result accessors retain the deleted objects.
- C projected write results expose `type_bridge_projected_batch_result_item`
  and generated `*_batch_result_item` accessors: an independently owned item
  for exactly one root, otherwise a successful null result.
- C `type_bridge_iid_open`, `type_bridge_iid_text`, and `type_bridge_iid_close`
  own validated TypeDB identities and preserve their original spelling.
- C unchecked TypeQL supports database/proxy `execute_query` and owned raw
  transactions for read, write, and schema work. Results retain exact provider
  JSON bytes; diagnostics retain provider details and commit certainty. Direct
  transactions support multiple queries, while proxy contexts accept one.
- C execution policies accept signed millisecond timeouts: nonpositive values
  disable the deadline, and omitted policies now default to 60 seconds. Proxy
  admission windows are independent; query and staged policies can collect
  execution timelines exposed through read-only diagnostic accessors.
- Node `executeQuery(text, kind)` and `rawTransaction(kind)` expose unchecked
  TypeQL on direct and proxy connections. Provider answers preserve unsafe
  integer tokens as `bigint`, with safe integers and doubles as `number`.
  `RawQueryError` retains provider details and commit certainty. Direct raw
  contexts support atomic multi-query work; proxy contexts accept one query.
- Python `raw_transaction(kind)` and `RawTransaction.execute_query` share the
  unchecked core with database-level `execute_query`, including proxy contexts
  and `RawQueryError` provider details/commit certainty. Python integers retain
  full provider precision; context-manager exit supports explicit rollback.
- Rust SDK unchecked TypeQL pair: `Database::execute_query` and
  `RawTransaction::execute_query`, also on proxy/configured connections.
  Direct raw contexts retain atomic multi-query transactions; proxy contexts
  allow one query, refuse a second with `raw_transaction_single_query`, and
  refuse rollback after a write with `raw_transaction_already_committed`.
  `RawQueryError` preserves provider details and uncertain commit outcomes.

- Node canonical and explicit keyword filters expose `update(replacement)` for
  every match, returning one `WriteResult`. IID `update(iid, replacement)`
  permanently redirects to `filter({ iid }).update(replacement)`. Hydration
  remains inside the mutation lease; unfiltered one-argument updates refuse.

- Node canonical filters and explicit keyword filters expose `delete()` for all
  matches. IID `delete(iid)` permanently redirects to `filter({ iid }).delete()`;
  existing keyword predicates are retained. Unfiltered zero-argument manager
  deletion is refused; use an explicit `filter({})` or `where()` to select all.

- Python canonical manager filters expose `delete()` and `update(replacement)`
  for all matches through the shared native mutation path. These terminals run
  no instance CRUD hooks;
  use an explicit read followed by instance operations when hooks are needed.

- The staged contract carries typed IID result references. Singleton
  answers broadcast; one fixed template row inherits every row from its single
  IID source. Other larger answers zip only with equal template row counts.
  Forward, scalar, incompatible-type and cross-source references are refused.
  Rust, Python and Node builders author invocation templates and queue them
  with `stage_stack` / `stageStack`; future IID cells remain absent until execution.

- Direct manager connections accept independently configured `QueryLimits`;
  borrowed transactions and projected single/batch writes inherit them.
  Raising every needed dimension keeps wide rows in one statement; an
  unchanged dimension retains bounded pieces in the same transaction.
  Python and Node connection options and generated direct policies expose
  the same full policy. Proxy ceilings intersect the staged advertisement.
  C adds direct/proxy open functions taking named query-limit overrides;
  existing configuration layouts retain their meanings.

- Python, Node, and Rust expose a nominal `Iid` value validated by the shared
  engine. Construction rejects malformed provider identifiers before I/O and
  preserves the exact accepted hexadecimal spelling. Rust entity and relation
  filters expose `delete()` and `update(replacement)` terminals and accept
  `iid(&Iid)` and `iids(&[Iid])` predicates; an empty IID set matches nothing
  without a provider request. Rust subtype managers expose the same read filter
  terminals and retain their concrete leaf or family result types.
- Python `filter(iid=...)` and `filter(iid__in=...)` retain their selection
  through `.where()` and expose canonical `delete()` and `update(replacement)`
  terminals directly. Empty IID lists
  match nothing without provider work; list iterators are consumed once.

- `DocumentScalar` fetch fields accept bound entities and relations and
  return their canonical IID. Optional thing bindings omit the field when
  absent, preserving source identity evidence across key-changing writes.

- Opt-in server `/v3/raw`, enabled by `[staged].raw_enabled` (false by
  default), with `query.remote.raw` discovery, finite nonce admission,
  host `on_raw` authorization and raw-text auditing. Shared runtime
  `execute_raw` / `query_raw` return TypeDB HTTP query-answer JSON for
  unchecked TypeQL without generated-model admission or hydration. Raw
  write/schema requests use staged write vouching; every refusal is audited.
  `execute_raw_with_options` accepts host deadline and answer-byte bounds;
  remote raw answers fit the remote-envelope ceiling without truncation.
  `RawQueryError::commit_outcome` preserves uncertain commit durability.

- Generated plan idioms in Python, TypeScript, Rust, and C bind caller values
  as typed given inputs and retain the shared builder's canonical bytes.
  Model and mixed model/scalar selections publish only after the full Core
  fetch proof succeeds, before commit; SDKs share its row and model ordinals.
  A bound value may compare with a class field token on the right, as in
  `item.price.le(Account.balance)` (TypeScript) or
  `item.price <= Account.balance` (Python); the handle receiving `where()`
  resolves the token, and a token of another model is refused.
- C ABI 3.0 includes typed scalar carriers, held model/scalar/tuple selections,
  frozen recording caches, and borrowed model views checked against generated
  layout digests. Result owners may outlive recordings and transactions.
  Regenerate old packages and rebuild consumers for the ABI 3.0 target.

- Generated C authoring handles stay 16 bytes regardless of model width and reuse
  per-recording model metadata. Boolean unset selections and nominal unordered
  role edits treat zeroed structs as no change; role arrays are borrowed only
  during the call.
- Explicit `fetch` terminals in the Python, TypeScript, Rust and C plan
  builders; plain writes keep their matched-count default.
- C ABI 3.0 includes borrowed row and document cursors with typed scalar
  getters, attribute-kind queries and optional role-player access.
- Fetch documents on direct and staged query-plan execution, with schema-derived
  validation, bounded answers, and Python, TypeScript and Rust answer variants.
- The staged endpoint advertises `query.fetch.thing` and `query.write.attach`.
- Opt-in deletion snapshots: a fetch immediately before a terminal delete
  captures documents in the same transaction and requires
  `query.write.delete-snapshot`. Plain deletion keeps its existing behavior.
- `delete_returning` and `delete_many_returning` in Rust and Python, and
  `deleteReturning` / `deleteManyReturning` in generated TypeScript managers.
  Snapshots retain stored fields and relation players; deleted roots refuse
  further mutation with `thing_deleted`.

- Registry-backed Rust dynamic and handwritten managers execute native plans,
  retaining descriptor and registry authority without per-call descriptor copies.
- Add capability-fenced nested IID operands, subtype-inclusive Put, optional
  attach items, key attachments, typed fetch scalar fields, collected unordered
  role documents, and Select/Distinct between write stages. Existing constructor
  defaults and canonical plan bytes remain unchanged.

- `migration abandon-plan --environment ENV` clears an open apply or
  rollback plan when the observed schema equals the last completed manifest
  and no commit or data evidence is uncertain. It keeps the applied ledger
  and refuses anything else with the reason. `migration verify` reports an
  open plan.

- `migration regenerate-previews [--check]` rewrites the derived `.typeql`
  review files from the verified manifests in one atomic batch. Manifests and
  plan bytes never change; `--check` lists the previews that differ without
  writing.

- Migrations can add and remove functions, ordered by their validated
  dependencies, and can add role specialization to a relation with no
  instances.

- Typed queries, grouped queries, managers and filters have an `explain`
  view whose methods mirror their terminals: same names, same arguments,
  same refusals. A view method returns the ordered program that terminal
  would send (`ExecutionProgramExplanation`,
  `typebridge.execution-program-explanation/v1`) and does no provider
  I/O; it runs no lifecycle hook and never stages. Python and TypeScript
  spell it `query.explain.rows(...)` and `people.explain.insert(ada)`;
  Rust spells it `query.explain().rows(100)?`. The explanation equals the
  `type_bridge.plan.program` TRACE event of the executed call, and the
  four SDKs return the same bytes for the same call.
- `Plan.explain_program()` (`explainProgram()` in TypeScript,
  `Plan::explain_program` in Rust, `type_bridge_plan_explain_program` in
  C) explains every plan, including the split bulks and model-row plans
  that `Plan.explain()` refuses with `plan_batch_split`.
- C: each execute call has an explain twin with the same arguments that
  writes the canonical JSON explanation into
  `type_bridge_canonical_bytes_t`: `type_bridge_{scope}_query_explain`,
  `type_bridge_{scope}_manager_explain_{op}`,
  `type_bridge_{scope}_projected_batch_explain_v1` and
  `..._projected_batch_explain_delete_returning`, the proxy pairs, and in
  generated packages `{prefix}_{scope}_query_explain_{kind}` and
  `{manager}_{scope}_explain_{op}`. The 44 exports are part of ABI 3.0.
  The new generated names are reserved, so a schema
  whose names collide with them is refused at generation.

- `type_bridge.debug.flush()` (Python) and `await debug.flush()`
  (TypeScript) wait until every debug record emitted before the call has
  reached `logging` or the Node listener, in emission order. Python blocks
  with the GIL released, so the same call works in coroutines, and Ctrl-C
  interrupts it; a forked child gets its own delivery thread. The Node
  promise keeps the process alive until it settles and settles even when
  the listener's worker has exited. Both return at once with nothing
  queued. Rust and C deliver records synchronously and need no flush. See
  [Debugging plans](docs/guide/debugging.md#wait-for-queued-records).

- `type-bridge migration merge --name <name>` joins two divergent history
  heads. It writes one arm per head, an ordinary migration that replays the
  other branch (schema steps, backfills and query-plan programs re-bound;
  TypeQL and user programs copied and listed), and a step-free join in the
  new manifest format `typebridge.migration/v2`. A database at either head
  applies its own arm and then the join; rollback returns it to its head.
  The merged Split-YAML is the resolution: the merge refuses while it would
  lose a change the workspace did not keep (`dropped`), cannot decide
  (`undecided`) or left at the base value of a conflict (`unresolved`);
  only a change proven impossible is reported without blocking
  (`structural`). Give a change up on purpose with `--accept-drop <key>`,
  spelled as the report prints it (for example `value name`). Reports are
  text or JSON (`typebridge.migration-merge-report/v1`).
- `migration merge` also joins two heads that are each a merge of the
  same branches, as when staging and prod merged on their own. Each side
  receives only the data steps and backfills it has not run, and every
  copied step is checked against the migration it came from. The merge
  refuses when it cannot prove that
  (`migration_merge_join_provenance_unverified`,
  `migration_merge_common_cut_unproven`) or when a copied step's ID would
  pass 255 bytes (`migration_merge_step_id_too_long`). See [Merge staging
  and prod after independent
  merges](docs/guide/migrations.md#merge-staging-and-prod-after-independent-merges).
- Applying migrations refuses a plan that would run one data step or
  backfill twice (`migration_apply_duplicate_effect`). The error names the
  step and the two migrations that supply it. The check covers the CLI,
  the runner and the SDK apply previews, including explicit targets.
- `type-bridge migration rebase --onto <head> --environment <env>...` moves
  an unpublished branch onto another head with new identities, after
  reading each named environment's ledger and refusing if the branch is
  applied or held by an open plan there. A journal that recorded and then
  rolled back the rebased-away migrations stays readable; `migration
  verify` lists those records as retired.
- `type-bridge migration unbundle --bundle <file>` recovers a migration
  history from a generated package's history bundle.
- `docs/reference/migrations.md` specifies the migration history format,
  the history and merge rules, rebase and the journal, so another
  implementation can read and write compatible histories.

- The Rust `PlanBuilder` (`type-bridge-contract`) builds read plans with
  read stages (`select`, `require`, `distinct`, `reduce`, `sort`, `offset`,
  `limit`) and nested patterns (`not`, `optional` for TypeQL `try`,
  `or`/`or_branch`, closed by `end`), plus `isa` on a binding, `links_as`,
  `reachable` and `function_call`. `cross(a, b)` declares an intended cross
  join. Typed reads are built by the same builder, so a typed read and a
  recorded read of the same query produce identical plans.

### Changed

- A stable release may pin the TypeDB 3.16 release-candidate driver;
  the release validators name the 3.16 series.
- Tests: Node's and Rust's cross-SDK queries journeys, serialization
  evidence and models single-row lanes run on step statements, directly
  and through the staged proxy; Python, Node and Rust record the same
  measured gaps and share the plan twins of the calls they moved.
- Perf: the released-version comparison is skipped until the final
  performance pass (released 2.3.x cannot reach TypeDB 3.16), and the
  history `store` job no longer depends on it.
- Tests: the cross-SDK queries journey keeps only what TypeDB answers
  (query-handle lifecycle, explanation pins, page totals, named rows
  and collection order go); a remote cancellation and replay are
  `after_reply` and `replayed_reply_refused`, measured by every SDK;
  the cardinality diagnostic is a step `one()` over two rows, its plan
  twin captured from the conformance build on the direct route too.
  The queries and models journeys record a binding's measured gaps
  (`binding_gaps`). Python's queries journey, serialization evidence
  and models single-row lanes run on step statements; Node's codec
  corpus, projected parity and projected live journey run on the
  package root. The serialization evidence no longer asks for the
  legacy detached-snapshot refusal, and the queries oracle names the
  TypeDB and commit it was recorded from.
- Strings are ordered in every SDK, as TypeDB orders them: Python's
  `String` and `Many[String]` take `<`, `<=`, `>` and `>=`, Rust's
  string fields are `OrderedValued`, and TypeScript accepts the same.
- TypeScript step typing: arithmetic is numeric only, as TypeDB
  refuses it otherwise; an Integer and a Double field mix in arithmetic
  and comparison and answer a Double; a Decimal or Duration field has
  no text predicates, as in Python and Rust.
- Tests: the Node unit, typing, runtime, deadline, proxy and live
  tests run on the package root and step statements; the tests of the
  legacy managers, query session, plan builder and eager transactions
  are removed. `./test.sh` runs the live C step consumers on the
  library as shipped.

- C: the queries conformance proof measures step reads: cancellation
  through `type_bridge_database_with_cancellation` and
  `type_bridge_proxy_connection_with_cancellation`, and a signed remote
  failure on a proxy read. The generated-package tests compile against
  `models.h` alone; the tests of the legacy CRUD, batch, query-facade,
  explain and recovery wrappers are removed. CI and `scripts/check.sh`
  build and test the C runtime as shipped (`--no-default-features`),
  including the projected parity producer and the live lifecycle and
  purchase-race programs.
- C: a step reduce that sums, or groups by, a field the reduced thing
  does not own is refused with `query_plan_undeclared_owns` when the
  statement is built, as TypeDB refuses the query.

- Rust's compile probes, projected parity, projected live and
  serialization producers, and the live consumer's own stories run on
  the public generated crate and step statements; the probes and
  stories of the removed manager, query-session, hook and
  eager-transaction surfaces are removed. A model's construction names
  a non-finite double by its declaring owner and field, as a step
  write does.
- Rust's remote proofs, transport tests and deadline consumer, and
  C's ABI probes, step tests, typed-query corpus, deadline consumer,
  transaction lifecycle and purchase race run on step statements and
  the shipped library; C's legacy query-session, plan-answer and
  plan-fixture tests are removed. A direct connection's no-deadline
  policy is set with the connection policy's answer limits:
  `with_limits` only tightens the connection's ceiling.
- The generated-live `manager` and `manager-tls` parity modes, their
  comparator and recorded manager filter explanations are gone with the
  legacy managers they compared; the TLS lane and the release artifact
  journey run the step delete story.
- The writes suite's shop checkout runs on step statements in Python,
  TypeScript, Rust and C: a cart is one
  `plan(buyer, stocks, balance, order lines).count()`, and every
  program reports its plans through the SDK's plan bytes accessor. The
  shop recording moved once (steps match subtypes, each step reads its
  values where it runs, write answers are counts); every answer value,
  the stored state and the proxy commit log are unchanged.
- Python's conformance producers and acceptance checks (the typed-query
  examples, the projected live journey and parity report, the codec
  corpus, the generated live stories, the runtime and typing checks)
  run on the public generated package and step statements. The models
  journey observes a foreign package's record refused by every SDK's
  public decode (`projected_record_schema_mismatch`).
- A write of an optional column's thing follows one rule however it
  is spelled: on the rows (`rows.set(&item, ..)`) or as a later step
  that names it (`plan(&[rows, item.set(..)])`, and the same for
  unset, delete, link, unlink and an insert taking it as a player).
  Plain, it is refused with `query_plan_write_unbound_target`, as
  TypeDB refuses it (`REP252`, also after a later match); under
  `optional(..)` it runs where the thing is present and keeps every
  row. Before, the later step matched the thing again and dropped the
  rows without it.
- A relation model with no player, where every role admits none, is
  a value: TypeDB runs `insert $b isa basket;`, answers the row, and
  drops the relation at commit. `relation_requires_player` is removed.
- Statements TypeDB runs are no longer refused: a lookup by a field
  that is no key (`get` and its SDK bindings) answers every thing it
  matches, as TypeQL's `has` does (`query_plan_step_get_non_key` is
  removed); a handle reads a field any type it can be owns, so a
  parent reads its subtypes' fields with or without `is(..)` (a field
  no such type owns is still `query_plan_undeclared_owns`, as TypeDB
  refuses it, `INF11`); a relation may be inserted or put with no
  player, or with only a player that may be absent under
  `optional(..)`, in a step and in a bulk write row, and TypeDB drops
  a relation left without players at commit
  (`query_plan_insert_relation_players` is removed).
- A statement that answers models no longer merges equal rows: the
  model's type label, and the IID of an optional thing's document
  scalar from TypeDB 3.15, are read inside the fetch rather than in a
  match before it. After a `select` without `distinct`, a write
  answers one model per row as TypeDB answers the statement (for
  example 4 rather than 2), and `put_many` over equal given rows
  answers one model per row. A relation model's listed role players
  are still read in a match before the fetch. The worked examples
  show the in-fetch `_type` entry.
- The step differential's oracle follows TypeDB: a put matches every
  thing with its type, values and players whatever else it has and
  binds each; a set over rows in no fixed order accepts any final
  state, and the library must report `lint_set_values`; each refusal
  is labelled with TypeDB's reason; the case space covers `select` and
  `distinct`, a match after a window, write or reduce, a reduce grouped
  by a thing, reads after a write, puts after any write and writes
  after a clear. The write table checks TypeDB's own answer beside
  each shape the library refuses.
- The perf drivers run only step statements: `staged_mixed` stages
  the purchase, a touch of every doctor and 50 orders (one
  `insert_many` of relation rows with their players) on one write
  transaction, each counted, with the same plan bytes in Rust, Python,
  TypeScript and C; `batch_given_rows_1k` counts its 1000 rows with
  `count()` instead of fetching them. Both series break here.
- The worked examples run on step statements in Python, TypeScript,
  Rust and C: each case shows its statement's canonical plans,
  `explain()` text and typed models, checked byte for byte across the
  four SDKs. The page no longer shows raw answer documents, except for
  the unchecked raw query, because step results do not keep them.
- A set of one IID is that IID's lookup: it is sent as `$x iid A;` in
  every SDK (C `type_bridge_plan_step_iid_in(.., &iid, 1)`, Rust
  `where_iids`, Python `iid.in_`, TypeScript `iid.in`), and a delete
  through it keeps its IID snapshot.
- `put_many` sends every row as TypeDB runs it: equal rows of a new
  key fail with `CNT9`, and the models are what TypeDB's match after
  the put answers. `insert_many` and `put_many` run their rows in the
  caller's order: consecutive rows that differ only in their literals
  share a statement and any other row starts one, so each row sees
  what the rows before it wrote. What TypeDB does with equal given
  rows is TypeDB's (see the query-plan reference).
- A role player of an abstract type follows TypeDB in every SDK and
  the core. A condition admits any abstract ancestor of a player, as
  TypeDB narrows it to the concrete subtypes that play the role. A
  write admits an abstract player when every concrete subtype under
  it plays the role, even where the abstract type does not declare it;
  otherwise TypeDB refuses it (`INF4`), and so do the generated types.
- The complex-query live programs of the four SDKs read their answers
  through step statements; the reads with no step spelling yet stay on
  the legacy session.
- A live writes conformance run checks each scenario's answers and
  stored state; the plan bytes are checked by the offline run alone.

- An answer column bound by a schema function call is optional, as
  TypeDB answers it: a `max`-style function that finds nothing gives
  an absent cell, and a `first`-style one gives no row (count 0, exists
  false). A select of only a function's value binds it with a
  top-level `let`.
- The plan core and the Python step runtime build a step `set` of a
  key, as TypeDB writes it; TypeDB refuses a key two things share
  (`CNT9`). The typed key setters in each SDK come with that SDK's step
  surface. `query_plan_key_update` is raised only by the managers.
- The library adds its IID order only to the first window after a
  reduce, and only when the statement has no window before the reduce;
  every other window keeps TypeDB's order. The query-plan reference
  says which.

- The perf drivers (Python, Rust, C, Node) and the races test fire
  step statements of their generated packages; `staged_mixed` still
  sends legacy plans. `batch_given_rows_1k`
  now answers the inserted items, and `fetch_by_key` and
  `fetch_filtered` read optional fields in `try` blocks with an IID
  order, so their times are not comparable with earlier runs. The
  binding ops (`build_purchase`, `build_rows_1k`, `encode_rows_1k`)
  time step statements' plan bytes in all four SDKs; a TypeScript
  statement keeps its built program, so its `encode_rows_1k` only
  encodes.
- The offline writes conformance run checks every shop scenario's
  plan bytes in all four SDKs against the core's recordings.

- Rust `SchemaManager::introspect` reads the schema only from TypeDB's
  schema export and returns the export's error. The fallback that scanned
  type queries is removed: it failed on TypeDB 3.14 and newer and could
  only turn a failed export into a partial schema.
- CI and the local test harness run on one TypeDB server, 3.16
  (`typedb/typedb:3.16.0-rc0` until TypeDB releases 3.16.0); `test.sh
  --typedb all` is removed. The performance comparison against released
  2.3.x versions runs on 3.14.0 until then, because 2.3.x cannot parse a
  pre-release version.
- Optional writes are spelled for the connected server: TypeDB 3.15
  and newer get `if { isset $a; ... } then { ... }` over the optional
  bindings the item reads, and TypeDB 3.14 keeps `try { ... }`, which
  3.16 warns it will stop accepting. Without a known server version
  the library writes `if`. An item that reads no optional binding is
  the plain statement. This covers optional plan items, optional
  input columns, clears and player deletions. `typeql` is pinned to
  `=3.15.0`, the first line that parses `if`; the driver stays on
  3.14.0.
- Reads of a variable that may be absent are spelled for the
  connected server by the same switch. On TypeDB 3.15 and newer each
  match block that reads one starts with `isset`, a presence check on
  an optional input column is `isset`, and a fetch reads it as `$v?`,
  with the `iid` and `label` of an optional role player computed in
  the `try` that binds it. TypeDB 3.14 parses neither form and gets
  the earlier text. Rows and documents are the same in both, and
  TypeDB 3.16 no longer logs "Deprecated usage of optional variable
  or try blocks" for a statement the library generates.
- Migration schema probes read type labels from rows. TypeDB 3.16
  refuses the earlier fetch form on a database with no type of the probed
  kind (`INF6`).
- Migration names ending in `-arm-` and digits are reserved for the arms
  `migration merge` generates; generating a migration with such a name is
  refused (`migration_generation_reserved_name`). An existing migration
  with such a name stays an ordinary migration.
- TypeScript generated packages no longer pass a model-token list to the
  runtime install; models register themselves when `models.js` loads.
  `tsc --strict` on a package of 50 ten-field models drops from 43 s to
  7 s.
- Write plans take the canonical form reads take: their leading match is
  sorted and renamed from labels, every literal becomes a parameter
  named after the attribute it compares or writes, a window gets the IID
  tie-break, and things the match does not connect are refused unless a
  cross join or a key lookup allows them (a write's players and link
  endpoints connect what they join). Write plan bytes and fingerprints
  change once; answers do not. Implicit values and explicit input
  columns are separate forms and no longer give the same bytes.
- A matched write counts its rows on the server
  (`reduce $PlanCount = count;`) instead of streaming them back.
- Typed reads over 100k rows run faster than 2.3.3 at every join width on
  TypeDB 3.14.0: 0.78x to 0.94x in Python and Node (width 10: 2.2 s vs
  2.9 s, was 5.9 s). Small-data typed reads are within 0.76x to 1.12x of
  2.3.3.
- The proxy no longer exports and re-verifies the live TypeDB schema per
  request; it checks the profile and validates each plan against its
  loaded schema in memory. Restart the proxy after a migration. Staged
  execute p50 on a 2,000-fact schema drops from 339 ms to 2.1 ms. Rust
  verifies each package's projection once (277 ms per codec call before)
  and C builds each package's remote authority once (about 210 ms per open
  before). Callers catch failures instead of pre-checking; see the
  fail-then-catch section of the typed-query guide.
- C typed-IID update/delete exports now redirect to canonical filter terminals.
  Insert/put exports also use the shared controlled single-write path.
- C entity/relation get-by-IID exports now redirect to an IID filter and the
  canonical `first` terminal, retaining the existing typed-IID signatures.

- C `type_bridge_projected_batch_builder_add_v1` and generated update/delete
  batch builders take validated IID owners. Insert/put pass a null IID; each
  added update/delete row copies its identity before the owner can close.

- C batch insert/put/update results count and retain every returned root,
  including missing inputs and several roots from one input. Additional
  result storage is reserved before commit.

- C database and write-transaction entity/relation `insert`, `put`, and
  `update` functions return an owned projected result
  instead of one thing. Use `count`, `thing_at`, and optional `item`, then
  close the result. Generated wrappers expose operation-specific result types.
  Zero or multiple roots no longer cause a binding cardinality refusal;
  complete result storage is prepared before commit.

- Canonical manager filter reads accept borrowed read or write transactions
  across SDKs, preserving read-after-write; borrowed schema targets remain
  refused and transaction ownership is unchanged.

- Python projected single writes hydrate and stage facade publication under
  Core's controlled write mapper. A failed write restores the input facade;
  zero or multiple roots leave it unchanged.

- Rust single writes retain the mutation lease through generated model
  materialization. A failed materializer makes a borrowed transaction
  rollback-only and preserves the original binding error.

- Node projected single-write envelopes materialize inside Core's controlled
  write mapper and use the connection-selected direct or proxy target.

- Proxy staged commit failures retain a caller-owned transport error as
  their source while keeping `commit_outcome_unknown` as the outcome.
  Rust SDK conversion preserves that cause and the typed commit failure.
  Application error text remains absent from public diagnostics and rendering.
  Proxy stack materialization failures and post-mapping cancellation retain
  an indeterminate outcome after remote commit, with the typed cause available.

- Single writes that match nothing now return `count: 0`, empty `items`, and
  absent `item`, including missing-player inserts and absent-root updates.
  The zero-answer `provider_identity_cardinality_invalid`,
  `mutation_rehydration_missing`, `provider_hydration_failed`,
  `projected_batch_mutation_result_missing`, and
  `projected_batch_reference_missing` refusals and their diagnostic lookup
  are removed from single writes. Input validation and the rare split-wide
  existence guard remain.

- Manager `all()` keeps the caller's authored window across direct and proxy
  targets. Proxy execution ceilings stay outside plan bytes and refuse an
  oversized answer without silently truncating it.

- `TransactionContext::execute_plans`, `OwnedTransaction::execute_plans`,
  and `EagerTransaction::execute_plans` now accept write plans in caller-owned
  Write and Schema transactions, sharing answer budgets and rollback-only
  latches. A write plan on a Read context fails with
  `query_plan_read_only`; the old `borrowed_target_not_read_only` refusal is
  removed.
- Typed Long SUM/MEAN share exact high/low partial aggregates, preventing
  native integer wrap without an extra query. SUM checks the final `i64`
  domain (`reduction_overflow`); MEAN divides the exact total by the count in
  binary64. More than 2^31 inputs per group fails as `reduction_input_bound`.
  Long MEDIAN/STD share a binary64 input projection, matching the 2.x numeric
  domain; MIN/MAX retain exact Long values.
- Native floating aggregates can differ from 2.x in the last bit.
  Witness-dependent reductions keep the bounded client reducer and choose
  the minimum witness IID per root/group.
- Native output columns now default to the binding ceiling (256), allowing
  complete hidden-witness identity evidence. The configured column ceiling
  cannot exceed the binding ceiling. Lower advertised plan caps remain binding.
- Explicit staged byte/item budgets can rise to the shared answer-policy
  maxima, while defaults and independent codec/envelope hard caps stay fixed.
- Typed reads execute native plan stacks directly and through `/v3/staged`.
  Proxy `stage_match` shares the tightest program, connection and transaction
  budget across the complete commit and reports which bound constrained it;
  projection failures after commit publish no partial results.
- Explicitly raised string limits now survive final model projection and size
  measurement, including nested role-player keys and scalar group values.
- Unset typed-read statement limits now cover the complete static adapter
  stack, with a minimum of three. Explicit limits remain strict; Rust stores
  `statements: Option<u32>` and Python/Node preserve an omitted value.
  The supported explicit maximum is 4,096. An explicitly advertised
  `statements: 3` remains distinct from an unset ceiling; a 2.x receiver
  refuses that explicit advertisement as noncanonical.
- Typed string values default to a 1 MiB ceiling in 3.0. The existing
  `canonical_string_bytes` query-limit option can raise it up to the complete
  artifact budget (16 MiB by default); servers retain their own configured
  maximum and refusals name the limit. In 2.x, typed predicate strings could
  reach the caller's artifact ceiling. Plan requests carrying strings above
  1 MiB require `query.input.wide-strings`.

- Typed-plan execution timeouts now default to 60,000 ms on direct and proxy
  connections, with no 24-hour maximum. Signed timeout inputs of zero or
  less mean no deadline; Rust uses `QueryTimeout`. Server ceilings remain
  tighten-only, and a dispatched commit runs to its actual outcome. Raw and
  schema calls retain their previous defaults. C ABI 3.0 uses the same
  60,000 ms default and signed timeout semantics. Frozen parity tests pass
  their historical policy values explicitly.
- Proxy request freshness is independent of execution duration. Configure
  `admission_window_milliseconds` on the client and server (default 60,000 ms);
  the server ceiling wins and even unbounded calls retain finite replay expiry.

- Plan calls report the failing execution phase and total elapsed time on
  deadline and cancellation diagnostics. Enable `collect_phase_timestamps`
  (Node: `collectPhaseTimestamps`) or a plan tracing subscriber for full
  UTC-anchored monotonic timelines, including each dispatched statement.
  Default execution retains scalar phase state without per-phase clock reads.

- Manager writes preserve TypeQL fan-out and repeated-player behavior.
  Multiple answered roots no longer cause `provider_identity_cardinality_invalid`,
  and repeated resolved role-player references no longer cause
  `duplicate_resolved_role_player`. All roots appear in the write result;
  a missing reference matches nothing and returns `count == 0`, and
  split-wide existence guards remain. No strict option or extra pre-flight
  query is introduced.

- Policy-controlled single entity and relation inserts use the same single
  native plan as ordinary inserts, retaining cancellation, resource limits,
  precommit hydration and transaction failure handling.
- Policy-controlled exact entity and relation reads use the same native
  manager plans as ordinary reads, retaining bounded streaming, cancellation,
  deadlines, cumulative resource limits and caller-owned transaction reuse.
- Empty ordered ownerships and roles now use native query plans. Nonempty
  ordered writes fail before provider IO with
  `query_plan_ordered_collection_unsupported`; TypeDB 3.12.3, 3.13.6 and
  3.14.0 do not implement list DML. Complete authored write/fetch model
  projections accept empty ordered roles and refuse populated ordered roles
  during hydration before commit.

- Generated C borrowed result views use `<model>_plan_view_t`, and nested
  player views use
  `<model>_plan_player_view_t`. Existing owned `<model>_t` types and hydrated
  getters retain their names. A held set is spelled `<model>_set` followed
  by the explicit `<model>_row` projection.
- Generated TypeScript model members reserve plan-authoring names and append
  `_` to their projected spelling: `byIid`, `definition`, `delete`,
  `deleteReturning`, `deleted`, `field`, `insert`, `insertMany`, `link`,
  `linkPlayers`, `match`, `modelType`, `models`, `open`, `put`, `putMany`,
  `recording`, `set`, `setFields`, `subtypes`, `thing`, `unlink`, `unset`,
  and `where`. For example, physical `by-iid` becomes `byIid_`, `set` becomes
  `set_`, and `model-type` becomes `modelType_`. Physical schema labels and
  query values keep their spelling.
- Generated Python model members additionally refuse `match`, `subtypes`,
  `by_iid`, `insert`, `put`, `insert_many`, `put_many`, `Values`, `where`,
  `set`, `unset`, `link`, `unlink`, `delete`, `delete_returning`, and
  `__plan_roles__` with `python_emitter_name_collision`; they receive no alias.
- Generated Rust models reserve `matching`, `matching_by`, `subtypes`,
  `by_iid`, `insert`, `put`, `insert_many`, and `put_many`; generated plan handles reserve `where_`,
  `models`, `delete`, `delete_returning`, `set`, `unset`, `link`, `unlink`,
  `clone`, and `player_reference`. Named-match builders reserve `handle`,
  and setter/role builders reserve `models`. Derived `Handle`, `Match`,
  `Set`, `Link`, `Insert`, and `Values` type names share the existing root namespace.
  Family enums reserve `exact_type`, which returns their physical concrete
  TypeDB label. Collisions refuse with `rust_emitter_name_collision`, without aliasing.
  Raw Rust builder values, expressions, and conditions are now named
  `PlanValue`, `PlanExpr`, and `PlanCondition`; typed authoring uses
  `Value<T>`, `Expr<T>`, and `Condition`.
- Generated C recordings open with `<package>_plan_open(options, out_builder)`
  (`shop_plan_open`), capturing the package and selected query limits once.
  Generated initializers retain their projection-brand check; an unbound raw
  builder reports `plan_context_missing`, with the opener in its typed path.
- Generated C plan-value getters use `<model>_plan_<field>`; for example,
  `shop_item_plan_stock` leaves the existing hydrated `shop_item_stock`
  accessor available. Match, set, and insert helper names retain their model
  prefixes. Real collisions refuse with `c_emitter_generated_symbol_collision`
  through the existing C inventory. Physical `-`, `_`, and `z` retain their
  `zh`, `zu`, and `zz` escapes, so `plan-stock`, `plan_stock`, and `has-stock`
  remain distinct from generated `plan_stock` and `has_stock` helpers.
  New authoring struct members append `zk` for C17/C++17 keywords (`classzk`,
  `intzk`, `operatorzk`); physical `classz` remains the distinct `classzz`.
- Standalone scalar entity insert/put plans correlate fetched rows with their
  canonical inputs before commit. Inconsistent replies roll back direct and
  proxy writes; the same check applies to explicit core-builder plans.

- Node staged-plan rows, fetched documents and `Pending.documents()` return
  every integer as `bigint`, including small and computed integers. Doubles
  stay `number`, `Count` and `Matched` stay `number`, and raw queries keep
  returning `number` for safe integers. `JSON.stringify` of such results
  needs a replacer for `bigint`.

- Node temporal attributes serialize as their canonical text through
  `toJSON()`; `value` is no longer enumerable, so object spread and
  `structuredClone` do not invoke the native conversion, and `value` returns
  a fresh `Date` on each read.

- Each SDK documents its exact scalar ranges; scalar-only results refuse a
  value the native type would truncate instead of rounding it.

- A player repeated in an unordered role counts once in every write and
  cardinality check, including plain inserts. Ordered roles keep positions
  and repetitions, and ordered-distinct roles still reject duplicates.

- An update writes a changed `@key` value as TypeDB does, on manager,
  dynamic, batch and proxy paths; the library's key guards and the proxy's
  diagnostic key read are gone. A key shared by two things is TypeDB's
  refusal, reaching the caller as `provider_operation_failed` (`CNT9`,
  rejection `unique`) with nothing written. A row named by IID writes the
  key it gives, also in a batch that mixes IID and key rows; a Rust dynamic
  replacement that leaves the key out keeps it, at every width and batch
  size. An update whose IID matches nothing answers no thing, directly and
  over a proxy. TypeDB checks `@key` and `@unique` after each write stage,
  so a key or unique-value swap succeeds when both rows share a stage and
  meets `CNT9` across stages; the reference lists where a batch is split.
  The step `set` of a key is still refused (`query_plan_key_update`).

- `migration plan` verifies every committed preview against its canonical
  manifest. A workspace authored before this change that contains a regex or
  a backfill step needs `migration regenerate-previews` once.

- Struct migrations, function body or signature replacement and standalone
  function metadata edits are refused offline with a precise message.

- Code generation refuses ownership of an abstract attribute type in every
  target, and escapes reserved member names per target: a trailing `_` in
  Python and TypeScript, repeated `_` in Rust, and the `zk` marker in C for
  real keyword or helper collisions. Names that were already valid, such as
  prefixed C helpers, keep their spelling. Names that collide after escaping
  are refused at `schema check`.

- A generated connection's `delete_database()` deletes the managed database
  together with its owned journal. A bare `Database` refuses while a journal
  database exists and names the safe path.

- Every Node `timeoutMilliseconds` option accepts `number | bigint`. A number
  must be a non-negative safe integer and a bigint a non-negative `u64`;
  `0` disables the timeout. Returned timeout values remain `bigint`.

- The Python package no longer depends on `isodate`, `jinja2` or `typer`.
  It requires `pydantic>=2.14.4,<3` for the generated models.

- Python binding benchmarks measure the IID and canonical enum operations
  that remain; the metric ids of the removed `ValidationEngine` benchmarks
  are retired.

- Examples forward the credential environment variables unchanged, so a
  half-set environment is refused instead of being completed with a default.

- `retry_safe` is documented as "repeating the transaction cannot duplicate a
  commit". A deterministic validation, inference or constraint rejection is
  retry-safe and fails again unchanged.

- The string-match rules are documented: `contains` ignores case, while
  `starts_with` and `ends_with` do not. Predicates on one multi-valued field
  are independent; requiring one value to satisfy several needs raw TypeQL.

- A label that is a reserved TypeQL keyword is refused at `schema check` with
  a diagnostic naming the keyword. Keyword-like labels that TypeDB accepts,
  such as `label`, `count`, `value` and `type`, work through generation,
  migration, managers and typed queries in every SDK.

- A size-parameterized complex-query fixture relating up to twelve types runs
  in the live SDK tier for all four SDKs, checked against raw TypeQL.

- The Rust core can describe the complete ordered program a model read or
  manager call sends, without opening a transaction: every statement,
  statements that depend on earlier answers, and conditional key checks with
  minimum and maximum statement counts. The description is produced by the
  same preparation code that executes the call and refuses exactly the calls
  execution refuses. Values passed as Given rows are redacted. The
  `type_bridge.plan.program` TRACE event carries the same description once
  per call. The SDK `explain` views (see Added) return it; `Plan.explain()`
  is unchanged.

- CI fails when a new `Any` appears in the public Python surface (library,
  native stub or generated packages) or a new `any` in the TypeScript
  declarations. Existing occurrences are listed in
  `scripts/ci/public_any_allowlist.json`, each with the 3.0 change that
  removes it. `scripts/check.sh` also offers `stable-docs`, `msrv-docs`,
  `rust-tests` and `remaining-source` groups so the full check can run in
  parallel. `scripts/check.sh` and CI also check Rust formatting on
  the pinned toolchain.

- A benchmark harness under `perf/` compares TypeBridge 2.3.3 with 3.0 on
  identical workloads, including a large complex-query sweep and an
  ablation tool for emitted TypeQL. See `perf/README.md`.

- Model reads evaluate the selection once. A typed model read or a split
  manager fetch used to repeat the whole selection (match, joins, filters,
  sort and window) in every fetch statement. It now runs the selection
  once and fetches the documents by the selected IIDs in the same
  transaction, in chunks. On a 100,003-object fixture the provider time of
  joined reads fell by about half at every join width in Python and Node.
  Explain and TRACE show the selection followed by a hydration template
  with a `{hydration_iids}` placeholder and a chunk-count range, and the
  plan fingerprints of split model reads change. Authored non-unique
  `PlanFetchStack` reads keep the previous execution.
- An explicit `statements` ceiling covers all steps in the transaction,
  including plain counts, writes and the fetches needed for each nonempty
  batch of IDs. An empty selection costs one statement. If a later call
  would exceed the budget, the transaction rolls back with
  `statement_count_limit`. Deferred model reads with no explicit limit
  allow up to 4,096 statements within the enclosing limits.
- Proxy: the optional capability `query.stage.hydration-v1` lets a staged
  entry name an earlier selection as its source
  (`hydration {source_plan, source_column, provider_bytes}`). The server
  setting `[staged].provider_bytes` (default 64 MiB) caps the combined
  provider traffic of one hydration source. Peers without the capability
  keep the static fetch stack.

- Writes keyed by IID match their targets with a literal IID membership
  predicate instead of comparing `iid($root)` against each input row,
  which scanned the type. Returning deletion by distinct IIDs uses the
  same predicate for the capture and the mutation; duplicate or
  correlated inputs keep their row semantics. Deleting 1,000 of 10,000
  objects with returned snapshots on TypeDB 3.14.0 now takes a median
  833 ms (2.3.3 receipt delete: 1,005 ms), and a returning update of
  the same size 1,444 ms (2.3.3: 3,166 ms). Membership width, depth and
  node ceilings split work into more statements within the statement
  budget. When a caller sets both a tight physical byte limit and a
  tight statement count, a split that no longer fits is refused with
  `statement_count_limit` or `statement_size_limit`.
- Explain, TRACE and server logs show caller values as named
  placeholders (`{root_iid_0}`, `{root_iids}`, `{player_0_iid_0}`,
  `{value_0}`) instead of the values: IIDs, reference keys, filter
  operands, write values and authored constants. A statement whose value
  origins are unknown or stale is shown as `<redacted statement>`. The
  provider still receives the exact values, and plan fingerprints of
  affected plans change. An upgraded proxy server redacts every bindable
  literal in its own logs, including requests from older clients.
- Provider failures keep their error class and the validated leading
  provider error code, but the message is now fixed text such as
  `Provider query failed`, since provider text can echo caller data.
- Custom `TransactionOps` backends that keep the default methods now
  receive returning-delete capture and mutation without Given rows
  through `query_plan_bounded` (then `query_bounded` and `query`), not
  `query_canonical`. That path must return canonical scalars; override
  it otherwise.

- Python and TypeScript writes accept plain values:
  `Item(sku="M1", stock=5)` and `Item.create({ sku: "M1", stock: 5n })`.
  Each value is wrapped and validated as before, wrappers are still
  accepted, and reads still return wrappers. Python accepts an exactly
  representable `int` for a double field and takes a list or tuple for
  repeated text and temporal fields; a value the type checker cannot
  reject (a `datetime` for a date field, a `bool` for a number) is
  refused at construction with the model, field, received type and
  accepted types. The upgrade guide lists the accepted host type for
  every value type in each SDK. Rust recording accepts the checked
  `type_bridge::value` decimal, duration, date and datetime types.

- While a history has two heads, `migration make`, `plan`, `apply` and
  `verify` refuse with the heads and a hint naming `migration merge` and
  `migration rebase`; `apply` and `verify` refuse before connecting.
  History graphs and bundles require every edge to start at its parent's
  target state.

- Nested test builds follow `CARGO_TARGET_DIR`: tests and scripts that
  compile generated consumers use `ACCEPTANCE_TARGET_DIR`, else a named
  subdirectory of `CARGO_TARGET_DIR`, else their previous location, and
  the Python and TypeScript acceptance stages follow `CARGO_TARGET_DIR`.
  The SDK conformance runners refuse an inherited `ACCEPTANCE_TARGET_DIR`
  and say to set `CARGO_TARGET_DIR` instead.

- The `writes` SDK conformance suite gains shop scenarios: stories
  with a cast, a claim and a way to fail (Alice cannot afford a Coke;
  Danial and Jack buy at the same moment; the last Coke; a checkout
  that fails after paying; Jack cancels his order; packers take the
  open orders; the items nobody stocks). Each story's statements are
  written once per SDK in `examples/shop/scenarios/` and run from
  Python, TypeScript, Rust and C on the direct and the proxy route;
  every actor's plan must equal the plan recorded from the core, and
  after every story the books balance: no lost unit, no lost coin, no
  half purchase, nothing below zero. Races must really overlap and
  contend, and a racer's conflicts must match what the proxy saw. Two
  more stories (B-bay clears its sold-out shelf; what the stores
  sell) and the Rust and C statements of the items story are written
  down and wait for the typed pipeline. The scenarios run live only;
  an offline run compares no scenario plan.

- Read plans have one canonical form: the same query gives the same plan
  bytes whatever order its conditions were added in. Plan variables are
  named from labels (`$item`, `$item_sku`), and comparison and function
  literals become parameters named after what they compare (`$sku`). A
  count lowers to `reduce $PlanCount = count;` over the rows that reach
  it, with no `select` or `distinct` added, and is computed on the
  server. A window without a sort is ordered by the things' IIDs and
  then by ordered root-ownership values. Statement text and plan
  fingerprints of reads change accordingly; answers do not.
- A read whose matched things no condition connects is refused with
  `query_plan_disconnected` unless it declares the cross join
  (`PlanBuilder::cross`, typed `allow_cross_join`). The SDK plan builders
  gain `cross` with the step-values surface later in 3.0.
- Global `max`, `min`, `mean`, `median` and `std` no longer need a group
  and are absent over zero rows; `query_plan_reduce_requires_groups` is
  removed. `optional` bindings are optional columns, `null` when the block
  does not match. A negative count answer is refused with
  `query_plan_answer_shape`.

### Fixed

- A connection's `QueryLimits` bound the step plans it fires, in every
  SDK, directly and through a proxy: `boolean_terms` raised to 1,024
  admits an insert of one relation with 90 players. Before, plans were
  held to the defaults: a raised limit had no effect, and a direct
  connection ignored a lowered one. Without configured limits the same
  plans are refused as before, and a server still enforces its own. In C
  a plan and its connection may each name limits: the stricter value
  holds where both name one, the named value where one does.
- `query_plan_write_term_limit` carries the `limit`, `maximum` and
  `source` details of the other limit refusals; it had none. C passes on
  the details of every plan it refuses; it gave only the code.
- Node refuses `set({ field: null })` on a many-valued field with
  `query_plan_update_cardinality`, as Python does. It removed every
  value of the field.
- Python refuses a date, datetime, datetime-tz or duration text with an
  unpaired surrogate as it refuses such a string, `wrong_scalar_domain`
  naming the field; it raised a bare `UnicodeEncodeError`.

- A database operation TypeDB refuses, such as a delete while another
  connection holds a transaction on the database (`DBD2`), keeps
  TypeDB's code in detail `provider_code`, as raw failures do. A bare
  connection raises `provider_operation_failed`; a generated package's
  managed delete keeps `migration_typedb_provider_error`. Before, the
  code was lost. TypeDB's text is not kept.

- An empty vector, a vector with a non-finite element and a vector
  with an element outside float32 are refused before sending with
  `invalid_canonical_scalar` at the field (at the attribute when built
  alone) in every SDK; the C JSON loader answers `json_value_invalid`.
  A stored vector that fails the same check is reported as a stored
  domain violation with its attribute path. A Python model with a
  vector field loads from JSON; before, a valid JSON vector raised a
  panic. A schema function named `validate_vector_length` gets a
  trailing underscore in generated Rust, as other reserved names do.

- `TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT` (C) leaves the
  statement ceiling unset (`TYPE_BRIDGE_QUERY_STATEMENTS_UNSET`), as
  the other SDKs do; before, it set 3 and a handle built from the
  default refused a read of a relation with its two players.

- A selection's `count()` and `exists()` (TypeScript, and C's count and
  exists step results over a select) count the rows the selection
  returns, also after `limit()`, `offset()` or `sort()`. Before, a
  multi-valued column made a row per value but counted once per owner.
- A window on a selection with a multi-valued column and a collected
  column bounds its rows, also after an earlier `select`. Before,
  `limit(1)` windowed owners and could return two rows.
- A collected column lists the members of its row's own things. Before,
  a selection of values with a collected column, such as
  `select(person.score, collect(links))`, gave every row with an equal
  score the links of all of them.
- `distinct()` on a selection keeps a row whose value column is absent,
  as the plain rows do; before, it dropped it. It merges rows equal on
  every column. A `select` before another step keeps its meaning.
- `distinct()` on a selection is refused when built
  (`query_plan_step_collect_scope`, naming the thing by its type and
  variable, such as ``person `$person_2` ``, or by its type and the
  earlier `select`, `delete` or `reduce` that dropped it) when a
  collected column's members join, or a sort key that is not a column
  reads, a thing no model or optional column shows, or when the members
  compare with a row value no value column shows, such as a value a sort
  written after `distinct` reads: select that thing or value too. Before,
  `select(person.score, collect(links)).distinct()` answered equal rows,
  and `select(person.nickname).sort(person.identifier).distinct()`
  paired every row with every person.
- Two collected columns whose conditions read one `Value` that no column
  holds read it each in its own `try`, as fresh reads do. Before, the
  value was read once, required, outside both, so a row without it was
  dropped and `count()` disagreed with the rows.
- A selection's `count()` and `exists()` bind a value handle where its
  rows do. Before, a handle first read inside a `not` or an `or` and
  cloned into a collected column's condition (Rust) was bound at the top
  level for the rows but inside the block for the count, so `count()`
  counted rows the selection does not answer.
- A sort on a selection by one of its columns sorts by that column's
  cell and keeps every row, an absent value first ascending and last
  descending. Before, it read the field again as required:
  `select(p.identifier, p.nickname).sort(p.nickname)` dropped the people
  without a nickname, and a sort by a multi-valued column repeated each
  row once per value.
- `distinct()` after a sort whose key is not a column merges rows equal
  on the columns. Before, `select(person).sort(person.aliases).distinct()`
  kept a person once per alias.
- A selection of only collected columns is refused when built
  (`query_plan_step_collect_scope`); before, it failed with
  `query_plan_empty_pipeline`.

- Several reducers over the same multi-valued field in one step (for
  example `sum` and `count`, grouped or not) share one match, as TypeDB's
  `reduce` does. Before, each value was paired with every other value:
  sum and count over 2, 5, 11, 2, 5 and 17 gave (100, 14) instead of
  (42, 6).
- A value breaking an attribute rule inside a create is refused at the
  model's field (`entity:person` / `person:val_constrained`) in every
  SDK; an attribute value built alone still names the attribute.
- Rust: generated models refuse a value breaking `@regex`, `@range` or
  `@values` with the core's codes (`regex_constraint_violation`,
  `range_constraint_violation`, `values_constraint_violation`); a
  wrapper names its attribute, a field names the instance's own type and
  field, and an unset required field or role answers
  `missing_required_field` or `missing_required_role`. Step writes name
  the instance's own type for an inherited field.
- `migration verify` on a database moved from 2.3.x, before the first
  3.0 `apply`, reports `migration_journal_import_pending` naming the
  `<database>__tbv2_journal` still to import, and creates nothing.
- A stored record whose value breaks its attribute's `@regex`,
  `@range` or `@values` is refused as `stored_value_constraint_violation`
  (`integrity`), naming the rule and the owner's field, as every other
  rule a stored record breaks already was. Rust decoding a canonical
  record the installed projection refuses answers that refusal, with
  its path, instead of `canonical_projected_codec_failure`.
- Python and Node: a host value for a model field that breaks its
  attribute's `@regex`, `@range` or `@values` is refused at the field;
  an attribute built alone names the attribute. A refused field names
  the instance's own type, as TypeDB does, not the supertype that
  declares the ownership. Python's bare attribute given a non-finite
  double or a wrong host value names the attribute.
- Node: a step `insert`, `put` or `set` whose value breaks a rule of
  its ownership is refused before anything is sent, with the same code,
  category and path as construction and Python's step write.
- Node answers a host value of the wrong type for a field with
  `wrong_scalar_domain` naming the instance's own type and field, at
  construction, a step write, `get` and a literal; a record codec
  refusal raises its coded error.
- Node: closing a handle derived with `withLimits` or
  `withCancellation` no longer closes the connection its parent and
  siblings share; the last handle to close closes it.
- Node: a transaction commits under its handle's whole answer policy,
  as Python's does, so a staged proxy request carries the graph-node,
  attribute-value, member and role-player limits as well as items and
  bytes.

- A write through a relation family, and a batch insert of a relation
  subtype, answer their models when the subtype specializes a parent
  role (`relates employee as member`); they refused with
  `plan_returning_models_after_write`. TypeDB answers the parent role
  with the specializing role's players, and the fetch check and
  hydration follow it.
- Rust and C refuse a non-finite double (and, in C, a Boolean other
  than 0 or 1) as `wrong_scalar_domain` wherever it is written; a step
  insert, `set`, key lookup or field comparison names the declaring
  owner and field. They answered `noncanonical_double`,
  `invalid_canonical_scalar`, `c_projected_value_double_non_finite`,
  `c_projected_value_boolean_invalid` or `c_plan_builder_value_invalid`
  with no path.
- C: closing a handle derived with `*_with_limits` or
  `*_with_cancellation` no longer closes the connection its parent and
  siblings share; the last handle to close closes it.
- C: reversed reachable bounds answer the core's
  `query_plan_reachable_bounds`, and the query limits a plan captures
  in `<package>_plan_open` govern its statements (a five-column select
  under `selected_slots = 4` answers `query_plan_output_limit`).
- Python answers a host value of the wrong type for a field with one
  refusal, `wrong_scalar_domain` naming the field, at construction,
  assignment, a step `insert`, `put` or `set`, and a key lookup;
  before, steps answered `query_builder_scalar_host_type`,
  `invalid_canonical_scalar`, `query_builder_scalar_integer_range` or
  a bare `TypeError`. A decimal given as text is refused at a step
  write as at construction.
- Python raises `generated_token_package_mismatch` (integrity) for a
  role player from another generated package, and Python and Node
  raise `projected_record_schema_mismatch` (invalid_input) when
  decoding one record of another schema, as Rust, C and every archive
  do; Python's record codecs raise `TypeBridgeError` with the
  refusal's code instead of a bare `ValueError`.
- A relation that inherits a role from its supertype can be encoded
  and stored as a projected record
  (`projected_record_role_owner_mismatch` is removed).
- A read over a step proxy cancelled while its reply is pending
  reports `provider_cancelled`, and a cancelled Python asyncio task
  raises `CancelledError`, instead of `provider_operation_failed`.
- Python types `!=` on a model field like `==`.
- A value column beside an optional column in a `select` followed by
  more steps is read in that column's `try`, as the answer reads it;
  before, it made the optional column required and dropped the rows
  where it was absent.
- A Python, Rust or TypeScript step insert writes its fields and role
  players in schema order, whatever order the caller sets them in, so
  one statement gives the same plan bytes in every SDK.

- The perf drivers delete each pipeline's database and its migration
  journal through a connection bound to the package; since the
  journal refusal they had failed on their first drop.

- A read no longer merges two zoned datetimes of the same instant at
  different offsets into one value; TypeDB stores both.
- A TypeQL zone offset written as hours only (`+05`) is refused, as
  TypeDB refuses it.

- `update_many`, `put_many` and other writes that clear or set an
  optional field no longer crash TypeDB 3.16.0-rc0. That server panics
  on a write `try` block whose two variables are both optional; the
  library now sends `if` blocks to it.
- A failed migration data plan keeps its typed code. When a callback
  catches a write failure that requires rollback, later operations and
  the migration report that first cause. A raw query that makes TypeDB
  abort the transaction leaves `raw_transaction_failed`. Acknowledged
  cancellation reports `migration_execution_cancelled`. A plan from
  another generated package reports `generated_token_package_mismatch`
  (Python, TypeScript). Callback steps share the migration's
  cancellation, deadline and limits (TypeScript, Rust), and a cancel or
  a deadline interrupts a raw query that is still running.
- A C optional scalar column whose value is absent reads as absent
  instead of failing the answer.
- A generated Rust package no longer fails when a create role played by
  several models would name its reference union like an existing model or
  reference: the member moves (`manager_2`) and the union follows
  (`GatheringManager2Ref`).
- In generated C packages, a relation role whose member is renamed to
  avoid a collision now names its player union, and every symbol derived
  from it, after the renamed member; a role whose union name collided with
  another symbol now moves instead of failing generation.
- A relation matched with subtypes and reached through a role matched
  only its own type. `PlanBuilder` `subtypes(T)` with `links(...)`
  (Python, TypeScript, Rust, C) and the step core's `relation.links(...)`
  dropped every subtype relation: a required row disappeared, an optional
  column read absent, a fetch left the relation out and a negation let it
  through. These links now also match subtypes (`$r isa T, links (...)`).
  Typed session reads and relation managers were not affected. The bug
  dates from 2.3.0.
- Native writes count all their work against the call's limits, as the
  proxy already did. A keyed batch update with missing rows is refused
  before its first key check when the update's statements plus the key
  checks it needs exceed the statement limit; each key check's request
  and reply count against the byte and item limits. A single or filtered
  keyed update that matches no row now counts its second, diagnostic read,
  so two statements no longer pass a limit of one. Filtered update and
  delete now charge the Given rows they send. A refused call rolls back the
  transaction it owns and marks a borrowed transaction rollback-only.

- A native keyed batch update whose missing rows needed more than one key
  check (more than 64 missing rows, or fewer under a lower input-row
  limit) failed with an internal error after
  checking only the first group. Every group is now checked, a changed key in
  any group is reported with its row, and the transaction rolls back. A key
  check answer with a wrong row number is refused instead of accepted.

- The generated Rust consumer test no longer overflows the default 2 MiB test
  thread stack. Offline tests now fail when a public SDK future grows past its
  size budget.

- A proxy request that exceeds the advertised budgets, such as more staged
  plans than one request admits, now reports its contract code (for example
  `query_remote_plan_limit`) instead of `transaction_state_invalid`. Nothing
  is sent in either case.

- Exact manager reads of relations with many roles now split their fetch
  projection within the effective query limits, using one transaction.
  Results preserve all fields and role players; in-budget plans are unchanged.

- Provider statement TRACE now covers manager, streaming, split, counted, and
  migration-assertion paths with prepared input redaction.
- Node debug listeners no longer silently lose events under synchronous load.
- Provider panics during shared controlled write commits now report an unknown
  commit outcome across C, Rust, Python, and Node, preserving durability
  uncertainty instead of surfacing a generic panic.

- Node generated `manager.filter(...).where(...)` retains keyword predicates.
  The 2.3.3 chain discarded them and could read extra rows. Wider lookups refuse
  the canonical path with `unsupported_manager_filter`; read their matches
  before explicit instance or IID batch operations.

- Python generated `manager.filter(...).where(...)` now retains the keyword
  predicates. In 2.3.3, this chain discarded those predicates and could read
  extra rows. Unsupported wider lookups refuse the canonical path; use the
  keyword filter's read terminal and explicit instance operations instead.

- The server `/health` response reports its actual crate version instead of
  the stale `1.5.11` literal.

- Signed staged proxy cancellations retain their `cancelled` category and
  original diagnostic code when surfaced to callers and pending answers.
- Server call deadlines remain absolute while plans are staged. Preparing a
  transaction no longer refreshes its remaining execution time before commit.

- Provider datetime ingress accepts one through nine fractional digits and
  normalizes insignificant trailing zeros without losing precision. Canonical
  wire datetime parsing remains strict.
- Polymorphic relation `delete_returning` and `delete_many_returning` now
  capture complete subtype snapshots in one plan, preserving optional roles
  instead of refusing with `plan_returning_models_given_window`.
- Preserve nullable `given` columns in native plan lowering so sparse batch cells
  bind as absent instead of failing at the provider.
- Refuse playerless projected relation creates with `relation_requires_player`
  before I/O: TypeDB accepts their insertion but removes them at commit.

- Treat every nonzero C migration callback return, including `-1`, as a
  defined migration failure. Require empty diagnostics output slots and close
  diagnostics between calls in the C guide.

- Report the supported Ubuntu 24.04 x86_64 C shared-runtime matrix throughout
  artifact, security, consumer and FULL-C evidence; remove the obsolete #189
  gate from the audit summary while preserving nonpublishing audit authority.

- Apply the same clock-skew allowance to raw and staged proxy requests and
  intersect raw client admission windows with the server advertisement.

- Reject remote envelope budgets above the codec's 32 MiB ceiling and enforce
  all advertised graph, attribute and role-player answer limits.

- Include native third-party notices in the server image and describe its
  current routes. Document unauthenticated reads and gateway requirements.

- Require a dated changelog for stable tag publication and wait for successful
  crates.io publication before core PyPI publication. Remove temporary 3.0
  preparation wording and correct the documented server execution deadline.

- After a failed walkthrough child, delay database cleanup until a fresh read
  opens and closes successfully; bound retries and report the exact retained
  database when the server remains unavailable, avoiding the observed upstream
  TypeDB 3.13.6 delete-after-abort panic. An interrupted child is handled
  the same way.

- The native third-party notices now cover the server's dependencies, and the
  server image ships them read-only.

- The Rust SDK applies the server's advertised admission window to raw proxy
  requests made before a schema is bound.

- IANA-zone `datetime-tz` values now hydrate through the shared pinned
  timezone parser in all SDKs, including Python packages without ordered
  roles.

- Python and Node keep the stored canonical temporal value through
  hydration, `put` and `update`, so reading a row and updating another field
  no longer truncates sub-microsecond or sub-millisecond digits or rewrites a
  UTC offset. Temporal attribute wrappers expose a read-only `canonical`;
  constructors accept canonical strings; a native view that cannot hold the
  value reports the range or precision error for that field only.

- Values read from the database can be used as filters, in typed-query
  comparisons and as schema-function inputs, including named-zone and
  extended-year temporals and decimals that print in exponent form.

- Node staged-plan rows, fetched documents and `Pending.documents()` no
  longer round integers above 2^53.

- Python accepts exponent-form `Decimal` inputs through one bounded
  conversion in managers, plans and typed queries.

- Provider duration spellings are normalized, and Python and Node accept
  the same canonical duration strings; Python reads exact negative day-time
  durations natively.

- `update` and `put` clear each multi-valued attribute and each role
  separately instead of multiplying them in one delete. A row with 150
  values and 150 role players updates in tens of milliseconds, where it
  previously hit the execution deadline. Cleanup after a deadline or
  cancellation no longer waits behind the busy query.

- A replacement update too wide for one statement that changed a key kept
  the old key without an error; it now writes the new key, and a wide
  update no longer splits a key's removal from its re-attach.

- Plan `update` on a multi-valued attribute, and deleting a required
  ownership without replacing it (a key included), are refused when the
  plan is built. `query_plan_key_delete` is removed.

- Generated C for a model without fields compiles with `-Werror`.

- A keyless `put` that lists the same player more than once in an unordered
  role is idempotent.

- Commit conflicts surface as `CommitConflict`, `CommitRejected` or
  `CommitOutcomeUnknown` on manager writes and on explicit and eager
  transaction commits in Python; a failed explicit commit is no longer
  masked by the context exit.

- IID predicates use the indexed `iid` form. `delete` and `delete_many` no
  longer scan every instance, and large `update_many` and `delete_many`
  batches are sent in chunks of 64 rows inside one transaction, so their
  cost grows linearly with the batch.

- Bounded queries prefetch up to 32 answer messages instead of 2.

- Regex annotations keep their backslashes in migration TypeQL; `\d`, `\.`
  and similar escapes no longer change before they reach TypeDB. A string
  `@values` entry containing a backslash, and a regex with a backslash before
  a double quote, are refused offline because TypeDB cannot export them
  losslessly.

- A refused apply or rollback closes its plan when no group committed, so
  later applies are no longer blocked by a stuck journal.

- `migration apply` resumes after a process crash between a schema commit and
  its journal checkpoint, instead of failing with "equals neither supplied
  candidate".

- Removing an ownership or role with a widened cardinality is no longer
  refused as tightening, and tightening only a maximum is allowed after the
  existing data is checked.

- An attribute named `count` works through generated managers. Specializing
  roles keep the inherited required cardinality in generated create types.

- CLI schema errors keep their diagnostic code, file, line and column.
  `schema check` validates owns-level range and value-set narrowing and
  redundant constraints offline, for every configured generator.

- A generated Python connection keeps its configured HTTP port and
  credentials when its retained driver is used.

- Closing a database immediately after a rejected typed query no longer
  fails with `resource_in_use`. The transaction opened for the rejected
  operation is closed, within a bounded wait, before the rejection is
  returned, in Python, Node, Rust and C.

- A generated Python connection keeps its TLS policy and the verified custom
  root snapshot for both the native connection and the retained Python
  driver, instead of falling back to plaintext for the driver.

- Node lifecycle, raw-query, staged-kind and migration catalog errors are
  `PlanError`s with stable codes, and the `resource_in_use` refusal on close
  has its own message. Python, Node and C share one secure-connection error
  mapping that carries no credentials or private key paths.

- Python connection identity representations redact the password.

- Node byte inputs to the record and archive codecs and to migration
  catalogs are copied before use, and `SharedArrayBuffer` inputs are refused.

- The Node package reports unsupported musl targets instead of loading a
  glibc binary, no longer promises a source build from the npm tarball, and
  its declarations compile without the DOM library.

- The server builds with only its `typedb` feature enabled.

- `rows`, `first` and `page_by` accept entity and relation types without a
  key, ordering and paging by IID. The cross-type query in the quickstart and
  the relation examples no longer fail with `missing_stable_unique_key`.

- An optional scalar field can be sorted when the query's predicates
  guarantee it is present in every matching row.

- Managers and bindings on an abstract type read its concrete subtypes in
  every SDK, including keyword filters, role-player positions and nested
  relation keys. They previously failed with a TypeDB inference error.

- Two predicates on the same multi-valued field no longer make a manager
  read fail with `predicate_evidence_mismatch`; managers now agree with typed
  queries, keyword filters, `count` and `exists`.

- Comparisons between incompatible value types, such as a naive datetime
  against a `datetime-tz` field, an integer against a boolean or a string
  against an integer, are refused when the plan is built instead of matching
  nothing. Typed queries and managers require the same numeric type on both
  sides; the generic `Plan` and raw TypeQL follow TypeDB's numeric comparison.

- Generated Python field-to-field comparison methods accept a field of a
  different attribute class in their type signatures.

- The Node SDK keeps the sign of `-0.0` in double attributes.
  `ValDouble.create(-0)` and decoded or hydrated `-0.0` values were encoded
  as `+0.0` in canonical records and writes, unlike Python, Rust and C.
- CI runs the four-SDK serialization suite on both TypeDB legs and the
  administration suite on the 3.13.6 leg; both ran only in the C release
  workflow before.

- `migration rollback` works while a history has two heads; its offline
  preview no longer assumes every committed migration is applied.

### Security

- Remote reply signing uses ed25519-dalek 3.0.0, so every Rust dependency
  graph resolves curve25519-dalek 5.1.0, which fixes RUSTSEC-2026-0620 (a
  scalar multiplication bug in the AVX-512 backend). Signatures and wire
  bytes are unchanged.
- Every maintained lockfile resolves sha2 0.11.3 in place of 0.11.2,
  which was yanked from crates.io, so dependency audits pass again. No
  other crate moved.
- Every maintained lockfile resolves serde_json 1.0.157 in place of
  1.0.149, which fixes RUSTSEC-2026-0649 (deserializing a `RawValue`
  from a map skipped JSON validation) and RUSTSEC-2026-0650 (parsing a
  `Value` from untrusted input could overflow the stack). The native
  dependency notices are regenerated; error wording is unchanged.

## [3.0.0-rc0] - 2026-12-22

A preview of 3.0 for testing. It contains every entry of 3.0.0 above.

- Install it by its exact version: `type-bridge==3.0.0rc0` from PyPI,
  `@type-bridge/node@3.0.0-rc0` from npm (tag `next`), `=3.0.0-rc0` from
  crates.io and `ghcr.io/ds1sqe/type-bridge-server:3.0.0-rc0`. Unpinned
  installs stay on 2.3.4, and no image alias moves.
- A client generated by rc0 works only with rc0. Generate it again for
  every later version, 3.0.0 included.
- The [release notes](https://github.com/ds1sqe/type-bridge/releases/tag/v3.0.0-rc0)
  list the known limits.

## [2.3.4] - 2026-11-23

### Changed

- Prepared queries no longer verify the live TypeDB schema (#270). Every
  direct prepared query from any SDK, and every `type-bridge-server`
  `/v2/query`, `/v2/capabilities` and `/v3/staged` request, used to export,
  parse and compare the whole schema, twice per query, and the server also
  did so at startup. This was the dominant fixed cost per query and, under
  a container CPU limit, serialized concurrent requests. Executors now trust
  their schema authority: a schema changed out of band fails at TypeDB or
  returns different types or values. After a schema migration, deploy the
  regenerated package, and restart or redeploy the server.
- Direct prepared queries and `/v2/query` run in an ordinary `READ`
  transaction instead of a schema-fenced `WRITE` transaction, so the
  credential no longer needs write permission for them. With a managed
  authority, direct prepared queries and `/v2/query` still refuse while a
  migration holds the control singleton. `/v3/staged` never reads the
  control singleton and does not refuse during a migration.
- Server startup checks only the connected server's semantic profile and,
  in `managed` mode, the free migration-control singleton. Every request
  still checks the semantic profile. A `query_only` server or authority no
  longer checks that the database lacks migration control: pointed at a
  managed database, it now starts and serves reads during a migration
  instead of refusing.
- These diagnostic codes are no longer produced: `query_remote_stale_schema`,
  `query_remote_live_schema_unavailable`, `query_remote_live_schema_invalid`,
  `query_remote_managed_control_missing`,
  `query_remote_query_only_control_present`,
  `query_remote_query_only_legacy_control_present`,
  `query_prepared_stale_schema`, `query_prepared_live_schema_unavailable`,
  `query_prepared_live_schema_invalid`,
  `query_prepared_managed_control_missing`,
  `query_prepared_query_only_control_present` and
  `query_prepared_query_only_legacy_control_present`. Request and reply
  envelopes, signatures and the capability advertisement are unchanged.
- Schema authority work is no longer repeated per call. The Rust SDK
  verifies a package's runtime projection once instead of on every codec
  call and `with_schema` (about 0.8 s each for a 491 KB authority); the C
  SDK builds a package's remote query authority once instead of on every
  remote context or proxy connection open (about 0.3 s); the server shares
  its schema views with each `/v2/query` instead of copying them (about
  3 ms); and staged proxy transactions share the connection's declared
  schema instead of copying it (about 1 ms).

### Security

- Update url to 2.5.9 (RUSTSEC-2026-0592), cap-primitives to 4.0.3
  (RUSTSEC-2026-0482), quinn-udp to 0.5.16 (RUSTSEC-2026-0538) and rustix
  to 1.1.6 (RUSTSEC-2026-0486) in every maintained lockfile.

## [2.3.3] - 2026-10-27

### Fixed

- The C runtime's `type_bridge_database_server_version` reports the
  version of the connected TypeDB server. Since 2.3.1 it reported the
  newest version admitted by the profile, so a connection to 3.13.6 said
  3.14.0.
- TypeDB versions at or above 3.11.0 are now admitted without an upper
  version ceiling. Measured, supported lines remain 3.11–3.14. A connection
  to a newer line reuses the newest measured semantic profile and protocol
  assumptions and warns that it is
  "not tested or supported by this TypeBridge release". Admission does not
  guarantee compatibility; versions below 3.11.0 remain refused (#286).
- Generated SDK packages, the C runtime, and connected migrations admit
  `3.12.3+` on the 3.12 line for profile `typedb-3.12.1/v1`, and `3.13.6+`,
  `3.14.0+`, and newer lines for `typedb-3.13.6/v1`. Older profiles retain
  their line and patch-floor constraints. Measured test pins are unchanged.

## [2.3.2] - 2026-10-23

### Added

- `type_bridge_server::transport::v3::StagedExecutor`: the staged V3
  executor as a library entry for hosts that embed the server crate, the
  V3 counterpart of `preflight_remote_request_v2` /
  `execute_admitted_remote_request_v2`. `execute_staged_request` takes an
  admitted caller and the signed request bytes and returns a
  `StagedOutcome` (signed reply bytes, code, committed / failed / unknown);
  `/v3/staged` is that call behind HTTP framing. The hook order is
  documented on the V3 interceptor hooks and pinned by a test.

### Changed

- Native typed queries refuse a populated ordered relation role with
  `query_plan_hydration_ordered_role`: native role evidence cannot prove
  its authored order. Empty ordered roles remain queryable. Canonical
  snapshot codecs continue to preserve ordered role values.

- Predicate nesting is bounded by canonical encoding depth (default 64) and
  native predicate depth (64), whichever is reached first. The alternating
  AND/OR typed terminal now admits depth 39; depth 40 refuses with
  `canonical_json_too_deep`. Raising the caller and receiver codec depth
  explicitly admits native depth 64; depth 65 refuses with
  `predicate_limit_exceeded`. The former depth 38 encoding refusal now
  reaches normal capability negotiation. Production limits are unchanged.
- Native typed reply binding failures use `query_remote_binding_mismatch`
  with `reason` equal to `nonce` or `request`; foreign embedded programs
  differ through the whole request digest. Unsupported reply formats use
  `query_remote_format_unsupported` before binding checks. Frozen raw V2
  diagnostics remain unchanged.

- TypeDB 3.14's query rules are refused at plan build on every profile and
  in every language (#268): a sort on a duration (`query_plan_sort_unordered_value`,
  V2 `query_plan_v2_sort_unordered_value`) and a range comparison of
  durations (`query_plan_duration_range`, V2 `query_plan_v2_duration_range`).
  On 3.12 and 3.13 these plans ran or crashed the server; on 3.14 they failed
  at the server. `like`/`contains` on non-strings were already refused
  (`query_plan_v2_string_operator_type`).

## [2.3.1] - 2026-10-23

2.3.1 adds TypeDB 3.14 to the supported matrix (#268). Applications and
generated packages need no change. TypeDB 3.14's stricter query rules
(no sort on unordered value types, no range comparison of durations, no
`like`/`contains` on non-strings) are not yet refused by the plan builder;
such plans fail at the server on 3.14 and follow in a later patch.

### Added

- TypeDB 3.14 is supported: the window is 3.11–3.14, and 3.14.0 is the
  recommended server and the default `test.sh` lane. A 3.14 server speaks
  band 9 natively and also accepts band 8, so version discovery is unchanged.
- TypeDB 3.14 shares semantic profile `typedb-3.13.6/v1`: it changed no
  schema syntax, default or lowering. Generated packages and connected
  migrations on that profile run on TypeDB 3.13.6 or 3.14.0, and profile
  names, generated files and migration histories stay as they are.

### Changed

- Band 9 runs the official `typedb-driver` 3.14.0 (protocol 3.14.0), which
  serves TypeDB 3.12, 3.13 and 3.14. Band 8 keeps the namespaced 3.11.5
  driver.
- TypeBridge depends on `typeql =3.14.0` and `chrono =0.4.45`. `typeql` pins
  its own `chrono` and `regex` exactly, so an application that links the
  TypeDB 3.14 server crates could not resolve beside TypeBridge 2.3.0
  (`typeql =3.13.4`). The driver pin check now also requires `typeql` on the
  support window's newest line.
- The Python `typedb-driver` extra accepts `>=3.11,<3.15`
  (`>=3.12.3,<3.15` on CPython 3.14).

### Fixed

- Fetched integers beyond 2^53 stay exact on every supported server; a live
  test now checks it. TypeBridge reads typed concept values, not the
  driver's JSON rendering, which rounds them in drivers before 3.14.

## [2.3.0] - 2026-10-22

2.3.0 runs every query, direct or through a proxy, on one Rust pipeline, and
adds staged transactions over typed `query-plan/v3` programs in every SDK
(#253). See the "Upgrading to 2.3" guide for the steps from 2.2.

### Breaking changes

2.3.0 removes the duplicate query paths that let one query behave
differently direct and through a proxy. Each entry says what to do instead.

- Generated packages need their embedded schema authority. A package
  installed without one is refused with `schema_authority_required`. Every
  generator has embedded it since 2.1.0; regenerate older packages.
- Direct queries now apply the same query limits as remote ones, because
  every match request, direct or remote, from a generated package or a
  dynamic registry, runs on one executor: a predicate nested past
  `canonical_depth` is refused with `canonical_json_too_deep` instead of
  running, and a dynamic descriptor registry no longer falls back to the old
  executor when a request does not fit. Raise the session's `QueryLimits` to
  run such a query.
- `QueryExecutionResourceLimits` constructors in Python, TypeScript/Node, and
  C no longer clamp a value above the default: they keep it, and refuse a
  timeout past one day or more than 3 statements. Pass the values you mean.
- Renamed Rust constants: `MAX_QUERY_ITEMS`, `MAX_QUERY_BYTES`,
  `MAX_QUERY_GRAPH_NODES`, `MAX_QUERY_ATTRIBUTE_VALUES`,
  `MAX_QUERY_COLLECTION_MEMBERS`, and `MAX_QUERY_ROLE_PLAYERS` are
  `DEFAULT_PROXY_QUERY_*`, with the same values, beside the new, larger
  `DEFAULT_DIRECT_QUERY_*`; they are defaults, no longer ceilings. The
  `MAX_QUERY_*` names remain as deprecated aliases (see Deprecated).
  `DEFAULT_DIRECT_QUERY_TIMEOUT_MILLISECONDS`,
  `DEFAULT_PROXY_QUERY_TIMEOUT_MILLISECONDS`,
  `DEFAULT_DIRECT_QUERY_STATEMENTS`, and `DEFAULT_PROXY_QUERY_STATEMENTS` are
  the defaults of the two dimensions that keep a maximum
  (`MAX_QUERY_TIMEOUT_MILLISECONDS`, `MAX_QUERY_STATEMENTS`).
- `ProjectedQueryMaterializationLimits::tightened` is replaced by `new`, and
  the `MAX_PROJECTED_QUERY_*` constants are removed; materialization takes
  its bounds from the answer policy.
- Changed refusal codes:
  - remote model-query preparation reports the limit that refused
    adaptation, such as `canonical_json_too_deep` with `maximum_depth` or
    `query_v2_adapter_literal_byte_limit` with `actual_bytes` and
    `maximum_bytes`, instead of `query_remote_v2_model_artifact_limit`;
  - a generated manager filter with more than 256 predicates is refused
    with `structural_limit_exceeded` instead of
    `manager_filter_predicate_limit`;
  - replies to authored low-level plans (`query_v2_prepare_remote`,
    `queryV2PrepareRemote`) are refused with `query_remote_v2_*` codes, and
    a missing executor capability with `unsupported_required_capability`.
- The V1 remote envelope is removed (`typebridge.query-remote-request/v1`,
  `-response/v1`, `-failure/v1`). Authored low-level plans now travel in the
  `typebridge.query-remote-request/v2` envelope that model queries already
  used; their binding API keeps its shape, and a failure carries the
  complete structured diagnostic. The capability advertisement and the
  signed outer reply are unchanged. Removed Rust API, with the `*_v2` item
  to use instead where one exists:
  - contract: `RemoteQueryRequest`, `RemoteQueryResponse`,
    `RemoteQueryFailure`, `RemoteLimits`, `RemoteReplyDecodeLimits`,
    `RemoteOutcome`, `RemoteReply`, `RemoteRequestFingerprint`,
    `decode_remote_reply`, `decode_signed_remote_failure`, and the constants
    `QUERY_REMOTE_REQUEST_FORMAT_V1`, `QUERY_REMOTE_RESPONSE_FORMAT_V1`,
    `QUERY_REMOTE_FAILURE_FORMAT_V1` and
    `QUERY_REMOTE_REQUEST_CANONICALIZATION`. `RemoteOutcomeShape` has no
    replacement.
  - orm: `prepare_remote_query`, `preflight_remote_request`,
    `preflight_remote_request_at`, `execute_admitted_remote_request`,
    `encode_remote_request`, `encode_remote_request_at`,
    `check_advertised_capabilities`, `decode_remote_outcome`,
    `AdmittedRemoteRequest`, `RemoteRejection`, `PendingRemoteQuery` and
    `ClaimedRemoteReply`.
  - orm, the V1-or-V2 dispatch: `AdmittedRemoteRequestEnvelope`,
    `RemoteRejectionEnvelope`, `preflight_remote_request_versioned` and
    `execute_admitted_remote_request_versioned` become
    `AdmittedRemoteRequestV2`, `RemoteRejectionV2`,
    `preflight_remote_request_v2` and `execute_admitted_remote_request_v2`;
    `RemoteRequestFormat` and `remote_request_format` are removed, since
    only V2 is accepted.
  - orm `RemoteReplyExpectation` is a struct instead of an enum with one
    variant per envelope version.
- Rust connections: `SchemaPackage::connect(policy)` takes a
  `DirectConnectionPolicy` or a `ProxyConnectionPolicy` and returns
  `Connection<S>` (`Direct(Database<S>)` or `Proxy(ProxyDatabase<S>)`)
  instead of `Database<S>`; match `Connection::Direct` for CRUD managers.
  Renamed: `RemoteDatabase` to `ProxyDatabase`, `RemoteQueryTransport` to
  `ProxyExchange`, `RemoteConnectionOptions` to `ProxyConnectionPolicy`
  (`generated(limits, transport)` is
  `with_exchange(transport).answer_limits(limits)`; `new(scope, profile,
  limits, transport)` adds `.authority(scope, profile)`), and `DirectTls` to
  `TlsPolicy`; pass `QueryExecutionResourceLimits` where 2.2 took
  `RemoteQueryLimits`. The 2.2 names remain as deprecated aliases (see
  Deprecated), so 2.2 `RemoteDatabase` code compiles. What breaks is the
  `Connection<S>` return of `connect` and of `connect_with_cancellation`;
  both take `impl Into<ConnectionPolicy>`, and `connect_with_cancellation`
  no longer needs the `typedb` feature.
- Two exhaustive enums gain a `Complete` variant for the new `complete` row
  cardinality: orm `match_request::RowCardinality` and contract
  `query_plan::QueryRowCardinalityV2`. Add an arm to a `match` over them.
- The server's `config::V2Section` gains the public fields `query_limits`,
  `answer_limits` and `allow_unauthenticated_staged_writes`. A struct
  literal needs them or `..Default::default()`; TOML configuration is
  unaffected.
- Generated Python packages have one async session. `QuerySession`,
  `Query`, and `GroupedQuery` run on every connection, and every terminal
  (`one`, `first`, `rows`, `page_by`, `count_by`, `exists_by`, `aggregate`,
  grouped `aggregate`) is a coroutine, direct included; composition stays
  synchronous. `QuerySession(connection, *, resources, cancellation,
  query_limits)` takes the connection first and no projection, and
  `Model.query(connection, ...)` accepts the same options. Removed:
  `QuerySession.remote_factory` and the native
  `PyRuntimeProjection.match_session()` (use
  `match_session_with_resources`); the 2.2 remote names remain as
  deprecated aliases (see Deprecated). To migrate:
  - `await` each terminal; a script without an event loop wraps the session
    in `type_bridge_core.blocking(session)`, which runs each terminal to
    completion on a private thread.
  - `RemoteQuerySession(advertisement, exchange, limits)` becomes
    `QuerySession(ExchangeConnection(advertisement, exchange),
    resources=limits)`, or `QuerySession(connect_proxy(url))` for the
    built-in HTTP route. `RemoteQueryLimits(max_items=..., ...)` becomes
    `QueryExecutionResourceLimits(items=..., ...)`; its defaults are the
    statement count and deadline the flat limits used.
- The handwritten Python typed-query facade `type_bridge.typed` is removed:
  `QuerySession`, `Query`, `RemoteQuerySession`, `RemoteQuery`,
  `RemoteQueryExchange`, `RemoteQueryLimits`, `Page`, `BoundVar`,
  `BoundField`, `BoundRole`, `Collected`, `Predicate`, `QueryOrder`,
  `Selection`, `FieldRef`, `RoleRef`, `TypedQueryCapabilityError`,
  `TypedQueryConnectionError`, `TypedQueryMaterializationError`, and
  `TypedQueryWindowError`. The generated packages' 2.2 remote names stay as
  deprecated aliases (see Deprecated). Use the generated package's own
  `QuerySession`, `Query`, and tokens (`from your_generated_package import
  Query, QuerySession`); every terminal is awaited, and a script without an
  event loop wraps the session in `type_bridge_core.blocking(session)`.
  Generated model stubs import their static descriptor protocols from
  `type_bridge.fields._generated_descriptors`; a package generated earlier
  still runs, but a type checker reports the missing module until it is
  regenerated. Removed with it, from
  `type_bridge_core`: the flat-limit `query_v2_remote_model_context` (use
  `query_v2_remote_model_context_with_resources`),
  `revalidate_match_diagnostic`, and `validate_match_order_term_count`.
- Rust: `ast::FetchItem` gains `Raw(String)` for raw fetch entries; an
  exhaustive `match` on it needs that arm.
- Generated TypeScript packages have one session. `QuerySession`, `Query`,
  and `GroupedQuery` run on every connection, and every terminal (`one`,
  `first`, `rows`, `pageBy`, `countBy`, `existsBy`, `aggregate`, grouped
  `aggregate`) returns a `Promise`, direct included; composition stays
  synchronous, and direct terminals no longer block the event loop.
  `new QuerySession(connection, { resources, cancellation, queryLimits })`
  takes a `RustDatabase`, a transaction, a `ProxyConnection`, or an
  `ExchangeConnection`; the 2.2 remote names remain as deprecated aliases
  (see Deprecated). Removed from `@type-bridge/node/runtime-projection`:
  `RuntimeProjectionRemoteLimits`, the seven
  `InstalledRuntimeProjection.execute*` methods (use `direct(connection)`),
  and the natives `matchSession()` without resources and the flat-limit
  `queryV2RemoteModelContext` (use `matchSessionWithResources` and
  `queryV2RemoteModelContextWithResources`). To migrate:
  - `await` each terminal.
  - `new RemoteQuerySession(advertisement, exchange, limits)` becomes
    `new QuerySession(new ExchangeConnection(advertisement, exchange),
    { resources })`, or `new QuerySession(await connectProxy(url))` for the
    built-in HTTP route. Flat limits `{ maxItems, maxBytes, ..., deadlineMs }`
    become `new QueryExecutionResourceLimits({ items, bytes, ...,
    timeoutMilliseconds })`.
- Generated Python and TypeScript packages no longer check query windows,
  selection and aggregate caps, group-by keys, or reachability depth
  themselves; the Rust core refuses them with its structured diagnostic
  (in Python `InvalidQueryRequestError`, still a `ValueError`; in
  TypeScript the structured error with `category` and `code`), the same on
  every connection. TypeScript callers catch the core codes instead of the
  old host errors:
  - a zero limit is `zero_window_limit` and an offset plus limit past the
    unsigned 64-bit range is `window_overflow` (TypeScript accepted
    `limit: 0n` and now refuses it);
  - more selections than `selected_slots` is `selection_cap_exceeded`, no
    or too many aggregate terms are `empty_reducers` /
    `reducer_cap_exceeded`, and too many group-by fields are
    `field_group_tuple_cap_exceeded`, still raised by `group_by()` /
    `groupBy()` (TypeScript raised `RangeError`);
  - a reachability minimum depth above its maximum is `reachable_bounds`,
    and a maximum above the predicate-depth ceiling (64) is
    `reachable_depth_limit`.

  The caps follow the session's `QueryLimits`: a session that lowers
  `selected_slots` is refused at its own limit, where the hosts used to
  apply a fixed sixteen. Marshalling stays a host error with the 2.2
  classes in Python: a malformed window (a `bool`, a non-`int`, or a value
  outside the unsigned 64-bit range) raises `ValueError`, and a depth that
  is not an `int` raises `TypeError` or outside 0 to 255 `ValueError`; in
  Node a window that is not a `u64` `bigint` or a depth that is not an
  integer from 0 to 255 is a native argument error (it was a `RangeError`).
  These are the same on every connection: a caller-exchanged session no
  longer reports a malformed window as `query_remote_limit_invalid`.

  C query descriptors get the same codes instead of
  `c_query_descriptor_layout_invalid` for a zero limit, no selected slots
  (`empty_output`) or reducers, a slot, order, group-field, or reducer table
  above the core's ceiling, and an invalid output name
  (`invalid_output_name`); a terminal now accepts up to 64 order terms, the
  core's limit, instead of 16.
- Every enum the native modules accept as text (comparison operator, sort
  direction, missing-key order, row cardinality, reducer, transaction type,
  value type, record kind, manager lookup and comparison, owner lookup,
  match mode, given-row column type) is parsed by the Rust core. An unknown spelling is one structured diagnostic
  in every language: category `invalid_input`, code `unknown_enum_value`,
  details `kind`, `accepted`, and `value` (the rejected text, left out when
  it is not a bounded identifier). Python raises the new
  `type_bridge_core.UnknownEnumValueError`, a subclass of both
  `MatchRequestError` and `ValueError`, so `except ValueError` still
  catches it; TypeScript raises the structured error with that `code`
  instead of a plain native argument error. The old message texts are gone.
  As in 2.2, transaction types are trimmed and ASCII case-folded (`" READ "`
  opens a read transaction), and Node `compareValueJson` /
  `functionValueJson` accept the TypeQL spelling `datetime-tz` as an alias
  of the scalar domain `datetime_tz`. Accepted spellings changed:
  - row cardinality also accepts `complete`, which the core validates;
  - TypeScript `QuerySession.var(model, mode)` refuses a mode other than
    `exact` or `subtypes` with the structured error (was `TypeError`); the
    native match session's new `binding(typeName, matchMode)` parses it;
  - Python `execute_with_rows` column types are `boolean`, `integer` (alias
    `long`), `double`, `string`, `date`, `datetime`, and `datetime-tz`; any
    other raises `UnknownEnumValueError` before a row is read (was a
    `ValueError` naming the row);
  - the manager lookup aliases `exact` (for `eq`) and `like` (for `regex`)
    and the owner lookup alias `exact` remain, now defined by the core.

  The low-level query-v2 builders (Python and Node) report an unknown
  value type, type kind, comparator, order direction, or reducer the same
  way, with code `unknown_enum_value` and the same details; the category
  stays `invalid_contract`, like every builder refusal. The codes
  `query_builder_value_type_unknown`, `query_builder_type_kind_unknown`,
  `query_builder_comparator_unknown`, `query_builder_order_direction_unknown`,
  and `query_builder_reducer_unknown` are gone.

  Rust: `ValueType::parse` (returned `Option`) is replaced by
  `str::parse::<ValueType>()`; the core enums gain `FromStr`, `ACCEPTED`,
  `KIND`, and `spelling()`, and `ValueType` / `ValueTypeTag` convert with
  `From`.
- A structured SDK diagnostic reaches Python and Node in one JSON form,
  defined by the Rust core (`SdkExecutionDiagnostic::host_json`): `version`,
  `category`, `sdk_category`, `query_category`, `code`, `message`, `path`,
  `details`. In the JSON form `count`, `byte_count`, and `signed` detail
  values are decimal strings, because a `u64`/`i64` does not fit a
  JavaScript number; path positions (`index`, `output_slot`, `binding`,
  `role_edge`) stay numbers.
  - Python: `MatchRequestError` (and `UnknownEnumValueError`) keep their
    classes and attribute names, and `count`, `byte_count`, and `signed`
    detail values stay `int`, as in 2.2. The exception gains a `version`
    attribute.
  - Node: the native error message of a structured diagnostic uses the keys
    `sdk_category` and `query_category` (was `sdkCategory`,
    `queryCategory`) and adds `version`. `QueryV2Error` properties are
    unchanged. TypeScript no longer re-validates the native JSON field by
    field; it takes the core's form as given (internal failures still stay
    plain errors).
  - Rust and C are unchanged: the C ABI keeps its typed accessors, and its
    contract diagnostic JSON is the same serde form Python and Node give a
    `QueryV2Error`.

  The cases in `tests/contracts/diagnostic-json.json` are checked to be
  identical in Rust, Python, Node, and C (for the cases C can produce).
- Generated Python and TypeScript packages no longer check a model member's
  cardinality themselves; the Rust core checks it at the same call (Python
  field assignment and construction, TypeScript `create` and
  `decodeCreate`) with the rule and codes encoding uses: no value for a
  required member is `missing_required_field` / `missing_required_role`,
  any other count outside the cardinality is `field_cardinality_violation`
  / `role_cardinality_violation`, with `actual_count`, `minimum_count`, and
  `maximum_count` details.
  - Python raises the new `type_bridge_core.ProjectedCardinalityError`, a
    subclass of both `MatchRequestError` and `ValueError`, so
    `except ValueError` still catches it; the old message texts are gone.
  - TypeScript raises the structured error with that `code` instead of a
    `RangeError`. Hydrated values are no longer re-checked in TypeScript;
    the core checked them when it hydrated them.
  - A provider row whose member count is outside the projected cardinality
    is refused by the core with the same codes in category `integrity`
    (Python `MatchRequestError`, Node the structured error) instead of a
    `RuntimeError` reading "provider row violates projected cardinality".
  - A generated manager write (insert, put, update, and their batch forms)
    whose model holds a member count outside the cardinality, such as a
    hand-built Node wire, is refused by the core with the same codes in
    category `invalid_input` (Python `ProjectedCardinalityError`, Node the
    structured error) instead of a `ValueError` reading "projected value
    violates resolved cardinality" or a Node error reading "projected member
    violates resolved cardinality".
- Mixed versions: clients and executors must both be 2.3.
  - A 2.3 executor refuses a V1-format request with
    `query_remote_v2_format_unsupported` and a `supported` detail naming the
    accepted format.
  - A 2.3 client prepares authored plans only for an executor that
    advertises `query.plan.v2`, `query.remote.envelope-v2`, and
    `query.remote.structured-diagnostic`.
  - A client older than 2.3 cannot decode the advertisement of an executor
    configured with non-default query or answer limits.

### Added

- TypeDB 3.13 servers are supported for queries and CRUD. The support window
  is 3.11.0–3.13.x; 3.13 servers negotiate the band-9 driver and use the
  semantic profile `typedb-3.13.6/v1`. Generated packages on that profile
  connect to exactly TypeDB 3.13.6. TypeDB 3.14 and newer are refused. A
  connection whose band-8 discovery probe finds a 3.13 server reconnects
  on band 9 instead of refusing it.
- Connected migrations (`migration apply`, `verify`, `adopt`, and
  `rollback`) run on TypeDB 3.13.6 with the workspace profile
  `typedb-3.13.6/v1`. Each profile runs on exactly one server:
  `typedb-3.12.1/v1` on 3.12.3 and `typedb-3.13.6/v1` on 3.13.6; any other
  pair is refused with `migration_typedb_server_version_unsupported`, which
  names the server the profile expects, and any other profile with
  `migration_typedb_semantic_profile_unsupported` before credentials or the
  filesystem are touched. An existing 3.12 history moves to the new profile
  with `migration upgrade-profile --to typedb-3.13.6/v1` (below).
  `require_supported_migration_server_for_profile`,
  `require_supported_migration_profile`, and `migration_server_for_profile`
  in `type_bridge_schema_migration_typedb` expose the pairing.
- `type-bridge migration upgrade-profile --environment <env> --to
  typedb-3.13.6/v1` moves a migration history to a newer TypeDB line. After
  the databases are moved to the new server and
  `compatibility.semantic-profile` names the new profile, it writes one
  zero-operation profile bridge manifest and records it in that
  environment's ledger. It requires the ledger at the history head and the
  live schema unchanged (`migration_upgrade_profile_live_drift`), is
  idempotent, and cannot be rolled back (`migration_rollback_profile_bridge`).
  `migration make`, `plan`, `apply`, and `verify` on a history still on the
  older profile refuse with `migration_history_profile_upgrade_required` and
  print the command to run. A bridged history also replays into a new,
  empty database on the newer server: `migration apply` applies the older
  migrations under their own profile, the bridge as a profile flip, then
  the newer ones, all verified. Older-profile migrations are refused
  anywhere else.
- `typebridge.query-plan/v3`, an open canonical plan format for one typed
  TypeQL pipeline: an optional match with comparisons and `let` values
  (typed arithmetic and builtin expressions, checked against TypeDB numeric
  rules), bounded `given` input rows, `insert`, `put`, `update` and
  `delete` write stages, and a read (`Rows`, `Count`, `Exists`) or write
  operation. A plan is validated against schema authority (write targets,
  concrete types, ownerships, roles, key immutability, binding lifetimes).
  Rust owns the canonical bytes and every SDK calls it, so one program has
  the same bytes in every language; released V2 read plans lift into V3
  without changing their representation. The format, its capabilities and
  the staged envelope are specified in the Query-plan V3 reference.
- `query-plan/v3` match stages accept an `iid` pattern that identifies an
  already typed entity or relation binding by its canonical IID
  (`query.pattern.iid`).
- `query-plan/v3` gains a terminal `fetch` stage that answers a thing's
  hydration document (IID, exact type, owned attributes, and the players of
  listed roles) in the same pipeline (`query.fetch.thing`, not yet
  advertised by proxies).
- `query-plan/v3` gains an `attach` write stage that adds an ownership
  value or a role player to an already bound thing, keeping the existing
  ones (`query.write.attach`, not yet advertised by proxies).
- Conditional writes in one transaction. A `query-plan/v3` write plan puts
  its checks (`where` comparisons, `let` values) and its writes in one
  TypeQL pipeline, and a staged transaction commits all its staged plans
  atomically: a failing plan stores nothing, and a lost race is a typed
  conflict failure (Python `CommitConflict`) to rerun when `retry_safe` is
  true. A condition that matches nothing is not an error: the commit
  succeeds and the plan answers `Matched(0)`, so check the answer. See
  [Concurrency and conditional writes](docs/guide/concurrency.md) for the
  purchase example in every SDK, and
  [Checkout: a whole cart in one query](docs/guide/checkout.md) for a cart
  whose stock checks, total, balance check and writes are one plan (#253).
- `query-plan/v3` delete stages gain `DeleteItem::Players { relation, role }`,
  which removes every player of a role, so a relation update can clear a
  role and attach its new players in one plan. `DeleteItem`, `AttachItem`
  and `Stage` are `non_exhaustive`.
- Rust staged transactions run `query-plan/v3` programs and typed reads.
  `Transaction::stage_plan` lowers a plan to one provider query when it is
  staged and resolves to a `PlanAnswer` (`Rows`, `Count`, `Exists` or
  `Matched`) only after the commit succeeds; plan inputs need the TypeDB
  3.12+ `given` stage. `Transaction::stage_match` stages a validated typed
  read, including in a `Write` transaction, where it sees the writes staged
  before it. Staged reads honour the transaction's answer limits, deadline
  and cancellation. A `Schema` transaction refuses both with
  `borrowed_target_not_read_only`.
- The Rust SDK builds typed `query-plan/v3` programs and stages them.
  `type_bridge::plan::Plan::builder()` declares things (`exact`,
  `subtypes`), field values (`field`), inputs and input rows (`input`,
  `row`), comparisons (`where_`), role links (`links`) and `let` values
  from generated model, field and role tokens, then `update`, `insert`,
  `put` and `delete` writes; `build(&SCHEMA)` validates it against the
  generated package. `Database::transaction(TransactionOptions)` returns
  `type_bridge::staged::Transaction` with `stage`, `commit`, `rollback`
  and `close`; nothing opens before `commit`.
  `ProxyDatabase::transaction` returns the same type, and commit and
  pending-answer errors convert into `type_bridge::Error`. The rules that
  number handles, order terms and name variables live in the contract's
  `query_plan::v3::PlanBuilder`, so a program has one canonical encoding.
- Python builds the same plans with `type_bridge.plan.Plan.builder()`
  (`where_`, `let_`, and otherwise the Rust names in snake_case) from
  generated model, field and role tokens; `build(schema_authority())`
  validates it, and generated Python packages export `schema_authority()`.
  `Database.staged_transaction(kind=None, *, commit_on_exit=True)` and
  `RustDatabase.staged_transaction` open a direct staged transaction beside
  the released `transaction()`; it and `ProxyConnection.transaction` stage
  built plans and answer typed
  `Rows`, `Count`, `Exists` or `Matched` values from `Pending.result()`.
- TypeScript builds the same plans with `Plan.builder()` from
  `@type-bridge/node` (`exact`, `subtypes`, `field`, `input`,
  `optionalInput`, `where`, `links`, `let`, `update`, `updatePlayer`,
  `insert`, `put`, `delete`, `deleteField`, `deletePlayer`, `row`,
  `returning`, `count`, `exists`, then `build(authority)`) from generated
  model, field and role tokens; a token of another model is a type error.
  `RustDatabase.stagedTransaction(kind)` opens a direct staged transaction
  with `stage(plan)`, `commit`, `rollback`, `close`, and an async
  dispose that closes without
  committing (`await using`). Generated packages export `schemaAuthority()`.
  `RustDatabase.transaction(kind)` keeps its released eager context.
- C ABI 1.7, a strict superset of 1.6: every 1.6 symbol keeps its
  behaviour. It adds:
  - staged transactions over `query-plan/v3` plans:
    `type_bridge_plan_v3_decode` (canonical plan bytes under declared
    schema bytes), `type_bridge_database_transaction`,
    `type_bridge_proxy_connection_transaction`,
    `type_bridge_staged_transaction_{stage,commit,rollback,close}` and
    `type_bridge_pending_answer`. As in the other SDKs, the handle is a
    reusable logical transaction: commit and rollback take it by pointer
    and keep it usable, and `close` is the only release;
  - the plan builder (`type_bridge_plan_builder_*`), which forwards to the
    core builder, so a C program has the same plan bytes as any other SDK;
  - `type_bridge_execution_diagnostics_failure_get_v1`, which reads a typed
    failure (outcome, phase, reason, lock kind, annotation, `retry_safe`,
    staged `op_index`, provider code) into
    `type_bridge_execution_failure_v1_t`;
  - `type_bridge_write_transaction_rollback_keep`;
  - the `TYPE_BRIDGE_DEPRECATED(msg)` header macro, not yet applied.

  Schema package descriptors of ABI 1.6 and 1.7 are both accepted. The
  installed CMake package reports ABI 1.7.0 and accepts 1.6 and 1.7
  requests, `EXACT` included, so `find_package(TypeBridge 1.6.0 EXACT)`
  keeps resolving and `find_package(TypeBridge 1.7)` requires the new
  minor. pkg-config keeps `Version: 1.6.0` for exact pins and provides
  `type-bridge-abi = 1.7.0` (`Requires: type-bridge-abi >= 1.7.0`).
- Staged transactions cross the proxy. `ProxyDatabase::transaction`
  (Rust), `ProxyConnection.transaction(kind)` (Python and TypeScript) and
  `type_bridge_proxy_connection_transaction` (C) return the same staged
  transaction: commit sends every staged plan in one
  `typebridge.query-remote-request/v3` envelope to `POST /v3/staged`,
  verifies the signed reply, and resolves the answers and typed failures
  direct execution gives. The server keeps no replies: a lost or
  unverifiable reply is `commit_outcome_unknown`, as a lost direct commit
  is, and the application reads the database to learn whether it applied.
  The server runs each request at most once; resent bytes are refused, as
  `commit_outcome_unknown` for a write. Only plans stage over the proxy; raw TypeQL and `stage_match` are refused
  with `staged_proxy_unsupported`.
- The TypeBridge server runs staged `query-plan/v3` transactions at
  `POST /v3/staged` and advertises them at `GET /v3/capabilities`. Every
  configured interceptor must declare `supports_v3`, or each V3 request is
  refused with `query_remote_policy_rejected`. A write transaction needs an
  interceptor to vouch for the caller through `on_v3_write_authority`,
  unless `[v2] allow_unauthenticated_staged_writes = true` (default
  `false`); otherwise it is refused with `staged_write_not_authorized`.
- Server interceptors can authorize each staged plan with `on_v3_plan`,
  which sees a redacted `V3PolicyPlan` (capabilities, touched types,
  operation, writes; input rows only when `wants_v3_plan_rows` opts in) and
  refuses the whole request before anything is reserved or opened, and can
  observe each staged transaction's outcome with `on_v3_commit`
  (`V3CommitOutcome`: committed, code, commit certainty, typed failure).
  Both default to no-ops.
- Typed provider failures. Every query and commit failure is classified
  once, from TypeDB's error code and fixed message text, into a value-free
  `Failure`: `Rejected` (definitely not stored, with phase `query` or
  `commit`, a reason, and the staged `op_index`) or `Indeterminate` (the
  commit may have applied). Reasons are a conflict with its lock kind
  (`exclusive`, `require_deleted_key`, `deleting_required_key`,
  `unknown`), cardinality, uniqueness, a constraint with its annotation, or
  another code. `retry_safe` says whether rerunning the whole transaction
  on a fresh snapshot is safe; an indeterminate commit must be reconciled
  first. The winner of a conflict is not reported: TypeDB does not expose
  it.
  - Rust: `error.failure()` on `type_bridge::Error` and the ORM, runtime
    and server errors, in the `type_bridge::failure` vocabulary.
  - Python: an immutable `error.failure` (`phase`, `reason`, `lock_kind`,
    `annotation`, `op_index`, `retry_safe`, `code`). Commit errors raise
    `type_bridge.CommitRejected`, its subclass `CommitConflict`, or
    `CommitOutcomeUnknown`, all `RuntimeError` subclasses, from released
    and staged commits alike; staged pending answers that observe the
    commit outcome raise the same class, while staged query-phase failures
    keep `MatchRequestError`.
  - TypeScript: readonly `failure` on `QueryV2Error`.
  - C: ABI 1.6 keeps its statuses (`TYPE_BRIDGE_STATUS_EXECUTION_FAILED`,
    `TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN`), now chosen from the
    typed outcome, and its released detail set; ABI 1.7 reads the failure
    through its accessor.
  - Server: HTTP `error.details` carry the failure.

  Diagnostics keep their released codes and add the details `retry_safe`,
  `code`, `rejection`, `lock_kind` and `annotation`.
- One connection, direct or proxy, chosen by configuration, in every
  language; the same query program runs on either and returns the same
  results and refusals. A proxy connection uses a built-in HTTP route to a
  TypeBridge server's `/v2/capabilities` and `/v2/query` over plaintext or
  TLS (native roots or a custom root bundle), with optional request headers
  such as `Authorization` and an optionally pinned advertisement; it follows
  no redirects and ignores proxy environment variables. Every proxy
  connection takes an answer-limit ceiling.
  - Rust: `SchemaPackage::connect(policy)` with
    `ProxyConnectionPolicy::new(ProxyEndpoint::new(url))` (`TlsPolicy`), or
    `ProxyConnectionPolicy::with_exchange` for a host-owned `ProxyExchange`.
  - Python: `connect_proxy(endpoint, ...)`, or
    `ExchangeConnection(advertisement, exchange, *, answer_limits=None)` for a
    host-owned exchange; pass either to `QuerySession` or `Model.query`. The
    native `ProxyConnection` behind it has `execute_*_proxy` terminals.
  - TypeScript: `connectProxy(endpoint, options)` resolves to a
    `ProxyConnection`, and `new ExchangeConnection(advertisement, exchange,
    { answerLimits })` is the host-owned exchange; pass either to
    `QuerySession`.
  - C: `type_bridge_proxy_connection_open_v1` opens a synchronous connection
    from `type_bridge_proxy_connection_options_v1_t` (endpoint, TLS mode and
    custom root, headers, pinned advertisement, connection and answer
    limits), and `type_bridge_proxy_query_execute_v1` runs a terminal on it
    with the same arguments and result family as
    `type_bridge_database_query_execute_v1`. Generated C packages emit
    `{prefix}_proxy_query_execute_{kind}`. The remote context stays as the
    exchange extension point for hosts that own the route. These entry
    points and types are new in ABI 1.7; the 2.2.6 (ABI 1.6) header does
    not declare them. Generated packages that call them carry an ABI 1.7
    descriptor, and their CMake and pkg-config files require ABI 1.7
    (`find_package(TypeBridge 1.7.0 EXACT)`, `type-bridge-abi >= 1.7.0`),
    so a 2.2.6 runtime is refused at build time.
- Configurable query limits. `QueryLimits` replaces the fixed ceilings on a
  query's encoded size, nesting depth, and structure, and a session can lower
  or raise them, including plans larger than 16 MiB. Python, TypeScript/Node,
  and Rust sessions accept it (`query_limits`, `queryLimits`,
  `with_query_limits`); C ABI 1.7 adds
  `type_bridge_query_limit_override_v1_t` and
  `type_bridge_query_session_open_with_limits_v1`. Defaults are unchanged.
- Remote executors advertise the query limits and answer ceilings they
  enforce. A client holds a request to the stricter of its own and the
  advertised limits, refuses a query limit before sending, and asks for no
  more answer than was advertised. The standalone server reads
  `[v2.query_limits]` and `[v2.answer_limits]`.
- Configurable answer limits. How much a query may return is one policy,
  `QueryExecutionResourceLimits`, on both transports. A caller may raise a
  dimension as well as tighten it: more than its transport's default can be
  returned when the session, and through a proxy the executor too, are
  configured for it. Only `timeout_milliseconds` (one day) and `statements`
  (3) have a supported maximum; a value past it is refused by name.
- Query-limit and answer-limit refusals report `limit`, `maximum`, and
  `source` (`default`, `configured`, or `advertised`).
- `type_bridge_core.DEFAULT_DIRECT_QUERY_*` and
  `type_bridge_core.DEFAULT_PROXY_QUERY_*` (`TIMEOUT_MILLISECONDS`, `ITEMS`,
  `BYTES`, `GRAPH_NODES`, `ATTRIBUTE_VALUES`, `COLLECTION_MEMBERS`,
  `ROLE_PLAYERS`, `STATEMENTS`), and the same names on the native Node
  module: the answer-limit defaults of each transport, read from the Rust
  core. The TypeScript package no longer carries its own copies of
  these defaults or of the codec byte ceilings; an omitted
  `QueryExecutionResourceLimits` dimension takes the core default in every
  language.
- `type_bridge_core.InvalidQueryRequestError`, a subclass of both
  `MatchRequestError` and `ValueError`, for the query refusals 2.2 raised as
  `ValueError` (codes `zero_window_limit`, `window_overflow`,
  `selection_cap_exceeded`, `empty_reducers`, `reducer_cap_exceeded`,
  `field_group_tuple_cap_exceeded`, `reachable_bounds`,
  `reachable_depth_limit`), so `except ValueError` still catches them. Python
  exception `details` keep `int` counts; only the JSON form uses strings.
- `type_bridge_core.canonical_enum_spelling(kind, value)` and the native
  Node `canonicalEnumSpelling(kind, value)`: check a spelling against the
  core enum named by `kind` and return its canonical spelling (`exact`
  becomes `eq`). Generated Python owner lookups (`has()`, `owners()`) use
  it instead of their own list. The cases in
  `tests/contracts/enum-spellings.json` are checked in Rust, Python, and
  Node; C checks that its integer constants spell the same enums.
- The core's TypeQL compiler renders any single legacy node:
  `QueryCompiler::try_compile_node` over the new `ast::QueryNode`, and a raw
  fetch entry `ast::FetchItem::Raw`. The String-returning `compile_node`,
  `compile_pattern`, `compile_statement`, `compile_constraint`, and
  `compile_value` are public for bridging only and deprecated on arrival
  (see Deprecated). Python's native `QueryCompiler.compile_node(dict)` takes
  the tagged node form.
- `type_bridge_core.blocking(obj)`: a blocking view of an object with
  coroutine methods, such as a generated session, for code without an event
  loop.
- A `complete` row cardinality in the request model and the V2 plan: every
  distinct selected row, or a refusal when there are more than the limit. It
  needs no order and no unique key. Plans that use it require the new
  `query.operation.complete-rows` capability, which an executor older than
  this release does not advertise.
- The pipeline stages emit field-free `tracing` spans a subscriber can
  time: `tb.orm.plan` (plan build and staging), `tb.query.compile`
  (lowering and rendering), `tb.runtime.execute`, `tb.commit` and
  `tb.decode`. They record no query text or values; with no subscriber a
  span costs one callsite check.

### Changed

- A successful rollback keeps the transaction usable: the writes are
  discarded, and more work can run and be committed on the same
  transaction until `close()`. This holds for Python and TypeScript
  transaction contexts (a Python `with` block commits work done after an
  explicit rollback when it exits normally) and for the staged transaction
  in every SDK. Rust `WriteTransaction::rollback(self)` and C ABI 1.6
  `type_bridge_write_transaction_rollback` still consume the transaction;
  use the new `WriteTransaction::rollback_keep(&mut self)` and ABI 1.7
  `type_bridge_write_transaction_rollback_keep` to keep it.
- TypeDB-origin errors now expose a bracketed code and fixed description instead
  of provider prose, including ordinary SDK errors, debug output, HTTP messages,
  migration diagnostics and Rust source chains. Existing exception ancestry,
  error variants, HTTP statuses and C ABI 1.6 statuses are preserved. Query values,
  credentials and endpoint text are excluded. Locally authored validation and
  application transport errors retain their existing messages.
- TypeDB transport failures keep a fixed failure kind and the operation name.
- A close failure after a successful commit is logged and no longer reported
  as an error: the write is durable, and reporting failure invited duplicate
  retries.
- Schema generation, TOML conversion, migration statements, V2 read plans,
  local functions, bounded fetch lists and prepared control reads render
  through the official TypeQL AST. Whitespace, stage separators, block
  indentation, capability commas, fetch objects and numeric spelling follow
  its plain display form; plan bytes and ordered given rows are unchanged.
  Snapshots, migration sources, carried queries, caller-owned function bodies
  and checksums keep their original bytes; new artifacts hash their new
  rendered bytes. Updates use the TypeQL 3 equality constraint.
- Active schema and query parsers use the official grammar and refuse
  unofficial syntax or constructs legacy nodes cannot hold; empty legacy input
  still parses to an empty clause list. The deprecated archive reader keeps
  released inputs until 3.0. Checked lowering refuses non-`Has` relation
  attributes and ownership deletes whose attribute type it cannot retain.
- Retained Python schema, migration, CRUD and query helpers pass typed
  metadata to Rust for rendering; their signatures are unchanged.
- TOML function bodies the official parser rejects report
  `MalformedFunctionBody`.
- Ordered ownership and role lists in live schemas are read through the
  official AST. List drift reports `migration_typedb_observation_no_candidate_match`
  instead of `migration_typedb_export_invalid`, while refusing the migration.
- The published `type-bridge-orm` and `type-bridge-schema-compat` crates pin
  `typeql =3.13.4` (was `=3.12.0`).
- Generated manager writes that go through the projected executor run as
  `query-plan/v3` write plans; the next entries describe them. Where they
  go through it:
  - Rust SDK: single insert, put, update and delete in every generated
    package; batches (`*_many`) only in packages generated with ordered
    collections (projection handler version 2).
  - C SDK: every single write and batch in every package; C has no handler
    gate.
  - Python and TypeScript/Node: single writes and batches only in packages
    generated with ordered collections (handler version 2). A TypeScript
    single `delete` keeps the released path in every package.
  - The exceptions each entry names (ordered models, relation puts) keep
    the released path inside the executor.

  Packages generated without ordered collections carry handler version 1,
  and the handler version is the package's behaviour version. In 2.3 those
  packages keep the released write path in Python and TypeScript (every
  write) and for Rust batches, because routing them would change error
  classes, rollback-only latching and batch limits without a regeneration.
  Routing them to plans is a later opt-in (a handler bump on regeneration,
  or 3.0).
- A projected relation insert resolves its role-player references inside
  the write: each reference is an exact `isa!` match, or a disjunction over
  the concrete candidate types, in the insert's own pipeline, so no lookup
  query runs first. A reference that matches nothing still fails with
  `provider_identity_cardinality_invalid` and writes nothing. A polymorphic
  reference that matches several things, and two references of one role
  that resolve to one player (`duplicate_resolved_role_player`), are now
  refused after the write instead of before it.
- A projected entity `put` with a key value is one write: it puts the key
  on exactly the declared type, clears the non-key fields the input omits
  and updates the given ones in the same pipeline, so no key lookup runs
  first. A multi-valued field it gives is emptied and its values attached
  in the same plan. A put on a model with an ordered field, and every
  relation put, still look the key up first.
- Projected entity insert, update and delete, and relation update and
  delete, are each one write plan; inserts and updates answer their own
  hydration document, so no read-back follows. Updates keep the complete
  replacement: every non-key field (and, for a relation, every role) is
  cleared and the given values and players attached, references resolved
  in the same plan. Inserts and updates on models with ordered fields or
  roles, and relation updates without players, keep the released path;
  every delete that reaches the executor runs as a plan. For the Rust SDK
  single insert, provider answers that do not describe exactly one
  canonical thing now report `missing_post_write_row`,
  `provider_identity_cardinality_invalid` or `provider_identity_mismatch`
  instead of `invalid_provider_evidence`.
- When a projected insert, update, keyed put or delete (entity or
  relation) fails after its write plan was dispatched (including
  hydration), a borrowed transaction is now rollback-only. A plan that
  could not be lowered reached no provider and latches nothing.
- A projected relation insert or keyed entity put hydrates its result from
  the write's own fetch, so one query does the whole call and no read-back
  follows it. If that answer names two relations, the call fails with
  `provider_identity_cardinality_invalid` (the write made two) instead of the
  read-back's `provider_hydration_failed`.
- In Python packages generated with ordered collections (handler version
  2), a generated model's single delete goes through the projected
  executor, as one `query-plan/v3` delete plan, like its batch deletes.
  Packages generated without ordered collections keep the released delete
  path. An absent thing is still a successful no-op on both paths.
- A projected batch write (Rust, Python and TypeScript batches in packages
  generated with ordered collections; every C batch) runs each
  stage as one statement over all its rows and splits only past the
  limits: contiguous, ordered chunks of at most 4,096 rows within the
  32 MiB envelope less the plan bytes, fired on the same transaction, so a
  split batch stays all-or-nothing. Every binding and the proxy split a
  batch the same way. Before, a batch past those limits could not be sent;
  a single row too large for any chunk keeps the `batch_statement_limit`
  refusal. Batches in packages generated without ordered collections
  (Python, TypeScript, Rust) keep the released path and its limits.
- Migration lease acquisition is one conditional write. A concurrent
  acquirer that commits between this acquirer's read and write now fails it
  with `migration_execution_stale_fence` instead of letting it silently take
  the newer fence.
- Band 9 runs on the official Rust `typedb-driver` 3.13.6 (with
  `typedb-protocol` 3.13.4), up from 3.12.3. It serves TypeDB 3.12 and 3.13
  servers (band 8 does not serve 3.13) and includes upstream's fetch-kind
  decoding fix. The release pin check now also fails when crates.io publishes
  a stable driver on a newer minor line.
- TypeDB 3.13.6 is the recommended server, the V2 conformance baseline, and
  the default image in `docker-compose.yml`, `docker-compose.proxy.yml`, and
  `test.sh`. The installation guide lists the TypeDB window of every
  TypeBridge release and recommends the newest supported TypeDB. New
  workspaces and the shipped examples use the semantic profile
  `typedb-3.13.6/v1`; existing workspaces keep the profile they declare. The
  CLI `--version` output lists `typedb-3.13.6/v1` among its semantic profiles.
- The Python `typedb-driver` extra accepts `>=3.11,<3.14`, and
  `>=3.12.3,<3.14` on CPython 3.14. CPython 3.14 remediation messages name
  the 3.13 driver line.
- Answer-limit defaults are per transport. A direct session keeps the 2.2
  values: 100,000 items, 64 MiB, 1,000,000 graph nodes, 4,000,000 attribute
  values, 1,000,000 collection members and role players, 30 seconds, and 3
  statements. Proxy connections and the server use the wire limits, as in
  2.2: 65,536 items, graph nodes, attribute values, collection members, and
  role players, and 32 MiB. One constructor chooses between them:
  `QueryExecutionResourceLimits::default_for(AnswerTransport)`; `Default` is
  the direct policy. An answer between the two defaults is returned direct and
  refused through a proxy as a wire limit (`limit` `items` or `bytes`,
  `source` `default`).
  - C: a direct database, transaction, call, or batch without a limits
    descriptor now gets the direct defaults, looser than 2.2's 65,536
    items; a proxy connection or remote context gets the proxy defaults. ABI
    1.7 adds `TYPE_BRIDGE_QUERY_DIRECT_DEFAULT_*` and
    `TYPE_BRIDGE_QUERY_PROXY_DEFAULT_*`; the released
    `TYPE_BRIDGE_QUERY_DEFAULT_*` keep their 2.2 values.
  - Node: `ProxyConnection.answerLimits` reports the connection's ceiling,
    as Python's `answer_limits` does.
- C database, read-transaction, and proxy executes run through the Rust
  query target that the other SDKs use, and the C remote context (the
  caller-owned exchange) prepares requests through the Rust proxy
  connection, so a connection's answer limits bind them the same way. The
  header no longer describes limit values as clamped: they are kept, and a
  value above its maximum is refused.
- A generated package runs direct queries on the executor a proxy uses. Each
  request is adapted to a V2 plan under the package's embedded schema
  authority, so the same query is accepted or refused the same way direct and
  remote. The second selected-row executor is removed.
- Generated manager `all` and `first` run as complete fetches on the same
  executor. Results and the `manager_first_identity_not_unique` refusal are
  unchanged.
- A hydration graph and a row sequence in a reply are no longer capped at
  65,536 by the container; the caller's budget bounds them.
- `selected_slots` validation messages no longer spell the number sixteen;
  the ceiling is reported in the `maximum` detail.
- Python's raw builders render TypeQL through the Rust core only. Raw
  `Query`/`QueryBuilder`, expressions, CRUD patterns, `to_insert_query`, and
  `QueryCompiler.compile`/`compile_batch` send every node (clause, pattern,
  statement, constraint, value, raw fetch string) to the core; the Python
  renderer and its silent fallback are gone, and a node the core cannot
  decode raises `ValueError`. Output is unchanged except:
  - a `str` literal with a non-string declared value type
    (`LiteralValue("2024-01-01", "date")`) renders unquoted in a pattern,
    statement, constraint, or value compiled on its own, as it already did
    inside a clause;
  - a small double whose Python form has a negative exponent renders
    positionally (`0.00001`, was `1e-05`) where Python rendered it;
  - an integer outside the signed 64-bit range and a non-finite double have
    no TypeQL literal and raise `ValueError` (they were rendered as a quoted
    string or `nan`).
- A generated Rust package verifies its embedded plan authority once per
  process instead of on every plan `build` (3.4 to 9 ms per plan before).
  A package that fails verification still fails every build.

### Deprecated

Unless an entry says otherwise, each name below keeps working until it is
removed in 3.0; the deprecated aliases build their replacement. 2.2 remote
terminals were already awaited, so 2.2 remote-session code runs unchanged.

The released transaction entry points (Python `Database.transaction()`,
TypeScript `RustDatabase.transaction()`, Rust `ReadTransaction` and
`WriteTransaction`, the C ABI 1.6 functions) and the generated managers'
write paths are not deprecated in 2.3: the staged transaction does not yet
carry managers or typed queries.

- TypeDB 3.11 support is deprecated in 2.3.0 and removed in 2.4.0. 2.3 still
  runs queries and CRUD on 3.11 servers; move to TypeDB 3.12 or 3.13 (3.13.6
  recommended) before upgrading to 2.4.
- Python `update_with(func)` on filtered queries and generated managers is
  deprecated since 2.3.0 for removal in 3.0 and emits a
  `DeprecationWarning`. It runs a host callback over rows it read; compute
  the new value with `let_()` in an update plan and stage it in a
  transaction instead (see the typed-queries guide).
- Python `type_bridge.session.Transaction`, the direct-driver transaction
  wrapper, emits a `DeprecationWarning`; use `Database.transaction()`.
- Rust String schema-generation and fragment helpers (the ORM's
  `schema::generator` functions such as `generate_define_block`,
  `attribute_definition` and `card_annotation`) are deprecated since 2.3.0
  for removal in 3.0. Use checked `SchemaInfo::to_typeql` or adapter
  builders. Python schema generation propagates checked errors as `ValueError`.
- Legacy query nodes and String-returning compiler methods are deprecated
  since 2.3.0 for removal in 3.0: the `ast` types (`Clause`, `Pattern`,
  `Statement`, `Constraint`, `Value`, `FetchItem`, `QueryNode`, and their
  parts) and `QueryCompiler::compile`, `compile_node`, `compile_clause`,
  `compile_pattern`, `compile_statement`, `compile_constraint` and
  `compile_value`. Use generated typed query plans, or
  `try_compile` / `try_compile_node`, which return `compiler::TqlError`, when
  bridging legacy nodes. Python `QueryCompiler.compile`, `compile_clause_body`,
  `compile_batch` and `parse_typeql_query` emit `DeprecationWarning`;
  type-bridge's own helpers do not.
- The frozen schema archive reader is deprecated since 2.3.0 for removal in
  3.0: Python `type_bridge_core._ArchivedTypeSchema.from_typeql` emits a
  `DeprecationWarning`, and Rust `type-bridge-core-lib`
  `_parser::parse_typeql` and `_schema::TypeSchema::from_typeql` are
  `#[deprecated]`. Use Split-YAML schema authority.
- Generated Python packages (each constructor emits a
  `DeprecationWarning`):
  - `RemoteQuerySession(advertisement, exchange, limits, *, cancellation=None)`
    is a `QuerySession` subclass that only builds
    `QuerySession(ExchangeConnection(advertisement, exchange),
    resources=limits, cancellation=cancellation)`.
  - `RemoteQueryLimits(max_items=..., max_bytes=...,
    max_collection_members=..., max_graph_nodes=..., max_attribute_values=...,
    max_role_players=..., deadline_ms=None)` returns a
    `QueryExecutionResourceLimits` (`items=`, `bytes=`, ...,
    `timeout_milliseconds=`); `isinstance(limits, RemoteQueryLimits)` still
    holds, but read the new field names (`limits.items`, not
    `limits.max_items`).
  - `RemoteQuery` is `Query`; `RemoteGroupedQuery` is `GroupedQuery`.
- Generated TypeScript packages (`@deprecated` in the declarations):
  - `new RemoteQuerySession(advertisement, exchange, limits, cancellation?)`
    is a `QuerySession` subclass that only builds
    `new QuerySession(new ExchangeConnection(advertisement, exchange),
    { resources, cancellation })`.
  - `RemoteQueryLimits` is the 2.2 shape `{ maxItems, maxBytes,
    maxCollectionMembers, maxGraphNodes, maxAttributeValues, maxRolePlayers,
    deadlineMs? }` or a `QueryExecutionResourceLimits`;
    `RemoteQuerySession` converts the former. Use
    `QueryExecutionResourceLimits`.
  - `RemoteQuery` is `Query`, `RemoteGroupedQuery` is `GroupedQuery`, and
    `RemoteQueryExchange` is the `ExchangeConnection` exchange callback type.
- Rust (`#[deprecated]`):
  - `SchemaLoweringProfileFingerprint::compute(bytes)` scopes the
    fingerprint to the TypeDB 3.12.1 lowering profile, as in 2.2. Use
    `compute_for_profile(profile_id, bytes)`.
  - `SchemaLoweringBinding::current(capabilities)` binds the TypeDB 3.12.1
    lowering profile, as in 2.2. Use
    `SchemaLoweringBinding::for_semantic_profile` or `for_context`, which
    select the registry of the profile in use.
  - `RemoteDatabase<S>` is `ProxyDatabase<S>`.
  - `RemoteQueryTransport` is the 2.2 trait; every implementation is a
    `ProxyExchange`. Implement `ProxyExchange`.
  - `RemoteConnectionOptions::generated(limits, transport)` returns
    `ProxyConnectionPolicy::with_exchange(transport).answer_limits(limits)`,
    and `RemoteConnectionOptions::new(scope, profile, limits, transport)`
    adds `.authority(scope, profile)`. `RemoteConnectionOptions` itself is
    only these constructors, because `ProxyConnectionPolicy::new` now takes
    a `ProxyEndpoint`; name `ProxyConnectionPolicy` in type positions.
  - `RemoteQueryLimits::new(max_items, max_bytes, max_collection_members,
    max_graph_nodes, max_attribute_values, max_role_players)` with
    `.deadline_ms(ms)` converts into `QueryExecutionResourceLimits` with
    the matching fields, the proxy default statements, and the proxy
    default timeout unless `deadline_ms` sets one. Use
    `QueryExecutionResourceLimits`.
  - `DirectTls` is `TlsPolicy` (`type_bridge`, `type_bridge_orm`, and
    `type_bridge_orm::session`).
  - `MAX_QUERY_ITEMS`, `MAX_QUERY_BYTES`, `MAX_QUERY_GRAPH_NODES`,
    `MAX_QUERY_ATTRIBUTE_VALUES`, `MAX_QUERY_COLLECTION_MEMBERS`, and
    `MAX_QUERY_ROLE_PLAYERS` (`type_bridge` and `type_bridge_orm`) equal the
    matching `DEFAULT_PROXY_QUERY_*`, their 2.2 values.
  - `type_bridge_schema_migration_typedb::require_supported_migration_server`
    still requires exactly TypeDB 3.12.3, the `typedb-3.12.1/v1` server. Use
    `require_supported_migration_server_for_profile`.
  - `type_bridge_orm::Transaction` and `type_bridge_orm::session::Transaction`
    are `OwnedTransaction`; name `OwnedTransaction`. In 3.0 the staged
    transaction takes the session-level `Transaction` name.
  - `DriverBackend::open_schema_fenced_read_transaction`, the custom backend
    schema-fence hook; use the core transaction options.

### Fixed

- Generated entity models' `insert_many` (Python, Node) sends one batched
  insert again on TypeDB 3.12+, instead of one query per row (regression
  since 2.1.0).
- `Transaction::stage_plan` refuses a `query-plan/v3` program lifted from a
  V2 plan that keeps its filter or model terminal as compatibility evidence
  (`query_plan_compatibility_unsupported`), instead of running it without
  the filter and answering unfiltered rows.
- Legacy query compilation no longer emits TypeQL that the TypeQL 3 parser
  rejects: attribute values render as one `isa` constraint instead of
  `$a isa T; $a "v"`, keyed wildcards as fetch objects, zero-argument `count`
  as a reducer, and optional blocks parse back as `try`. Decimals keep exact
  digits and fetch keys are escaped.
- Deprecated String compile and schema helpers return empty output for structured
  shapes the official AST rejects, instead of invalid TypeQL. Python
  `QueryCompiler.compile` and the server pipeline raise on non-`Has` relation
  attributes that earlier releases silently dropped.
- Python `compile_batch(..., "match")` terminates each pattern with a
  semicolon, correcting batches rejected by TypeDB with TQL03.
- Native schema migrations preserve ordered ownership and role list markers,
  including annotations, specialisations and removals, preventing scalar drift.
- Backfill count queries retain unrelated negative filters and accept equivalent
  compact carried statements, correcting overstated matched/skipped totals.
- Structured migration tuple functions emit comma-separated return types,
  correcting headers rejected with TQL03. Ordered role specialisations emit
  matching list markers on the parent, correcting invalid `as` clauses.
- TOML `long`/`int` and `bool` aliases now emit TypeDB builtin `integer`
  and `boolean` domains instead of unresolved type labels (SYR4).
- Schema generation omits unchanged inherited plays declarations on subtypes,
  correcting schemas rejected by TypeDB with SVL42. Introspection stores
  scoped role labels as local role names.
- TOML structs now use TypeQL 3 `struct name: field value type;` syntax.
  Schema introspection binds type labels with `label`, correcting the
  obsolete `type` constraint in ownership and role queries.
- Python and Node generated queries on a direct connection now run under
  the connection's answer limits (`answer_limits` / `answerLimits` given
  when connecting). They used only the session's own limits, so a session
  could return more, or run longer, than its connection allowed. Rust and
  C already applied the ceiling; every binding now shares one rule.
- Generated manager filters in every binding now stop at the connection
  ceiling's timeout. They tightened resources to the ceiling but kept the
  deadline captured before it.
- Repeated `where` clauses and chained `and`/`or` predicates build one flat
  conjunction or disjunction in every binding. A query with more than about
  thirty clauses used to nest past the canonical JSON depth of 64, so remote
  sessions refused it with `canonical_json_too_deep` and direct sessions ran
  it on a separate fallback path.

### Security

- Prebuilt distributions use rustls-webpki 0.103.16, which fixes
  RUSTSEC-2026-0382 (certificate verification could accept distrusted
  intermediates).
- No distribution bundles the webpki root store any more
  (RUSTSEC-2026-0381, distrusted emSign intermediates in webpki-roots).
  The HTTP version probe and the proxy client already trusted only the
  operating-system roots or the configured PEM bundle; they now reach
  HTTPS through their own rustls connector instead of ureq's `tls`
  feature, which linked webpki-roots.

### Tests and tooling

- SDK conformance test contracts are named by concern: queries, models,
  administration, serialization and artifacts. The sdk-v1 smoke report is
  folded into queries, and administration runs natively on each TypeDB profile.
- The `writes` SDK conformance suite runs its staged programs (the purchase,
  key constraints, and the shop checkout of `examples/shop`) in Python,
  TypeScript, Rust and C, directly and through the proxy, and checks that
  plan bytes, answers and stored state are identical, on TypeDB 3.13.6.
- The SDK conformance sets (`sdk-v1` to `sdk-v6`) run on TypeDB 3.12.3 and
  3.13.6 through a per-profile matrix: each set lists the expected server and
  fingerprints for every supported semantic profile, and a report set must
  share one profile.
- `./test.sh --typedb <line|all>` runs the live tier on one supported TypeDB
  line (3.11.5, 3.12.3, or 3.13.6; default 3.13.6), or on every line followed
  by the two-server profile-upgrade run. Each line runs under its own
  semantic profile.
- Generated live fixtures follow `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`
  (default `typedb-3.13.6/v1`) and require the exact server their profile
  names: 3.12.3 for `typedb-3.12.1/v1`, 3.13.6 for `typedb-3.13.6/v1`.
- Perf tracking groundwork: the `Perf` workflow runs the core and ORM micro
  benchmarks on pushes to master, nightly, on dispatch and on pull requests,
  and uploads Criterion wall times and gungraun instruction counts as one
  validated `perf-result/v1` file. Master, nightly and dispatch runs are
  stored on the `perf-data` branch, and the docs site charts that history
  at `/perf/`.
- The same `Perf` run records the Python binding benchmarks in
  `benchmarks/` (native query compilation, clause marshalling and
  validation through `type_bridge_core`) as `binding.python.*` metrics. The
  suite drops its pure-Python comparison benches and
  `benchmarks/run_benchmarks.py` with its TOML reports, and the `benchmark`
  pytest marker is gone: run `uv run pytest benchmarks --benchmark-only`.
- The `Perf` workflow also records build times, artifact sizes and
  test-suite durations, and compares base and head on pull requests. On
  master, nightly and dispatch runs it times the Rust SDK pipelines
  (insert, fetch by key and filtered, update, delete, a 1,000-row batch, a
  staged purchase, migration apply) against TypeDB 3.13.6 and draws each
  pipeline's stage medians on `/perf/`.

## [2.2.6] - 2026-10-16

### Fixed

- Commit failures report a definite abort only for TypeDB codes that prove the
  commit was rejected; other server failures now report unknown certainty, as
  transport failures already did, so callers no longer retry an unproven abort
  (#251).
- Invalid given-row values report the column and type without exposing
  the value or parser details.
- The local test harness validates every SDK report and comparison summary
  before logging SHA-256 evidence, and fails when validation fails.

## [2.2.5] - 2026-10-14

### Added

- `TypeDBClient::execute_classified` preserves commit-failure certainty and
  driver text, distinguishing rejected commits from indeterminate outcomes
  while retaining the existing `execute` error contract (#251).

### Fixed

- Write queries ending in `fetch` now return commit failures instead of
  returning documents for writes that were never stored (#252).

### Security

- Updated `quinn-proto` to 0.11.19 for RUSTSEC-2026-0338 through
  RUSTSEC-2026-0342, addressing memory-exhaustion and connection-ID
  retirement issues in QUIC handling.
- Updated `rustls` to 0.23.46 for RUSTSEC-2026-0346 through
  RUSTSEC-2026-0349, addressing TLS secrets in `Debug` output, a key
  exchange downgrade, certificate decompression memory use and data sent
  after ECH rejection.

## [2.2.4] - 2026-10-08

### Fixed

- Closing a transaction after a bounded query stops early no longer wedges
  the TypeDB server. Bounded queries asked the server to stream one answer
  per batch; with that prefetch, TypeDB 3.11 to 3.13 could deadlock while
  closing the paused stream whenever the driver's latency estimate rounded
  to 0 ms. The close then never completed, the transaction never timed out,
  and its database stayed "in use" until the server restarted. Bounded
  queries now request two answers per batch, which leaves room for the
  stream's trailing messages.
- Python batches running on several threads no longer leave the garbage
  collector disabled. Each batch disabled the collector and restored the
  state it had seen on entry, so batches ending out of order could turn
  collection back on mid-batch or leave it off for the rest of the process.
  The collector is now restored only when the last running batch ends.

## [2.2.3] - 2026-10-07

### Security

- Install Debian's fixed Bookworm PCRE2 (`10.42-1+deb12u2`) and Perl
  (`perl-base 5.36.0-7+deb12u4`) packages in the server image for both
  architectures, pinned by checksum. The pinned base image predates fixes
  for CVE-2026-103111, CVE-2026-13221, CVE-2026-42496, CVE-2026-8376,
  CVE-2026-42497, CVE-2026-48962, CVE-2026-57432, and CVE-2026-57433.

### Fixed

- Bounded projections sorted by a unique key now validate when they select
  mandatory single-valued fields, such as a `[1,1]` Double. The window-order
  proof derives each `[1,1]` attribute from its determined owner, and each
  player of a `[1,1]` role from its determined relation; a key it cannot
  use on its own, such as a Double, may sort alongside the keys that
  determine it. Optional, negated, and disjunctive patterns do not
  propagate, and a Double alone is still refused with
  `query_plan_window_order_not_total`. Plans that validated before keep
  their canonical bytes (#244).

## [2.2.2] - 2026-09-14

### Security

- Require rustls 0.23.45 and update resolved TLS dependencies to fix
  [RUSTSEC-2026-0285](https://rustsec.org/advisories/RUSTSEC-2026-0285),
  which rejects TLS 1.3 handshake messages crossing encryption levels.

### Fixed

- Avoid unused imports and empty function/struct re-exports in generated Rust
  for schemas containing attributes and entities without roles, functions, or
  structs. Pristine consumer test modules pass strict Clippy.

## [2.2.1] - 2026-09-14

### Fixed

- Add per-binding canonical type-name overrides through workspace `type-names`
  and Rust `ProjectionConfig`. Resolve generated model/reference collisions
  without changing database labels or semantic schema identity.
- Generate Rust validation checks on separate lines and emit Clippy-clean
  reference validation and collection encoding. Cover pristine generated
  consumer test modules under `-D warnings`.

## [2.2.0] - 2026-09-14

### Fixed

- Apply Debian's PCRE2 security update to both server-container architectures,
  fixing CVE-2026-86145 and CVE-2026-89161 with checksum-pinned packages.
- Fix generated TypeScript construction for unbounded roles and list fields by
  recognizing canonical `"unbounded"` cardinality metadata.
- Project model fields and roles that collide with runtime members to names with
  a trailing underscore, including the physical string key `name` as `name_`.
  Preserve schema identity and existing non-colliding names. Regenerate complete
  TypeScript packages after updating the generator and compatible runtime.

### C SDK and standalone CLI

- Release the standalone CLI and ABI 1.6 C shared runtime for Linux
  x86_64 on Ubuntu 24.04, with independent generated schema packages and
  complete V1–V6 application acceptance. Signed public artifacts passed
  independent provenance, installation, C17/C++17, and live-consumer checks.
- Add exact-source artifact verification and signed promotion to the GitHub
  release draft, preserving accepted archive bytes and supporting only
  absent-or-identical partial-upload recovery.
- Use TypeDB 3.12.3 for the exact connected migration baseline while retaining
  the canonical `typedb-3.12.1/v1` semantic profile.

## [2.1.0] - 2026-09-08

### Security and release reliability

- Forward-ported the patched PyO3 0.29.2 and dependency graph from the 2.0.2
  maintenance release, preserving the generated-only 2.1 boundary, abi3-py312
  and GIL-required semantics. CI and releases require fresh dependency audits.
- Pinned deterministic native license selection and the metadata-2.5-compatible
  PyPI publisher; validate facade metadata before cross-registry publication.

### Changed

- **Generated-only application bindings (#189)** - Split YAML plus
  `type-bridge schema generate` is now the sole active schema/model authoring
  path. Generated Python, TypeScript/Node, and Rust packages retain the
  supported CRUD, transaction, hook, query, reducer, local/remote, hydration,
  and diagnostic outcomes previously exercised through handwritten models.
  Python keeps the concise generated single-type manager API, including
  `Person.manager(db).put(...)` and lookup-suffixed `filter(...)` terminals.
- **TypeDB 3.11/3.12 support window** - Native packages now contain only bands
  8 and 9. Active TypeDB 3.8/3.10 support, provider sources, warning APIs,
  build features, matrices, and release inputs are removed; retired versions
  fail before data work.
- **Authoring cutover with recovery retained** - Handwritten Python/Node/Rust
  schema declarations, direct TOML generator routing, programmatic TypeQL
  model generation, and root Python/JSON migration authoring are removed.
  Read-only TOML conversion and archived migration loading, checksum
  verification, ledger import, snapshots, adoption, and recovery remain.
- **2.1.0 artifact identity** - Python, npm, Cargo, generated Rust templates,
  documentation, and release validation share the 2.1.0 identity. See the
  [2.1.0 release notes](https://github.com/ds1sqe/type-bridge/releases/tag/v2.1.0)
  for the complete cutover inventory and upgrade guidance.

## [2.0.2] - 2026-09-07

### Security and compatibility notice

- Patched PyO3, crossbeam-epoch, h2, rustls-webpki, anyhow, rand and chacha20
  while retaining 2.0.x APIs, provider support, existing warnings and abi3-py312.
- Published the expanded, fully qualified 2.1 removal/replacement inventory
  and safe `<2.1` pins in the
  [2.0.2 release notice](https://github.com/ds1sqe/type-bridge/releases/tag/v2.0.2).
  This new notice does not rewrite the historical 2.0.0/2.0.1 commitments.
- Recovered the unchanged Python facade artifacts with a metadata-compatible
  publisher; the release notice records original source and recovery-control
  provenance. Existing tag and registry bytes were not replaced or rebuilt.

## [2.0.1] - 2026-08-03

### New Features

- **Cargo-distributed Rust SDK** - `type-bridge` and its complete supporting
  Rust graph are publishable to crates.io in dependency order. Release gates
  package and preflight every candidate without mutation, preserve the
  checksum-pinned historical TypeDB band-7 crates, and publish the authorized
  band-8 compatibility packages only from the accepted stable tag. Python and
  Node native binding crates retain their separate PyPI and npm identities.

### Documentation

- Added a linked crates.io version badge and crates.io-first Rust installation
  guidance while retaining the exact Git instructions for historical 2.0.0.

## [2.0.0] - 2026-07-31

### New Features

- **Canonical Split-YAML schema and multi-language projections (#188)** -
  TypeBridge V2 workspaces now make versioned
  `typebridge.schema-set/v1` manifests and `typebridge.schema/v2` fragments
  the canonical schema authority. The strict, bounded YAML subset rejects
  unknown or duplicate facts, unsupported future shapes, unsafe paths, and
  nondeterministic discovery before provider I/O. Rust resolves the complete
  document set once and projects the same declared meaning into Python,
  TypeScript/Node, and Rust bindings. The workspace CLI validates schemas
  offline with `schema check`, generates every configured SDK with
  `schema generate`, and emits the deterministic authority consumed by V2
  executors with `schema export-declared`.
- **Offline history-based migrations and workspace CLI (#188)** - Rust now
  authors immutable `migrations/v2` programs from the desired schema and
  committed history, orders and verifies the chain, detects drift, and never
  infers destructive approval. The `type-bridge migration` CLI exposes
  `make`, `plan`, `apply`, `verify`, and `adopt` against named workspace
  environments. Legacy adoption validates the complete dependency graph,
  applied ledger, original checksums, portable sidecars, and snapshot
  authority; it records a writer cutover and canonical
  `adopted-genesis.typeql` without re-executing legacy operations such as
  `RunPython`. Failed adoption remains retryable, while retained legacy
  readers and historical artifacts stay available.
- **Authenticated local/remote Query V2 and standalone executor (#188)** -
  the same Rust-owned canonical plan, invocation, schema/profile validation,
  capability checks, limits, and structured diagnostics now govern direct
  execution and the standalone server's `/v2/capabilities` and `/v2/query`
  routes. Prepared remote requests bind the executor identity, nonce,
  fingerprint, expiry, capability set, and response budget before provider
  transaction construction; signed successes and failures are authenticated
  before hydration. The capability advertisement is an explicit trust input
  that callers obtain over authenticated TLS or pin out of band. One awaited
  remote terminal performs exactly one caller-owned exchange with no built-in
  discovery, credential, HTTP-client, retry, traversal, or follow-up hydration
  behavior.
- **Complete V2 query authoring and remote model facade (#195)** - Python now
  exposes the complete low-level Rust plan builder from
  `type_bridge.query_v2`, with the equivalent Node API at
  `@type-bridge/node/query-v2`. Opaque handles cover the full V2 pattern,
  function, reduction, stage, document, reachability, typed-input, and
  invocation vocabulary while Rust alone owns validation, canonical bytes,
  fingerprints, and capabilities. The model-oriented
  `RemoteQuerySession` / `RemoteQuery` facade reuses the released immutable
  direct grammar with explicitly awaitable terminals: composition performs no
  I/O, and one awaited terminal performs exactly one caller-owned exchange
  with no built-in discovery, authentication, HTTP client, retry, traversal,
  or hydration query. Authenticated graph validation and caller ceilings
  precede model construction; direct and remote paths preserve result order,
  structured diagnostics, and registered concrete-subtype hydration. V1 query
  facades remain operational with no removal schedule. The Rust-owned
  `count`/`max`/`mean`/`median`/`min`/`std`/`sum` reducer vocabulary is pinned
  through Python and TypeScript source and packaged declarations. The Python
  and Node V2 binding smokes now author plans at runtime, and exact-artifact
  parity covers documents, bounded reachability, and authenticated structured
  failures; canonical, fingerprint, hostile, V1 wire, MatchRequest, and
  released compatibility fixtures remain retained.
- **Bounded typed reachability (#193)** - Python and Node typed query sessions
  can now express an inclusive finite directed walk over an exact relation and
  ordered endpoint roles. Zero depth is concept identity; positive depths
  admit cycles and repeated vertices while proof paths remain existential, so
  selected result identity and stable ordering retain the ordinary typed-query
  contract. Bounds and expansion budgets fail during construction before
  provider I/O, and Rust lowers the full range into one query without
  client-side traversal.
- **Public generated Rust application client** - `type-bridge` and generated
  schema crates now expose owner-branded entity/relation CRUD, exact and
  subtype reads, complete replacement, reusable write/read transactions,
  typed expressions and reductions, selected/collected pages, bounded
  reachability, and identical local/one-exchange remote materialization. The
  generated crate has only one direct TypeBridge dependency and the complete
  consumer contract is accepted on Rust 1.88. Public `ErrorCategory`, stable
  codes, structured paths, and validation phases now survive both direct and
  remote adapters; caller-owned transports use `Error::remote` for classified
  transport failures.
- **Hardened server OCI distribution** -
  `ghcr.io/ds1sqe/type-bridge-server:2.0.0` is built once for `linux/amd64`
  and `linux/arm64` from digest-pinned bases with the locked V2-capable server.
  Exact layouts run as UID/GID 10001 with a read-only root, no capabilities,
  and no-new-privileges; acceptance covers V1 compatibility, authenticated V2,
  and the external generated Rust application. Stable publication imports the
  accepted manifests without rebuilding, verifies all aliases and digests,
  and attaches keyless signatures, SPDX SBOMs, provenance, and scan evidence.

### Changed

- **Fail-fast schema-annotation compatibility** - all ORM schema-query
  boundaries now reject `@doc`/`@meta` before provider dispatch when the known
  TypeDB server is older than 3.12. One-shot execution rejects before opening
  a transaction, while caller-owned schema transactions reject before their
  provider query. The 3.12 generated-projection fixture remains annotation
  preserving and runs only in the 3.12 TLS lane; older lanes continue to prove
  transport compatibility.
- **Legacy TypeDB server notices (#189)** - each successful TypeDB 3.8/3.10
  connection now emits one filterable compatibility notice while continuing
  normally: Python uses `TypeDBServerDeprecationWarning`, Node uses standard
  warning type `DeprecationWarning`, and Rust tracing uses code
  `TYPE_BRIDGE_TYPEDB_LEGACY_SERVER`. The conservative unknown-version
  notice is limited to an actually negotiated band-7 fallback and does not
  claim an exact server version; missing HTTP identity on band 8 or 9 does not
  warn. TypeDB 3.11 and 3.12 connections do not emit it. Active 3.8/3.10
  support remains operational throughout every 2.0.x release and is removed
  in the 2.1.0 minor. Warning lookup or
  delivery cannot turn a successful connection into a failure: Python
  warning-to-error promotion and synchronously throwing replacements of
  Node's `process.emitWarning` are contained, while Node
  `--throw-deprecation` suppresses this compatibility notice. Exceptions
  raised later by application-owned Node `warning` listeners retain ordinary
  Node process semantics.
  The removal schedule names a single release, documented exactly in
  [V2 Deprecations](https://github.com/ds1sqe/type-bridge/blob/v2.3.2/docs/guide/v2-deprecations.md#removed-in-21).
  Every scheduled removal lands in the 2.1.0 minor release as a deliberate,
  exactly-enumerated exception to ordinary major-version scheduling:
  active TypeDB 3.8/3.10 provider and driver support ends (the wheel then
  embeds only the band-8 and band-9 driver lines), and direct `schema.toml`
  desired-schema authoring, `generate_models(..., format="toml")`, and
  Python `.toml` generator auto-routing are removed; both TOML authoring
  routes emit a filterable Python `DeprecationWarning`. Deployments
  retaining a 2.1.0-scheduled surface pin `type-bridge>=2,<2.1`.
  V1 query facades have no removal schedule, and archival migration readers,
  checksum verification, ledger import, snapshots, converters, and the
  legacy-frontier bridge remain retained. The 2.1.0 removal inventory
  further includes:

  - `type_bridge_core.TypeSchema`,
    `type_bridge_core_lib::schema::TypeSchema`,
    `type_bridge.SchemaInfo`, `type_bridge.migration.SchemaInfo`,
    `type_bridge_orm::SchemaInfo`, `type_bridge.SchemaManager`,
    `type_bridge.migration.SchemaManager`, and
    `type_bridge_orm::SchemaManager`;
  - the fused `type_bridge.Role[T]` /
    `type_bridge.models.Role[T]` declaration surface; and
  - authoring new legacy root `NNNN_*.py` migrations and sibling JSON files,
    plus treating those files as active migration authority.

  `type_bridge.MigrationManager` /
  `type_bridge.migration.SimpleMigrationManager`; the Python V1
  `type_bridge.Query` and `type_bridge.QueryBuilder`; the Node V1
  `TypedQuery<T, Row>` and `TypedGroupByQuery<Row>`; and the Rust V1
  `type_bridge_orm::MatchRequest` entity, relation, and group-by query facades
  are each deprecated without a removal schedule. Read-only TOML conversion,
  legacy migration readers, original checksums, applied-ledger import,
  snapshots, historical server metadata, and the legacy-frontier bridge are
  explicitly retained. Apart from the named 2.1.0 removals there is no
  other removal or calendar cutoff — there is no 3.0.0 removal plan;
  deployments retaining any scheduled surface can pin
  `type-bridge>=2,<2.1`.
- **Rust V2 source/Git distribution boundary** - the internal V2 semantic,
  migration, projection, workspace, and CLI crates remain first-party
  workspace packages with `publish = false`; they are not crates.io release
  identities. The public `type-bridge` package still depends on that
  unpublished graph, so 2.0 distributes it from the exact release Git
  revision instead of publishing a broken crates.io package. The release gate
  blocks Cargo mutation and names the exact source/Git SDK in the closed
  artifact set.
- **Direct Python driver 3.12.1** - CPython 3.14 dependency markers, native
  artifact probes, and live compatibility cells now use the current 3.12.1
  Python driver patch; CPython 3.12–3.13 retains the released multi-line
  compatibility contract.
- **Upstream-native TypeDB 3.12 runtime** - the default band-9 path now uses
  the official upstream Rust driver/protocol packages directly and is
  exercised against the TypeDB 3.12.1 conformance server. The exact source pin
  is the newest non-yanked stable 3.12.x release at the first-publish cutoff
  (currently 3.12.1); retries after that cutoff retain the exact release graph
  already started. No active, consumed, or release-input TypeBridge band-9
  fork exists.
- **Terminal embedded-driver close dispatch (#196)** - Python, Node, and Rust
  database close boundaries now invoke the selected driver's upstream
  idempotent `force_close()` API and immediately reject new work. Upstream
  3.12.1 dispatches shutdown but releases its final callback worker only when
  the last shared driver lease drops, so TypeBridge does not promise a
  synchronous worker join from a retained closed handle. This is a temporary
  downstream lifecycle workaround, not a driver or protocol patch;
  [#196](https://github.com/ds1sqe/type-bridge/issues/196) is its removal gate.
- **Legacy multi-band compatibility packaging** - band 7 reuses the already
  published `type-bridge-typedb-driver-b7` 3.8.1 and protocol 3.7.0 packages;
  band 8 uses namespaced driver 3.11.5 and protocol 3.11.0 source-unmodified
  packaging candidates. The later Cargo-distribution authorization permits
  first publication; these exact source-unmodified packages remain the
  authorized compatibility artifacts, with protocol preceding driver. Their
  Rust source behavior is byte-identical to the respective upstream archives,
  with no downstream transaction-close or other behavioral patch.
  Namespacing is solely a Cargo package-identity mechanism that permits all
  protocol bands in one native graph. TypeDB remains the original upstream
  owner, and its Apache-2.0/MPL-2.0 licenses are preserved.

### Documentation

- **Multi-surface documentation and contributor workflow (#200)** - the
  public README and MkDocs site now present TypeBridge as one Rust semantic
  engine exposed through Python, TypeScript/Node, generated Rust, schema and
  migration tooling, immutable queries, and the standalone server. The
  README is kept below 200 lines with a runnable schema-before-CRUD quick
  start and an accessible repository-owned hero that renders on package
  pages. Stable detailed URLs now sit behind focused SDK, modeling, data,
  schema, operations, Python API, and maintainer routes.
  `DEVELOPMENT.md` is the canonical contributor guide, with regular
  cross-platform `AGENTS.md` and `CLAUDE.md` pointers; stale test totals and
  directory snapshots are removed, and `docs/SKILL.md` now validates and
  routes workflows across every supported product surface.

## [1.5.11] - 2026-07-19

### Bug Fixes

- **Declared role-player migration authoring (#190)** - Migration authoring
  now reduces inheritance-flattened role-player vectors to the capabilities
  actually declared in each schema. This prevents phantom `plays` operations,
  preserves declaration changes hidden behind identical effective player
  sets, and orders player changes safely around entity and relation hierarchy
  updates.

## [1.5.10] - 2026-07-16

### Bug Fixes

- **Sub-type migration planning and apply (#190)** - Planning a migration
  that adds an entity or relation with a parent no longer panics with
  `no entry found for key`. Authored add operations now emit parents before
  children and carry only declared capabilities, so the child's define step
  keeps its `sub` clause without redeclaring inherited attributes or roles,
  which TypeDB rejects at apply time. Verified against live TypeDB servers
  from 3.8.3 through 3.12.1.

## [1.5.9] - 2026-07-15

### New Features

- **Public migration and TOML-transpiler crates** -
  `type-bridge-migration` and `type-bridge-toml-transpiler` now participate in
  the validated crates.io publication graph. The transpiler publishes as an
  independent crate; migration publishes only after its `type-bridge-orm`
  dependency is visible in the registry index.

### Bug Fixes

- **Fail-closed Python relation players (#170)** - Python typed queries reject
  nested relation-player materialization during planning, before provider I/O,
  while preserving legacy `Role[Relation]` declarations and CRUD. Defensive
  result hydration also rejects unsupported evidence; Node retains its released
  shallow V1 result contract.

### Testing & Tooling

- **Exact F8 release-artifact gate (#170)** - registry publication now waits
  for the exact Python wheels and packed Node tarball to prove the Python
  rejection and Node shallow-result contracts live on TypeDB 3.8.3, 3.11.5,
  and 3.12.1.

## [1.5.8] - 2026-07-15

### New Features

- **`@doc`/`@meta` schema annotations (#169)** - TypeDB 3.12's schema
  documentation and metadata annotations are declarable from all three model
  surfaces: `TypeFlags(doc=..., meta=...)` / `AttributeFlags(doc=..., meta=...)`
  and the `Flag(Doc(...), Meta(...))` ownership markers in Python, with
  matching TypeScript typed-layer and Rust static-model options, plus
  role-level `doc=`/`meta=` on `Role(...)`. Annotations are emitted in schema
  define lowering, round-trip through the generator with three-target surface
  parity, and are carried by schema export/introspection.

- **Annotation-aware migrations (#169)** - `makemigrations` detects
  `@doc`/`@meta` additions, value changes, and removals on types, ownerships,
  and roles, authoring new `ModifyTypeAnnotations` / `ModifyRoleAnnotations`
  operations with reverse steps. Annotation transitions lower to
  per-annotation schema steps (grouped `define`/`undefine` blocks, one
  `redefine` per value change; removals first) — this also fixes
  `ModifyOwnership` transitions involving parameterless annotations
  (`@key`/`@unique`), which the old blanket-`redefine` lowering rejected
  live (REX28). Annotation-only changes classify as metadata-safe.

- **Version gate for schema annotations (#169)** - the server version
  detected by the connect-time gate is retained and exposed as
  `Database.detected_server_version()`. Schema-apply seams
  (`SchemaManager.sync_schema`, the migration executor) check annotated DDL
  against it before sending: annotated schemas bound for a pre-3.12 server
  fail client-side with an actionable versioned error instead of a server
  syntax error. `Database.check_schema_annotation_support()` exposes the
  check directly.

- **Band-9 embedded driver (#169)** - the TypeDB 3.12 Rust driver ships
  vendored as `type-bridge-typedb-driver-b9` alongside the band-7 fork and
  the crates.io band-8 driver, so 3.12 connections negotiate the native
  band-9 protocol automatically. Live measurement surfaced a hazard: a
  band-9 connection attempt crashes a 3.11 server, so the gRPC fallback
  discovers unknown servers through band 8 and upgrades to band 9 only
  after the reported version proves it safe.

- **`given`-stage parameterized queries (#169)** - one compiled TypeQL
  pipeline runs over many input rows, with the rows passed through the
  driver API instead of interpolated into the query string.
  `Database.execute_with_rows()` / `TransactionContext.execute_with_rows()`
  expose the raw surface (requiring both TypeDB 3.12+ and the negotiated
  band-9 provider; `Database.supports_given_stage()` reports that effective
  capability), and entity `insert_many()` automatically rides one given
  pipeline for homogeneous batches when available — measured ~4x faster than
  the per-row path at 1000 rows — while degrading transparently to per-row
  inserts on older servers, band-8 fallbacks, and heterogeneous batches.

- **Unified immutable typed queries (#170–#177)** - added additive
  `type_bridge.typed` and `@type-bridge/node/typed` facades with owner-aware
  variables, fields, and roles; exact or subtype matching; exact 1–16-slot
  positional and named output typing; collected pages; and distinct-root
  page/count/exists operations. Rust owns canonical validation, TypeQL
  lowering, bounded execution, result identity, and transaction lifecycle. On
  negotiated band-9 connections, supported predicate values travel separately
  from TypeQL in one compiler-owned `given` row; older bands retain the
  validated inline path, and both routes preserve bounded streaming;
  existing package-root query and manager APIs remain available unchanged.

- **TypeDB 3.12 server support** - the compatibility window now extends to
  3.12.x. Compatibility was measured live: server 3.12 accepts band-8 (3.11)
  drivers, while a 3.12 driver is refused by a 3.11 server, so the version
  gate now models servers as accepting a *set* of protocol bands and
  negotiates the connect band from that set. The embedded band-9 driver is
  selected only after a server is confirmed as 3.12; unknown-server fallback
  starts with band 8 to avoid probing a 3.11 server with the incompatible
  band-9 client. Installed Python driver 3.12 (band 9) is dispatched with the
  band-8 option form and gated correctly against both 3.11 (reject) and 3.12
  (accept) servers; the `typedb-driver` extra now allows `<3.13`.

### Bug Fixes

- **Reliable band-7 fallback on remapped TypeDB endpoints** - when the HTTP
  version probe is unavailable, a lazy band-8 connection failure now advances
  to band 7 instead of terminating negotiation early. Rust integration helpers
  and Node parity consumers also honor the configured HTTP port.
- **CPython 3.14 direct-driver compatibility** - optional and development
  dependencies now select TypeDB driver 3.12.0 on CPython 3.14, with native
  constructor coverage. The CPython 3.12–3.13 development environments retain
  driver 3.11.5 for the default 3.11 server, while the public extra continues
  to permit driver lines 3.8–3.12. The embedded ORM runtime remains compatible
  with TypeDB 3.8–3.12 on every supported interpreter.
- **CPython 3.12 typed-facade compatibility** - package metadata, defaulted
  owner generics, static-tool targets, CI, and exact-artifact acceptance again
  cover the declared `>=3.12,<3.15` release range.

### Testing & Tooling

- **Typed-query artifact and live parity gates (#170–#177)** - added isolated
  Python-wheel and packed-npm consumers, positive/negative static contracts,
  native resource/lifecycle/snapshot regressions, and shared Python/Node live
  query coverage on the TypeDB 3.8, 3.10, 3.11, and 3.12 server lines.
- **Release-candidate acceptance (#170–#177)** - each package registry consumes
  only its accepted immutable candidate; crates.io publication additionally
  waits for both complete Python archive/metadata/payload validation and exact
  npm-package acceptance. Exact-wheel runtime and typing consumers run on
  CPython 3.12, 3.13, and 3.14, and exact npm-package runtime consumers run on the
  declared Node 18 and 20 lines. Registry retries accept an existing artifact
  only when its published hash matches the candidate.
- **TypeDB 3.12.0 CI legs** - all ordinary Python integration groups (including
  `session` coverage for `given` negotiation), node-integration, and
  cross-language-parity matrices gained `typedb/typedb:3.12.0` legs (paired
  with Python driver 3.12.0), and the version-gate cells gained a
  `NEG-driver-band9` regression for the asymmetric 3.12-driver /
  3.11-server rejection.

## [1.5.6] - 2026-07-10

### New Features

- **Expose migration-state schema boundary for external ledgers (#165)** - added a public
  migration-state schema descriptor and filtering helpers so callers can keep
  migration execution metadata in an external state store while leaving target
  application schema management untouched.

- **Pluggable migration state manager (#165)** - `MigrationExecutor` now accepts an
  optional `state_manager` so external orchestrators can inject their own state
  persistence backend while retaining the existing default TypeDB-backed behavior.

### Testing & Tooling

- **Integration coverage for external-state migrations (#165)** - added live tests for
  external ledger execution paths and schema filtering behavior that validate default
  and injected-state modes across TypeDB live integration.

## [1.5.5] - 2026-06-30

### Bug Fixes

- **Strict Boolean wrappers** - `Boolean` now rejects non-`bool` values at
  construction, Pydantic validation, Pydantic serialization, hydration, and
  Rust-backend dynamic value boundaries instead of truthiness-coercing strings
  such as `"False"` into `True`.

### Testing & Tooling

- **Boolean strictness regressions** - added unit coverage for direct Boolean
  construction, Pydantic hooks, CRUD hydration through `wrap_attribute_value`,
  and Rust backend boolean value marshalling.

## [1.5.4] - 2026-06-26

### New Features

- **Generator name-case overrides (#163)** - bindgen now accepts case
  annotations case-insensitively, including `@case(PascalCase)` and
  language-scoped forms such as `@case(Python, SnakeCase)`.
- **PascalCase and TOML bindgen metadata (#163)** - Python model generation now
  maps PascalCase TypeDB names to `TypeNameCase.CLASS_NAME`, and TOML schemas
  can carry `bindgen_case` plus `annotations` metadata for generated bindings.

### Bug Fixes

- **Mixed-case generated names (#163)** - class-name generation now preserves
  mixed-case sub-segments such as `FirstPerson` instead of lowercasing them
  during Python and Rust bindgen output.
- **Explicit generated type names (#163)** - generated attribute configs now
  emit explicit `name="..."` flags when the TypeDB name does not align with
  the default language-specific name inference.

### Testing & Tooling

- **Cargo CI isolation (#163)** - CI now keeps Cargo homes and caches outside
  the workspace, isolates cache keys by lockfile, and pins the stable Rust
  toolchain to reduce release-run cache and registry churn.
- **Cargo lock checksum repair (#163)** - refreshed the affected Rust lockfile
  checksums so locked metadata validation passes cleanly in release checks.

## [1.5.3] - 2026-06-24

### New Features

- **ORM-backed Python data migrations (#158)** - migrations can now use
  `ops.RunPython(...)` to run normal TypeBridge ORM code during migration
  execution, including `User.manager(db).filter(...)`, bulk inserts, updates,
  deletes, and JSON/TOML-backed data loading.
- **Database-backed migration history (#158)** - applied migration state and
  execution attempts are stored in TypeDB through `type_bridge_migration` and
  `type_bridge_migration_run`, including run IDs, checksums, direction, status,
  timestamps, errors, and executor metadata when available.
- **Historical snapshot bindings for generated migrations (#160)** - generated
  migrations now import stable time-state bindings such as
  `migrations.snapshots.v0001.User` instead of the active generated model
  package, keeping old migrations replayable after later bindgen output removes
  or reshapes types.

### Changes

- **Snapshot drift protection (#160)** - existing snapshot packages are
  validated by schema hash, generated file hash manifest, and top-level binding
  exports before reuse, so stale or hand-edited historical bindings fail
  clearly instead of silently changing migration semantics.

### Documentation

- **Migration guide added (#158/#160)** - added a dedicated migration guide that
  explains the generated migration workflow, why snapshots matter, `RunPython`
  data migrations, rollback, sidecar checksum drift, and TypeDB-backed
  migration/run history.

## [1.5.2] - 2026-06-18

### New Features

- **Rust bindgen model renderer (#157)** - Python, TypeScript, and Rust model
  rendering now run through the shared Rust bindgen engine, with Python
  `generate_models` and the Node generator facade delegating to native
  `render_models_json` bindings.
- **Renderer deduplication (#157)** - The old Python Jinja renderer and
  duplicated TypeScript renderer implementation were removed, so future model
  generation changes land in one core implementation with cross-language parity
  coverage.

### Bug Fixes

- **Shared TypeDB runtime parity (#155/#154)** - `type_bridge_server::typedb::TypeDBClient`
  now uses the same gRPC-only connect path, HTTP-probe fallback, and exact
  `server_version` override logic as the ORM `Database.connect` surface. The
  ORM and server both depend on a shared TypeDB runtime crate for driver
  construction, database lifecycle, transaction execution, and JSON result
  conversion.
- **Node gRPC-only connect option parity (#154)** - `@type-bridge/node`
  `ensureDatabase` and `RustDatabase.connect` now accept `serverVersion`, letting
  Node callers skip the HTTP version probe for gRPC-only deployments while still
  validating the exact TypeDB server version.

## [1.5.1] - 2026-06-17

### Bug Fixes

- **gRPC-only TypeDB connect support (#154)** - `Database.connect(..., server_version=...)`
  now accepts an exact server version across Rust, PyO3, and Python connect surfaces,
  letting deployments without a reachable HTTP version endpoint skip the HTTP probe
  while still validating the supported window.
- **HTTP probe fallback to embedded driver negotiation (#154)** - when no
  `server_version` is supplied and the HTTP probe fails, the Rust runtime now falls
  back through gRPC band negotiation, trying band 8 and then band 7 and reporting
  every attempted path if neither driver can connect.
- **Version-gate CI coverage for fallback paths (#154)** - CI now includes positive
  cells that force the HTTP probe onto a bad port and assert the gRPC fallback
  succeeds, with helper updates for both success and rejection expectations.

### New Features

- **Band-aware server database admin API (#155)** - `type_bridge_server::typedb::TypeDBClient`
  now exposes `database_exists`, `create_database`, `delete_database`, and
  `reset_database`, dispatching through the embedded TypeDB driver band selected
  at connection time.
- **Node database lifecycle parity (#155)** - `@type-bridge/node` `RustDatabase`
  now exposes `databaseExists`, `createDatabase`, `deleteDatabase`, and
  `resetDatabase` on the bound database handle, matching the Python/Rust ORM
  lifecycle surface.

## [1.5.0] - 2026-06-15

### Changes

#### Rust-SSOT typed migrations from generated schema diffs (#152)

- **Generated migrations default to typed operations** — `makemigrations` now
  renders schema diffs as operations such as `ops.AddAttribute(...)`,
  `ops.AddEntity(...)`, `ops.AddRelation(...)`, `ops.AddOwnership(...,
  optional=True)`, and role/player changes instead of flattening schema diffs to
  raw TypeQL.
- **Rust remains the migration execution source of truth** — generated migration
  sidecars preserve structured Rust `OperationSpec` values, and the Rust planner
  lowers typed operations to executable TypeQL at planning/execution time.
- **`ops.RunTypeQL` remains supported as an escape hatch** — handwritten data
  migrations and custom TypeQL can still use `ops.RunTypeQL(...)`; Rust planning
  infers schema vs write transaction kind so data scripts execute correctly.
- **Django-style `schema.toml` lifecycle documented** — the generator guide and
  `examples/advanced/toml_migration/` now show the user flow: edit
  `schema.toml`, run bindgen/generator and `makemigrations`, receive
  `0001_initial.py`, migrate, edit the TOML again, and receive a follow-up
  typed migration such as `0002_add_email.py`.
- **Real smoke coverage added** — integration coverage exercises TOML bindgen,
  an initial typed migration, real data insertion, a typed optional-ownership
  delta, an explicit `ops.RunTypeQL` data migration, and a failing migration path
  that remains unapplied while preserving prior data.

#### Rust runtime as the default Python execution backend

- **`Database.connect()` now opens the embedded Rust runtime by default** — the
  Python ORM no longer needs the optional external `typedb-driver` package for
  normal connection, schema, CRUD, query, migration, or database lifecycle
  operations.
- **Database lifecycle operations are Rust-backed** — `database_exists()`,
  `create_database()`, `delete_database()`, and schema export use the same
  embedded Rust runtime path as query execution.
- **Direct Python driver access remains explicit** — `Database.driver` still
  opens the optional external Python `typedb-driver` and keeps its installed
  driver/server compatibility gate for callers that need direct driver APIs.

#### Dual-band TypeDB driver support: servers 3.8–3.11 served by one artifact (#145)

- **Both TypeDB Rust driver lines now embedded** — the wheel ships a vendored band-7 fork
  (3.8.1) alongside the upstream band-8 driver (3.11.5). The runtime dispatches to the
  correct driver at `Database.connect()` time based on the server's protocol band; no
  user-side configuration is required.
- **TypeDB 3.11 newly supported** — band-8 (3.11.x) servers are now served in addition
  to the existing band-7 window.
- **Existing 3.8/3.10 deployments keep working without change** — the band-7 embedded
  driver is a drop-in for the previous release line; upgrading type-bridge does not require
  a server upgrade.
- **One release artifact covers TypeDB 3.8.0 through 3.11.x** — the per-band install
  guidance is retired. Install `type-bridge` and connect to any server in the supported
  window.
- **CI proven on all three server lines** — `test-integration`, `node-integration`, and
  `cross-language-parity` now fan across 3.8.3, 3.10.4, and 3.11.5 (parity ×2). The
  `version-gate-cells` job retains only the true rejection cells (NEG-window, NEG-driver).

#### Cross-language CI and release coverage (#110)

- **Node binding built, tested, and released** — the `@type-bridge/node` binding is
  now built and gated in CI (native module, TypeScript surface, unit, `.d.ts`
  baseline, and package smoke), runnable locally via `scripts/check.sh node`, and
  packaged as a tarball attached to each GitHub release (registry publish staged
  behind an `NPM_TOKEN`).
- **Cross-language parity enforced** — the Python/Node parity suite runs against live
  TypeDB in CI under a strict mode that fails (rather than silently skips) when the
  binding is unbuilt, so a semantic divergence between the two bindings reds CI; the
  `migration` integration group is also covered.
- **Release hardening** — third-party GitHub Actions are pinned to commit SHAs, and a
  crates.io publish that fails for any reason other than an already-published version
  now fails the release instead of being swallowed.
- **Node binding integration gated in CI** — a `node-integration` job runs the binding's
  own live-TypeDB suites (`test:integration`, which chains `test:typed-integration`)
  against a TypeDB service, mirroring the Python integration job. Previously only the
  offline Node gates and the Python-side parity suite ran; the binding's own integration
  assertions now red CI on a regression.
- **Consolidated test/check scripts** — `test.sh` is now the single full-test entrypoint
  (Rust + Python + Node, unit + integration) with `--no-integration`, `--proxy`, and
  `--no-isolated` flags; it manages a TypeDB by default. The `test-integration.sh`,
  `test-integration-dind.sh`, and `test-proxy-integration.sh` scripts (and the
  Docker-in-Docker image stack) are retired into those flags, and `scripts/check.sh`
  is the single canonical check (the redundant root `check.sh` is removed).

#### Generator parsing routed through the Rust core (#125)

- **`lark` removed** — the generator no longer depends on `lark`. TQL schema
  parsing runs entirely through the Rust `type_bridge_core` core, which is the
  single source of the parsed schema. The `typeql.lark` grammar and the
  lark-vs-Rust differential test have been deleted, and `lark` is dropped from
  the runtime dependencies.
- **Structured function return types** — `FunctionSpec.return_type` is now a
  structured `ReturnTypeSpec` (a `is_stream` flag plus an ordered list of
  `ReturnTypeItem(name, optional)`) instead of a formatted string. Optionality
  is carried as a boolean, so the intermediate representation is
  language-neutral and additive for future bindings. Generated output is
  unchanged — the renderer reconstructs any `?` tokens at its own emit site.

### New Features

#### Plays-side role cardinality (#130)

- **Cross-language plays-cardinality authoring** — Rust `SchemaInfo`, Python
  `Role(..., plays_cardinality=Card(...))`, TypeScript
  `role(..., { playsCardinality: Card(...) })`, and TOML `plays = [{ card =
  "..." }]` now emit `plays relation:role @card(...)` through the shared Rust
  schema emitter/parser path.
- **Relates/plays separation** — relates-side `cardinality` still constrains
  players per relation instance, while plays-side cardinality constrains how
  many relation instances a single player may participate in for that role. The
  two constraints may coexist on the same role.
- **Generated surface round-trip** — parsed TypeQL with plays-side `@card`
  renders back to Python and TypeScript role declarations, preserving
  authoring/render parity.

#### TOML schema DSL (#138)

- **TOML schema authoring** — schemas may now be authored in TOML as an
  additive alternative to TypeQL. A new Rust/PyO3 `toml_to_typeql` transpiles a
  TOML document to canonical TypeQL, which feeds the single existing parse path,
  so the intermediate representation, renderers, and generated packages are
  unchanged. Equivalent TOML and `.tql` schemas produce byte-for-byte identical
  packages. `.tql` authoring remains fully supported.
- **Full schema surface** — the DSL covers attributes (value types, `sub`,
  `abstract`, `@regex`/`@values`/`@range`), entities (`owns` with
  `@key`/`@unique`/`@card`, `plays` with optional per-plays `@card`, `sub`,
  `abstract`), relations (`roles` with per-role `@card` and `as` super-role
  overrides, `owns`, relation-level `plays`, `sub`, `abstract`), functions
  (signature plus verbatim body), and structs.
- **Generator routing** — `generate_models` transpiles a `.toml` source by file
  suffix, or for raw text via an explicit `format="toml"` argument.
- **Field-level diagnostics** — a semantic validation pass rejects malformed TOML
  with a clear `ValueError` naming the offending field or type (unknown value
  type, `value`/`sub` conflict, dangling `sub` parent, missing role player, empty
  struct, malformed function body) before any TypeQL is emitted.

#### Node.js typed model layer (#124)

- **Branded attributes** — `class Name extends attr.String("name") {}` defines a
  hard-typed attribute whose class is nominally distinct from other attributes
  (`Name` is not interchangeable with `Email` or raw `string`). One factory per
  TypeDB value type; the mandatory name is both the schema attribute name and the
  compile-time brand.
- **Typed `Entity` / `Relation` classes** — `class Person extends Entity("person",
  { name: field(Name, Key), age: field(Age).optional() }) {}` yields typed
  construction and field reads, mirroring the Python class surface. Relations
  support multi-player `role(...)` declarations.
- **Descriptor emission** — typed models emit registration descriptors
  byte-identical to the Python facade (verified against the shared parity
  fixture), so the same model definition drives the existing dynamic managers.

## [1.4.5] - 2026-05-21

### Bug Fixes

##### Python ORM
- **Relation role-player hydration** — relation role players fetched as IID-only placeholders now hydrate correctly without requiring their own nested role players (#126).
- **Optional relation roles** — `Relation.manager(...).all()` / fetch queries now include relations whose optional roles have no players (#127).
- **Optional role validation** — omitted optional roles normalize to `None` instead of leaking class-level `RoleRef` defaults, while required roles are still rejected when missing.
- **Role-player deduplication** — relation role players are deduplicated by IID when available, preserving distinct attribute-less relation players.
- **TypeDB driver compatibility** — added `create_driver_options()` helper and exported it from `type_bridge` to support driver option construction across supported TypeDB driver APIs.

##### Rust Core / Server
- **Raw TypeQL endpoint** — restored `POST /query/raw` on the Rust server, parsing TypeQL text into clauses before running the existing query pipeline.
- **Server configuration** — TypeDB connection settings can now be overridden with `TYPEDB_ADDRESS`, `TYPEDB_DATABASE`, `TYPEDB_USERNAME`, and `TYPEDB_PASSWORD`.
- **Clippy cleanup** — updated ORM role collection code to satisfy current Rust lints.

### Compatibility

- **Pinned TypeDB runtime** — Python dependency now pins `typedb-driver==3.10.0`.
- **Python version bounds** — package metadata now declares `>=3.13,<3.15`.
- **Integration environment** — Docker Compose defaults now use TypeDB 3.10.4 and expose a configurable `TYPEDB_PORT`.

### Testing & Tooling

- **Pinned Docker-in-Docker integration runner** — added `Dockerfile.integration`, `docker-compose.dind.yml`, and `test-integration-dind.sh` for reproducible Python 3.13.5 + TypeDB 3.10.4 integration tests.
- Added regression coverage for relation role-player hydration, optional relation fetches, raw proxy queries, and server environment overrides.

## [1.4.4] - 2026-04-09

### New Features

#### Cross-type attribute lookup (PR #117)

`Entity.has` / `Relation.has` / `<Concrete>.has` — find all instances that own a
given attribute, optionally filtered by value or expression.

##### Python ORM — `type_bridge.crud.has_lookup`
- **Cross-type form** — `Entity.has(db, Name)` returns mixed concrete subtypes across all entities owning `Name`.
- **Concrete-class narrowing** — `HLPerson.has(db, Name)` narrows to that type and its TypeDB subtypes via `isa` polymorphism. Abstract base subclasses get subtype matching for free.
- **Role-player hydration** — relation results always include hydrated role players. Entity lookups remain single-query; relations are re-fetched per result through `concrete_class.manager(connection).get(_iid=iid)`.
- **`Attribute.get_owners()`** — static discovery of attribute owners without a database connection, backed by a reverse `_attribute_owners` index in `ModelRegistry`.

## [1.4.3] - 2026-04-05

### Bug Fixes

##### Rust Server — `type-bridge-server`
- **fix**: `extract_crud_info()` now reports the write-target type for Match + Insert/Put queries (#121)

##### Rust Core — `type-bridge-core-lib`
- **refactor**: use idiomatic match guards in validation.rs

## [1.4.2] - 2026-03-04

##### Rust Server — `type-bridge-server`
- **`CrudInfo`** on `RequestContext` — operation, type_name, type_kind, attribute_names, iid
- **`CrudInterceptor` trait** with `on_crud_request` / `on_crud_response` and `should_intercept`
- **`CrudInterceptorAdapter`** bridges `CrudInterceptor` into the existing `Interceptor` chain

## [1.4.1] - 2026-03-03

### New Features

#### Lifecycle Hook System (PR #118, closes #116)

Three-layer hook system for reacting to CRUD lifecycle events (audit logging, validation, cache invalidation, async notifications).

##### Python ORM — `type_bridge.crud.hooks`
- **`CrudEvent` enum** — `PRE_INSERT`, `POST_INSERT`, `PRE_UPDATE`, `POST_UPDATE`, `PRE_DELETE`, `POST_DELETE`, `PRE_PUT`, `POST_PUT`
- **`LifecycleHook` protocol** — implement only the methods you need (`pre_insert`, `post_delete`, etc.)
- **`HookCancelled` exception** — raise in a pre-hook to abort the operation
- **Per-manager registration** — `manager.add_hook(hook)` / `manager.remove_hook(hook)`, chainable
- **`should_run(event, sender)`** filtering by event type or model class
- Pre-hooks run in registration order; post-hooks run in reverse order (middleware unwinding)
- Zero overhead when no hooks are registered

##### Rust ORM — `type-bridge-orm`
- **`LifecycleHook` trait** with `HookContext`, `PreHookResult` (Continue/Reject), and `HookRunner`
- Integrated into `EntityManager` and `RelationManager` via `add_hook()`
- Same semantics as the Python layer (registration-order pre-hooks, reverse-order post-hooks)

#### Put (Upsert) Clause — `type-bridge-core-lib`
- **Added `Clause::Put(Vec<Statement>)` variant** for idempotent insert (upsert) operations
  - Parser: `parse_put_clause` with keyword lookahead in both `parse_patterns` and `parse_statements`
  - Compiler: Generates `put\n<statements>;` TypeQL output
  - Validation: Reuses Insert validation rules (`Clause::Insert | Clause::Put`)
  - Full roundtrip support (parse → AST → compile → parse)

### Refactoring

#### Server API Simplification — `type-bridge-server`
- **Removed standalone CRUD module** (`/entities/*`, `/relations/*` endpoints, `CrudQueryBuilder`, raw query support) — superseded by the interceptor-based design
- **Removed `crud_builder` benchmark** and `criterion` dev-dependency
- **Server now has 4 endpoints**: `POST /query`, `POST /query/validate`, `GET /health`, `GET /schema`

## [1.4.0] - 2026-02-20

### Highlights

- 5 new Rust crates: `core-lib`, `orm`, `orm-derive`, `server`, and `python` (PyO3 bindings)
- Up to **40x faster validation** and **2.5x faster query compilation** via the Rust backend
- Async Rust ORM with derive macros, chainable queries, and batch operations
- Query-intercepting proxy server with REST endpoints
- MkDocs Material documentation site

### New Features

#### Rust Core — `type-bridge-core-lib` (PRs #95, #101-#108)
- **TypeQL schema parser** with inheritance resolution and PyO3 bindings
- **TypeQL query parser** with bidirectional AST roundtrip
- **Schema-aware query validation** with statement and pattern validators
- **Rust-backed value coercion** and `format_value`
- **Custom validation rules** with portable JSON DSL
- **Wired Rust core into Python** compiler and validation pipeline

#### Async Rust ORM — `type-bridge-orm` (PR #114)
- **Async ORM** with entity CRUD and mock-testable session layer
- **Derive macros** — `#[derive(TypeBridgeEntity)]`, `#[derive(TypeBridgeRelation)]`, `#[derive(TypeBridgeAttribute)]`
- **Chainable query builders** with expression filtering and aggregation
- **Schema management** — registration, generation, diff, and sync
- **Abstract types** with inheritance and code generation
- **Batch operations** — `insert_many`, `delete_many`, `update_many`
- **`FieldRef<A>`** for type-safe query field references
- **`include_schema!`** proc-macro for compile-time TQL codegen
- **Schema introspection** from live TypeDB database
- **Group-by queries** with `GroupByResult`
- **Role player field access** for relation query filtering
- **Expression helpers** — `in_range()`, `startswith()`, `endswith()`
- **Connection pooling** with `Database::into_shared()`
- **Serde support** on all ORM model types
- **Structured tracing** spans on all public methods

#### Query Intercept Proxy — `type-bridge-server` (PR #109)
- **REST CRUD endpoints** with schema-aware query building
- **`CrudQueryBuilder` PyO3 class** for TypeQL generation from Python
- **Extensible library/framework** — pluggable `QueryExecutor`, `Interceptor`, `SchemaSource`
- **207 tests** with 100% MC/DC coverage

### Performance: Python vs Rust

#### Validation

| Operation | Python | Rust | Speedup |
|-----------|--------|------|---------|
| Single type name | 1.89 us | 354.75 ns | **5.3x** |
| Long name (100+ chars) | 24.90 us | 620.52 ns | **40.1x** |
| Batch 1,000 names | 5.32 ms | 266.80 us | **19.9x** |
| Batch 5,000 names | 28.02 ms | 1.33 ms | **21.1x** |

#### Query Compilation (via serde bridge)

| Operation | Python | Rust | Speedup |
|-----------|--------|------|---------|
| Standalone update | 93.28 us | 37.82 us | **2.5x** |
| Large batch (200 clauses) | 2.26 ms | 1.07 ms | **2.1x** |
| Heavy insert (100x6) | 1.71 ms | 896.19 us | **1.9x** |

### Documentation & CI

- **MkDocs + Material** documentation site with auto-generated API reference (PR #98)
- **Rust crate CI** with multi-platform wheel builds — Linux (x86_64, aarch64), macOS (x86_64, aarch64), Windows (x86_64) (PR #95)
- **Comprehensive benchmark suite** with TOML storage, comparison reports, and markdown generation (PR #103)
- **Codecov integration** for Rust coverage tracking (PR #109)

### Bug Fixes

- Resolve Rust 1.93.0 clippy lint errors
- Pin Python 3.13 for Rust CI jobs and fix coverage script
- Add version specifiers to inter-crate path dependencies for crates.io publishing
- Make release workflow idempotent (skip already-published packages)

## [1.3.0] - 2026-02-09

### New Features

#### API DTO Generator (PRs #96, #97, #99, #100)
- **Pydantic DTO generation from TypeQL schemas** — Generate typed Create/Out/Patch DTOs directly from parsed schemas
- **Composite DTOs** — `CompositeEntityConfig` for flat/merged DTOs across entity types with name clash validation
- **Per-variant field requiredness overrides** — `FieldOverride` and `EntityFieldOverride` to control field requiredness per DTO variant (Create, Out, Patch)
- **`skip_variants`** — Skip generating specific variant classes while keeping the type Literal enum
- **`extra_fields_out`** — Per-variant override for extra fields on Out DTOs
- **`strict_out_models`** — Flag for required fields in Out DTOs
- **Reusable Jinja macros** — Refactored templates into `_dto_macros.jinja`
- **CLI support** — `python -m type_bridge.generator` now supports DTO generation

#### Date Arithmetic and Query-Level Arithmetic Expressions
- **Date arithmetic** — `__add__`, `__radd__`, `__sub__` on `Date` for Duration arithmetic, matching DateTime/DateTimeTZ
- **ArithmeticExpr** — New expression class with helpers (`add`, `sub`, `mul`, `div`, `mod`, `pow_`) for TypeQL infix operators
- **ArithmeticValue AST node** and compiler support

### Improvements

- **TypeDB 3.8.0 stable** — Bumped from 3.8.0-rc0 to 3.8.0 release
- **TypeDB driver 3.8.0** — Upgraded `typedb-driver` dependency to 3.8.0
- **Expression module cleanup** — Improved handling across boolean, comparison, and string expression modules
- **Field module cleanup** — Enhanced field handling in base and role modules

### Housekeeping

- Applied ruff formatting to all test files
- Added `.coverage` to `.gitignore` (was accidentally tracked)

## [1.2.7] - 2026-02-03

### New Features

#### TypeDB 3.8.0 Support (PR #93)
- Full compatibility with TypeDB 3.8.0
- Updated driver integration

### Performance Improvements

#### Batch Operations Optimization
- **Batch delete operations** with disjunctive IID matching
- **Batch entity inserts/puts** into single query
- **Optimized IID retrieval** with single-query insert+fetch

### Bug Fixes

- **HydrationError handling** - Raise HydrationError instead of silently swallowing exceptions
- **Variable collision prevention** - Use double underscore separator to prevent variable collisions
- **TypeDB 3.x relation syntax** - Use correct relation insert syntax with `links` keyword
- **Multi-variable let fix** - Remove incorrect parentheses in multi-variable let assignment
- **Polymorphic attributes** - Restore polymorphic attribute fetching with nested wildcard

### Refactoring

- Consolidate duplicated code and fix Python 3.13 warnings
- Unify entity identification logic across managers
- Extract shared attribute-to-AST logic into TypeDBType
- Remove `.c` accessor for direct field access

### Code Quality

- Remove all `type: ignore` comments for full type safety

### Testing

- Add recursive relation tests
- Add validation performance benchmarks

## [1.2.6] - 2026-02-01

### New Features

#### Polymorphic Role Player Type Resolution (PR #92)
- **Role players now resolve to their concrete Python types**
  - When querying relations with abstract role types, role players are resolved to concrete types (e.g., `Person` instead of `Profile`)
  - Uses TypeQL `label()` function to fetch type labels and resolve to correct Python class
  - Location: `type_bridge/crud/relation/manager.py`

#### Relations as Role Players
- **Fixed hydration for relations serving as role players**
  - Relations can now properly participate as role players in other relations
  - Comprehensive test suites added for this pattern
  - Location: `type_bridge/crud/relation/manager.py`

### Improvements

#### Modular Helper Methods (PR #92)
- **Extracted reusable helper methods for DRY refactoring**
  - `_resolve_entity_class_from_label()` - Resolves concrete types using TypeQL `label()` function
  - `_hydrate_entity_from_data()` - Helper for role player instantiation
  - Eliminates duplicate code in `get()` and `get_by_iid()` methods

#### Generator Enhancements (PR #92)
- **Improved code generation for relations**
  - Role cardinality annotations now properly rendered
  - Docstrings and type annotations rendering improvements
  - Location: `type_bridge/generator/`

### Bug Fixes

#### Polymorphic Role Validation (PR #92)
- **Fixed polymorphic role validation and role player IIDs**
  - Correct handling of abstract types in role player resolution
  - Fixed role player IID extraction in polymorphic queries

#### Test Fixes (PR #92)
- Fixed `manager.count()` → `manager.filter().count()` in tests
- Renamed attribute types to avoid naming collisions

### Testing

- **19 new integration tests** (`tests/integration/queries/test_social_network_queries.py`)
  - Deep inheritance (3-level: Entity → Profile → Person/Organization)
  - Self-referential symmetric relations (Friendship)
  - Geographic hierarchy chains (Person → City → Country)
  - Polymorphic role players with concrete type verification
  - Multi-value attributes with `@card(0..*)`
  - Chained relations and complex filter combinations

### Key Files Modified

- `type_bridge/crud/relation/manager.py` - Polymorphic role player resolution
- `type_bridge/generator/render/` - Role cardinality and annotations rendering
- `tests/integration/queries/test_social_network_queries.py` - New comprehensive tests

## [1.2.5] - 2026-01-31

### New Features

#### IID-preferring Role Player Matching (PR #91)
- **RelationManager now prefers IID for role player matching**
  - Uses IID for precise matching when available
  - Falls back to key attribute matching when IID not set
  - Raises clear `ValueError` when neither IID nor key attributes available
  - Location: `type_bridge/crud/relation/manager.py`

**Affected Methods:** `insert()`, `put()`, `update()`, `delete()` and `*_many` variants

### Documentation

- Updated role player matching docs in `docs/SKILL.md` and `docs/api/crud.md`

## [1.2.4] - 2026-01-30

### New Features

#### TypeDB 3.8.0 Built-in Functions (PR #88)
- **Added support for TypeDB 3.8.0 built-in functions**
  - Identity functions: `iid()`, `label()`
  - Math functions: `abs_()`, `ceil()`, `floor()`, `round_()`
  - Collection functions: `len_()`, `max_()`, `min_()`
  - Location: `type_bridge/expressions/builtins.py`

**Usage Example:**
```python
from type_bridge.expressions import iid, label, abs_, ceil, floor

# Get entity IID
query = Person.manager(db).filter(iid() == "0x1a2b3c").execute()

# Use math functions
query = Person.manager(db).filter(abs_(Age.value) > 18).execute()
```

#### Unicode XID Identifier Validation (PR #88)
- **Added Unicode identifier validation for TypeDB 3.8.0 compatibility**
  - Validates identifiers follow Unicode XID_Start/XID_Continue rules
  - Ensures TypeQL identifiers are compatible with TypeDB 3.8.0
  - Clear error messages for invalid identifiers
  - Location: `type_bridge/validation.py`

### Bug Fixes

#### Value Extraction Fix (PR #88)
- **Fixed value extraction for `_Value` concepts**
  - Changed from `.as_value()` to `.get()` for proper value extraction
  - Fixes issues with function return values and aggregations
  - Location: `type_bridge/session.py`

#### Driver Initialization Warning Fix (PR #88)
- **Fixed "Failed to initialize logging" warning**
  - Suppresses fd 2 (stderr) during TypeDB driver initialization
  - Eliminates spurious warning messages on startup
  - Location: `type_bridge/typedb_driver.py`

### Documentation

- **Added AI Assistant Skill Documentation** (`docs/SKILL.md`)
  - Guidelines for using TypeBridge with AI code assistants

### Testing

- 32 new unit tests for builtin expressions
- 7 new integration tests for `iid()` and `label()` functions
- All existing tests pass with TypeDB 3.8.0-rc0
- Fixed hardcoded port 1729 in tests to use TEST_DB_ADDRESS

### CI/CD

- **Updated CI to TypeDB 3.8.0-rc0**
  - All tests now run against TypeDB 3.8.0-rc0

### Key Files Modified

- `type_bridge/expressions/builtins.py` - New built-in function expressions
- `type_bridge/session.py` - Value extraction fix
- `type_bridge/typedb_driver.py` - Driver initialization fix
- `type_bridge/validation.py` - Unicode identifier validation
- `docs/SKILL.md` - New AI assistant documentation

## [1.2.3] - 2025-12-28

### New Features

#### Enhanced FunctionQuery System (PR #84)
- **Complete TypeQL query generation for function calls**
  - FunctionQuery generates full `match let` queries with variable binding
  - Support for scalar returns, stream returns, and composite tuples
  - Query methods: `to_call()`, `to_match_let()`, `to_fetch()`, `to_query()`
  - Pagination support with limit/offset/sort
  - Location: `type_bridge/expressions/functions.py`

**Usage Example:**
```python
from myschema.functions import count_artifacts, get_neighbor_ids

# Simple count
fn = count_artifacts()
query = fn.to_query()
# → match let $integer = count-artifacts(); fetch { "integer": $integer };

# Stream with pagination
fn = get_neighbor_ids(target_id="abc-123")
query = fn.to_query(limit=10, offset=5)
```

#### Driver Injection Support (PR #86)
- **Share TypeDB driver instances across Database objects**
  - Optional `driver` parameter in `Database.__init__()`
  - Ownership tracking with `_owns_driver` flag for lifecycle control
  - Enables connection pooling and framework integration
  - Location: `type_bridge/session.py`

**Benefits:**
- Resource efficiency (share one TCP connection)
- Application-level connection pooling strategies
- Centralized driver lifecycle management
- Backwards compatible (default behavior unchanged)

**Usage Example:**
```python
driver = TypeDB.driver("localhost:1729", Credentials("admin", "password"))

db1 = Database(database="project_a", driver=driver)  # Shares driver
db2 = Database(database="project_b", driver=driver)  # Shares driver

db1.close()  # Just clears reference
db2.close()  # Just clears reference
driver.close()  # Actually closes connection
```

#### @independent Annotation Support (PR #83)
- **Standalone attributes without entity/relation owners**
  - Add `independent = True` ClassVar to attribute classes
  - Generates `@independent` annotation in TypeQL schema
  - Enables standalone attribute insertion and queries
  - Location: `type_bridge/attribute/base.py`

**Usage Example:**
```python
class Language(String):
    """Can exist without an owner."""
    independent = True

# Generated TypeQL: attribute Language @independent, value string;
```

#### @range Validation and Schema Generation (PR #82)
- **Runtime validation with database enforcement**
  - `Integer` and `Double` validate `range_constraint` ClassVar at initialization
  - Schema generation includes `@range(min..max)` annotations
  - Also generates `@regex` and `@values` annotations from ClassVars
  - Two-layer validation: Python-side (fail-fast) + TypeDB-side (enforcement)
  - Location: `type_bridge/attribute/integer.py`, `type_bridge/attribute/double.py`

**Usage Example:**
```python
from typing import ClassVar

class Age(Integer):
    range_constraint: ClassVar[tuple[str | None, str | None]] = ("0", "150")

Age(200)  # Raises: ValueError: Age value 200 is above maximum 150

# Generated schema: attribute Age, value integer @range(0..150);
```

#### Batch IID Filtering (PR #81)
- **Django-style `iid__in` lookup for efficient batch queries**
  - Filter entities/relations by multiple IIDs in single query
  - Role player filtering: `employee__iid__in=[...]`
  - Uses flat BooleanExpr to avoid stack overflow with many IIDs
  - Location: `type_bridge/expressions/iid.py`, `type_bridge/crud/entity/manager.py`

**Usage Example:**
```python
# Fetch multiple entities by IID
persons = Person.manager(db).filter(iid__in=["0x1a2b3c", "0x4d5e6f"]).execute()

# Filter relations by role player IIDs
employments = Employment.manager(db).filter(employee__iid__in=["0x1a2b3c"]).execute()
```

**Performance:** O(1) query vs O(N) `get_by_iid()` calls.

#### TypeQL Annotation Validation (PR #86)
- **Comprehensive validation for schema annotations**
  - `@card`: Validates min ≤ max, non-negative values, detects comma syntax
  - `@regex`: Validates patterns compile as valid regex
  - `@values`: Validates at least one value, detects duplicates
  - `@range`: Validates proper `..` syntax, rejects comma/single-value
  - Clear, actionable error messages
  - Location: `type_bridge/generator/parser.py`

### Bug Fixes

#### Code Generator Fixes (PR #86)
- **Fixed relation inheritance to include keys, uniques, and cardinalities**
  - Child relations now inherit `@key`, `@unique`, and `@card` from parent
  - Ensures complete type definitions in generated code
  - Location: `type_bridge/generator/render/relations.py`

- **Fixed optional relation attributes in generated models**
  - Correct type hints with `| None` for optional fields
  - Proper default values (e.g., `timestamp: Timestamp | None = None`)
  - Respects cardinality: `@card(1)` = required, no annotation = optional
  - Location: `type_bridge/generator/render/relations.py`

- **Fixed Python literal rendering for @range annotations**
  - Range values output as numeric literals: `(1, None)` not `("1", null)`
  - Fixed type hint from `str | None` to `int | float | None`
  - Location: `type_bridge/generator/render/attributes.py`

#### Query Generation Fixes (PR #84)
- **Fixed composite variable lists in FunctionQuery**
  - Removed incorrect parentheses around variable lists
  - Correct: `match let $a, $b in func()`
  - Incorrect (previous): `match let ($a, $b) in func()`
  - Location: `type_bridge/expressions/functions.py`

#### Type Checking Fixes
- **Proper type annotations for ty type checker**
  - Use `type[Attribute]` instead of generic type
  - Use `type[Entity] | type[Relation]` for model params
  - Core library passes ty with zero warnings
  - Location: `type_bridge/crud/relation/lookup.py`, `type_bridge/schema/introspection.py`

- **Added None checks for optional attributes**
  - `assert position is not None` guards before accessing `.value`
  - Fixes pyright errors in tests
  - Location: `tests/integration/crud/test_iid_feature.py`

### Development & Tooling

#### Project Restructuring
- **Moved Python package to repository root**
  - Transitioned from monorepo (`packages/python/`) to root-level package
  - TypeScript split into separate [type-bridge-ts](https://github.com/ds1sqe/type-bridge-ts) repository
  - Simplified CI/CD configuration

#### Pre-commit Hooks
- **Comprehensive code quality automation**
  - ruff linting and formatting
  - pyright type checking
  - ty type checker for enhanced type safety
  - Location: `.pre-commit-config.yaml`

#### Type Checker Configuration
- **Configured ty rules for metaclass compatibility**
  - Overrides for tests/examples to handle metaclass-generated code
  - Rules: unknown-argument, unresolved-attribute, call-non-callable
  - Location: `pyproject.toml` [tool.ty.overrides]

### Documentation

- **FunctionQuery documentation and integration tests**
  - Comprehensive examples of query generation patterns
  - All function patterns tested (scalar, stream, composite)

- **Database driver injection guide**
  - Connection pooling examples
  - Framework integration patterns

- **Generator relation cardinality documentation**
  - Clarified `@card` behavior on relation attributes
  - Required vs optional attribute patterns

### Testing

- **1096 unit tests passing** (100% pass rate)
- **All integration tests passing**
- **0 errors with pyright and ty type checkers**

### Key Files Modified

- `type_bridge/expressions/functions.py` - Enhanced FunctionQuery
- `type_bridge/session.py` - Driver injection support
- `type_bridge/generator/parser.py` - Annotation validation
- `type_bridge/generator/render/relations.py` - Inheritance and optional attributes
- `type_bridge/generator/render/attributes.py` - Python literal rendering
- `type_bridge/crud/relation/lookup.py` - Type annotations
- `type_bridge/schema/introspection.py` - Type annotations
- `type_bridge/attribute/base.py` - @independent support
- `type_bridge/attribute/integer.py` - @range validation
- `type_bridge/attribute/double.py` - @range validation
- `.pre-commit-config.yaml` - Pre-commit hooks configuration
- `pyproject.toml` - ty type checker configuration

## [1.2.2] - 2025-12-25

### Bug Fixes

#### RelationManager IID Correlation Fix (Issue #78)
- **Fixed incorrect IID assignment in RelationManager.all()**
  - Problem: All relations were getting the same IID values for their role players instead of unique IIDs for each relation
  - Root cause: `_populate_iids` method didn't properly correlate query results to the correct relation instances
  - Solution: Capture key attribute values as variables in the query and build a lookup map for correlating results back to the correct relations
  - Impact: Critical for code relying on role player `_iid` values for deduplication or correlation
  - Example: Multiple friendships now correctly show unique IIDs for each person instead of all showing the same IIDs
  - Location: `type_bridge/session.py`, `type_bridge/crud/relation/manager.py`

### Testing
- Added 133 lines of regression tests for Issue #78
- Verifies multiple relations each get their own unique IIDs

### Key Files Modified
- `type_bridge/session.py` - Added value extraction for attribute concepts in `_extract_concept_row`
- `type_bridge/crud/relation/manager.py` - Fixed IID correlation logic (198 additions, 134 deletions)
- `tests/integration/crud/test_iid_feature.py` - Added regression tests for Issue #78

## [1.2.1] - 2025-12-25

### Bug Fixes

#### Stack Overflow Fix for __in Lookup (Issue #76)
- **Fixed TypeDB stack overflow when using `__in` lookup with many values (75+)**
  - Root cause: Deeply nested binary OR expressions `((((a or b) or c) or d)...)` caused TypeDB query planner to stack overflow
  - Solution: Use flat BooleanExpr structure for OR operations
  - Example: `manager.filter(name__in=["Alice", "Bob", ...150 names])` now works reliably
  - Location: `type_bridge/crud/entity/manager.py`, `type_bridge/crud/relation/lookup.py`, `type_bridge/expressions/boolean.py`
- **Added automatic flattening of BooleanExpr operations**
  - `BooleanExpr.and_()` and `BooleanExpr.or_()` now automatically flatten operands of the same operation type
  - Prevents deeply nested expression trees
  - Improves query compilation performance

### Testing
- Added 249 new tests for BooleanExpr flattening and __in lookup edge cases
- All tests passing

### Key Files Modified
- `type_bridge/crud/entity/manager.py` - Flat OR structure for __in lookups
- `type_bridge/crud/relation/lookup.py` - Flat OR structure for relation lookups
- `type_bridge/expressions/boolean.py` - Automatic flattening in and_() and or_()
- `tests/unit/crud/test_lookup_parser.py` - Entity lookup tests (37 tests)
- `tests/unit/crud/test_role_lookup_parser.py` - Relation lookup tests (31 tests)
- `tests/unit/expressions/test_boolean_expr.py` - BooleanExpr flattening tests (181 tests)

## [1.2.0] - 2025-12-22

### New Features

#### TypeDB 3.0 Structs Support (PR #71)
- **Parse and generate Python code for TypeDB struct types**
  - Structs are value types composed of named fields
  - Full code generator support for struct definitions
  - Location: `type_bridge/generator/`

#### Additional Annotations Support (PR #71)
- **`@range` annotation rendering** in code generator
  - Support for `@range(min..max)` constraints on attributes
  - Renders as validation metadata in generated code

#### Role Player IIDs (PR #70)
- **Populate IIDs on role player entities** when fetching relations
  - Role players now have their `_iid` field populated automatically
  - Enables direct IID-based lookups on role players

#### Generator CLI Enhancement (PR #70)
- **New `--schema-path` CLI option** for code generator
  - Specify custom path for schema file in generated output

#### Batch Delete Error Handling
- **`strict` parameter for `delete_many`** - Optional error handling for batch deletes
  - When `strict=True`, raises error if any entity not found
  - When `strict=False` (default), silently skips missing entities

### Performance Improvements

#### Batch Query Optimizations (PR #75)
- **50-100x improvement for bulk operations**
  - Batch `update_with` operations to reduce round-trips
  - Batch `_populate_iids` for efficient IID resolution
  - Significant performance gains for large datasets

#### N+1 Query Fix (PR #73)
- **Fix N+1 query problem in entity IID/type resolution**
  - Previously: 1 query per entity for IID resolution
  - Now: Single batched query for all entities
  - Major performance improvement for `all()` and `filter().execute()`

#### Batched CRUD Operations
- **Batched `update_many` and `delete_many`** operations
  - Efficient batch processing instead of per-entity queries
  - Reduced database round-trips

### Bug Fixes

- **None check in `delete_many`** - Add None check for entity in batched delete query to prevent errors when entity list contains None values

### Key Files Modified

- `type_bridge/generator/parser.py` - Struct parsing support
- `type_bridge/generator/render/` - Struct code generation
- `type_bridge/generator/__main__.py` - `--schema-path` CLI option
- `type_bridge/crud/entity/manager.py` - Batch operations, strict parameter
- `type_bridge/crud/entity/query.py` - Batch IID population
- `type_bridge/crud/relation/manager.py` - Role player IID population

## [1.1.0] - 2025-12-19

### New Features

#### Polymorphic Entity Instantiation
- **Querying a supertype now returns proper subtype instances** (Issue #65)
  - `Artifact.manager(db).all()` returns a mix of `UserStory`, `DesignAspect`, etc.
  - Each entity has the correct Python type with all subtype-specific attributes populated
  - IIDs and type information correctly extracted for each subtype

**Usage Example:**
```python
# Define type hierarchy
class Artifact(Entity):
    flags = TypeFlags(abstract=True)
    name: Name = Flag(Key)

class UserStory(Artifact):
    story_points: StoryPoints

class DesignAspect(Artifact):
    priority: Priority

# Query supertype - get proper subtypes back
artifacts = Artifact.manager(db).all()
for artifact in artifacts:
    print(type(artifact))  # UserStory, DesignAspect, etc.
    print(artifact.name)   # All have base attributes
    if isinstance(artifact, UserStory):
        print(artifact.story_points)  # Subtype-specific attributes
```

### Refactoring

#### Jinja2 Templates for Code Generation
- **Code generator now uses Jinja2 templates** instead of string concatenation
  - 6 new templates: attributes, entities, relations, functions, package_init, registry
  - Significant code reduction in render modules:
    - `registry.py`: 578 → 156 lines (-422)
    - `package.py`: 116 → 61 lines (-55)
    - `entities.py`: 234 → 198 lines (-36)

#### Typer CLI
- **Generator and migration CLIs migrated to Typer**
  - Improved help messages and command structure
  - Better argument parsing and validation

### Dependencies

- Added `jinja2>=3.1.0` - Template engine for code generation
- Added `typer>=0.15.0` - CLI framework for generator and migration tools

### Key Files Modified

- `type_bridge/crud/entity/manager.py` - Polymorphic instantiation in `get()`
- `type_bridge/crud/entity/query.py` - Polymorphic instantiation in `execute()`
- `type_bridge/crud/utils.py` - `resolve_entity_class()` utility
- `type_bridge/generator/__main__.py` - Typer CLI
- `type_bridge/generator/render/` - Jinja2 template integration
- `type_bridge/generator/templates/` - 6 new Jinja2 templates
- `type_bridge/migration/__main__.py` - Typer CLI with subcommands

## [1.0.1] - 2025-12-19

### New Features

#### TypeDB IID Support
- **Expose TypeDB Internal ID (IID) on entity and relation instances**
  - `_iid` field automatically populated when entities/relations are fetched from database
  - New `get_by_iid(iid: str)` method on EntityManager and RelationManager
  - IID populated from `get()`, `filter().execute()`, and `all()` operations

**Usage Example:**
```python
# Insert entity
person = Person(name=Name("Alice"), age=Age(30))
Person.manager(db).insert(person)

# Fetch - IID is automatically populated
fetched = Person.manager(db).get(name="Alice")
print(fetched[0]._iid)  # '0x1e00000000000000000000'

# Direct IID lookup
person = Person.manager(db).get_by_iid("0x1e00000000000000000000")
```

### Bug Fixes

- **Fixed relation IID assignment order** - Set `_iid` after role player assignments to prevent Pydantic revalidation from resetting the value

### Key Files Modified

- `type_bridge/session.py` - IID extraction functions
- `type_bridge/crud/entity/manager.py` - `get_by_iid()` method
- `type_bridge/crud/entity/query.py` - IID extraction from results
- `type_bridge/crud/relation/manager.py` - `get_by_iid()` method
- `type_bridge/crud/relation/query.py` - IID extraction from results

## [1.0.0] - 2025-12-15

### New Features

#### Django-style Migration System
- **Complete migration framework for TypeDB schema evolution**
  - Auto-generate migrations from Python model changes
  - Apply and rollback migrations with transaction safety
  - Track migration state in TypeDB database
  - CLI commands: `type-bridge makemigrations`, `type-bridge migrate`
  - Location: `type_bridge/migration/` (2872 lines)

- **Migration Operations**
  - `AddAttribute` - Add new attribute types
  - `AddEntity` - Add new entity types
  - `AddRelation` - Add new relation types with roles
  - `AddOwnership` - Add attribute ownership to types
  - `AddRolePlayer` - Add role players to relations
  - `RemoveAttribute`, `RemoveEntity`, `RemoveRelation` - Remove types
  - `RunTypeQL` - Execute raw TypeQL for custom migrations
  - All operations support forward and rollback
  - Location: `type_bridge/migration/operations.py`

- **Migration Generator**
  - Auto-detect schema changes by comparing Python models to database
  - Generate migration files with operations
  - Support for incremental migrations (detect only changes)
  - Location: `type_bridge/migration/generator.py`

- **Migration Executor**
  - Apply pending migrations in order
  - Rollback migrations in reverse order
  - Dry-run mode for previewing changes
  - `sqlmigrate` for viewing generated TypeQL
  - Location: `type_bridge/migration/executor.py`

- **Migration State Tracking**
  - Track applied migrations in TypeDB
  - Location: `type_bridge/migration/state.py`

- **Model Registry**
  - Register models for migration tracking
  - Auto-discover models from modules
  - Location: `type_bridge/migration/registry.py`

#### Schema Introspection
- **Query existing schema from TypeDB database**
  - Introspect entities, relations, attributes, and ownerships
  - TypeDB 3.x compatible queries
  - Model-aware introspection for efficient checking
  - Location: `type_bridge/schema/introspection.py` (527 lines)

#### Breaking Change Detection
- **Analyze schema changes for safety**
  - Detect breaking vs safe changes
  - Categories: BREAKING, SAFE, WARNING
  - Check role player narrowing, type removal, etc.
  - Location: `type_bridge/schema/breaking.py` (411 lines)

#### Enhanced Schema Diff
- **Improved schema comparison**
  - Compare by TypeDB type name instead of Python object identity
  - Detect modified entities, relations, and role players
  - Track attribute and ownership changes
  - Location: `type_bridge/schema/info.py`, `type_bridge/schema/diff.py`

### Bug Fixes

#### TypeDB 3.x Compatibility
- **Fixed schema comparison using Python object identity instead of type name**
  - `SchemaInfo.compare()` now correctly matches entities/relations by type name

- **Fixed migration executor to execute operations separately**
  - TypeDB 3.x doesn't allow multiple `define` blocks in single query

- **Fixed schema introspection to query ownership from schema definition**
  - Uses `match {type_name} owns $a;` for schema queries

- **Fixed migration state tracking for TypeDB 3.x @key semantics**
  - Uses composite key (`migration_id`) instead of dual `@key` attributes

### Testing

- **All 391 integration tests passing**
- Added comprehensive migration test suite
- Added role player diff tests
- Added schema introspection tests

### Key Files Added

- `type_bridge/migration/__init__.py` - Migration module exports
- `type_bridge/migration/__main__.py` - CLI commands
- `type_bridge/migration/base.py` - Migration base class
- `type_bridge/migration/operations.py` - Migration operations
- `type_bridge/migration/generator.py` - Auto-generation
- `type_bridge/migration/executor.py` - Apply/rollback
- `type_bridge/migration/loader.py` - Load migration files
- `type_bridge/migration/state.py` - State tracking
- `type_bridge/migration/registry.py` - Model registry
- `type_bridge/schema/introspection.py` - Schema introspection
- `type_bridge/schema/breaking.py` - Breaking change detection
- `tests/integration/migration/` - Migration integration tests
- `tests/integration/schema/test_role_player_diff.py` - Role player tests

### Usage Example

```python
from type_bridge.migration import MigrationGenerator, MigrationExecutor
from type_bridge import Database

db = Database("localhost:1729", "mydb")

# Generate migration from models
generator = MigrationGenerator(db, "./migrations")
generator.generate(models=[Person, Company], name="initial")

# Apply migrations
executor = MigrationExecutor(db, "./migrations")
results = executor.migrate()

# Rollback
executor.rollback()
```

### CLI Usage

```bash
# Generate migrations
type-bridge makemigrations ./migrations --models myapp.models

# Apply migrations
type-bridge migrate ./migrations

# Show migration status
type-bridge showmigrations ./migrations

# Preview TypeQL
type-bridge sqlmigrate ./migrations 0001_initial
```

## [0.9.4] - 2025-12-12

### New Features

#### Debug Logging Support (Issue #43)
- **Added comprehensive logging throughout TypeBridge using Python's standard `logging` module**
  - See generated TQL queries during CRUD operations
  - Hierarchical logger structure for fine-grained control
  - Documentation: `docs/api/logging.md`

### Bug Fixes

#### Type Safety Improvements
- Fixed pyright errors for `TransactionType.name` access in session.py
  - Added `_tx_type_name()` helper function for type-safe transaction type logging

### Documentation

- Added `docs/api/logging.md` - Comprehensive logging configuration guide
- Updated `docs/DEVELOPMENT.md` with logging section

### Key Files Modified

- `type_bridge/session.py` - Fixed type errors, added logging
- `type_bridge/query.py` - Added logging
- `type_bridge/validation.py` - Added logging
- `type_bridge/schema/manager.py` - Added logging
- `type_bridge/schema/migration.py` - Added logging
- `type_bridge/crud/entity/manager.py` - Added logging
- `type_bridge/crud/entity/query.py` - Added logging
- `type_bridge/crud/entity/group_by.py` - Added logging
- `type_bridge/crud/relation/manager.py` - Added logging
- `type_bridge/crud/relation/query.py` - Added logging
- `type_bridge/crud/relation/group_by.py` - Added logging
- `type_bridge/generator/__main__.py` - Added logging
- `type_bridge/generator/render/attributes.py` - Added logging
- `type_bridge/generator/render/entities.py` - Added logging
- `type_bridge/generator/render/relations.py` - Added logging
- `type_bridge/models/entity.py` - Added logging
- `type_bridge/models/relation.py` - Added logging
- `docs/api/logging.md` - New documentation
- `docs/DEVELOPMENT.md` - Added logging section

## [0.9.3] - 2025-12-12

### Documentation

#### @key Attribute Requirement for update() (Issue #45)
- **Added prominent documentation explaining that `update()` requires @key attributes**
  - New section "Important: @key Attributes Required for update()" in CRUD docs
  - Clear examples showing proper `@key` attribute definition
  - Error scenarios documented: no `@key` defined, `@key` value is `None`
  - Guidance for UUID/ID fields as `@key` attributes
  - Cross-reference to Exception Handling section
  - Location: `docs/api/crud.md` (lines 369-413)

### Key Files Modified

- `docs/api/crud.md` - Added @key requirement documentation in Update Operations section

## [0.9.2] - 2025-12-12

### New Features

#### KeyAttributeError Exception (Issue #44)
- **Added `KeyAttributeError` exception for @key validation failures**
  - Raised when @key attribute is None during update/delete
  - Raised when no @key attributes are defined on entity
  - Structured attributes: `entity_type`, `operation`, `field_name`, `all_fields`
  - Helpful error messages with hints for fixing issues
  - Inherits from `ValueError` for backward compatibility
  - Location: `type_bridge/crud/exceptions.py`

### Testing

- Added 7 unit tests for `KeyAttributeError`
- **813 unit tests** passing

### Key Files Added/Modified

- `type_bridge/crud/exceptions.py` - Added `KeyAttributeError` class
- `type_bridge/crud/__init__.py` - Export `KeyAttributeError`
- `type_bridge/__init__.py` - Export `KeyAttributeError` in public API
- `type_bridge/crud/entity/manager.py` - Use `KeyAttributeError`
- `type_bridge/crud/entity/query.py` - Use `KeyAttributeError`
- `tests/unit/exceptions/test_exceptions.py` - Added KeyAttributeError tests

### Usage Example

```python
from type_bridge import KeyAttributeError

try:
    manager.update(entity_with_none_key)
except KeyAttributeError as e:
    print(f"Entity: {e.entity_type}")
    print(f"Operation: {e.operation}")
    print(f"Field: {e.field_name}")
```

## [0.9.1] - 2025-12-11

### New Features

#### Enhanced Code Generator (PR #53)

- **Registry Module** - Generates `registry.py` with schema metadata as Python dictionaries
  - Entity/relation attributes, roles, and inheritance info
  - JSON Schema fragments for validation
  - Convenience lookup functions
  - Schema hash for change detection
  - Location: `type_bridge/generator/render/registry.py`

- **Enhanced Function Generation** - Generic `FunctionCallExpr[T]` with precise return type hints
  - Support for all TypeDB function variations: stream, scalar, tuple, optional returns
  - Added `bool` to type mapping
  - Improved docstrings with return type documentation
  - Location: `type_bridge/generator/render/functions.py`

- **TypeQL Parser Enhancements**
  - `@independent` attribute flag support
  - `@range(min..max)` constraint parsing (integers, floats, dates, datetimes, open-ended)
  - `@card` on `plays` declarations with inheritance
  - `@card` on `relates` declarations
  - `//` C-style comments alongside `#` comments
  - Comment annotations parsing (`@prefix`, `@tags`, etc.)
  - Location: `type_bridge/generator/parser.py`, `type_bridge/generator/typeql.lark`

### Testing

- Added comprehensive generator unit tests for annotations, functions, and registry
- **1,268 total tests** passing

### Key Files Added/Modified

- `type_bridge/generator/render/registry.py` - Registry module generation (new)
- `type_bridge/generator/annotations.py` - Annotation parsing (new)
- `type_bridge/generator/render/functions.py` - Enhanced function generation
- `type_bridge/generator/parser.py` - Parser enhancements
- `type_bridge/generator/typeql.lark` - Grammar updates
- `type_bridge/generator/models.py` - New annotation models
- `type_bridge/expressions/functions.py` - Generic FunctionCallExpr
- `docs/api/generator.md` - Updated documentation

### Contributors

- @CaliLuke - Generator enhancements

## [0.9.0] - 2025-12-11

### New Features

#### Type-Safe Role Player Expressions (PR #42)
- **Type-safe role player field expressions**
  - Access role player attributes with type safety: `Employment.employee.age.gte(Age(30))`
  - `RoleRef` class for class-level role access
  - `RolePlayerFieldRef` for type-safe attribute access
  - `RolePlayerNumericFieldRef` for numeric comparison methods
  - `RolePlayerStringFieldRef` for string-specific methods (contains, like, regex)
  - Location: `type_bridge/fields/role.py`

- **Django-style role-player lookup filters**
  - Filter by role player attributes: `filter(employee__age__gt=30)`
  - Support for comparison operators: `__eq`, `__gt`, `__lt`, `__gte`, `__lte`
  - Support for string operators: `__contains`, `__like`, `__regex`
  - Location: `type_bridge/crud/relation/lookup.py`

- **Added `order_by()` method to EntityQuery and RelationQuery**
  - Sort results by entity/relation attributes or role player attributes
  - Supports ascending (default) and descending (`-field`) order
  - Role-player sorting: `order_by('employee__age', '-salary')`
  - Location: `type_bridge/crud/entity/query.py`, `type_bridge/crud/relation/query.py`

- **Added public `Relation.get_roles()` method**
  - Clean API for accessing relation roles without internal `_roles` access
  - Returns: `dict[str, Role]` mapping role names to Role instances
  - Location: `type_bridge/models/relation.py`

### Bug Fixes

- **Fixed `RelationQuery.filter()` to support Django-style kwargs**
  - Chained `.filter()` calls now properly support `**filters` parameter
  - Location: `type_bridge/crud/relation/query.py`

### Testing

- Added `TestCombinedWithPagination` integration tests
- Added `TestRoleMultiAttributeAccess` unit tests
- All type checks pass without suppressions (uses `isinstance` for type narrowing)
- **806 unit tests** + **377 integration tests** = **1,183 total tests**

### Key Files Added/Modified

- `type_bridge/fields/role.py` - RoleRef and RolePlayerFieldRef classes
- `type_bridge/crud/relation/lookup.py` - Django-style lookup parser
- `type_bridge/crud/relation/query.py` - RelationQuery with filter and order_by
- `type_bridge/crud/entity/query.py` - EntityQuery with order_by
- `type_bridge/models/relation.py` - Added get_roles() method
- `type_bridge/generator/render/relations.py` - Updated generated code patterns
- `tests/unit/fields/test_role_ref.py` - RoleRef unit tests
- `tests/integration/queries/test_role_field_expressions.py` - Integration tests

### Usage Examples

```python
from type_bridge import Relation, Role, Entity, TypeFlags, String, Integer

class Age(Integer):
    pass

class Name(String):
    pass

class Person(Entity):
    flags = TypeFlags(name="person")
    name: Name = Flag(Key)
    age: Age | None = None

class Employment(Relation):
    flags = TypeFlags(name="employment")
    employee: Role[Person] = Role("employee", Person)

# Type-safe role player expression
results = Employment.manager(db).filter(
    Employment.employee.age.gte(Age(30))
).execute()

# Django-style lookup
results = Employment.manager(db).filter(employee__age__gt=30).execute()

# Combined with sorting and pagination
results = (
    Employment.manager(db)
    .filter(Employment.employee.age.gte(Age(25)), salary__gte=80000)
    .order_by("employee__age", "-salary")
    .limit(10)
    .execute()
)
```

## [0.8.1] - 2025-12-11

### New Features

#### TypeDB Function Support in Code Generator
- **Parse TypeQL `fun` declarations with parameters and return types**
  - Generate Python function wrappers that return `FunctionCallExpr` objects
  - Auto-generate `functions.py` module when functions are defined in schema
  - Support for all TypeDB data types (string, integer, date, datetime, double, boolean, decimal, duration)
  - Location: `type_bridge/generator/render/functions.py`

- **Added `FunctionCallExpr` class for building function calls in queries**
  - New expression type for calling TypeDB functions
  - Location: `type_bridge/expressions/functions.py`

#### Lark-based Parser
- **Migrated from regex-based parser to robust Lark grammar**
  - Added formal grammar file (`typeql.lark`) for better maintainability
  - Improved handling of edge cases (whitespace, optional clauses)
  - Better support for TypeDB 3.0 features
  - Location: `type_bridge/generator/typeql.lark`, `type_bridge/generator/parser.py`

### Bug Fixes

#### Parser Grammar Fixes
- **Fixed parsing of `sub` and `@abstract` in entity/relation bodies**
  - Now correctly handles patterns like `entity page @abstract, sub content,`
  - Supports `sub` appearing anywhere in the type definition, not just at the start
- **Fixed parsing of `@card` annotations on `plays` and `relates` statements**
  - Now correctly parses `plays posting:post @card(1)` and `relates subject @card(1)`

### Testing

- Added 136 new unit tests for function parsing and rendering
- All 808 tests passing (520 unit + 288 integration)

### Key Files Added/Modified

- `type_bridge/generator/typeql.lark` - Formal TypeQL grammar (75 lines)
- `type_bridge/generator/parser.py` - Rewritten with Lark integration
- `type_bridge/generator/models.py` - Added `FunctionSpec`, `ParameterSpec`
- `type_bridge/generator/render/functions.py` - Function code generation
- `type_bridge/expressions/functions.py` - `FunctionCallExpr` class
- `type_bridge/expressions/__init__.py` - Export `FunctionCallExpr`
- `type_bridge/generator/__init__.py` - Expose function parsing API
- `tests/unit/generator/test_functions.py` - Function unit tests

## [0.8.0] - 2025-12-11

### New Features

#### Code Generator (TypeQL → Python)
- **Added `type_bridge.generator` module for generating Python models from TypeQL schema files**
  - Eliminates manual synchronization between `.tql` schemas and Python code
  - Write schema once in TypeQL, generate type-safe Python models automatically
  - Location: `type_bridge/generator/`

- **CLI interface for code generation**
  - Usage: `python -m type_bridge.generator schema.tql -o ./models/`
  - Options: `--version`, `--no-copy-schema`, `--implicit-keys`
  - Location: `type_bridge/generator/__main__.py`

- **Programmatic API**
  - `generate_models(schema, output_dir)` - Main generation function
  - `parse_tql_schema(schema_content)` - Parse TypeQL to intermediate representation
  - Location: `type_bridge/generator/__init__.py`

- **Full TypeDB 3.x schema support**
  - All value types: string, integer, double, decimal, boolean, date, datetime, datetime-tz, duration
  - Entity and relation inheritance (`sub` declarations)
  - Abstract types (`@abstract`)
  - Attribute constraints: `@key`, `@unique`, `@card`, `@regex`, `@values`
  - Role definitions and `plays` declarations
  - Comment annotations for customization (`# @prefix:`, `# @internal`)

- **Generated package structure**
  ```
  output_dir/
  ├── __init__.py      # Package exports, SCHEMA_VERSION, schema_text()
  ├── attributes.py    # Attribute class definitions
  ├── entities.py      # Entity class definitions
  ├── relations.py     # Relation class definitions
  └── schema.tql       # Copy of original schema
  ```

### Bug Fixes

#### Optional Attribute Update Fix
- **Fixed silent update failures for optional attributes** (Resolves [#47](https://github.com/ds1sqe/type-bridge/issues/47))
  - Previously: Updating an entity with an optional attribute set to `None` could silently fail
  - Now: Properly handles `None` values in update operations
  - Location: `type_bridge/crud/entity/manager.py`

### Testing

- **Added comprehensive generator test suite**
  - 62 unit tests covering parser, naming utilities, and renderers
  - 18 integration tests verifying generated code imports and executes correctly
  - Test fixtures with complex TypeQL schemas
  - Location: `tests/unit/generator/`, `tests/integration/generator/`

- **Expanded lookup filter tests**
  - Additional test coverage for lookup filter parsing and execution
  - Location: `tests/unit/crud/test_lookup_parser.py`, `tests/integration/queries/test_lookup_filters.py`

### Documentation

- **Added generator documentation**
  - Complete API reference and usage guide
  - CLI reference and examples
  - Supported TypeQL features and cardinality mapping
  - Best practices for generated code management
  - Location: `docs/api/generator.md`

- **Updated project documentation**
  - Added generator to project structure in CLAUDE.md
  - Updated README.md with code generator feature

### Key Files Added/Modified

- `type_bridge/generator/__init__.py` - Public API: `generate_models()`, `parse_tql_schema()`
- `type_bridge/generator/__main__.py` - CLI interface
- `type_bridge/generator/models.py` - `ParsedSchema`, `AttributeSpec`, `EntitySpec`, `RelationSpec`
- `type_bridge/generator/parser.py` - TypeQL parser with inheritance resolution
- `type_bridge/generator/naming.py` - kebab-case → PascalCase/snake_case utilities
- `type_bridge/generator/render/` - Code generation renderers (attributes, entities, relations, package)
- `type_bridge/crud/entity/manager.py` - Optional attribute update fix
- `docs/api/generator.md` - Generator documentation

### Usage Examples

#### CLI Usage
```bash
# Generate models from a schema file
python -m type_bridge.generator schema.tql -o ./myapp/models/

# With options
python -m type_bridge.generator schema.tql \
    --output ./myapp/models/ \
    --version 2.0.0 \
    --implicit-keys id
```

#### Programmatic Usage
```python
from type_bridge.generator import generate_models

# From a file path
generate_models("schema.tql", "./myapp/models/")

# From schema text
schema = """
define
entity person, owns name @key;
attribute name, value string;
"""
generate_models(schema, "./myapp/models/")
```

#### Using Generated Models
```python
from myapp.models import attributes, entities, relations
from myapp.models import SCHEMA_VERSION, schema_text

# Access generated classes
person = entities.Person(name=attributes.Name("Alice"))

# Get schema version
print(SCHEMA_VERSION)  # "1.0.0"
```

## [0.7.2] - 2025-12-10

### Breaking Changes

#### New Exceptions for Delete Operations
- **Added `EntityNotFoundError`** - Raised when deleting an entity that doesn't exist
  - Now raised for both keyed and keyless entities when no match is found
  - Previously: keyed entities silently succeeded, keyless raised `ValueError`
  - Subclass of `LookupError`

- **Added `RelationNotFoundError`** - Raised when deleting a relation that doesn't exist
  - Raised when relation with given role players is not found
  - Previously: silently succeeded
  - Subclass of `LookupError`

- **Added `NotUniqueError`** - Raised when keyless entity matches multiple records
  - Replaces `ValueError` for multiple match scenarios
  - Subclass of `ValueError`
  - Suggestion to use `filter().delete()` for bulk deletion

### Migration Guide

```python
# Handling non-existent entity deletion (NEW in v0.7.2)
from type_bridge import EntityNotFoundError, RelationNotFoundError, NotUniqueError

# Entity with @key that doesn't exist
try:
    manager.delete(nonexistent_entity)
except EntityNotFoundError:
    print("Entity was already deleted or never existed")

# Relation that doesn't exist
try:
    relation_manager.delete(nonexistent_relation)
except RelationNotFoundError:
    print("Relation was already deleted or never existed")

# Entity without @key matching multiple records
try:
    manager.delete(keyless_entity)
except NotUniqueError:
    print("Multiple entities matched - use filter().delete() for bulk deletion")

# Bulk delete with __in (migrating from v0.7.0)
# OLD: manager.delete_many(name__in=["Alice", "Bob"])
# NEW:
count = manager.filter(name__in=["Alice", "Bob"]).delete()
```

### Key Files Modified

- `type_bridge/crud/exceptions.py` - **NEW** - Exception classes
- `type_bridge/crud/__init__.py` - Export exceptions
- `type_bridge/crud/entity/manager.py` - Add existence check before delete
- `type_bridge/crud/relation/manager.py` - Add existence check before delete
- `type_bridge/__init__.py` - Export exceptions

## [0.7.1] - 2025-12-09

### Breaking Changes

#### Delete API Refactored to Instance-Based Pattern
- **Changed `EntityManager.delete()` signature**
  - Old: `delete(**filters) -> int` (filter-based, returns count)
  - New: `delete(entity: E) -> E` (instance-based, returns deleted entity)
  - Uses `@key` attributes to identify entity (same pattern as `update()`)
  - Related: [Issue #37](https://github.com/ds1sqe/type-bridge/issues/37)

- **Changed `EntityManager.delete_many()` signature**
  - Old: `delete_many(**filters) -> int` (filter-based with `__in` support)
  - New: `delete_many(entities: list[E]) -> list[E]` (instance list, returns list)

- **Changed `RelationManager.delete()` and `delete_many()` similarly**
  - Uses role players' `@key` attributes to identify the relation
  - Each role player is matched by their `@key` attribute

### New Features

#### Instance Delete Methods
- **Added `Entity.delete(connection)` instance method**
  - Delete entity directly: `alice.delete(db)`
  - Returns self for chaining
  - Location: `type_bridge/models/entity.py`

- **Added `Relation.delete(connection)` instance method**
  - Delete relation directly: `employment.delete(db)`
  - Returns self for chaining
  - Location: `type_bridge/models/relation.py`

#### Fallback for Entities Without @key
- **Entities without `@key` can still be deleted** if they match exactly 1 record
  - Matches by ALL non-None attributes
  - Raises `ValueError` if 0 or >1 matches found
  - Provides safer delete behavior than filter-based approach

### Migration Guide

```python
# OLD (v0.7.0): Filter-based deletion
deleted_count = manager.delete(name="Alice")  # Returns int

# NEW (v0.7.1): Instance-based deletion
alice = manager.get(name="Alice")[0]
deleted = manager.delete(alice)  # Returns Alice instance

# OR use instance method
alice.delete(db)  # Returns alice

# For filter-based deletion, use filter().delete()
count = manager.filter(name__in=["Alice", "Bob"]).delete()  # Still returns int
count = manager.filter(Age.gt(Age(65))).delete()  # Expression filters
```

### Key Files Modified

- `type_bridge/crud/entity/manager.py` - Refactored `delete()`, `delete_many()`
- `type_bridge/crud/relation/manager.py` - Refactored `delete()`, `delete_many()`
- `type_bridge/models/entity.py` - Added `delete()` instance method
- `type_bridge/models/relation.py` - Added `delete()` instance method

## [0.7.0] - 2025-12-08

### 🚀 New Features

#### TransactionContext for Shared Operations
- **Added `TransactionContext` class for sharing transactions across operations**
  - Multiple managers can share a single transaction
  - Auto-commit on context exit, rollback on exception
  - Location: `type_bridge/session.py`

```python
with db.transaction(TransactionType.WRITE) as tx:
    person_mgr = Person.manager(tx)     # reuses tx
    artifact_mgr = Artifact.manager(tx)  # same tx
    # ... operations commit together
```

#### Unified Connection Type
- **Added `Connection` type alias for flexible connection handling**
  - `Connection = Database | Transaction | TransactionContext`
  - All managers accept any Connection type
  - `ConnectionExecutor` handles transaction reuse internally
  - Location: `type_bridge/session.py`

#### Entity Dict Helpers
- **Added `Entity.to_dict()` for serialization**
  - Unwraps Attribute instances to `.value`
  - Supports `include`, `exclude`, `by_alias`, `exclude_unset` options
- **Added `Entity.from_dict()` for deserialization**
  - Optional `field_mapping` for external key names
  - `strict=False` mode to ignore unknown fields
  - Location: `type_bridge/models/entity.py`

```python
person.to_dict()  # {'name': 'Alice', 'age': 30}
Person.from_dict(payload, field_mapping={"display-id": "display_id"})
```

#### Django-style Lookup Filters
- **Added lookup suffix operators to `filter()`**
  - `__contains`, `__startswith`, `__endswith`, `__regex` for strings
  - `__gt`, `__gte`, `__lt`, `__lte` for comparisons
  - `__in` for disjunction (multiple values)
  - `__isnull` for null checks
  - Location: `type_bridge/crud/entity/manager.py`

```python
person_manager.filter(name__startswith="Al", age__gt=30).execute()
person_manager.filter(status__in=["active", "pending"]).execute()
```

#### Bulk Operations
- **Added `EntityManager.update_many()`** - Update multiple entities in one transaction
- **Added `EntityManager.delete_many()`** - Bulk delete with `__in` filter support

### 📚 Documentation

- **Comprehensive documentation update**
  - Fixed broken example paths in README.md
  - Added Connection types documentation to docs/api/crud.md
  - Added TransactionContext usage examples
  - Added lookup filter documentation with TypeQL mappings
  - Added dict helpers documentation to docs/api/entities.md

### 🔧 Maintenance

- Fixed version mismatch between pyproject.toml and __init__.py
- Added `typings/` stubs for `isodate` and `typedb.driver`

### 📦 Key Files Modified

- `type_bridge/session.py` - Added TransactionContext, Connection, ConnectionExecutor
- `type_bridge/models/entity.py` - Added to_dict(), from_dict()
- `type_bridge/crud/entity/manager.py` - Added lookup filters, update_many, delete_many
- `type_bridge/crud/relation/manager.py` - Unified connection handling
- `docs/api/crud.md` - New sections for transactions, lookups, bulk ops
- `docs/api/entities.md` - Dict helpers documentation

## [0.6.4] - 2025-12-04

### 🚀 New Features

#### CRUD PUT Operations (Idempotent Insert)
- **Added `EntityManager.put()` for idempotent entity insertion**
  - Inserts entity only if it doesn't already exist
  - Safe to call multiple times without creating duplicates
  - Uses TypeQL's PUT clause for atomic match-or-insert semantics
  - Location: `type_bridge/crud/entity/manager.py`

- **Added `EntityManager.put_many()` for bulk idempotent insertion**
  - All-or-nothing semantics: entire pattern must match or all is inserted
  - Efficient batch operations for data synchronization

- **Added `RelationManager.put()` for idempotent relation insertion**
  - Same PUT semantics for relations with role players
  - Prevents duplicate relationships
  - Location: `type_bridge/crud/relation/manager.py`

- **Added `RelationManager.put_many()` for bulk relation PUT**
  - Batch idempotent insertion for relations

#### Use Cases
- Data import scripts (safe re-runs)
- Ensuring reference data exists
- Synchronization with external systems
- Idempotent API endpoints

### 📚 Documentation

- **Updated `docs/api/crud.md`** with PUT operations section
  - Comparison table: INSERT vs PUT behavior
  - All-or-nothing semantics explanation
  - Usage examples for entities and relations

- **Added `examples/basic/crud_08_put.py`** tutorial
  - Demonstrates PUT vs INSERT differences
  - Shows idempotent behavior patterns

### 🧪 Testing

- **Added entity PUT integration tests** (`tests/integration/crud/entities/test_put.py`)
  - Single put, bulk put_many
  - Idempotency verification
  - All-or-nothing behavior

- **Added relation PUT integration tests** (`tests/integration/crud/relations/test_put.py`)
  - Relation put operations
  - Role player handling

### 📦 Key Files Modified

- `type_bridge/crud/entity/manager.py` - Added `put()`, `put_many()`
- `type_bridge/crud/relation/manager.py` - Added `put()`, `put_many()`
- `docs/api/crud.md` - PUT documentation
- `examples/basic/crud_08_put.py` - New tutorial
- `tests/integration/crud/entities/test_put.py` - Entity PUT tests
- `tests/integration/crud/relations/test_put.py` - Relation PUT tests
- `README.md` - Updated features

### 💡 Usage Examples

```python
# Single PUT (idempotent insert)
alice = Person(name=Name("Alice"), age=Age(30))
person_manager.put(alice)
person_manager.put(alice)  # No duplicate created

# Bulk PUT
persons = [Person(name=Name("Bob")), Person(name=Name("Carol"))]
person_manager.put_many(persons)
person_manager.put_many(persons)  # No duplicates

# Relation PUT
employment = Employment(employee=alice, employer=techcorp)
employment_manager.put(employment)
```

## [0.6.3] - 2025-12-04

### 🚀 New Features

#### Multi-Player Roles
- **Added `Role.multi()` for roles playable by multiple entity types**
  - Syntax: `origin: Role[Document | Email] = Role.multi("origin", Document, Email)`
  - Eliminates need for artificial supertype hierarchies
  - Generates multiple `plays` declarations in TypeQL schema
  - Location: `type_bridge/models/role.py`
- **Full CRUD support for multi-role relations**
  - Filter by specific player type: `manager.get(origin=doc)`
  - Chainable operations work with multi-roles
  - Batch insert with mixed player types supported
- **Runtime validation**: TypeError if wrong player type assigned
- **Pydantic integration**: Union types provide IDE/type-checker support

#### TypeDB 3.7 Compatibility
- **Verified compatibility with TypeDB 3.7.0-rc0**
- Updated documentation to reflect tested TypeDB version

### 🐛 Bug Fixes

#### Inherited Attribute Filter Bug
- **Fixed filters on inherited attributes being silently ignored**
  - Root cause: `get_owned_attributes()` was used instead of `get_all_attributes()` in filter operations
  - Affected methods: `EntityManager.delete()`, `EntityQuery.delete()`, `QueryBuilder.match_entity()`
  - Example: `Dog.manager(db).get(name=LivingName("Buddy"))` now works when `name` is inherited from parent `Living` class
  - Location: `type_bridge/crud/entity/query.py:215`, `type_bridge/crud/entity/manager.py:219`, `type_bridge/query.py:193`
- **Impact**: Dictionary-based filters (`get()`, `delete()`) now correctly handle inherited attributes in subtype queries

### 🧪 Testing

#### Multi-Role Tests
- **Multi-role integration tests** (`tests/integration/crud/relations/test_multi_role.py`) - 37 tests
  - Insert relations with different role player types
  - Filter by multi-role players
  - Delete filtered by multi-role
  - Chainable `update_with` operations
  - Multi-role with 3+ entity types
- **Multi-role unit tests** (`tests/unit/core/test_multi_role_players.py`)
  - Role.multi() API validation
  - Type safety and runtime validation

#### Inherited Attribute Filter Tests
- **Created unit tests** (`tests/unit/core/test_inherited_attribute_filter.py`) with 9 tests:
  - `get_owned_attributes()` vs `get_all_attributes()` behavior verification
  - `QueryBuilder.match_entity()` with inherited/owned/mixed attribute filters
  - Deep inheritance chain (grandparent → parent → child) attribute access
- **Created integration tests** (`tests/integration/crud/test_inherited_attribute_filter.py`) with 5 tests:
  - `get()` with inherited key attribute
  - `delete()` with inherited attribute filter
  - Combined inherited + owned attribute filters

### 📦 Key Files Modified

- `type_bridge/models/role.py` - Added `Role.multi()` and multi-player support
- `type_bridge/schema/info.py` - Generate multiple `plays` declarations
- `type_bridge/crud/relation/manager.py` - Multi-role query handling
- `type_bridge/crud/relation/query.py` - Multi-role filtering support
- `docs/api/relations.md` - Added "Multi-player Roles" documentation
- `type_bridge/crud/entity/query.py` - Fixed `delete()` to use `get_all_attributes()`
- `type_bridge/crud/entity/manager.py` - Fixed `delete()` to use `get_all_attributes()`
- `type_bridge/query.py` - Fixed `match_entity()` to use `get_all_attributes()`
- `tests/integration/crud/relations/test_multi_role.py` - New multi-role test suite (37 tests)
- `tests/unit/core/test_multi_role_players.py` - New multi-role unit tests

## [0.6.0] - 2025-11-24

### 🚀 New Features

#### Chainable Delete and Update Operations
- **Added `EntityQuery.delete()` for chainable deletion**
  - Delete entities after complex filtering: `manager.filter(Age.gt(Age(65))).delete()`
  - Builds TypeQL delete query from both dict-based and expression-based filters
  - Single atomic transaction with automatic rollback on error
  - Returns count of deleted entities (0 if no matches)
  - Location: `type_bridge/crud.py:626-676`

- **Added `EntityQuery.update_with(func)` for functional bulk updates**
  - Update multiple entities using lambda or named functions
  - Example: `manager.filter(Age.gt(Age(30))).update_with(lambda p: setattr(p, 'age', Age(p.age.value + 1)))`
  - Fetches matching entities, applies function, updates all in single transaction
  - Returns list of updated entities (empty list if no matches)
  - Error handling: Stops immediately and raises error if function fails on any entity
  - All updates in single atomic transaction (all-or-nothing)
  - Location: `type_bridge/crud.py:678-730`

- **Helper methods added**
  - `_build_update_query(entity)`: Builds TypeQL update query for single entity
  - `_is_multi_value_attribute(flags)`: Checks attribute cardinality
  - Reuses existing EntityManager logic for consistency

#### Benefits
1. **Chainable API**: Natural method chaining for complex operations
2. **Type-safe**: Full integration with expression-based filtering
3. **Atomic transactions**: All operations are all-or-nothing
4. **Functional updates**: Clean lambda/function-based bulk updates
5. **Consistent API**: Works seamlessly with existing filter() method

#### AttributeFlags Configuration for Attribute Type Names
- **Added `AttributeFlags.name` field**
  - Explicitly override attribute type name: `flags = AttributeFlags(name="person_name")`
  - Use case: Interop with existing TypeDB schemas, legacy naming conventions
  - Location: `type_bridge/attribute/flags.py:229`

- **Added `AttributeFlags.case` field**
  - Apply case formatting to attribute type names: `flags = AttributeFlags(case=TypeNameCase.SNAKE_CASE)`
  - Supports: CLASS_NAME (default), LOWERCASE, SNAKE_CASE, KEBAB_CASE
  - Use case: Consistent naming conventions across large schemas
  - Location: `type_bridge/attribute/flags.py:230`

- **Updated `Attribute.__init_subclass__` to use AttributeFlags**
  - Priority: flags.name > attr_name > flags.case > class.case > default CLASS_NAME
  - Respects both explicit name and case formatting
  - Location: `type_bridge/attribute/base.py:108-126`

#### Benefits
1. **Flexible naming**: Support for legacy schemas and naming conventions
2. **Consistent API**: Mirrors TypeFlags.name pattern for entities/relations
3. **Migration friendly**: Easier interop with existing TypeDB databases
4. **Developer choice**: Explicit name or automatic case formatting

### 🏗️ Refactoring

#### Modularized CRUD Operations
- **Refactored monolithic `crud.py` (3008 lines) into modular structure**
  - Split into 11 focused modules under `crud/` directory
  - Entity operations: `crud/entity/` with manager, query, and group_by modules
  - Relation operations: `crud/relation/` with manager, query, and group_by modules
  - Shared utilities: `crud/utils.py` for `format_value` and `is_multi_value_attribute`
  - Base definitions: `crud/base.py` for type variables
- **Benefits**:
  - Eliminated code duplication (shared utilities now have single implementations)
  - Improved maintainability (files are now 200-800 lines each)
  - Better code organization and discoverability
  - Preserved backward compatibility (all imports still work)
- **Impact**: No breaking changes, all existing code continues to work

#### Modularized Models
- **Previously refactored `models.py` into modular structure**
  - Split into `models/` directory with base, entity, relation, role, and utils modules
  - Improved separation of concerns and maintainability

### 🐛 Bug Fixes

#### String Attribute Escaping in Multi-Value Attributes
- **Fixed proper escaping of special characters in multi-value string attributes**
  - Backslashes are now properly escaped: `\` → `\\`
  - Double quotes are properly escaped: `"` → `\"`
  - Escape order matters: backslashes first, then quotes
  - Location: `type_bridge/query.py`, `type_bridge/crud.py`, `type_bridge/models/base.py`
- **Impact**: Multi-value string attributes with quotes or backslashes now work correctly in insert/update operations
- **Examples**:
  - Quotes: `Tag('skill "Python"')` → TypeQL: `has Tag "skill \"Python\""`
  - Backslashes: `Path("C:\\Users\\Alice")` → TypeQL: `has Path "C:\\Users\\Alice"`
  - Mixed: `Description(r'Path: "C:\Program Files"')` → TypeQL: `has Description "Path: \"C:\\Program Files\""`

### 📚 Documentation

#### API Documentation Updated
- **Updated `docs/api/crud.md`** with comprehensive new sections:
  - Chainable Delete section with examples and behavior explanation
  - Bulk Update with Function section demonstrating lambda and named function usage
  - Updated EntityQuery method signatures
  - Added "New in v0.6.0" markers for discoverability
  - Error handling and empty results behavior documented

- **Updated `docs/api/attributes.md`** with new section:
  - "Configuring Attribute Type Names" section with comprehensive examples
  - Documents AttributeFlags.name for explicit type name overrides
  - Documents AttributeFlags.case for automatic case formatting
  - Shows priority order and all configuration options
  - Use cases and best practices

- **Updated `docs/INTERNALS.md`**:
  - Updated AttributeFlags dataclass documentation
  - Added name and case fields with usage examples
  - Updated cardinality field names (card_min, card_max)

#### README Updated
- **Added "Chainable Operations" to features list**
  - Highlights filter, delete, and bulk update capabilities
  - Location: `README.md`

#### New Example Created
- **Created `examples/advanced/crud_07_chainable_operations.py`**
  - Comprehensive demonstration of chainable delete and update
  - Shows lambda functions, named functions, and complex multi-attribute updates
  - Demonstrates atomic transaction behavior with rollback examples
  - Interactive tutorial format with step-by-step explanations

### 🧪 Testing

#### Integration Tests Added
- **Created `tests/integration/crud/entities/test_chainable.py`** with 9 comprehensive tests:
  1. `test_chainable_delete_with_expression_filter` - Basic delete with expressions
  2. `test_chainable_delete_with_multiple_filters` - Multiple filter combinations
  3. `test_chainable_delete_returns_zero_for_no_matches` - Empty results handling
  4. `test_chainable_delete_with_range_filter` - Range queries (gte/lt)
  5. `test_update_with_lambda_increments_age` - Lambda function updates
  6. `test_update_with_function_modifies_status` - Named function updates
  7. `test_update_with_returns_empty_list_for_no_matches` - Empty results handling
  8. `test_update_with_complex_function_multiple_attributes` - Multi-attribute updates
  9. `test_update_with_atomic_transaction` - Transaction rollback verification

#### Test Results
- **All 9 tests passing** ✅
- Tests verify:
  - Correct entity deletion with expression filters
  - Accurate counts returned
  - Proper transaction boundaries (atomic behavior)
  - Error propagation and rollback
  - Empty result handling
  - Multi-attribute updates
  - Lambda and function-based updates

#### Escaping Test Coverage Added
- **Created comprehensive string escaping test suite**
  - 7 unit tests for multi-value string escaping patterns
  - 9 integration tests verifying end-to-end escaping behavior
  - Location: `tests/unit/attributes/test_multivalue_escaping.py`, `tests/integration/crud/attributes/test_multivalue_escaping.py`
- **Test coverage includes**:
  - Quotes in strings: `'skill "Python"'`
  - Backslashes in paths: `C:\Users\Alice`
  - Mixed escaping: `"C:\Program Files\App"`
  - Empty strings and special characters
  - Unicode characters (café, 日本語, emoji😀)
  - Single quotes (not escaped in TypeQL)
  - Relations with multi-value escaping
  - Batch operations: `insert_many()`, `update_with()`

### 📦 Key Files Modified

- `type_bridge/crud.py` - Added delete() and update_with() to EntityQuery class
- `docs/api/crud.md` - Updated API documentation with new methods
- `README.md` - Added chainable operations to features list
- `examples/advanced/crud_07_chainable_operations.py` - New comprehensive example
- `tests/integration/crud/entities/test_chainable.py` - New integration test suite
- `tests/unit/attributes/test_multivalue_escaping.py` - New unit test suite (7 tests)
- `tests/integration/crud/attributes/test_multivalue_escaping.py` - New integration test suite (9 tests)

### 💡 Usage Examples

#### Chainable Delete
```python
# Delete all persons over 65
count = Person.manager(db).filter(Age.gt(Age(65))).delete()

# Delete with multiple filters
count = manager.filter(
    Age.lt(Age(18)),
    Status.eq(Status("inactive"))
).delete()
```

#### Chainable Update with Lambda
```python
# Increment age for all persons over 30
updated = manager.filter(Age.gt(Age(30))).update_with(
    lambda person: setattr(person, 'age', Age(person.age.value + 1))
)
```

#### Chainable Update with Function
```python
def promote(person):
    person.status = Status("senior")
    person.salary = Salary(int(person.salary.value * 1.1))

promoted = manager.filter(Age.gte(Age(35))).update_with(promote)
```

## [0.5.1] - 2025-11-20

### 🐛 Bug Fixes

#### Integer Key Query Bug
- **Fixed entities with Integer-type keys failing to query by key value**
  - Root cause: Attribute instances not being unwrapped before TypeQL value formatting
  - `EntityId(123)` was formatted as `"123"` (string) instead of `123` (integer)
  - Generated incorrect TypeQL: `has EntityId "123"` causing type mismatch
  - Fix: Added `.value` extraction in `_format_value()` before type checking
  - Location: `type_bridge/query.py:252-256`, `type_bridge/crud.py:419-423`, `type_bridge/crud.py:1145-1149`
- **Impact**: All non-string attribute types (Integer, Double, Decimal, Boolean, Date, DateTime, DateTimeTZ, Duration) now work correctly as entity keys and in query filters
- **Silent failure fixed**: Entities would insert successfully but couldn't be queried, now both work correctly

### 🧪 Testing

#### Regression Tests Added
- **Created comprehensive Integer key test suite**
  - 5 new integration tests specifically for Integer key bug regression
  - Tests cover: basic insert/query, comparison with String keys, various integer values, chainable queries, all()/count() methods
  - Location: `tests/integration/crud/entities/test_integer_key_bug.py`
- **Test Results**: 422/422 tests passing (284 unit + 138 integration) ✅
  - All existing tests still passing
  - All new regression tests passing
  - Zero test failures or regressions

#### Why String Keys Worked
- String attributes need quotes in TypeQL anyway
- Bug accidentally produced correct output: `"KEY-123"`
- Integer, Boolean, Double, etc. require unquoted values in TypeQL
- These would fail with incorrect quoting: `"123"`, `"true"`, `"3.14"`

### 📦 Key Files Modified

- `type_bridge/query.py` - Fixed `_format_value()` function
- `type_bridge/crud.py` - Fixed `EntityManager._format_value()` and `RelationManager._format_value()`
- `tests/integration/crud/entities/test_integer_key_bug.py` - New regression test suite (5 tests)

## [0.5.0] - 2025-11-20

### 🚀 New Features

#### Concise Attribute Type-Based Expression API
- **New streamlined query API using attribute class methods**
  - Old: `Person.age.gt(Age(30))` → New: `Age.gt(Age(30))` ✨
  - Shorter, more readable syntax with better type checking support
  - Type checkers now correctly validate all expression methods
  - Location: `type_bridge/attribute/base.py`, `type_bridge/attribute/string.py`

#### Class Methods Added to Attribute Base Class
- **Comparison methods**: `gt()`, `lt()`, `gte()`, `lte()`, `eq()`, `neq()`
  - Example: `Age.gt(Age(30))`, `Salary.gte(Salary(80000))`
- **Aggregation methods**: `sum()`, `avg()`, `max()`, `min()`, `median()`, `std()`
  - Example: `Salary.avg()`, `Age.sum()`
- **String-specific methods** (on `String` class): `contains()`, `like()`, `regex()`
  - Example: `Email.contains(Email("@company.com"))`, `Name.like(Name("^A.*"))`

#### Runtime Validation
- **Automatic attribute ownership validation in filter() methods**
  - Validates that entity owns the attribute type being queried
  - Raises `ValueError` with helpful message if validation fails
  - Example: `person_manager.filter(Salary.gt(Salary(50000)))` validates Person owns Salary
  - Location: `type_bridge/crud.py`, `type_bridge/expressions/base.py`

### 🔄 API Changes

#### Expression Classes Refactored
- **Changed from field-based to attribute type-based**
  - `ComparisonExpr`, `StringExpr`, `AggregateExpr` now use `attr_type` instead of `field`
  - Simpler internal structure with 1-to-1 mapping (attribute type uniquely identifies field)
  - Location: `type_bridge/expressions/comparison.py`, `type_bridge/expressions/string.py`, `type_bridge/expressions/aggregate.py`

#### Backwards Compatibility
- **Old field-based API still works**
  - `Person.age.gt(Age(30))` continues to work alongside new API
  - FieldRef classes now delegate to attribute class methods internally
  - Gradual migration path for existing code
  - Location: `type_bridge/fields.py`

### 🔧 Type Safety Improvements

#### Keyword-Only Arguments Enforced
- **Changed `@dataclass_transform(kw_only_default=False)` → `True`**
  - All Entity/Relation constructors now require keyword arguments for clarity and safety
  - Improves code readability and prevents positional argument order errors
  - Example: `Person(name=Name("Alice"), age=Age(30))` ✅
  - Positional args now rejected by type checkers: `Person(Name("Alice"), Age(30))` ❌
  - Location: `type_bridge/models/base.py:20`, `type_bridge/models/entity.py:81`, `type_bridge/models/relation.py:30`

#### Optional Field Defaults Required
- **Added explicit `= None` defaults for all optional fields**
  - Pattern: `age: Age | None = None` (previously `age: Age | None`)
  - Makes field optionality explicit in code for better clarity
  - Improves IDE autocomplete and type checking accuracy
  - Required by `kw_only_default=True` to distinguish optional from required fields
  - Applied throughout codebase: examples, tests, integration tests

#### Pyright Type Checking Configuration
- **Added `pyrightconfig.json`** for project-wide type checking
  - Excludes validation tests from type checking (`tests/unit/type-check-except/`)
  - Tests intentionally checking Pydantic validation failures now properly excluded
  - Core library achieves **0 errors, 0 warnings, 0 informations** ✨
  - Proper separation of type-safe code vs runtime validation tests
  - Location: `pyrightconfig.json` (new file)

#### Validation Tests Reorganized
- **Moved intentional validation tests to `tests/unit/type-check-except/`**
  - Tests using raw values to verify Pydantic validation now excluded from type checking
  - Original tests fixed to use properly wrapped attribute types
  - Clean separation: type-safe tests vs validation behavior tests
  - Moved files: `test_pydantic.py`, `test_basic.py`, `test_update_api.py`, `test_cardinality.py`, `test_list_default.py`

#### Benefits
1. **Clearer code**: Keyword arguments make field names explicit at call sites
2. **Better IDE support**: Explicit `= None` improves autocomplete for optional fields
3. **100% type safety**: Pyright validates correctly with zero false positives
4. **Maintainability**: Adding new fields doesn't break existing constructor calls
5. **Error prevention**: Type checker catches argument order mistakes at development time

### 📚 Documentation

#### Automatic Conversions Documented
- **`avg()` → `mean` in TypeQL**
  - TypeDB 3.x uses `mean` instead of `avg`
  - User calls `Age.avg()`, generates `mean($age)` in TypeQL
  - Result key converted back to `avg_age` for consistency
  - Clearly documented in docstrings and implementation comments
- **`regex()` → `like` in TypeQL**
  - TypeQL uses `like` for regex pattern matching
  - `regex()` provided as user-friendly alias
  - Both methods generate identical TypeQL output
  - Documented in method docstrings and code comments

#### TypeQL Compliance Verification
- **All expressions verified against TypeDB 3.x specification**
  - Comparison operators: `>`, `<`, `>=`, `<=`, `==`, `!=` ✓
  - String operations: `contains`, `like` ✓
  - Aggregations: `sum`, `mean`, `max`, `min`, `median`, `std`, `count` ✓
  - Boolean logic: `;` (AND), `or`, `not` ✓
  - Created `tmp/typeql_verification.md` and `tmp/automatic_conversions.md`

#### Examples Updated
- **Updated query_expressions.py to use new API**
  - All field-based expressions converted to attribute type-based
  - Added notes about API improvements and type safety
  - Location: `examples/advanced/query_expressions.py`

### 🧪 Testing

#### Test Results
- **417/417 tests passing** (100% pass rate) ✅
- **Unit tests**: 284/284 passing (0.3s)
- **Integration tests**: 133/133 passing
- **Type checking**: 0 errors, 0 warnings, 0 informations ✅
- All type errors eliminated (250 errors → 0 errors)

#### Tests Updated
- **Updated field reference tests for new API**
  - Tests now check `attr_type` instead of `field` attributes
  - All expression creation and TypeQL generation tests passing
  - Location: `tests/unit/expressions/test_field_refs.py`

#### Test Organization
- **Integration tests reorganized into subdirectories**
  - `tests/integration/queries/test_expressions.py` - Query expression integration tests
  - `tests/integration/crud/relations/test_abstract_roles.py` - Abstract role type tests
  - Better organization: crud/, queries/, schema/ subdirectories
  - Improved test discoverability and maintenance

### 🔧 Type Safety

#### Type Checking Improvements
- **Eliminated all expression-related type errors**
  - Before: 26 errors (`.gt()`, `.avg()` "not a known attribute" errors)
  - After: 0 errors ✅
  - Type checkers now fully understand class method API
  - Pyright passes with 0 errors, 0 warnings, 0 informations

#### Benefits
1. **Type-safe**: Full type checker support with zero errors
2. **Concise**: Shorter syntax (`Age.gt()` vs `Person.age.gt()`)
3. **Validated**: Runtime checks prevent invalid queries
4. **Compatible**: Old API still works for gradual migration
5. **Documented**: All automatic conversions clearly explained

### 📦 Key Files Modified

- `type_bridge/attribute/base.py` - Added class methods for comparisons and aggregations
- `type_bridge/attribute/string.py` - Added string-specific class methods
- `type_bridge/expressions/comparison.py` - Changed to `attr_type`-based
- `type_bridge/expressions/string.py` - Changed to `attr_type`-based
- `type_bridge/expressions/aggregate.py` - Changed to `attr_type`-based
- `type_bridge/expressions/base.py` - Added `get_attribute_types()` method
- `type_bridge/expressions/boolean.py` - Added recursive attribute type collection
- `type_bridge/fields.py` - Updated to delegate to attribute class methods
- `type_bridge/crud.py` - Added validation in filter() methods
- `examples/advanced/query_expressions.py` - Updated to use new API

## [0.4.4] - 2025-11-19

### 🐛 Bug Fixes

- **Fixed inherited attributes not included in insert/get operations**
  - Entity and Relation insert queries now include all inherited attributes
  - Fetch operations properly extract inherited attribute values
  - Added `get_all_attributes()` method to collect attributes from entire class hierarchy
  - Location: `type_bridge/models/base.py`, `type_bridge/models/entity.py`, `type_bridge/crud.py`

### 🔄 API Changes

- **Removed deprecated `EntityFlags` and `RelationFlags` aliases**
  - Use `TypeFlags` for both entities and relations
  - All example files updated to use `TypeFlags`
  - Documentation updated to reflect unified API

### 📚 Documentation

- **Updated CLAUDE.md**: Replaced all EntityFlags/RelationFlags references with TypeFlags
- **Updated examples**: All 17 example files now use the unified TypeFlags API

## [0.4.0] - 2025-11-15

### 🚀 New Features

#### Docker Integration for Testing
- **Automated Docker management for integration tests**
  - Added `docker-compose.yml` with TypeDB 3.5.5 server configuration
  - Created `test-integration.sh` script for automated Docker lifecycle management
  - Docker containers start/stop automatically with test fixtures
  - Location: `docker-compose.yml`, `test-integration.sh`, `tests/integration/conftest.py`
- **Optional Docker usage**: Set `USE_DOCKER=false` to use existing TypeDB server
- **Port configuration**: TypeDB server on port 1729

#### Schema Validation
- **Duplicate attribute type detection**
  - Prevents using the same attribute type for multiple fields in an entity/relation
  - Validates during schema generation to catch design errors early
  - Raises `SchemaValidationError` with detailed field information
  - Location: `type_bridge/schema/info.py`, `type_bridge/schema/exceptions.py`
- **Why it matters**: TypeDB stores ownership by attribute type, not by field name
  - Using `created: TimeStamp` and `modified: TimeStamp` creates a single ownership
  - This causes cardinality constraint violations at runtime
  - Solution: Use distinct types like `CreatedStamp` and `ModifiedStamp`

### 🧪 Testing

#### Test Infrastructure
- **Improved test organization**: 347 total tests (249 unit + 98 integration)
- **Docker-based integration tests**: Automatic container lifecycle management
- **Added duplicate attribute validation tests**: 6 new tests for schema validation
  - Location: `tests/unit/validation/test_duplicate_attributes.py`

### 📚 Documentation

- **Updated CLAUDE.md**:
  - Added Docker setup instructions for integration tests
  - Documented duplicate attribute type validation rules
  - Added schema validation best practices
  - Included examples of correct vs incorrect attribute usage
- **Updated test execution patterns**: Docker vs manual TypeDB server options

### 🔧 CI/CD

- **Updated GitHub Actions workflow**:
  - Integrated Docker Compose for automated integration testing
  - Added TypeDB 3.5.5 service container configuration
  - Location: `.github/workflows/` (multiple CI updates)

### 📦 Dependencies

- Added `docker-compose` support for development workflow
- No changes to runtime dependencies

### 🐛 Bug Fixes

- **Fixed test fixture ordering**: Improved integration test reliability with Docker
- **Enhanced error messages**: Schema validation errors now include field names

## [0.3.X] - 2025-01-14

### ✅ Full TypeDB 3.x Compatibility

**Major Achievement: 100% Test Pass Rate (341/341 tests)**

### Fixed

#### Query Pagination
- **Fixed TypeQL clause ordering**: offset must come BEFORE limit in TypeDB 3.x
  - Changed `limit X; offset Y;` → `offset Y; limit X;`
  - Location: `type_bridge/query.py:151-154`
- **Added automatic sorting for pagination**: TypeDB 3.x requires sorting for reliable offset results
  - Automatically finds and sorts by key attributes when using limit/offset
  - Falls back to required attributes if no key exists
  - Location: `type_bridge/crud.py:447-468`

#### Schema Conflict Detection
- **Updated to TypeDB 3.x syntax**: Changed from `sub` to `isa` for type queries
  - TypeDB 3.x uses `$e isa person` instead of `$e sub entity`
  - Fixed `has_existing_schema()` to properly detect existing types
  - Fixed `_type_exists()` to use correct TypeQL syntax
  - Location: `type_bridge/schema/manager.py:65-284`
- **Improved conflict detection**: Now properly raises SchemaConflictError when types exist

#### Type Safety
- **Fixed AttributeFlags attribute access**: Changed `cardinality_min` to `card_min`
  - Resolved pyright type checking error
  - Location: `type_bridge/crud.py:460`

### Testing

#### Test Results
- **Unit tests**: 243/243 passing (100%) - ~0.3s runtime
- **Integration tests**: 98/98 passing (100%) - ~18s runtime
- **Total**: 341/341 passing (100%)

#### Test Coverage
- All 9 TypeDB attribute types fully tested (Boolean, Date, DateTime, DateTimeTZ, Decimal, Double, Duration, Integer, String)
- Full CRUD operations for each type (insert, fetch, update, delete)
- Multi-value attribute operations
- Query pagination with limit/offset/sort
- Schema conflict detection and inheritance
- Reserved word validation

#### Code Quality
- ✅ Ruff linting: 0 errors, 0 warnings
- ✅ Ruff formatting: All 112 files properly formatted
- ✅ Pyright type checking: 0 errors, 0 warnings, 0 informations

### Documentation

- Updated README.md with current test counts and features
- Updated CLAUDE.md testing strategy section
- Added TypeDB 3.x compatibility notes
- Documented pagination requirements and automatic sorting

#### Key Files Modified
- `type_bridge/query.py` - Fixed clause ordering in build()
- `type_bridge/crud.py` - Added automatic sorting for pagination, fixed attribute access
- `type_bridge/schema/manager.py` - Updated to TypeDB 3.x `isa` syntax

## [0.2.0] - Previous Release

See git history for earlier changes.
