# Migrations

TypeBridge migrations move a declared Split-YAML schema through an ordered,
binding-neutral history. Generated Python, TypeScript, Rust, and C packages are
projections of the resulting schema; they are not migration authority. The
[migration reference](../reference/migrations.md) specifies the manifest
formats, history rules, merge, rebase and journal precisely.

## Configure the workspace

History defaults to `migrations/` beside the workspace manifest. Set
`migrations.directory` explicitly to use another confined directory.

```yaml
format: typebridge.workspace/v1

schema:
  root: schema/schema.yaml
  ownership: exclusive
  managed-scope: application

migrations:
  directory: migrations
  app-label: application
  destructive: require-approval

bindings:
  python:
    output: generated/python/app_models

environments:
  development:
    database: application
    uri: localhost:1729
    tls: 'false'
    migrate: 'true'
    credential:
      username: env:TYPEDB_USERNAME
      password: env:TYPEDB_PASSWORD
```

`migration make` and `migration plan` are offline. Connected commands resolve
one named environment and enforce its `migrate` policy. TypeDB-backed
`migration apply`, `migration verify`, `migration rollback --execute`,
and `migration upgrade-profile` run on workspace semantic profile
`typedb-3.13.6/v1`. TypeBridge 3.0 supports only TypeDB 3.16, starting
with `3.16.0-rc0`. It refuses older servers at connect with
`provider_version_unsupported`. Newer lines are untested and unsupported.
TypeBridge admits them with one warning per connection. Migrations use
the connection's version check.

## Author and apply a change

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
type-bridge --manifest typebridge.yaml migration make --name add-person
type-bridge --manifest typebridge.yaml migration plan
type-bridge --manifest typebridge.yaml migration apply --environment development
type-bridge --manifest typebridge.yaml migration verify --environment development
```

Review the committed migration and preview before applying. `migration plan`
prints the committed path a fresh database would apply, with each migration's
safety class; it does not read an environment's pending work. It re-renders
every committed `.typeql` preview from its verified manifest and refuses
missing, stale, or edited previews, including already-applied entries.
A renderer upgrade can change these derived files even when their committed
bytes were canonical under the older CLI. Inspect and regenerate them offline:

```bash
type-bridge migration regenerate-previews --check
type-bridge migration regenerate-previews
```

`--check` lists differences and exits nonzero without writing. Regeneration
verifies the complete canonical history before rendering, then replaces only
its derived `.typeql` previews under the authoring lock. Manifest and plan bytes
never change. Invalid manifests and linked output files are refused. For a
profile-bridge preview, rerun `migration upgrade-profile` with the bridge's
original environment and target profile instead.

Destructive migrations, backfills (`backfill_required`) and data steps
(`opaque`) need an approval for the exact compound migration identity, whatever
`migrations.destructive` says; `migrations.destructive: reject` only turns
destructive work into a refusal. Generated packages always apply this default
policy and ignore the workspace setting. Approve with:

```bash
type-bridge --manifest typebridge.yaml migration apply \
  --environment production \
  --approve application/0002_remove-old-field
