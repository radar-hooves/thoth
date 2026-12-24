//! The word-list service's shared conformance fixtures (version 1), run against Thoth's own
//! apply path: every entry in list order, then the canonical terms, as the
//! pipeline does. Thoth is the reference implementation, so all cases run,
//! snapping ones included.
//!
//! `tests/fixtures/wordhoard/apply-v1.json` is vendored from that
//! service's repository (commit 3a4652da).

use crate::canonical::{CanonicalTerm, apply_list};
use crate::dictionary::DictionaryEntry;
use serde::Deserialize;

const FIXTURES: &str = include_str!("../tests/fixtures/wordhoard/apply-v1.json");

#[derive(Deserialize)]
struct Fixtures {
    version: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    list: List,
    text: String,
    expected: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct List {
    entries: Vec<DictionaryEntry>,
    canonical_terms: Vec<CanonicalTerm>,
}

#[test]
fn shared_list_apply_fixtures_v1() {
    let fixtures: Fixtures = serde_json::from_str(FIXTURES).expect("fixtures parse");
    assert_eq!(fixtures.version, "1");
    let mut failed = Vec::new();
    for c in &fixtures.cases {
        let got = apply_list(&c.list.entries, &c.list.canonical_terms, &c.text);
        if got != c.expected {
            failed.push(format!(
                "{}: {:?} -> {:?}, expected {:?}",
                c.id, c.text, got, c.expected
            ));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {} fixture cases failed:\n{}",
        failed.len(),
        fixtures.cases.len(),
        failed.join("\n")
    );
}

/// The shared list's spellings from the 21/12/2026 test dictations (#237),
/// run through the same apply path.
#[test]
fn shared_list_spellings_from_the_test_dictations() {
    let list: List = serde_json::from_str(
        r#"{
            "entries": [
                {"from": "budgees", "to": "budgies", "caseSensitive": false},
                {"from": "maydee", "to": "May Dee", "caseSensitive": false}
            ],
            "canonicalTerms": [
                {"term": "TradingView", "aliases": ["trading view"], "policy": "aliasOnly"},
                {"term": "Deepvue", "aliases": ["deep view"], "policy": "aliasOnly"}
            ]
        }"#,
    )
    .unwrap();
    for (text, expected) in [
        (
            "eight budgees, and one giraffe",
            "eight budgies, and one giraffe",
        ),
        (
            "Driftwood, Maydee, Trading View, Deep View, Jellyfin.",
            "Driftwood, May Dee, TradingView, Deepvue, Jellyfin.",
        ),
    ] {
        assert_eq!(
            apply_list(&list.entries, &list.canonical_terms, text),
            expected
        );
    }
}
