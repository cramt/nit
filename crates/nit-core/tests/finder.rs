#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]
//! The repo-wide calls, over a small repository on disk.

use std::time::Duration;

use nit_core::{DiffLang, Finder, GrepOptions};

fn repo() -> (tempfile::TempDir, Finder) {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    };
    write(
        "src/token.ts",
        "export function resolveToken(cfg: Config) {\n  return cfg.token;\n}\n",
    );
    write(
        "src/use.ts",
        "import { resolveToken } from \"./token\";\n// resolveToken in a comment\nconst s = \"resolveToken\";\nconst café = \"é\"; export const t = resolveToken(cfg);\nconsole.log(t, café);\n",
    );
    write("docs/guide.md", "Call resolveToken first.\n");
    write("notes.conf", "hook = resolveToken\n");
    write("lib/tool.py", "def resolve_token(cfg):\n    print(cfg)\n");
    let finder = Finder::open(dir.path().to_str().unwrap()).unwrap();
    assert!(finder.wait_until_ready(Duration::from_secs(10)));
    (dir, finder)
}

const OPTIONS: GrepOptions = GrepOptions {
    regex: false,
    smart_case: true,
    offset: 0,
    page_size: 50,
    max_matches_per_file: 20,
    time_budget_ms: 0,
    context: 0,
    classify_definitions: true,
};

#[test]
fn grep_reports_utf16_ranges() {
    let (_dir, finder) = repo();
    let page = finder.grep("resolveToken(cfg)", OPTIONS).unwrap();
    let hit = page
        .matches
        .iter()
        .find(|m| m.path == "src/use.ts")
        .unwrap();
    assert_eq!(hit.line, 4);
    // "const café = \"é\"; export const t = " is 35 UTF-16 units (37 bytes).
    assert_eq!(hit.ranges, [(35, 52)]);
    assert_eq!(page.next, 0);
}

#[test]
fn files_are_found_by_fuzzy_name() {
    let (_dir, finder) = repo();
    let found = finder.files("token", 10).unwrap();
    assert_eq!(found.first().unwrap().path, "src/token.ts");
}

#[test]
fn references_are_identifiers_not_text() {
    let (_dir, finder) = repo();
    let refs = finder
        .references("resolveToken", &["src/use.ts".to_owned()])
        .unwrap();
    let got: Vec<_> = refs
        .items
        .iter()
        .map(|r| {
            format!(
                "{}:{}:{}{}{}",
                r.path,
                r.line,
                r.col,
                if r.definition { " def" } else { "" },
                if r.written.is_some() { "" } else { " text" }
            )
        })
        .collect();
    // The diff's file first; the comment, the string and the doc are not uses; a file with no
    // grammar is reported as text.
    assert_eq!(got[..2], ["src/use.ts:1:9", "src/use.ts:4:35"]);
    let mut rest = got[2..].to_vec();
    rest.sort();
    assert_eq!(rest, ["notes.conf:1:7 text", "src/token.ts:1:16 def"]);
    assert!(!refs.truncated);
}

#[test]
fn definitions_are_found_across_the_repo() {
    let (_dir, finder) = repo();
    let defs = finder.definitions("resolveToken", true).unwrap();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].path, "src/token.ts");
    assert_eq!(defs[0].symbol.kind, "function");
    assert_eq!((defs[0].symbol.line, defs[0].symbol.end_line), (1, 3));
}

#[test]
fn structural_search_matches_code_shape() {
    let (_dir, finder) = repo();
    let found = finder
        .structural("console.log($$$ARGS)", DiffLang::TypeScript, 10)
        .unwrap();
    let got: Vec<_> = found
        .matches
        .iter()
        .map(|m| (m.path.as_str(), m.line, m.col, m.end_col))
        .collect();
    assert_eq!(got, [("src/use.ts", 5, 0, 20)]);
    let python = finder
        .structural("print($A)", DiffLang::Python, 10)
        .unwrap();
    assert_eq!(python.matches.len(), 1);
}

#[test]
fn a_closed_finder_says_so() {
    let (_dir, finder) = repo();
    finder.close();
    assert!(finder.grep("x", OPTIONS).is_err());
}

#[test]
fn structural_search_reaches_languages_without_an_outline() {
    let (dir, finder) = repo();
    std::fs::write(
        dir.path().join("config.json"),
        "{\"port\": 40, \"name\": \"nit\"}\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("deploy.sh"), "echo \"ready\"\nexit 0\n").unwrap();
    drop(finder);
    let finder = Finder::open(dir.path().to_str().unwrap()).unwrap();
    assert!(finder.wait_until_ready(std::time::Duration::from_secs(10)));
    let json = finder.structural("\"port\"", DiffLang::Json, 10).unwrap();
    assert_eq!(json.matches.len(), 1);
    let bash = finder.structural("echo $A", DiffLang::Bash, 10).unwrap();
    assert_eq!(bash.matches.len(), 1);
}

