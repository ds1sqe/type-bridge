//! The C half of the typed-query parity corpora.
//!
//! Runs, through the public C step ABI, every case of
//! `tests/contracts/typed_query/corpus-v1.json` and
//! `tests/contracts/enum-spellings.json` that C can express, and asserts
//! the code each answers. Cases C cannot express are skipped by id with a
//! reason, and the lists are exact, so a new corpus case must be placed.

use serde_json::Value;
use std::collections::BTreeSet;

const ENUM_SPELLINGS: &str = include_str!("../../../../tests/contracts/enum-spellings.json");
const HEADER: &str = include_str!("../include/typebridge/type_bridge.h");

/// The step constants each corpus enum kind maps to, valued from 1 in this
/// order: `#define TYPE_BRIDGE_PLAN_STEP_<NAME> <n>u`. C states comparisons
/// as functions (`tb_<domain>_eq`, `tb_string_contains`, ...), and has no
/// missing-order or row-cardinality constant (a statement answers as its
/// result: ROWS, FIRST, ONE, COUNT or EXISTS).
const ENUM_CONSTANTS: &[(&str, &[(&str, &str)])] = &[
    (
        "sort_direction",
        &[("ASCENDING", "ascending"), ("DESCENDING", "descending")],
    ),
    (
        "reducer",
        &[
            ("REDUCE_COUNT", "count"),
            ("REDUCE_SUM", "sum"),
            ("REDUCE_MIN", "min"),
            ("REDUCE_MAX", "max"),
            ("REDUCE_MEAN", "mean"),
            ("REDUCE_MEDIAN", "median"),
            ("REDUCE_STD", "std"),
        ],
    ),
    (
        "match_mode",
        &[("EXACT", "exact"), ("SUBTYPES", "subtypes")],
    ),
];

#[test]
fn c_enum_constants_spell_the_corpus_canonical_spellings() {
    let corpus: Value = serde_json::from_str(ENUM_SPELLINGS).unwrap();
    for (kind, constants) in ENUM_CONSTANTS {
        let case = corpus["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["kind"] == *kind)
            .unwrap_or_else(|| panic!("corpus lost the {kind} case"));
        let canonical: BTreeSet<&str> = case["expected"]["details"]["accepted"]["value"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .filter(|spelling| {
                type_bridge_orm::canonical_enum_spelling(kind, spelling) == Ok(*spelling)
            })
            .collect();
        let spelled: BTreeSet<&str> = constants.iter().map(|(_, spelling)| *spelling).collect();
        assert_eq!(spelled, canonical, "{kind}");
        for (value, (name, _)) in (1..).zip(constants.iter()) {
            let define = format!("#define TYPE_BRIDGE_PLAN_STEP_{name} {value}u\n");
            assert!(
                HEADER.contains(&define),
                "{kind}: the header lacks {define}"
            );
        }
    }
}

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
))]
#[path = "typed_query_corpus/native.rs"]
mod native;