```

Generation is deliberately separate from migration application and never
contacts TypeDB. It emits every configured binding from one captured workspace,
and each package privately embeds the verified authority needed by its managers
and query sessions. Ordinary applications need no standalone authority JSON;
generated packages remain projections rather than migration or authoring
authority.

## State authority

Canonical migrations in 3.0 support function add/remove and role specialization.
Struct transitions and `@distinct` ordered interfaces are refused before
publication. `schema check` reports struct declarations when any workspace
environment enables migration. The Split-YAML reference fixture can be migrated;
the complete SDK conformance model remains a projection fixture because it
contains structs and distinct ordered interfaces.

Tightening an ownership maximum is conditional: the generated migration
checks existing ownership counts in the schema transaction before changing
`card`. Raising a minimum can still require backfill. Removing an ownership
or role removes its cardinality constraint with it; its former widened
maximum does not turn that destructive removal into a tightening operation.

For managed database `NAME`, TypeBridge owns a companion journal database named
`NAME__tb_journal`. Reserve that suffix. Back up, restore, clone, and delete
the managed database and journal together.

The journal is bootstrapped only when its exact owner, control schema, and
managed scope can be established. A partial/foreign journal, wrong owner,
missing manifest, checksum drift, or schema-fingerprint mismatch fails closed.
`migration verify` is read-only and never creates a database.

A refused apply or rollback closes its new plan automatically when no group
committed and the rejection is proven. `migration verify` reports open apply
and rollback plans, including their migration IDs. Restore those exact
manifests and retry to resume interrupted work.

For a previously stuck plan that you intend to discard, run:

```bash
type-bridge migration abandon-plan --environment development
```

This command requires `migrate: true` and the existing database pair. Under
the migration lease it verifies that the live schema equals the applied
ledger's last completed manifest state, then clears the open plan and its
transient group events. The applied ledger is retained. Unresolved or unknown
commits, backfill/data evidence, and schema changes without a manifest
checkpoint refuse abandonment; restore the original manifests and resume
instead. Repeating a successful abandonment reports no open plan.

A generated package's `delete_database()` / `deleteDatabase()` deletes the
managed database and its verified owned journal through the same deletion plan
as `plan_database_delete()` / `planDatabaseDelete()`. A bare connection refuses
before deleting either member if `<database>__tb_journal` exists, and names the
journal and the generated-package path to verify ownership. A standalone
database with no journal retains ordinary idempotent deletion. C exposes the
explicit pair deletion plan; execute that plan to remove the owned pair.
TypeDB refuses to delete a database while another connection holds a
transaction on it, with code `DBD2` in detail `provider_code`. A bare
connection raises `provider_operation_failed`; the generated package's delete
raises `migration_typedb_provider_error`. Close the transaction and delete
again.

The committed history, the applied ledger in the journal, and the workspace's
declared schema form the state triad; `migration verify` checks all three
against the live managed schema. Apply advances them under a lease and
execution journal so interruption can be diagnosed and retried without
silently skipping a step.

Roll back named applied migrations with an explicit removal set:

```bash
type-bridge migration rollback --environment development \
  --remove application/0003_add-email --approve application/0003_add-email
type-bridge migration rollback --environment development \
  --remove application/0003_add-email --approve application/0003_add-email --execute
