//! The same situations in all 12 languages, read by nit's own engine: a function imported from
//! another file, an import under another name, a re-export, a local that shadows an import, an
//! exported and a private symbol, a method in a class, and a call reformatted across lines.
//!
//! Each language is a small project in `tests/conformance/<lang>/`. Comments mark the cases:
//! `@use <name> <scenario>` where a name is used, `@def <scenario>` where it should lead (more
//! than one is fine: any counts), `@exported <name>` / `@private <name>` on a declaration, and
//! `@na <scenario>` where the language has no such thing. `reformat.before.<ext>` is the old side
//! of `reformat.<ext>`. The grid of language by scenario is `tests/conformance/GRID.md`; the test
//! fails when the grid changes (`NIT_CONFORMANCE_WRITE=1` writes the new one) or a cell has no
//! case.
#![allow(
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::map_unwrap_or,
    reason = "a test harness: one long table-building pass reads best"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::Navigator;
use nit_app::types::Side;

const SCENARIOS: [&str; 7] = [
    "imported",
    "alias",
    "reexport",
    "shadow",
    "visibility",
    "method",
    "reformat",
];
const DEFINITIONS: [&str; 5] = ["imported", "alias", "reexport", "shadow", "method"];

/// The language server each language's cells fall back to (`lsp::adapters`).
const SERVERS: [(&str, &str); 12] = [
    ("cpp", "clangd"),
    ("csharp", "csharp-ls"),
    ("go", "gopls"),
    ("java", "jdtls"),
    (
        "javascript",
        "TypeScript's (tsc --lsp) or typescript-language-server",
    ),
    ("php", "Phpactor (or Intelephense, if installed)"),
    ("python", "basedpyright or pyright"),
    ("ruby", "Solargraph"),
    ("rust", "rust-analyzer"),
    (
        "tsx",
        "TypeScript's (tsc --lsp) or typescript-language-server",
    ),
    (
        "typescript",
        "TypeScript's (tsc --lsp) or typescript-language-server",
    ),
    ("zig", "zls"),
];

#[derive(Default)]
struct Marks {
    /// scenario → (path, line, name, col)
    uses: BTreeMap<String, (String, u32, String, u32)>,
    /// scenario → (path, line)
    defs: BTreeMap<String, BTreeSet<(String, u32)>>,
    /// (path, line, name, exported)
    visibility: Vec<(String, u32, String, bool)>,
    na: BTreeSet<String>,
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn marks(root: &Path) -> Marks {
    let re =
        regex::Regex::new(r"@(use|def|exported|private|na)\s+([A-Za-z_][\w-]*)(?:\s+([a-z]+))?")
            .unwrap();
    let mut m = Marks::default();
    let mut all = Vec::new();
    files(root, &mut all);
    for path in all {
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        if rel.starts_with(".git/") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            let n = u32::try_from(i + 1).unwrap();
            let code = line.split('@').next().unwrap_or(line);
            for c in re.captures_iter(line) {
                let (kind, a, b) = (
                    &c[1],
                    c[2].to_owned(),
                    c.get(3).map(|m| m.as_str().to_owned()),
                );
                match kind {
                    "use" => {
                        let scenario =
                            b.unwrap_or_else(|| panic!("{rel}:{n}: @use needs a scenario"));
                        let col = code
                            .match_indices(a.as_str())
                            .find(|(at, _)| {
                                let before = code[..*at].chars().next_back();
                                let after = code[at + a.len()..].chars().next();
                                !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                                    && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
                            })
                            .map(|(at, _)| code[..at].encode_utf16().count())
                            .unwrap_or_else(|| panic!("{rel}:{n}: no {a} before the mark"));
                        m.uses
                            .insert(scenario, (rel.clone(), n, a, u32::try_from(col).unwrap()));
                    }
                    "def" => {
                        m.defs.entry(a).or_default().insert((rel.clone(), n));
                    }
                    "exported" | "private" => {
                        m.visibility.push((rel.clone(), n, a, kind == "exported"));
                    }
                    _ => {
                        m.na.insert(a);
                    }
                }
            }
        }
    }
    m
}

