//! What changed inside changed lines, by syntax token rather than by word, and hiding noise
//! hunks from a patch. nit-core compares the tokens; this side says
//! which lines each change covers, shapes the answer for the page, and knows the noise that is
//! plain text (reordered imports).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::patch::{self, FileDiff, Part};

/// The kinds of noise the page can hide, in the page's names.
pub const NOISE: [&str; 3] = ["layout", "commas", "imports"];

/// Ranges to highlight by 1-based line, each `[start column, length]` in UTF-16 units.
pub type Spans = BTreeMap<u32, Vec<[u32; 2]>>;

/// `TokenDiff` in `web/core/types.ts`. `noise` has, per hunk, one entry per change: its kind of
/// noise, or null for a real change. `moves` are the blocks that moved within the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TokenDiff {
    pub additions: Spans,
    pub deletions: Spans,
    pub noise: Vec<Vec<Option<&'static str>>>,
    pub moves: Vec<Moved>,
}

/// A moved block: its first and last line before, and after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Moved {
    pub old: [u32; 2],
    pub new: [u32; 2],
}

fn spans(table: &[u32]) -> Spans {
    let mut out = Spans::new();
    for t in table.as_chunks::<3>().0 {
        out.entry(t[0]).or_default().push([t[1], t[2]]);
    }
    out
}

/// Every change in a file's diff compared by syntax, in the language each path names (any of
/// ast-grep's); `None` when nit has no grammar for a side.
/// `old` and `now` are the file's path and text before and after.
#[must_use]
pub fn token_diff(file: &FileDiff, old: (&str, &str), now: (&str, &str)) -> Option<TokenDiff> {
    let (old_lang, new_lang) = (nit_core::diff_syntax(old.0)?, nit_core::diff_syntax(now.0)?);
    let mut changes = Vec::new();
    let mut counts = Vec::new(); // changes per hunk
    for hunk in &file.hunks {
        let (mut old_line, mut new_line) = (hunk.deletion_start, hunk.addition_start);
        let mut count = 0;
        for part in &hunk.parts {
            match *part {
                Part::Context(lines) => {
                    old_line += lines;
                    new_line += lines;
                }
                Part::Change(c) => {
                    changes.push(nit_core::Change {
                        old_line,
                        deletions: c.deletions,
                        new_line,
                        additions: c.additions,
                    });
                    old_line += c.deletions;
                    new_line += c.additions;
                    count += 1;
                }
            }
        }
        counts.push(count);
    }
    let d = nit_core::token_diff((old.1, old_lang), (now.1, new_lang), &changes).ok()?;
    // Import lines that only changed places: taken out in one spot and put back, unchanged, in another.
    let moved = import_moves(file);
    let mut at = 0;
    let noise = counts
        .iter()
        .enumerate()
        .map(|(h, &count)| {
            (0..count)
                .map(|i| {
                    let kind = match d.noise.get(at) {
                        Some(nit_core::Noise::Layout) => Some("layout"),
                        Some(nit_core::Noise::Commas) => Some("commas"),
                        _ => moved.contains(&(h, i)).then_some("imports"),
                    };
                    at += 1;
                    kind
                })
                .collect()
        })
        .collect();
    Some(TokenDiff {
        additions: spans(&d.additions),
        deletions: spans(&d.deletions),
        noise,
        moves: d
            .moves
            .iter()
            .map(|m| Moved {
                old: [m.old.0, m.old.1],
                new: [m.new.0, m.new.1],
            })
            .collect(),
    })
}

static IMPORT_LINE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^\s*(import\b|from\b|use\b|using\b|#include\b|require\b|export\b.*\bfrom\b)").ok()
});

fn import_line(line: &str) -> bool {
    line.is_empty() || IMPORT_LINE.as_ref().is_some_and(|re| re.is_match(line))
}

/// One change's lines, trimmed, keyed by hunk and its index among the hunk's changes.
struct ChangeLines<'a> {
    key: (usize, usize),
    removed: Vec<&'a str>,
    added: Vec<&'a str>,
}

impl ChangeLines<'_> {
    fn all_imports(&self) -> bool {
        self.removed
            .iter()
            .chain(&self.added)
            .all(|l| import_line(l))
    }
}

fn changes_of(file: &FileDiff) -> Vec<ChangeLines<'_>> {
    fn lines(list: &[String], from: usize, n: u32) -> Vec<&str> {
        list.iter()
            .skip(from)
            .take(n as usize)
            .map(|l| l.trim())
            .collect()
    }
    let mut out = Vec::new();
    for (h, hunk) in file.hunks.iter().enumerate() {
        let changes = hunk.parts.iter().filter_map(|p| match p {
            Part::Change(c) => Some(c),
            Part::Context(_) => None,
        });
        for (i, c) in changes.enumerate() {
            out.push(ChangeLines {
                key: (h, i),
                removed: lines(&file.deletion_lines, c.deletion_index, c.deletions),
                added: lines(&file.addition_lines, c.addition_index, c.additions),
            });
        }
    }
    out
}