```

Without `--execute` the command only prints the offline preview (`--output
json` for `typebridge.migration-rollback-preview/v1`). Removals run children
first, and a rollback that destroys data needs its own approval; a forward
approval never authorizes a rollback.

## Safety and replay

Each migration has a stable identity, exact parents, checksum, normalized
operations, safety classification, and resulting declared schema. A clean
database can replay the committed migration chain without importing the current
application package.

Use expand/backfill/contract as separate migrations when data must move:

1. expand the schema so old and new facts coexist;
2. backfill through a reviewed binding-neutral operation or application job
   bound to the intermediate generated projection;
3. verify the backfill;
4. contract the old schema in a separately approved migration.

TypeDB refuses to remove an ownership that instances still hold (`SVL51`),
even with an approval. On populated data, clear the old values with a data
step before the contract migration, for example
`match $p isa person, has name $n; delete has $n of $p;`.

Do not place target-language callbacks or model declarations in new migration
authority. Application data jobs use generated bindings for the exact
intermediate schema and are coordinated explicitly around migration apply.

## Merge two histories

Two branches authored from one head leave two heads after they meet, and
`make`, `plan`, `apply` and `verify` refuse with a hint. When both heads are
applied somewhere, merge them. First make the Split-YAML the merged schema:
keep both sides' changes and resolve every conflict there. Then:

```bash
type-bridge migration merge --name sync
type-bridge migration plan
```

The merge writes an arm for each head that needs steps to reach the
workspace schema. It brings over the other side's missing work, including
backfills and data steps. From either head alone, a database applies its
arm, if needed, then the step-free join. If a database already holds a
join parent and its whole frontier lies under the join, it applies only
the join. Approve the arm by its own identity when it carries
destructive, backfill or data steps. Give `--head app/name` twice to
select a pair when the history has more than two heads.

The report lists every key a head changed, with the workspace's value:

- `kept`, `overridden`, `workspace_only`: the workspace keeps, replaces or adds
  the value;
- `conflict add_add | modify_modify | modify_delete`: the heads disagree and
  the workspace's value (one side's, or a third) resolves it;
- `unresolved`: the heads disagree and the workspace kept the base value,
  so neither change survives;
- `structural`: the workspace keeps the base value and the change provably
  cannot return, because something it needs is gone or something kept needs
  what it removes (the validator code says why);
- `dropped`: the workspace lost a change it could have kept;
- `undecided`: the workspace lost a change, and the merge could not tell
  whether it could have kept it;
- `accepted`: a dropped, undecided or unresolved change you gave up on
  purpose, with the outcome it had;
- `opaque transplant`: a TypeQL or user program copied onto a schema it was
  not written for. Review it.

A merge or rebase never succeeds while it loses a change you did not accept,
unless the change is `structural`. So `dropped`, `undecided` and `unresolved`
entries refuse the merge (`migration_merge_dropped_change`). Restore the
change in the Split-YAML (or resolve the conflict with a value) and rerun,
or, when you give it up on purpose, name its key exactly as the report
prints it after the outcome (`value name`, `owns entity person.nickname`,
`annotation value age @range`; the [key
spelling](../reference/migrations.md#key-spelling) lists every form):

```bash
type-bridge migration merge --name sync --accept-drop 'annotation value age @range'
```

Expect accepts for collisions: when the other side's change makes yours
invalid (a `@key` beside its `@card`, say), the merge usually cannot prove
it, so the entry is `undecided` until you accept it.

Repeat `--accept-drop` per change; there is no flag that accepts them all.

`--output json` prints merge-report v1 for genesis or a single common
tip, and v2 for two common tips. The latter shows which comparison blocked
a key and how each earlier join resolved its inputs. If authoring stops
before the join is written, remove its unpublished arms before rerunning.

### Merge staging and prod after independent merges

Staging and prod each merged the same branches. Both checkouts have
`0001_person`, `0002_company`, `0003_seed` (inserts one company) and
`0002_team`. Staging applied the company branch, then its `0004_staging`
merge, which also added `office`. Prod applied the team branch, then its
`0004_prod` merge, which also added `league`. Prod received the seed in
its arm.

Bring both joins and both pairs of `-arm-1` and `-arm-2` files into the
same checkout, including their `.tbmigration.json` manifests and
`.typeql` previews. Keep `person`, `company`, `team`, `office` and
`league` in the Split-YAML. From that checkout run:

```bash
type-bridge migration merge --name sync
```

Selected lines from the output:

```text
merged shop/0004_prod (ours) and shop/0004_staging (theirs); base combined shop/0002_team and shop/0003_seed
from shop/0004_prod apply shop/0005_sync-arm-1 then shop/0005_sync
from shop/0004_staging apply shop/0005_sync-arm-2 then shop/0005_sync
blocking keys: none
```

Commit the generated files and apply the same history in both environments:

```bash
type-bridge migration apply --environment staging
type-bridge migration apply --environment prod
```

Staging gains `league`; prod gains `office`. Both finish at `0005_sync`
with one seeded company. Each database ran the data step once.
Merge trusts arms both heads already share and [proves the arms it
copies](../reference/migrations.md#transplanting-a-branch), while apply
counts each arm's expected effects from the graph.

If a merge refuses:

- **More than two common tips** (`migration_merge_common_cut_unproven`).
  Keep one join and re-author the other line's later work on it.
- **Partly shared arm without a safe donor boundary** (same code).
  Re-author the unpublished overlap as separate migrations so a whole
  donor migration ends at the common schema, then regenerate its merge.
- **An arm's copies differ from its donors, or its route misses or
  repeats an effect** (`migration_merge_join_provenance_unverified`).
  Regenerate the affected merge if it is unpublished.

Before replacing **applied** history, roll back the discarded join, its
applied arm and all applied descendants in every affected environment.
Use `migration rollback --environment E --remove app/name --execute`,
repeating `--remove` and supplying any required approvals. If a removal
is irreversible, keep the heads apart and retain their files.

## Rebase an unpublished branch

When your branch is applied nowhere that matters, move it onto the other head
instead and keep a linear history:

```bash
type-bridge migration rollback --environment local \
  --remove application/0005_team --remove application/0004_crew \
  --approve application/0005_team --approve application/0004_crew --execute
