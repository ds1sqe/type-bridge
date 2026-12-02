#!/usr/bin/env bash
# Local source-tree CI checks. Release-artifact acceptance is workflow-only:
# this script neither builds/installs Python wheels nor claims publication parity.
# Run from repo root. Use all or an SDK scope for sequential checks.
# For parallel execution, run stable-docs, msrv-docs, rust-tests and remaining-source
# with separate Cargo targets and writable worktrees.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
source scripts/ci/test_build_target.sh

# PyO3 0.29 supports the declared CPython matrix and abi3-py312 directly.
# Do not opt unverified future Python versions into source builds by default.

RED='\033[0;31m'
GREEN='\033[0;32m'
CYAN='\033[0;36m'
BOLD='\033[1m'
RESET='\033[0m'

pass=0
fail=0
failures=()

run_step() {
    local name="$1"
    shift
    printf "${CYAN}▶ %s${RESET}\n" "$name"
    if "$@"; then
        printf "${GREEN}  ✓ %s${RESET}\n\n" "$name"
        pass=$((pass + 1))
    else
        printf "${RED}  ✗ %s${RESET}\n\n" "$name"
        fail=$((fail + 1))
        failures+=("$name")
    fi
}

# ── Rust checks (matching ci.yml rust-check job) ────────────────────────────
run_stable_docs() {
    run_step "first-party public Cargo docs" \
        python scripts/ci/validate_cargo_rustdoc.py
}

run_msrv_docs() {
    run_step "first-party public Cargo docs on MSRV 1.88" \
        python scripts/ci/validate_cargo_rustdoc.py --toolchain 1.88.0
}

run_rust_tests() {
    run_step "cargo test --all-targets" \
        cargo test --manifest-path type-bridge-core/Cargo.toml --all-targets --no-fail-fast
}

run_rust() {
    printf "${BOLD}━━━ Rust ━━━${RESET}\n\n"

    run_step "Rust workspace formatting" \
        cargo "+${RUST_STABLE_TOOLCHAIN:-1.94.1}" fmt --manifest-path type-bridge-core/Cargo.toml --all -- --check

    run_step "Standalone rule-wire formatting" \
        cargo "+${RUST_STABLE_TOOLCHAIN:-1.94.1}" fmt --manifest-path type-bridge-core/crates/core/tests/fixtures/rule-wire-standalone/Cargo.toml -- --check

    run_step "internal eager dependency boundary" python3 scripts/ci/check_internal_eager.py
    run_step "TypeQL text construction boundary" \
        python scripts/ci/check_typeql_text.py

    run_step "private TypeQL AST public API boundary" \
        python scripts/ci/check_typeql_public_api.py

    run_step "cargo audit (all maintained lockfiles)" \
        bash scripts/ci/check_dependency_security.sh

    run_step "frozen Rust consumer locks" \
        python scripts/ci/refresh_rust_consumer_locks.py --check

    run_step "cargo check --all-targets" \
        cargo check --manifest-path type-bridge-core/Cargo.toml --all-targets

    if [[ "${1:-all}" == all ]]; then
        run_stable_docs
        run_msrv_docs
        run_rust_tests
    fi

    run_step "contract alternate serde_json backend conformance" \
        cargo test --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-contract --features serde-backend-conformance

    run_step "released validation-rule wire without feature unification" \
        env CARGO_TARGET_DIR="$(test_build_target rule-wire-standalone)" \
        cargo test --locked \
        --manifest-path type-bridge-core/crates/core/tests/fixtures/rule-wire-standalone/Cargo.toml

    run_step "schema-codegen Rust projection acceptance" \
        cargo test --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-schema-codegen --test rust_acceptance

    # The live Rust consumer otherwise compiles only in TypeDB-backed runs.
    run_step "generated Rust live consumer check without TypeDB" \
        env TYPE_BRIDGE_RUST_PROJECTION_PREFLIGHT_ONLY=1 \
        ACCEPTANCE_TARGET_DIR="$(test_build_target rust-projection-live-preflight)" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-schema-codegen --test rust_projection_live \
        generated_rust_projection_round_trips_exact_live_models -- --exact --ignored

    # Cargo 1.88 can keep the mutate lock when its cleanup probe finds the download lock busy.
    # --frozen skips the probe so nested Cargo can read the cache (fixed in rust-lang/cargo#15698).
    run_step "generated Rust projection acceptance on MSRV 1.88" \
        cargo +1.88.0 test --frozen \
        --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-schema-codegen --test rust_acceptance -- --exact \
        generated_rust_crate_compiles_rejects_invalid_types_and_runs \
        generated_step_layer_types_plans_and_refuses_misuse

    run_step "cargo clippy --all-targets -- -D warnings" \
        cargo clippy --manifest-path type-bridge-core/Cargo.toml --all-targets -- -D warnings
}

