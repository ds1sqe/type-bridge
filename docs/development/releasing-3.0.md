# Releasing 3.0

This is the maintainer procedure for the 3.0 release candidates and for
3.0.0. Local preparation leaves the changelog undated and does not publish
anything. Run the outward steps only after release authorization. Keep the
source SHA, workflow run IDs, artifact hashes and public-consumer reports
together as release evidence.

## Publish a release candidate

A release candidate is a public, installable prerelease of one commit on `v3`.
Downstream projects test it before 3.0.0. It moves no stable name: npm uses the
tag `next`, PyPI and Cargo need the exact version, GHCR gets no alias, and the
GitHub release is a prerelease that is never "latest".

One source has one release identity, `release-version` in
`scripts/ci/cargo_release_inventory.toml`. `validate_release_identity.py`
requires the tag trigger, job guards, channel, npm tag, image aliases, crate
pins and generated package templates to agree with it. A `v3.0.0` tag on a
candidate source therefore starts nothing.

1. Date `[3.0.0-rc0]` in `CHANGELOG.md`; the date is part of the accepted
   commit. `[3.0.0]` stays `Unreleased`. Review
   `.github/release/notes-3.0.0-rc0.md`, which opens the GitHub release.
2. Accept one commit. A second CI dispatch on `v3` cancels the first, so push
   nothing until the run ends. Each run must show `RC_SHA`. In CI and in the
   rehearsal, rerun only jobs that GitHub cancelled before they started, for
   lack of a runner; the [C release procedure](c-release.md) checks this for
   CI. C verification must show attempt 1.

   ```bash
   git push origin v3
   RC_SHA=$(git rev-parse HEAD)
   gh workflow run ci.yml --ref v3
   gh workflow run release.yml --ref v3 -f release_channel=prerelease
   # After CI:
   gh workflow run c-release.yml --ref v3 -f mode=verify -f ci_run_id="$CI_RUN_ID"
   ```

   **Rehearse with `release_channel=prerelease`, never `candidate`.** A
   `candidate` run skips the changelog date and release notes checks, so it can
   pass on a commit whose tag run then fails. The `prerelease` run makes every
   check and publishes nothing. It cannot test the npm login. The tag run does
   that before its first write.

   The server image gate fails when Debian has fixed a HIGH vulnerability in the
   pinned base image. Then pin the current `bookworm-slim` index in
   `Dockerfile.server` and accept a new commit. Tag soon after the rehearsal: a
   fix published in between fails the tag run before it publishes anything.
3. Push the tag. **Publication then runs by itself and cannot be undone.**

   ```bash
   git tag -a v3.0.0-rc0 "$RC_SHA" -m 'TypeBridge 3.0.0-rc0'
   git push origin v3.0.0-rc0
   ```

4. Add the C archives to the draft and open the release:

   ```bash
   gh workflow run c-release.yml --ref v3.0.0-rc0 -f mode=publish -f verify_run_id="$C_VERIFY_RUN_ID"
   gh release edit v3.0.0-rc0 --draft=false --prerelease --latest=false
   ```

5. If publication stops halfway, use "Re-run failed jobs" on the same run. It
   reuses the accepted bytes, skips identical published versions and stops on a
   difference. The Cargo artifact lives seven days. A new run builds other
   bytes and cannot continue. C uses a new `publish` dispatch. If the source is
   wrong, yank on crates.io and PyPI, deprecate on npm and prepare the next
   candidate. Never move the tag.
6. Check it as a downstream user, outside the checkout and with empty caches.
   Unpinned pip and npm, the GitHub latest release and the image aliases must
   be what they were before the tag. Install each SDK with the documented
   commands, generate a client, apply its migration, then write and read on
   TypeDB 3.16.0-rc1. `cargo tree` must show only candidate crates of
   TypeBridge.

Stop at rc9: SemVer sorts `rc10` before `rc2`.

### From a candidate to 3.0.0

1. Set `release-version` and every other rc string to `3.0.0`. Keep the exact
   `=` pins between crates and in the generated Rust package. Return the
   generated Node peer to `^3.0.0`.
2. In `release.yml`, set the trigger, guards, tag and versions, the channel
   `stable`, `NPM_DIST_TAG: 'latest'` and `SERVER_OCI_ALIASES: '3.0 3 latest'`.
   In `c-release.yml`, set the names and tags, and `refs/heads/master` as the
   source branch.