type-bridge migration rebase --onto application/0004_company \
  --environment local --environment staging
type-bridge migration plan
type-bridge migration apply --environment local
```

The rebase checks every named environment first and refuses while one holds a
branch migration (`migration_rebase_branch_applied`). It writes each branch
migration again on top of `--onto` with a new ordinal and the same base name,
then deletes the old files; commit both. It checks the Split-YAML as a merge
does and takes `--accept-drop` the same way. When the rebased head stops short of
the Split-YAML schema, the report says so: author the rest with `migration
make`. The local journal keeps reading its rolled-back records of the deleted
migrations; `verify` lists them as `retired`.

Three limits:

- The environment check is a read, not a lease. Do not apply the branch
  anywhere while you rebase.
- An environment you did not name that applied the branch cannot read its
  ledger afterwards (`migration_typedb_record_identity_mismatch`). Restore the
  old migration files from version control, roll the branch back there with
  `migration rollback`, delete the old files again, and apply.
- Do not reuse the names of rebased-away migrations. When the rebase writes
  nothing (no branch migration had a step left to replay), a later `make`
  with an old base name can recreate an old identity, and a journal that
  rolled the old migration back refuses it
  (`migration_typedb_record_identity_mismatch`). If no environment applied
  the new migration yet, delete it and make it again under another name.

## Recover a history from a generated package

A journal stores identities and checksums, not manifests, so a lost history
cannot come back from a database. Every generated package embeds its verified
history as `typebridge/migration-history.json`; recover it into an empty
migration directory with:

```bash
type-bridge migration unbundle --bundle path/to/package/typebridge/migration-history.json
```

A history that starts at an adopted legacy database is refused: its adopted
genesis is not in the bundle.

## Upgrade an archived history

Archive and sidecar adoption are removed in 3.0. Adopt frozen Python/JSON
histories with TypeBridge 2.3.x before upgrading. Existing canonical adopted
histories continue through `migration make`, `plan`, `apply`, and `verify`;
their permanent cutover binding remains checked against the database.

## Move a history to a new TypeDB line

A migration history records the schema semantics used to author it.
Moving a `typedb-3.13.6/v1` history to TypeDB 3.16 needs no profile bridge.

1. **Finish all 2.3.x work on TypeDB 3.14.** Use the latest TypeBridge
    2.3.x (2.3.1 or later admits 3.14). If necessary, move the managed
    database and its journal (`<database>__tbv2_journal`) to 3.14 together.
    Complete any archive adoption before upgrading.
2. For a `typedb-3.12.1/v1` history, set
    `compatibility.semantic-profile: typedb-3.13.6/v1` in `typebridge.yaml`.
    Still on 2.3.x and TypeDB 3.14, run the following command once per
    environment and commit the bridge manifest it writes.

    ```bash
    type-bridge --manifest typebridge.yaml migration upgrade-profile \
      --environment production --to typedb-3.13.6/v1
    ```

3. **Move both databases to TypeDB 3.16.** Stop writers and back up both
    databases at the same point in time. Use `database export` in the 3.14
    console and `database import` in the 3.16 console for each database,
    or stop 3.14 and open its data directory in place with 3.16.
4. **Install TypeBridge 3.0** on the application side and regenerate
    packages. Keep writers stopped. Use the history verified on 2.3.x
    for the first `apply`. This command [imports the old journal](upgrade-3.0.md#import-the-existing-journal-once)
    and applies any pending migrations. Running `verify` first reports
    `migration_journal_import_pending`. Check the verified head before
    resuming writes.

    ```bash
    type-bridge --manifest typebridge.yaml migration apply --environment production
    type-bridge --manifest typebridge.yaml migration verify --environment production
    ```

On a throwaway copy, TypeDB 3.16.0-rc0 imported a 3.14.0 export and also
opened a 3.14.0 data directory in place without a migration message.
Both routes returned identical schema and data reads for all nine scalar
value types, `@key`, `@card` and a function. The in-place test also
committed a data write and a schema `define`. A second test exported a
database migrated by TypeBridge 2.3.4 and its `<database>__tbv2_journal`
from 3.14.0 and imported both into 3.16.0-rc0 with identical reads; the
first 3.0 `migration apply` then imported the journal and `migration
verify` reported a coherent state. See
[the two transfer routes](upgrade-3.0.md#two-ways-to-move-the-databases).

3.0 refuses an unbridged 3.12.1 history in `make`, `plan`, `apply`, and
`verify` with `migration_history_profile_upgrade_required` and the hint
``run TypeBridge 2.3.x `migration upgrade-profile --environment <env> --to
typedb-3.13.6/v1` first``.
3.0 `migration upgrade-profile` refuses to author that bridge
(`migration_upgrade_profile_retired_history`); it only re-renders the preview
of a committed bridge and records it in a moved environment's ledger.
Recording requires the ledger to stand at the history head and the live schema
to equal that head's schema; out-of-band changes are refused with
`migration_upgrade_profile_live_drift`. A second run reports the bridge as
already recorded. Other moved environments can also catch up with an ordinary
`migration apply`.

New environments need no export. `migration apply` into an empty database on
an admitted server replays the whole bridged history: the 3.12.1 migrations
before the bridge are lowered and verified under their own retired profile, the
bridge switches the recorded state to `typedb-3.13.6/v1`, and the later
migrations apply as usual. Older-profile migrations replay only as ancestors
of a bridge; without one they are refused.

The bridge is one-way. A history crosses at most one bridge, and rollback
refuses the bridge and every migration before it
(`migration_rollback_profile_bridge`); returning to 3.12 needs a database
restored on the old server and TypeBridge 2.3.x.

## Historical TOML

TOML conversion is removed in 3.0. Convert historical TOML with TypeBridge
2.3.x before upgrading, review its meaning, then express the target in
Split-YAML and use the canonical workspace migration flow above.

## CI acceptance

For every migration change, test:

- offline check/make/plan determinism;
- apply and verify against a clean database;
- interruption/retry and lease behavior;
- destructive approval rejection and acceptance;
- full replay from empty;
- existing adopted histories retain their cutover binding during migration;
- generated package regeneration and application operation parity.

See [schema workflows](schema-workflows.md), [schema commands](schema.md), and
the [Split-YAML reference](split-yaml-v1.md).

## Declarative data backfills

Use the canonical workspace migration engine for data backfills. The legacy
Rust migration planner and executor are removed in 3.0.

Canonical copy-attribute authoring uses format 2 and an explicit TypeQL mode:

```yaml
format: typebridge.migration-backfill-intent/v2
copy-attribute:
  mode: isa
  owner-kind: entity
  owner: person
  source: legacy-name
  destination: display-name
  partition-key: person-id
  batch-rows: 128
  reverse: remove-equal-copied-destination