# ── Python checks (matching ci.yml lint + typecheck + test-unit jobs) ────────
run_python() {
    printf "${BOLD}━━━ Python ━━━${RESET}\n\n"

    run_step "3.0 upgrade guide coverage" python scripts/ci/check_upgrade_guide.py

    run_step "public Python Any inventory" uv run python scripts/ci/check_public_any.py

    run_step "ruff check ." \
        uv run ruff check .

    run_step "ruff format --check ." \
        uv run ruff format --check .

    run_step "pyright type_bridge/" \
        uv run pyright type_bridge/

    run_step "pyright tests/" \
        uv run pyright tests/

    run_step "schema-codegen Python projection acceptance" \
        uv run python type-bridge-core/crates/schema-codegen/tests/acceptance/check.py

    run_step "pytest tests/unit/" \
        uv run pytest tests/unit/ -x --tb=short -q
}

# ── Node checks (matching ci.yml node-check job) ────────────────────────────
run_node() {
    printf "${BOLD}━━━ Node ━━━${RESET}\n\n"

    # npm run executes each script with the node crate as its working directory,
    # so the scripts' relative paths (e.g. ../../../tmp/node-unit) resolve.
    pushd type-bridge-core/crates/node >/dev/null

    run_step "npm ci"                npm ci
    run_step "npm run build"         npm run build
    run_step "ordered four-binding generated package compiler smoke" \
        cargo test --locked --manifest-path ../../Cargo.toml \
        -p type-bridge-schema-codegen --test ordered_collections \
        ordered_generated_packages_pass_all_four_language_compilers \
        -- --exact --ignored
    run_step "npm run typecheck"     npm run typecheck
    run_step "npm run typecheck:projection-integration" npm run typecheck:projection-integration
    run_step "npm run scope:probe"    npm run scope:probe
    run_step "schema-codegen TypeScript projection acceptance" \
        node ../schema-codegen/tests/typescript_acceptance/check.mjs
    run_step "npm run test:unit"     npm run test:unit
    run_step "npm run test:dts"      npm run test:dts
    run_step "npm run dts:parity"    npm run dts:parity
    run_step "npm run smoke:package" npm run smoke:package
    run_step "npm run test:contract-adapter" npm run test:contract-adapter

    popd >/dev/null
}