/// The changes that only reorder one-line imports: every line in them is an import, and across
/// the file the lines taken out are exactly the lines put in.
fn import_moves(file: &FileDiff) -> HashSet<(usize, usize)> {
    let changes = changes_of(file);
    let only: Vec<&ChangeLines> = changes.iter().filter(|c| c.all_imports()).collect();
    let lines = |removed: bool| {
        let mut all: Vec<&str> = only
            .iter()
            .flat_map(|c| if removed { &c.removed } else { &c.added })
            .copied()
            .filter(|l| !l.is_empty())
            .collect();
        all.sort_unstable();
        all.join("\n")
    };
    let removed = lines(true);
    if !removed.is_empty() && removed == lines(false) {
        only.iter().map(|c| c.key).collect()
    } else {
        HashSet::new()
    }
}

fn squeeze(lines: &[&str]) -> String {
    lines
        .concat()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect()
}

/// Hunks that might be nothing but noise: every change holds the same characters once
/// whitespace and commas are taken out, or holds only import lines. Cheap, so a whole patch can
/// be checked; the tokens then confirm it, since a space inside a string is a real change.
#[must_use]
pub fn noise_candidates(file: &FileDiff) -> Vec<usize> {
    let changes = changes_of(file);
    (0..file.hunks.len())
        .filter(|&h| {
            let mut mine = changes.iter().filter(|c| c.key.0 == h).peekable();
            mine.peek().is_some()
                && mine.all(|c| {
                    (!c.removed.is_empty()
                        && !c.added.is_empty()
                        && squeeze(&c.removed) == squeeze(&c.added))
                        || c.all_imports()
                })
        })
        .collect()
}

/// The hunks made only of the kinds of noise in `hide`.
#[must_use]
pub fn noise_hunks(d: &TokenDiff, hide: &[&str]) -> Vec<usize> {
    d.noise
        .iter()
        .enumerate()
        .filter(|(_, kinds)| {
            !kinds.is_empty() && kinds.iter().all(|k| k.is_some_and(|k| hide.contains(&k)))
        })
        .map(|(h, _)| h)
        .collect()
}

