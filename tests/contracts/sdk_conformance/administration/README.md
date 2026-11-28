# SDK administration

This additive contract owns Plan06 administration and migration evidence for
Python, Node, generated Rust, and internal C. It preserves the other suites'
observations and does not make C supported or publishable.

The catalog is `finalized` by the acceptance checks. Four real
source-bound producers independently passed the artifact fan-in against one
isolated exact TypeDB service before G04/G09/G10/G11 were promoted; the
same final comparator requires an empty pending-promotion list. Expected journey
data may be compared only after observation and may never seed a report.
The journey's `shared_fixture_oracles` are independently reproduced by the
exact-live TypeDB runner/provider tests. Binding producers must compute their
own public-facade observations before comparing them with these values; the
oracle objects are never copied into producer output.

The eight selected rows have two disjoint dispositions:

- G04, G09, G10, and G11 are the exact accepted manifest transitions.
- G05, G06, G08, and G13 are administration/migration evidence within this
  suite; their complete cross-slice acceptance requires the artifacts suite.

The committed migration authority is a 2.x history on the retired semantic
profile `typedb-3.12.1/v1`; its `typebridge.yaml` names that profile, so this
release refuses the committed workspace as is. Each per-run copy moves to
`typedb-3.13.6/v1`: it either regenerates the same four reversible migrations
with the existing engine (native) or adds the bridge 2.3.x
`migration upgrade-profile` authors. `profiles.json` pins the native history
fingerprint; base history files stay unchanged, and profile-bridge replay has
its own test. `native-workspace/` is the native copy, committed for the
standalone CLI artifact smokes, which run without a Rust toolchain; a CLI test
keeps it equal to what the native move writes.

`workspace/` is the canonical administration source workspace and immutable migration
fixture. Its four manifests were produced in order through the source-tree CLI:

1. `0001_initial` establishes keyed `person` rows with `legacy-name`.
2. `0002_expand-display-name` additively introduces `display-name`.
3. `0003_backfill-display-name` copies values through the retained closed YAML
   intent with one keyed row per transaction group.
4. `0004_contract-legacy-name` removes the legacy ownership and attribute.

The final Split-YAML source is the contracted head. The backfill intent remains
beside the manifests for review and deterministic regeneration; canonical
manifest JSON is the executable history authority.

`schema generate` projects a native per-run copy into Python,
TypeScript/Node, Rust, and internal C packages. Every package embeds
byte-identical canonical history at `typebridge/migration-history.json`; its
fingerprint, also the catalog fingerprint observed through generated public
facades, is the `typedb-3.13.6/v1` pin in `new-authoring-format2-history.json`.

The original format-1 backfill manifest and YAML intent remain historical
fixtures. New authoring examples live beside them as
`copy-display-name.format2.backfill.json` and
`copy-display-name.format2.backfill.yaml`; `backfill-format2-fixtures.json`
records only those new files. They require explicit `isa`/`isa!` mode and do
not replace or alter the historical four-manifest catalog.

`new-authoring-format2-history.json` pins the regenerated format-2 history for
live SDK reports on each semantic profile. The standalone report comparator
needs these pins without a generated workspace or Rust runtime. The CLI history
test regenerates the history and checks the pin; `profiles.json` and the
original manifests retain their historical format-1 fingerprints.

`merged-history-oracle.json` freezes, per semantic profile, what each binding
observes for a second history opened through its package's administration
API: `0001_site`, the branches `0002_north` and `0002_south`, and their merge
`0003_sync` (two arms and a join), authored by the CLI test support with the
library calls `migration merge` uses. Each producer applies the south branch
to a fresh database, then the arm and join the default head plans, deletes
that database pair, and reports the result as `merged_history` inside the
`sdk.migration.runtime-facade` observation. Python, Node and Rust plan the
arm and join from the database's applied ledger; C, whose API has no
applied-migrations read, passes the applied set it has just executed. Python
also joins a second fresh database through the north arm and checks it, but
does not report it. The
comparator requires it to equal the oracle, and the CLI history test
`the_merged_administration_history_matches_its_frozen_oracle` re-derives the
oracle offline. `journey.json` and `catalog.json` are unchanged by it.

Canonical migration review previews are derived from the verified manifests.
After changing the renderer, regenerate only the `.typeql` files from the
repository root and review the diff:

```bash
cargo +1.94.1 test --manifest-path type-bridge-core/Cargo.toml \
  -p type-bridge-schema-migration --test generate \
  regenerate_administration_previews -- --exact --ignored
```

The normal `committed_administration_previews_match_verified_manifests` test
checks that the committed previews match. Regeneration leaves canonical
manifests and plan bytes unchanged.