3. Refresh the lockfiles, native notices, Node and Rust projection
   fingerprints and the C distribution contract. Generate
   `.github/release/c-3.0.0.json` with `c_release_policy.py` and remove the
   candidate's file.
4. Write `.github/release/notes-3.0.0.md`, date `[3.0.0]`, and update the
   install commands in the documentation.

The sections below are the procedure for that source.

## Integrate and accept the release source

1. Review the release branch, including the merge of master's 2.3.3 publication
   record. Push the reviewed branch and open a PR targeting `master`:

   ```bash
   git push origin v3
   gh pr create --base master --head v3 --title 'Release TypeBridge 3.0.0' --body-file release-pr.md
   ```

   Write `release-pr.md` with the reviewed changes and validation first. Merge
   through the PR after required checks and review; master uses PRs and branch
   protection may reject direct pushes. Preserve the reviewed release history.
   Merging documentation to master deploys the 3.0 Pages site before registry
   publication. Keep this interval short; the public examples require 3.0 and
   are incompatible with the currently published 2.x packages.
2. Immediately before the tagging phase, change `3.0.0 - Unreleased` in
   `CHANGELOG.md` to the actual publication date in a final PR. Merge that PR
   before accepting the final source. Do not date the changelog in a new commit
   after acceptance: every source-bound gate must cover the exact dated SHA.
   `python scripts/ci/check_upgrade_guide.py --release --version 3.0.0` requires a valid
   publication date. The tag workflow and a manual `stable` run make this check;
   a manual `candidate` run skips it.
3. Require complete master CI on that SHA:

   ```bash
   gh run list --workflow ci.yml --commit "$RELEASE_SHA"
   gh run watch "$CI_RUN_ID" --exit-status
   gh workflow run release.yml --ref master -f release_channel=stable
   gh run watch "$CANDIDATE_RUN_ID" --exit-status
   gh workflow run c-release.yml --ref master -f mode=verify -f ci_run_id="$CI_RUN_ID"
   gh run watch "$C_VERIFY_RUN_ID" --exit-status
   ```

   Set each run ID from the newly created run, and verify its head SHA equals
   `RELEASE_SHA`. Candidate acceptance covers the full Python/native npm
   platform matrix, Cargo, multi-platform OCI and live artifact consumers.
   C verification consumes same-source master artifacts and must produce
   `c-verified-release-3.0.0`, including all SDK suites and FULL-C evidence.
   A rerun of a job that ran without passing does not establish acceptance.
   If master moves, explicitly verify the dispatched source or repeat
   acceptance on the intended SHA.

## Tag and publish

Recheck the changelog date immediately before tagging. If the date needs to
change, repeat the final PR and same-source acceptance above. Create the tag
only on the accepted dated commit:

```bash
git tag -a v3.0.0 "$RELEASE_SHA" -m 'TypeBridge 3.0.0'
git show v3.0.0
git push origin v3.0.0
```

Never move an existing tag. The tag push invokes stable `release.yml`.
**The workflow dependency order is authoritative:** npm, then crates.io and
GHCR, then core PyPI, then facade PyPI, then the GitHub draft, then C promotion.
Cargo follows the inventory's dependency order. Wait for every required job;
do not publish a later registry manually to bypass a failed predecessor.

After the ordinary draft exists, promote the exact verified C bytes:

```bash
gh workflow run c-release.yml --ref v3.0.0 -f mode=publish -f verify_run_id="$C_VERIFY_RUN_ID"
gh run watch "$C_PROMOTION_RUN_ID" --exit-status
```

Require twelve absent-or-identical assets and six verified Sigstore bundles.
Inspect the ordinary and C draft inventory, provenance, checksums and release
notes before making the draft public. Record the new 3.0.0 OCI digest in the
release notes; `3.0`, `3`, and `latest` alias that accepted manifest.

## Independently consume public packages

Candidate workflow downloads are not public-registry evidence. The
`accept-live-artifact-parity` job in `release.yml` supplies the Python/Node
consumer tests on candidate bytes. The commands below reuse those tests with
public PyPI/npm bytes on TypeDB `3.16.0-rc1`. TypeBridge 3.0 supports
only the 3.16 line starting with `3.16.0-rc0` and refuses older servers
at connect. The commands require the tagged checkout, its documented developer tools, an
already-running server, and assigned database names and proxy ports.