/// A language's fixture as a repository: the old side committed, the new side in the working
/// tree, and the patch between.
fn setup(lang_dir: &Path) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut all = Vec::new();
    files(lang_dir, &mut all);
    // The old side: every file, with reformat.before.<ext> standing in for reformat.<ext>.
    let mut after = Vec::new();
    for p in &all {
        let rel = p.strip_prefix(lang_dir).unwrap().to_str().unwrap();
        let text = std::fs::read(p).unwrap();
        let (to, later) = match rel.split_once(".before.") {
            Some((stem, ext)) => (format!("{stem}.{ext}"), false),
            None => (rel.to_owned(), rel.contains("reformat.")),
        };
        let dest = root.join(&to);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        if later {
            after.push((dest, text));
        } else {
            std::fs::write(&dest, text).unwrap();
        }
    }
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "base"]);
    for (dest, text) in after {
        std::fs::write(dest, text).unwrap();
    }
    let patch = git(root, &["diff", "--no-color", "--no-ext-diff", "HEAD"]);
    (dir, patch)
}

/// One language's row: each scenario's cell.
async fn row(lang_dir: &Path) -> BTreeMap<&'static str, String> {
    let (dir, patch) = setup(lang_dir);
    let root = dir.path();
    let marks = marks(root);
    let nav = Navigator::open(root, "HEAD").await.unwrap();
    let mut cells = BTreeMap::new();
    for scenario in SCENARIOS {
        let cell = if marks.na.contains(scenario) {
            "n/a".to_owned()
        } else if DEFINITIONS.contains(&scenario) {
            let (path, line, name, _) = marks
                .uses
                .get(scenario)
                .unwrap_or_else(|| panic!("{}: no @use for {scenario}", lang_dir.display()));
            let want = marks
                .defs
                .get(scenario)
                .unwrap_or_else(|| panic!("{}: no @def for {scenario}", lang_dir.display()));
            let got = nav
                .definition(name, path, Side::Additions, *line, &patch)
                .await;
            let got: Vec<(String, u32)> = got
                .as_array()
                .into_iter()
                .flatten()
                .map(|l| {
                    (
                        l["path"].as_str().unwrap_or_default().to_owned(),
                        u32::try_from(l["line"].as_u64().unwrap_or(0)).unwrap(),
                    )
                })
                .collect();
            match got.first() {
                None => "none".to_owned(),
                Some(_) if got.iter().all(|g| want.contains(g)) => "ok".to_owned(),
                Some(first) if want.contains(first) => format!("ok, {} more", got.len() - 1),
                Some(_) if got.iter().any(|g| want.contains(g)) => "not first".to_owned(),
                Some((p, l)) => format!("wrong ({p}:{l})"),
            }
        } else if scenario == "visibility" {
            assert!(
                !marks.visibility.is_empty(),
                "{}: no @exported/@private",
                lang_dir.display()
            );
            let mut wrong = Vec::new();
            let mut unknown = 0;
            for (path, line, name, exported) in &marks.visibility {
                let source = std::fs::read_to_string(root.join(path)).unwrap();
                let lang = nit_core::Lang::from_path(path).unwrap();
                // The flag is on the outline, or on the definitions where there is no outline.
                let a = nit_core::analyze(&source, lang).unwrap();
                let read = a.outline.unwrap_or(a.definitions);
                let sym = read
                    .iter()
                    .find(|s| s.name == *name && s.name_line == *line);
                match sym.map(|s| s.exported) {
                    Some(Some(e)) if e == *exported => {}
                    Some(None) => unknown += 1,
                    Some(Some(_)) => wrong.push(name.clone()),
                    None => wrong.push(format!("{name} not found")),
                }
            }
            if !wrong.is_empty() {
                format!("wrong ({})", wrong.join(", "))
            } else if unknown == marks.visibility.len() {
                "no flag".to_owned()
            } else if unknown > 0 {
                format!("{unknown} unflagged")
            } else {
                "ok".to_owned()
            }
        } else {
            let noise = nav.noise_hunks(&patch, &["layout"]).await;
            let changed: Vec<&str> = patch
                .lines()
                .filter_map(|l| l.strip_prefix("+++ b/"))
                .filter(|p| p.contains("reformat."))
                .collect();
            assert!(
                !changed.is_empty(),
                "{}: no reformat change",
                lang_dir.display()
            );
            if changed
                .iter()
                .all(|p| noise.get(*p).is_some_and(|h| !h.is_empty()))
            {
                "ok".to_owned()
            } else {
                "seen as a change".to_owned()
            }
        };
        cells.insert(scenario, cell);
    }
    cells
}