```

Author it with
`type-bridge migration make --name copy-name --backfill-intent copy-name.backfill.yaml`;
the intent is a direct child of the migration directory and the workspace must
equal the history head.

Use `mode: isa!` to match only the exact concrete attribute types. `mode: isa`
includes attribute subtypes and supports abstract source labels. Reverse
execution retains the forward plan's mode and removes only destination
ownerships whose values equal their source values.

Format-1 backfill records keep their original bytes, fingerprints, and historical
`isa` behavior for applied-history validation, recovery, and rollback. New
YAML intents and manifests must use format 2. An unapplied format-1 backfill can
execute only when it matches an existing persisted open plan from an interrupted
execution; otherwise regenerate it with an explicit mode. The refusal is
`migration_backfill_historical_execution_requires_open_plan` and occurs before
saving a new plan or mutating provider data.

## Atomic data steps

Use a data step for a canonical query plan, raw TypeQL, or an SDK callback.
Each forward or reverse program runs in one engine-owned managed write
transaction. The engine commits its completion marker in that same transaction;
a retry uses that marker to repair the journal without running committed work
again. Reversing the step deletes its marker atomically, so a later apply can
run forward again. One step is one transaction: split large derivations into
several steps to stay within TypeDB transaction limits. There is no batching API.

Put an intent beside the migration history, for example `seed.data.yaml`:

```yaml
format: typebridge.migration-data-step-intent/v1
id: seed-person
forward:
  typeql: 'insert $p isa person, has name "Ada";'
reverse:
  typeql: 'match $p isa person, has name "Ada"; delete $p;'