Use a new disk-backed evidence directory outside the checkout. Set
`PUBLIC_CHECK_ROOT` to that directory, `RELEASE_RUN_ID` to the successful stable
release run, and `PUBLIC_SERVER_DIGEST` to the verified published OCI digest.
Retain downloads and compare their SHA-256 values with the accepted release
records before running consumers. Never substitute a local wheel or npm build.

```bash
export GITHUB_WORKSPACE="$PWD"
export PUBLIC_CHECK_ROOT="$HOME/.cache/typebridge-public-3.0.0"
export RUNNER_TEMP="$PUBLIC_CHECK_ROOT"
export TMPDIR="$PUBLIC_CHECK_ROOT/tmp"
mkdir -p "$TMPDIR" "$PUBLIC_CHECK_ROOT/downloads"
findmnt -T "$TMPDIR"
uv venv --python 3.13 "$RUNNER_TEMP/release-generated-parity"
uv pip install --python "$RUNNER_TEMP/release-generated-parity/bin/python" \
  --index-url https://pypi.org/simple \
  'type-bridge==3.0.0' 'type-bridge-core==3.0.0' 'pytest>=9.0.1'
npm pack @type-bridge/node@3.0.0 --pack-destination "$PUBLIC_CHECK_ROOT/downloads"
npm install --ignore-scripts --no-audit --no-fund --no-package-lock --no-save \
  --prefix "$PUBLIC_CHECK_ROOT/node" "$PUBLIC_CHECK_ROOT/downloads/type-bridge-node-3.0.0.tgz"
export TYPE_BRIDGE_NODE_PACKAGE_ROOT="$PUBLIC_CHECK_ROOT/node/node_modules/@type-bridge/node"
gh run download "$RELEASE_RUN_ID" -n staged-smoke-server -D "$PUBLIC_CHECK_ROOT/server"
chmod +x "$PUBLIC_CHECK_ROOT/server/staged_smoke_server"
export TYPE_BRIDGE_SMOKE_SERVER="$PUBLIC_CHECK_ROOT/server/staged_smoke_server"
docker pull "ghcr.io/ds1sqe/type-bridge-server@$PUBLIC_SERVER_DIGEST"
gh release download v3.0.0 --dir "$PUBLIC_CHECK_ROOT/downloads"
```

The smoke server is test infrastructure from the accepted run, not a public
server-package check. Independently replay `accept-server-oci` with the public
OCI digest for server distribution acceptance. Verify C payload signatures
with the identities and procedure in [C release procedure](c-release.md).
The example below assumes the public archive filenames selected by
`.github/release/c-3.0.0.json`; locate exactly one of each, never a wildcard
that silently admits multiple versions.

Run the Python/Node workflow steps unchanged, including their import isolation
and exact three-test assertion. Fixture generation is test setup; installed
runtime modules must continue to resolve to public packages.

```bash
export USE_DOCKER=false
# Replace these names/ports with the resources assigned to this release run.
export TYPEDB_DATABASE=release_300_python
export TYPE_BRIDGE_NODE_INTG_DATABASE=release_300_node
export TB_STAGED_PROXY_PORT_RANGE=41550-41599
for entry in \
  '3.16.0-rc1 43127 43129 typedb-3.13.6/v1'; do
  read -r version grpc http profile <<< "$entry"
  export TYPEDB_VERSION="$version" TYPEDB_ADDRESS="127.0.0.1:$grpc" TYPEDB_HTTP_PORT="$http"
  export TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE="$profile"
  export TYPE_BRIDGE_GENERATED_PARITY_REPORT="$PUBLIC_CHECK_ROOT/python-$version.xml"
  export TYPE_BRIDGE_GENERATED_PYTHON_STAGE="$PUBLIC_CHECK_ROOT/python-$version"
  export TYPE_BRIDGE_GENERATED_NODE_STAGE="$PUBLIC_CHECK_ROOT/node-$version"
  bash scripts/ci/prepare_generated_live_fixture.sh python "$TYPE_BRIDGE_GENERATED_PYTHON_STAGE"
  bash scripts/ci/prepare_generated_live_fixture.sh node "$TYPE_BRIDGE_GENERATED_NODE_STAGE"
  uv run python - <<'PY'
import os
import subprocess
from pathlib import Path
import yaml
root = Path(os.environ['GITHUB_WORKSPACE'])
workflow = yaml.safe_load((root / '.github/workflows/release.yml').read_text())
selected = {
    'Run exact-wheel generated Python application',
    'Require the generated Python journeys',
    'Run exact-package generated Node application',
}
steps = [s for s in workflow['jobs']['accept-live-artifact-parity']['steps']
         if s.get('name') in selected]
assert len(steps) == len(selected)
for step in steps:
    # Keep the environment above over the workflow step defaults.
    subprocess.run(['bash', '-euo', 'pipefail', '-c', step['run']],
                   cwd=root / step.get('working-directory', '.'), check=True)
PY
 done
```