#[tokio::test]
async fn every_language_in_every_situation() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance");
    let mut table = String::from("# What nit's own reading gets right, by language\n\nGenerated by `nit-code/src/navigate/conformance.rs` from `tests/conformance/`; `NIT_CONFORMANCE_WRITE=1 cargo test conformance` rewrites it.\n\n");
    let _ = writeln!(
        table,
        "| language | {} | language server |",
        SCENARIOS.join(" | ")
    );
    let _ = writeln!(table, "|---|{}---|", "---|".repeat(SCENARIOS.len()));
    for (lang, server) in SERVERS {
        let dir = base.join(lang);
        assert!(dir.is_dir(), "no fixture for {lang}");
        let cells = row(&dir).await;
        let line: Vec<&str> = SCENARIOS.iter().map(|s| cells[s].as_str()).collect();
        let _ = writeln!(table, "| {lang} | {} | {server} |", line.join(" | "));
    }
    let file = base.join("GRID.md");
    if std::env::var_os("NIT_CONFORMANCE_WRITE").is_some() {
        std::fs::write(&file, &table).unwrap();
    }
    let expected = std::fs::read_to_string(&file).unwrap_or_default();
    assert_eq!(
        expected, table,
        "the grid changed; NIT_CONFORMANCE_WRITE=1 writes the new one"
    );
}

/// The language-server column: each installed server asked the same definition questions as
/// nit's own reading. Which servers are installed differs by machine, so it prints its grid
/// rather than comparing one: `cargo test -p nit conformance -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "starts the language servers installed here"]
async fn every_language_server_in_every_situation() {
    use nit_lsp::code_intel::{Answer, CodeIntel};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance");
    let by_lang = [
        ("cpp", "cpp"),
        ("csharp", "csharp"),
        ("go", "go"),
        ("java", "java"),
        ("javascript", "typescript"),
        ("php", "php"),
        ("python", "python"),
        ("ruby", "ruby"),
        ("rust", "rust"),
        ("tsx", "typescript"),
        ("typescript", "typescript"),
    ];
    println!("| language | {} |", DEFINITIONS.join(" | "));
    for (lang, id) in by_lang {
        let dir = base.join(lang);
        let (repo, _) = setup(&dir);
        let root = repo.path();
        let marks = marks(root);
        let Some(adapter) = nit_lsp::adapters().into_iter().find(|a| a.id == id) else {
            continue;
        };
        if (adapter.find)(root).is_empty() {
            println!("| {lang} | not installed |");
            continue;
        }
        let server = nit_lsp::Lsp::new(adapter, root);
        let mut cells = Vec::new();
        for scenario in DEFINITIONS {
            if marks.na.contains(scenario) {
                cells.push("n/a".to_owned());
                continue;
            }
            let (path, line, _, col) = &marks.uses[scenario];
            let want = &marks.defs[scenario];
            let mut answer = Answer::NotReady;
            for _ in 0..30 {
                answer = server.definition(path, *line, *col).await;
                if answer != Answer::NotReady {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            cells.push(match answer {
                Answer::Found(places) if places.is_empty() => "none".to_owned(),
                Answer::Found(places) => {
                    let got: Vec<(String, u32)> =
                        places.iter().map(|p| (p.path.clone(), p.line)).collect();
                    if got.iter().all(|g| want.contains(g)) {
                        "ok".to_owned()
                    } else if got.iter().any(|g| want.contains(g)) {
                        "ok, and more".to_owned()
                    } else {
                        format!("wrong ({}:{})", got[0].0, got[0].1)
                    }
                }
                Answer::NotReady => "still loading".to_owned(),
                Answer::Unavailable(why) => {
                    format!("unavailable: {}", why.chars().take(60).collect::<String>())
                }
            });
        }
        server.stop().await;
        println!("| {lang} | {} |", cells.join(" | "));
    }
}
