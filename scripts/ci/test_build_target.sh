# Sourced by the test entry points; the shell twin of
# tests/support/build_target.rs. Prints the target directory for the nested
# test build "$1": ACCEPTANCE_TARGET_DIR when set, else "$1" under
# CARGO_TARGET_DIR, else "$1" under the core workspace target.
test_build_target() {
    local root
    root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
    printf '%s\n' "${ACCEPTANCE_TARGET_DIR:-${CARGO_TARGET_DIR:-$root/type-bridge-core/target}/$1}"
}
