# type-bridge-cli

The `type-bridge` command-line interface for split-YAML workspaces, generated
bindings, and canonical schema migrations. Schema checking, generation, and
migration authoring/planning are offline; apply, verify, rollback, and
upgrade-profile connect only through an explicitly selected workspace
environment.

## Install and start

```bash
cargo install type-bridge-cli --version 3.0.0-rc0 --locked
type-bridge --help
type-bridge schema check
type-bridge schema generate
```

Run commands from a workspace containing `typebridge.yaml`, or pass
`--manifest <path>`. Keep credentials as symbolic environment references and
enable migration access explicitly in the chosen environment. The same entry
point is available to Rust integrators as `type_bridge_cli::run_cli`.

Binding-neutral attribute backfills are authored from a closed YAML intent
stored directly in the configured migration directory:

```yaml
format: typebridge.migration-backfill-intent/v1
copy-attribute:
  owner-kind: entity
  owner: person
  source: legacy-name
  destination: display-name
  partition-key: person-id
  batch-rows: 128
  reverse: remove-equal-copied-destination
```

After the schema history reaches the current Split-YAML state, publish the
reviewed intent with:

```bash
type-bridge migration make --name copy-name \
  --backfill-intent copy-name.backfill.yaml
```

The intent filename must be a regular direct child of the migration directory.
The historical owner must have the partition attribute as an effective key,
and the committed head must still equal the current schema sources. The CLI
serializes discovery, parsing, generation, and no-overwrite publication under
one directory lock.

`migration abandon-plan --environment <name>` clears an open execution plan
only when the live schema matches the applied ledger at a completed manifest
boundary and no unresolved commit, backfill, or data evidence remains. It
requires `migrate: true` and an existing owned database pair, retains the
applied ledger, and is safe to repeat. `migration verify` reports open plans;
restoring their exact manifests and retrying is the normal recovery path.

The crate has no optional features. It is released in lockstep with TypeBridge
3.0.0-rc0 and requires Rust 1.88+. Offline schema checking, generation, migration
authoring, and planning accept the frozen TypeDB 3.13.6 semantic profile.
Connected migration commands use `typedb-3.13.6/v1`. TypeBridge 3.0
supports only TypeDB 3.16 from `3.16.0-rc0` and refuses older servers at
connect.
Histories recorded on the retired `typedb-3.12.1/v1` replay once 2.3.x
`migration upgrade-profile` has bridged them; 3.0 does not author that bridge.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-cli/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)

`type-bridge migration regenerate-previews --check` lists derived review files
that differ from verified canonical history and exits nonzero without writing.
Omit `--check` to regenerate those previews; canonical manifest and plan bytes
remain unchanged. Profile-bridge previews are repaired by rerunning
`migration upgrade-profile` for the original environment and target profile.