#[test]
fn a_use_past_where_fff_cuts_a_line_is_found() {
    let (dir, finder) = repo();
    let pad = "x".repeat(600);
    std::fs::write(
        dir.path().join("src/long.ts"),
        format!("const pad = \"{pad}\"; export const late = resolveToken(cfg);\n"),
    )
    .unwrap();
    drop(finder);
    let finder = Finder::open(dir.path().to_str().unwrap()).unwrap();
    assert!(finder.wait_until_ready(Duration::from_secs(10)));
    let refs = finder.references("resolveToken", &[]).unwrap();
    let long: Vec<_> = refs
        .items
        .iter()
        .filter(|r| r.path == "src/long.ts")
        .map(|r| (r.line, r.col))
        .collect();
    assert_eq!(long, [(1, 636)]);
}

#[test]
fn a_name_that_starts_or_ends_in_punctuation_is_found() {
    let (dir, finder) = repo();
    std::fs::write(
        dir.path().join("src/store.ts"),
        "export const $store = 1;\nconsole.log($store);\n",
    )
    .unwrap();
    drop(finder);
    let finder = Finder::open(dir.path().to_str().unwrap()).unwrap();
    assert!(finder.wait_until_ready(Duration::from_secs(10)));
    let refs = finder.references("$store", &[]).unwrap();
    let got: Vec<_> = refs.items.iter().map(|r| (r.line, r.col)).collect();
    assert_eq!(got, [(1, 13), (2, 12)]);
}

#[test]
fn a_call_in_an_arrow_functions_body_is_a_use() {
    let (dir, finder) = repo();
    std::fs::write(
        dir.path().join("src/orders.ts"),
        "import { resolveToken } from \"./token\";\nexport const orders = (u) => resolveToken(u);\n",
    )
    .unwrap();
    drop(finder);
    let finder = Finder::open(dir.path().to_str().unwrap()).unwrap();
    assert!(finder.wait_until_ready(Duration::from_secs(10)));
    let refs = finder.references("resolveToken", &[]).unwrap();
    let got: Vec<_> = refs
        .items
        .iter()
        .filter(|r| r.path == "src/orders.ts")
        .map(|r| r.line)
        .collect();
    assert_eq!(got, [1, 2]);
}

#[test]
fn a_shape_is_found_in_the_files_that_hold_its_words_in_every_language_it_parses_as() {
    let (dir, finder) = repo();
    std::fs::write(
        dir.path().join("src/auth.ts"),
        "export function gate(u) {\n  if (!u) {\n    throw new Response(\"no\", { status: 429 });\n  }\n  throw new Error(\"x\");\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("lib/raise.py"),
        "def gate(u):\n    raise Response(\"no\")\n",
    )
    .unwrap();
    drop(finder);
    let finder = Finder::open(dir.path().to_str().unwrap()).unwrap();
    assert!(finder.wait_until_ready(Duration::from_secs(10)));
    let shaped = finder
        .shaped("throw new Response($$$)", None, &|_| true, 10)
        .unwrap();
    let found: Vec<_> = shaped
        .matches
        .iter()
        .map(|m| (m.path.as_str(), m.line))
        .collect();
    assert_eq!(found, [("src/auth.ts", 3)]);
    // Of the files that say Response, only those of a language the pattern parses as are
    // parsed: auth.ts, not raise.py, where `throw new` isn't Python.
    assert_eq!(shaped.parsed, 1, "{shaped:?}");
    assert_eq!(shaped.langs, ["TypeScript"], "{shaped:?}");
    let multi = finder
        .shaped("$X.status === 429", None, &|_| true, 10)
        .unwrap();
    assert!(
        multi.matches.is_empty(),
        "the status is in an object here: {multi:?}"
    );
    assert!(finder
        .shaped(
            "throw new Response(",
            Some(DiffLang::TypeScript),
            &|_| true,
            10
        )
        .is_err());
    // A metavariable is no syntax error where `$` can't start a name.
    let python = finder
        .shaped("raise Response($A)", None, &|p| p.starts_with("lib/"), 10)
        .unwrap();
    let found: Vec<_> = python
        .matches
        .iter()
        .map(|m| (m.path.as_str(), m.line))
        .collect();
    assert_eq!(found, [("lib/raise.py", 2)]);
}
