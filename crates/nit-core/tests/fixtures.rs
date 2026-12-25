#![allow(clippy::unwrap_used, clippy::panic, reason = "tests fail by panicking")]
//! Snapshots of what the engine reads from one file per language. Review changes with
//! `cargo insta review`.

use std::fmt::Write;
use std::path::Path;

use nit_core::{analyze, identifiers, Lang, Symbol, IDENTIFIER_FIELDS};

fn list(out: &mut String, title: &str, symbols: &[Symbol]) {
    writeln!(out, "{title}").unwrap();
    for s in symbols {
        writeln!(
            out,
            "  {}:{}-{}:{} {} {} @{}:{}{}",
            s.line,
            s.start_col,
            s.end_line,
            s.end_col,
            s.kind,
            s.name,
            s.name_line,
            s.name_col,
            match s.exported {
                Some(true) => " exported",
                Some(false) => " internal",
                None => "",
            }
        )
        .unwrap();
    }
}

#[test]
fn every_language_reads_its_fixture() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    assert_eq!(paths.len(), Lang::ALL.len());
    for path in paths {
        let source = std::fs::read_to_string(&path).unwrap();
        let lang = Lang::from_path(path.to_str().unwrap()).unwrap();
        let a = analyze(&source, lang).unwrap();
        let mut out = String::new();
        list(&mut out, "definitions", &a.definitions);
        if let Some(outline) = &a.outline {
            list(&mut out, "outline", outline);
        }
        if let Some(shape) = &a.shape {
            writeln!(out, "{shape:#?}").unwrap();
        }
        let table = identifiers(&source, lang).unwrap();
        writeln!(out, "identifiers: {}", table.len() / IDENTIFIER_FIELDS).unwrap();
        insta::assert_snapshot!(lang.name(), out);
    }
}

#[test]
fn names_round_trip() {
    for lang in Lang::ALL {
        assert_eq!(lang.name().parse::<Lang>().unwrap(), lang);
    }
    assert!("cobol".parse::<Lang>().is_err());
}

#[test]
fn columns_count_utf16_units() {
    let a = analyze("const s = \"日本😀\"; const after = 1;", Lang::TypeScript).unwrap();
    let after = a.definitions.iter().find(|s| s.name == "after").unwrap();
    assert_eq!(after.name_col, 24);
}

#[test]
fn a_property_points_at_its_namespace() {
    let table = identifiers("const x = ns.name + other;", Lang::TypeScript).unwrap();
    let rows: Vec<&[u32]> = table
        .as_chunks::<IDENTIFIER_FIELDS>()
        .0
        .iter()
        .map(|r| &r[..])
        .collect();
    // x, ns, name, other
    assert_eq!(
        rows,
        [[0, 6, 1, 0], [0, 10, 2, 0], [0, 13, 4, 2], [0, 20, 5, 0]]
    );
}