/// `patch` without the hunks in `drop` (file path to hunk indexes); a file left with no hunks
/// drops out. A hunk's header gives its own place in both files, so the rest still reads right.
#[must_use]
pub fn without_hunks(patch: &str, drop: &BTreeMap<String, BTreeSet<usize>>) -> String {
    let mut out = String::with_capacity(patch.len());
    for part in patch::split_before(patch, "diff --git ") {
        // The name as `noise_hunks` keys it: git's quoting undone.
        let name = patch::parse(part).pop().map(|f| f.name);
        let hunks = name
            .and_then(|path| drop.get(&path))
            .filter(|h| !h.is_empty());
        let Some(hunks) = hunks else {
            out.push_str(part);
            continue;
        };
        let mut pieces = patch::split_before(part, "@@ ").into_iter();
        let head = pieces.next().unwrap_or_default();
        let kept: Vec<&str> = pieces
            .enumerate()
            .filter(|(i, _)| !hunks.contains(i))
            .map(|(_, p)| p)
            .collect();
        if !kept.is_empty() {
            out.push_str(head);
            out.extend(kept);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n";

    fn diff(before: &str, after: &str, patch: &str) -> (FileDiff, TokenDiff) {
        let file = patch::parse(patch).remove(0);
        let d = token_diff(&file, ("a.ts", before), ("a.ts", after)).unwrap();
        (file, d)
    }

    /// The highlighted text on each side.
    fn spans_of(before: &str, after: &str, patch: &str) -> (Vec<String>, Vec<String>) {
        let (_, d) = diff(before, after, patch);
        let text = |src: &str, s: &Spans| -> Vec<String> {
            s.iter()
                .flat_map(|(line, rs)| {
                    let l: Vec<u16> = src
                        .split('\n')
                        .nth(*line as usize - 1)
                        .unwrap()
                        .encode_utf16()
                        .collect();
                    rs.iter()
                        .map(move |[c, n]| {
                            String::from_utf16(&l[*c as usize..(*c + *n) as usize]).unwrap()
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        (text(before, &d.deletions), text(after, &d.additions))
    }

    fn added(lines: &str) -> String {
        lines
            .trim_end()
            .split('\n')
            .flat_map(|l| ["+", l, "\n"])
            .collect()
    }

    #[test]
    fn a_reflowed_call_highlights_only_the_argument_that_was_added() {
        let before = "const job = (a.id ?? \"\").localeCompare(b.id ?? \"\");\n";
        let after = "const job = (a.id ?? \"\").localeCompare(\n  b.id ?? \"\",\n  undefined,\n  { numeric: true }\n);\n";
        let patch = format!("{HEADER}@@ -1 +1,5 @@\n-{before}{}", added(after));
        let (removed, added) = spans_of(before, after, &patch);
        assert_eq!(removed.len(), 0);
        assert_eq!(added, [",", "undefined,", "{ numeric: true }"]);
    }

    #[test]
    fn a_change_that_only_moves_line_breaks_highlights_nothing() {
        let patch = format!("{HEADER}@@ -1 +1,4 @@\n-foo(a, b);\n+foo(\n+  a,\n+  b\n+);\n");
        let (removed, added) = spans_of("foo(a, b);\n", "foo(\n  a,\n  b\n);\n", &patch);
        assert_eq!((removed.len(), added.len()), (0, 0));
    }

    #[test]
    fn columns_count_characters_not_bytes() {
        let before = "const s = \"é\"; const n = 1;\n";
        let after = "const s = \"é\"; const n = 2;\n";
        let patch = format!("{HEADER}@@ -1 +1 @@\n-{before}+{after}");
        assert_eq!(
            spans_of(before, after, &patch),
            (vec!["1".to_owned()], vec!["2".to_owned()])
        );
    }

    #[test]
    fn a_layout_only_hunk_is_noise_and_drops_out_of_the_patch() {
        let keep = "keep();\n".repeat(7);
        let before = format!("foo(a, b);\n{keep}const s = \"a b\";\n");
        let after = format!("foo(\n  a,\n  b\n);\n{keep}const s = \"ab\";\n");
        let second = "@@ -9 +12 @@\n-const s = \"a b\";\n+const s = \"ab\";\n";
        let patch =
            format!("{HEADER}@@ -1 +1,4 @@\n-foo(a, b);\n+foo(\n+  a,\n+  b\n+);\n{second}");
        let (file, d) = diff(&before, &after, &patch);
        // Both hunks hold the same characters without whitespace; only the first keeps the same tokens.
        assert_eq!(noise_candidates(&file), [0, 1]);
        assert_eq!(d.noise, [vec![Some("layout")], vec![None]]);
        assert_eq!(noise_hunks(&d, &["layout"]), [0]);
        assert_eq!(noise_hunks(&d, &["commas", "imports"]).len(), 0);
        let drop = |hunks: &[usize]| {
            BTreeMap::from([("a.ts".to_owned(), hunks.iter().copied().collect())])
        };
        assert_eq!(
            without_hunks(&patch, &drop(&[0])),
            format!("{HEADER}{second}")
        );
        assert_eq!(without_hunks(&patch, &drop(&[0, 1])), "");

        // A name git quotes is matched by what it reads as.
        let quoted_header = "diff --git \"a/caf\\303\\251.ts\" \"b/caf\\303\\251.ts\"\n--- \"a/caf\\303\\251.ts\"\n+++ \"b/caf\\303\\251.ts\"\n";
        let quoted = patch.replace(HEADER, quoted_header);
        let cafe = BTreeMap::from([("café.ts".to_owned(), BTreeSet::from([0]))]);
        assert_eq!(
            without_hunks(&quoted, &cafe),
            format!("{quoted_header}{second}")
        );
    }

    #[test]
    fn a_reflow_that_adds_a_trailing_comma_is_its_own_kind_of_noise() {
        let patch = format!("{HEADER}@@ -1 +1,4 @@\n-foo(a, b);\n+foo(\n+  a,\n+  b,\n+);\n");
        let (_, d) = diff("foo(a, b);\n", "foo(\n  a,\n  b,\n);\n", &patch);
        assert_eq!(d.noise, [vec![Some("commas")]]);
        assert_eq!(noise_hunks(&d, &["layout"]).len(), 0);
        assert_eq!(noise_hunks(&d, &["commas"]), [0]);
    }

    #[test]
    fn imports_in_another_order_are_noise_but_a_new_import_is_not() {
        let rest = "run();\n".repeat(8);
        let before = format!("import b from \"b\";\nimport a from \"a\";\n{rest}");
        let after = format!("import a from \"a\";\nimport b from \"b\";\n{rest}");
        let patch = format!("{HEADER}@@ -1,3 +1,3 @@\n-import b from \"b\";\n import a from \"a\";\n+import b from \"b\";\n run();\n");
        let (_, d) = diff(&before, &after, &patch);
        assert_eq!(d.noise, [vec![Some("imports"), Some("imports")]]);
        assert_eq!(noise_hunks(&d, &["imports"]), [0]);

        let other = format!("import a from \"a\";\nimport c from \"c\";\n{rest}");
        let patch = format!("{HEADER}@@ -1,3 +1,3 @@\n-import b from \"b\";\n import a from \"a\";\n+import c from \"c\";\n run();\n");
        assert_eq!(diff(&before, &other, &patch).1.noise, [vec![None, None]]);
    }

    #[test]
    fn a_file_nit_has_no_grammar_for_has_no_token_diff() {
        let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n";
        let file = patch::parse(patch).remove(0);
        assert!(token_diff(&file, ("a.txt", "a\n"), ("a.txt", "b\n")).is_none());
    }

    #[test]
    fn the_page_reads_the_token_diff_as_json() {
        let patch = format!("{HEADER}@@ -1 +1 @@\n-const n = 1;\n+const n = 2;\n");
        let (_, d) = diff("const n = 1;\n", "const n = 2;\n", &patch);
        assert_eq!(
            serde_json::to_value(&d).unwrap(),
            serde_json::json!({"additions": {"1": [[10, 1]]}, "deletions": {"1": [[10, 1]]}, "noise": [[null]], "moves": []})
        );
    }
}