```

Review the reverse against your application data: this example assumes that
name identifies the seeded person. Omit `reverse` when no safe inverse exists.
The preview then marks the step `IRREVERSIBLE`, and rollback refuses it before
writes.

Author with `type-bridge migration make --name seed --data-step seed.data.yaml`.
Repeat `--data-step` to include several intents in the given order. Data
migration authoring requires the compiled schema sources to equal the committed
history head; publish schema expansion first. Data work is classified as opaque
and uses the existing exact-manifest approval flow.

A plan program uses `plan-file: forward.plan.json`. The file must
contain canonical query-plan v3 JSON with no invocation inputs, bound to the
historical schema. Intent and plan paths must be regular files directly inside
the configured migration directory. Forward and reverse may use different
program kinds. The manifest digest covers embedded plan bytes and exact TypeQL
text.

A callback program uses `user: derive-gender`. Its manifest
covers the registration ID and whether a reverse is declared; it does **not**
cover the callback's source code. Keep callback code versioned with the
application. CLI apply cannot load user code and reports
`migration_user_step_unregistered`; execute such migrations through an SDK
catalog with the callback registered.


### Registered user data steps

Register code on the generated catalog **before creating the preview**. A
preview snapshots its registrations. Both directions of a user intent normally
name the same registration ID; the engine selects its forward or reverse
function. A missing callback or reverse is refused before writes. User callbacks
run only on direct connections; proxy execution is refused before writes.

Python callbacks are synchronous. `tx.execute(plan)` returns the typed answer immediately,
so later steps can read earlier writes. The migration engine owns commit and rollback.

```python
from app_models import Person, open_migration_catalog
from type_bridge.migration import MigrationTransaction


def derive_gender(tx: MigrationTransaction) -> None:
    for person in tx.execute(Person.all()):
        # Example legacy encoding: the final digit encodes this stored category.
        value = "male" if int(person.ssn.value[-1]) % 2 else "female"
        tx.execute(Person.get(person.ssn).set(gender=value))


def clear_gender(tx: MigrationTransaction) -> None:
    tx.execute(Person.all().set(gender=None))


catalog = open_migration_catalog()
catalog.register("derive-gender", derive_gender, clear_gender)
```

Use this reverse only when the migration owns all those gender values. A real
migration must preserve unrelated pre-existing data. The callback handle expires
on return. Use keyword writes in callbacks. List inserts and puts require a
staged transaction.

Node callbacks use `tx.read`, `tx.write`, and raw `tx.executeQuery` on the
engine's transaction. A block runs every staged plan in order, including plans
whose results it omits. Use individual writes for callback updates. Bulk
model plans require a staged transaction (`plan_batch_requires_staging`).

```typescript
catalog.register("derive-gender", async tx => {
  const people = await tx.read(Person.all());
  await tx.write(block => {
    for (const person of people) {
      const ssn = person.ssn.value;
      // Example legacy encoding: the final digit encodes this stored category.
      const gender = Number(ssn.slice(-1)) % 2 ? "male" : "female";
      block.stage(Person.get(ssn).set({ gender }));
    }
    return [];
  });
}, async tx => {
  await tx.write(Person.all().set({ gender: null }).count());
});
const report = await plan.execute(database, "deployment");
```

Rust callbacks take a `MigrationTransaction<AppSchema>`. Use `tx.read(plan).await`
and `tx.write(plan).await` with the same generated plans and result types as on
the database. Each call runs immediately in the migration's transaction.
Use `tx.execute_query(text).await` for raw TypeQL, including in a reverse callback.

```rust
use type_bridge::MigrationTransaction;
use type_bridge_generated_schema::{AppSchema, Person, PersonFields, select};