Require all three Python cases with zero skips and successful Node application
journeys on the server. Check exact-name database cleanup after each run;
remove only databases created by that run. Keep stdout, JUnit and package hashes.

For Rust, independently download the public crate versions using the release
inventory and run the existing external-consumer check. The validator extracts those downloaded bytes into an isolated consumer;
no dependency may point into the checkout:

```bash
mkdir -p "$PUBLIC_CHECK_ROOT/crates"
uv run python - <<'PY'
import os
import sys
import urllib.request
from pathlib import Path
sys.path.insert(0, 'scripts/ci')
from cargo_release_inventory import load_inventory
out = Path(os.environ['PUBLIC_CHECK_ROOT']) / 'crates'
for package in load_inventory().public_packages:
    url = f'https://crates.io/api/v1/crates/{package.name}/{package.version}/download'
    urllib.request.urlretrieve(url, out / f'{package.name}-{package.version}.crate')
PY
python scripts/ci/validate_cargo_external_consumers.py \
  --artifacts-dir "$PUBLIC_CHECK_ROOT/crates" --expected-release-version 3.0.0
```

This compile/consumer check does not substitute for the four-binding live
conformance record. Retain the same-source queries/models reports on 3.16
alongside these independent public-distribution checks.
For C, run `c_artifact_journey.py provider-free` with the downloaded CLI,
runtime and generated archives, and `connected` on the tested server:

```bash
# Validators use the manifest's original candidate basename. Copy public bytes
# under that name without repacking; retain the public downloads and signatures.
uv run python - <<'PYCODE'
import json
import os
import shutil
from pathlib import Path
policy = json.loads(Path('.github/release/c-3.0.0.json').read_text())
root = Path(os.environ['PUBLIC_CHECK_ROOT'])
(root / 'c-inputs').mkdir()
for original, public in policy['public_files'].items():
    shutil.copyfile(root / 'downloads' / public, root / 'c-inputs' / original)
PYCODE
mapfile -t runtimes < <(find "$PUBLIC_CHECK_ROOT/c-inputs" -maxdepth 1 -name 'type-bridge-c-runtime-abi-3.0-*.tar.gz')
mapfile -t generated < <(find "$PUBLIC_CHECK_ROOT/c-inputs" -maxdepth 1 -name 'tb_sdk-c-*.tar.gz')
mapfile -t cli < <(find "$PUBLIC_CHECK_ROOT/c-inputs" -maxdepth 1 -name 'type-bridge-cli-artifact-*.tar.gz')
test "${#runtimes[@]}" -eq 1 && test "${#generated[@]}" -eq 1 && test "${#cli[@]}" -eq 1
python scripts/ci/c_artifact_journey.py provider-free \
  "${cli[0]}" "${runtimes[0]}" "${generated[0]}" > "$PUBLIC_CHECK_ROOT/c-provider-free.json"
for entry in \
  '3.16.0-rc1 43127 43129 typedb-3.13.6/v1'; do
  read -r version grpc http profile <<< "$entry"
  TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE="$profile" \
  TYPE_BRIDGE_EXPECTED_SERVER_VERSION="$version" \
    python scripts/ci/c_artifact_journey.py connected "${runtimes[0]}" "${generated[0]}" \
      --address "127.0.0.1:$grpc" --http-port "$http" \
      --database "release_300_c_${version//./_}" --remote-port 41550 \
      > "$PUBLIC_CHECK_ROOT/c-$version.json"
done
```

Complete the TLS, migration, relocation, C17/C++17 and full application
journeys required by [C release procedure](c-release.md) using the same public
archives. Connected migrations run on the tested server and apply the
committed `administration/native-workspace/` fixture.
Do not claim FULL C support from the shorter connected probe alone.

After publication, inspect the release-triggered Perf workflow and compare
retained metrics with the prior release. Retired compiler metric IDs remain
historical; never insert zeroes or remap them to new metrics.