# ── C SDK and runtime checks (matching ci.yml rust-check C steps) ─────────
run_c() {
    printf "${BOLD}━━━ C SDK and runtime ━━━${RESET}\n\n"

    run_step "C distribution contract" \
        python scripts/ci/validate_c_distribution_contract.py

    run_step "C distribution cross-slice broad-case ledger" \
        uv run pytest tests/unit/compat/test_c_broad_case_ledger.py -q

    run_step "artifact-bound SDK artifacts fan-in contract" \
        uv run pytest \
        tests/unit/compat/test_sdk_artifacts.py \
        tests/unit/compat/test_sdk_artifacts_assembler.py \
        tests/unit/compat/test_persist_binding_reports.py \
        tests/unit/compat/test_sdk_conformance_runner.py \
        tests/unit/compat/test_sdk_artifacts_surfaces.py \
        tests/unit/compat/test_sdk_artifacts_surface_consumer.py -q

    run_step "independent FULL-C artifact auditor" \
        uv run pytest tests/unit/compat/test_full_c_artifact_auditor.py -q

    run_step "standalone CLI artifact and hostile archive contracts" \
        uv run pytest tests/unit/compat/test_standalone_cli_artifact.py -q

    run_step "C runtime/generated-package artifact and hostile archive contracts" \
        uv run pytest tests/unit/compat/test_c_package_artifacts.py -q

    run_step "C artifact supply-chain and hostile evidence contracts" \
        uv run pytest tests/unit/compat/test_c_distribution_security.py -q

    run_step "C artifact-only clean-consumer and hostile report contracts" \
        uv run pytest tests/unit/compat/test_c_artifact_journey.py -q

    local c_shared_target c_shared_library
    c_shared_target="$(mktemp -d)"
    if [[ "$(uname -s)" == "Darwin" ]]; then
        c_shared_library="$c_shared_target/debug/libtype_bridge_c.dylib"
    else
        c_shared_library="$c_shared_target/debug/libtype_bridge_c.so"
    fi
    trap 'rm -rf -- "$c_shared_target"' EXIT

    run_step "generated C package and strict installed-compiler checks" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-schema-codegen --test c_emitter

    run_step "generated ordered C17 and C++17 consumers" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-schema-codegen --test c_projection_live \
        query_successor_consumers_compile_as_strict_c17_and_cpp17 -- --exact

    run_step "C runtime, transaction, and cancellation ABI" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --lib --test execution_abi

    run_step "C typed-query, diagnostic, function, remote ABI, and parity corpus" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c \
        --test query_abi \
        --test query_diagnostic_abi \
        --test query_function_abi \
        --test query_remote_abi \
        --test typed_query_corpus

    run_step "build the isolated C ABI shared library as shipped" \
        env CARGO_TARGET_DIR="$c_shared_target" \
        cargo build --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --lib --no-default-features

    run_step "C ABI header, exports, and package" \
        env TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER=1 \
        TYPE_BRIDGE_C_SHARED_LIBRARY="$c_shared_library" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --test abi

    run_step "C runtime as shipped, without the removed surfaces" \
        cargo clippy --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --lib --no-default-features -- -D warnings

    # The consumers below still use the removed surfaces (legacy-v2).
    run_step "build the isolated C ABI shared library" \
        env CARGO_TARGET_DIR="$c_shared_target" \
        cargo build --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --lib

    run_step "C provider-free Projected parity producer" \
        env TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER=1 \
        TYPE_BRIDGE_C_SHARED_LIBRARY="$c_shared_library" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --test projected_parity

    run_step "C schema-package ABI and standalone consumer" \
        env TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER=1 \
        TYPE_BRIDGE_C_SHARED_LIBRARY="$c_shared_library" \
        cargo test --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --test schema_package_abi

    run_step "C foundation on MSRV 1.88" \
        cargo +1.88.0 check --locked --manifest-path type-bridge-core/Cargo.toml \
        -p type-bridge-c --all-targets

    rm -rf -- "$c_shared_target"
    trap - EXIT
}

run_generated_examples() {
    printf "${BOLD}━━━ Generated examples ━━━${RESET}\n\n"
    run_step "generated-only example workspace" \
        scripts/ci/validate_generated_examples.sh
}

run_projected_parity() {
    printf "${BOLD}━━━ Provider-free Projected value parity ━━━${RESET}\n\n"
    run_step "four-binding provider-free Projected parity fan-in" \
        uv run python scripts/ci/run_projected_parity.py
}

run_projected_live() {
    printf "${BOLD}━━━ Exact-TypeDB-3.13.6 Projected live parity ━━━${RESET}\n\n"
    run_step "four-binding exact-TypeDB-3.13.6 Projected live fan-in" \
        uv run python scripts/ci/run_generated_live.py projected
}

# ── Dispatch ─────────────────────────────────────────────────────────────────
run_scope() {
    local target="$1" rust_scope=all
    if [[ "$target" == remaining-source ]]; then
        rust_scope=remaining-source
        target=all
    fi
    case "$target" in
        stable-docs) run_stable_docs ;;
        msrv-docs) run_msrv_docs ;;
        rust-tests) run_rust_tests ;;
        rust)   run_rust   ;;
        python) run_python ;;
        node)   run_node   ;;
        c)      run_c      ;;
        projected-parity) run_projected_parity ;;
        projected-live) run_projected_live ;;
        all)    run_rust "$rust_scope"; run_python; run_node; run_c; run_projected_parity; run_generated_examples ;;
        *)
            echo "Usage: $0 [rust|python|node|c|projected-parity|projected-live|all|stable-docs|msrv-docs|rust-tests|remaining-source]"
            return 1
            ;;
    esac
}

if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then
    return
fi
run_scope "${1:-all}"

# ── Summary ──────────────────────────────────────────────────────────────────
printf "${BOLD}━━━ Summary ━━━${RESET}\n"
printf "${GREEN}  ✓ %d passed${RESET}\n" "$pass"
if ((fail > 0)); then
    printf "${RED}  ✗ %d failed:${RESET}\n" "$fail"
    for f in "${failures[@]}"; do
        printf "${RED}    - %s${RESET}\n" "$f"
    done
    exit 1
fi