async fn derive_gender(tx: MigrationTransaction<AppSchema>) -> type_bridge::Result<()> {
    let people = Person::all();
    for (ssn,) in tx.read(select((people.ssn(),))).await? {
        let Some(ssn) = ssn else { continue };
        let Some(digit) = ssn.bytes().last().filter(u8::is_ascii_digit) else {
            continue;
        };
        let gender = if digit % 2 == 0 { "female" } else { "male" };
        let matching = Person::where_(Person::SSN.eq(ssn));
        tx.write(matching.set(Person::GENDER, gender)).await?;
    }
    Ok(())
}
```

Register it with `catalog.register("derive-gender", derive_gender)` or
`catalog.register_with_reverse("derive-gender", derive_gender, clear_gender)`.

C uses `type_bridge_migration_catalog_register(catalog, step_id, forward,
reverse, context, &diagnostics)`. Its callback signature is:

```c
type_bridge_status_t forward(type_bridge_write_transaction_t *tx,
    void *context, type_bridge_execution_diagnostics_t **diagnostics);
```

Fire step statements on the borrowed handle with
`type_bridge_migration_transaction_read` and
`type_bridge_migration_transaction_write`. They take a plan, its steps and an
answer kind as `type_bridge_database_read` and `_write` do, and run at once in
the migration's transaction. A read sees the callback's earlier writes and
refuses a statement that writes (`query_plan_read_only`). As in the other SDKs,
`insert_many` and `put_many` rows need a staged transaction and are refused
(`plan_batch_requires_staging`): write rows one statement at a time.
`type_bridge_migration_transaction_execute_query` returns the ordinary raw JSON
result handle.

```c
static type_bridge_status_t derive_gender(type_bridge_write_transaction_t *tx,
    void *context, type_bridge_execution_diagnostics_t **diagnostics) {
  type_bridge_plan_builder_t *p = NULL;
  type_bridge_rows_result_t *rows = NULL;
  users_person_handle_t person;
  tb_step_t step;
  type_bridge_status_t status = users_plan_open(NULL, &p, diagnostics);
  (void)context;
  if (status == TYPE_BRIDGE_STATUS_OK) status = users_person_get(p, "1231", &person);
  if (status == TYPE_BRIDGE_STATUS_OK)
    status = users_person_set(p, person,
        &(users_person_set_t){.gender = tb_string((type_bridge_byte_view_t){(const uint8_t *)"male", 4})},
        &step);
  if (status == TYPE_BRIDGE_STATUS_OK)
    status = type_bridge_migration_transaction_write(tx, p, &step, 1,
        TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, diagnostics);
  type_bridge_rows_result_free(&rows);
  type_bridge_plan_builder_free(&p);
  return status;
}
```

Return an error status, optionally transferring owned execution
diagnostics, to fail the callback. The context must be callable from a worker
thread and remain live until the catalog and all derived plans close. Close
those owners before closing the database; they retain borrowed handle storage.
The transaction becomes unusable when the callback ends, but its C handle
allocation is freed only when the catalog and every derived plan close.
Database close is refused while those retained handles still hold it.
C callbacks must not unwind. Cancellation invalidates the borrowed transaction;
the execute call waits for the C function to return before releasing its context.

All surfaces share the same engine transaction. The engine commits its data
and completion marker together, or rolls both back on a callback error.
If cancellation interrupts a callback, the engine rolls back its writes and
reports `migration_execution_cancelled` once TypeDB acknowledges cleanup.
A callback can keep running after its deadline expires, and the engine refuses
further work it submits on the transaction.

You can correct a statement the engine refuses before it sends a write.
Once a write may have changed data, a failure makes the transaction
**rollback-only**. For example, if a write changes two people and
`.one()` requires one, it fails with `query_model_exactly_one`. Catching
that error leaves the transaction rollback-only. A later read, write or
raw query reports the same error without sending another statement. If
the callback returns normally, the engine rolls back the entire step
and reports the original error. A callback that raises its own error
reports `migration_user_step_failed`.

A rollback-only refusal sends no commit request. If TypeDB may have
received a commit and its reply was lost, `commit_outcome_unknown` means
you need to check the migration state before retrying.

A raw query that reaches TypeDB can fail while leaving the transaction
open. In that case the next step can run. If TypeDB aborted the
transaction, the next step or raw query reports `raw_transaction_failed`.

A process failure after commit is recovered from the marker without calling the
callback again. Callbacks cannot commit, roll back or close the transaction;
escaped handles and managers become invalid after return or cancellation.
Keep external side effects out of callbacks: retries cannot roll those back.
One data step is one TypeDB transaction. Split large derivations into several
steps to stay within TypeDB transaction limits.
