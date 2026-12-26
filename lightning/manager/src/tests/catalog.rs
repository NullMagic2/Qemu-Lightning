//! Module: lightning.manager.tests.catalog
//! Purpose: Check that every interface text is translated.
//! Created: 2026-12-25
//! Architecture: Reads the catalog and this crate's own sources, so a new text cannot be forgotten.
use crate::i18n::{catalog, Language};
use std::{fs, path::Path};

/// Texts passed to the translator directly as literals.
fn literals(source: &str) -> Vec<String> {
    source
        .match_indices("tr(\"")
        .filter(|(at, _)| {
            let before = source[..*at].chars().next_back();
            !before.is_some_and(|letter| letter.is_alphanumeric() || letter == '_')
        })
        .filter_map(|(at, start)| {
            let rest = &source[at + start.len()..];
            let end = rest.find("\")").or_else(|| rest.find("\","))?;
            serde_json::from_str(&format!("\"{}\"", &rest[..end])).ok()
        })
        .collect()
}

fn check(folder: &Path, missing: &mut Vec<String>, seen: &mut usize) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();

        if path.is_dir() {
            if !path.ends_with("tests") {
                check(&path, missing, seen);
            }
            continue;
        }
        for text in literals(&fs::read_to_string(&path).unwrap()) {
            *seen += 1;

            if !catalog().contains_key(&text) {
                missing.push(format!("{}: {text}", path.display()));
            }
        }
    }
}

#[test]
fn every_entry_has_three_translations() {
    for (source, values) in catalog() {
        assert!(!source.is_empty());
        assert!(values.iter().all(|value| !value.is_empty()), "{source}");
        // Placeholders must survive translation.
        for value in values {
            assert_eq!(
                source.matches("{}").count(),
                value.matches("{}").count(),
                "{source}"
            );
        }
    }
}

#[test]
fn every_text_in_the_sources_is_in_the_catalog() {
    let (mut missing, mut seen) = (Vec::new(), 0);
    check(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut missing,
        &mut seen,
    );
    assert!(seen > 0);
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn languages_are_found_by_code() {
    for language in Language::ALL {
        assert_eq!(Language::parse(language.code()), Some(language));
        assert!(language.flag().contains("<svg"));
    }
    assert_eq!(Language::parse("xx"), None);
}
