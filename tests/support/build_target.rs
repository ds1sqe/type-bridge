//! Where a test's nested Cargo build writes its output.

use std::env;
use std::path::{Path, PathBuf};

/// Target directory for the nested Cargo build `name`: `ACCEPTANCE_TARGET_DIR`
/// when set, else `name` under `CARGO_TARGET_DIR`, else `name` under
/// `default_parent`. A build leaves the source tree whenever Cargo's own
/// output does.
pub fn test_build_target(name: &str, default_parent: &Path) -> PathBuf {
    if let Some(target) = env::var_os("ACCEPTANCE_TARGET_DIR") {
        return target.into();
    }
    env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| default_parent.into(), PathBuf::from)
        .join(name)
}
