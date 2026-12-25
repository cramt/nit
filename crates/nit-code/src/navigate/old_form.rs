//! What a change replaced in several places, by its changed lines: one call taken out and one
//! put in (`toCents(x)` became `money(x)`). Code the change didn't touch that still has the old
//! call is the refactor it left unfinished.
//!
//! The simple case only: a block of changed lines whose calls differ by exactly one name on
//! each side. A replacement that changes the arguments as well is still found; one that turns a
//! call into something else (an operator, a property), or replaces two calls at once, is not.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::patch::{FileDiff, Part};

/// A call the change replaced with another, and in how many blocks of changed lines.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Replacement {
    pub old: String,
    pub new: String,
    pub replaced: usize,
}

/// The fewest blocks a call must be replaced in to count as the change's way of doing it.
pub(super) const AT_LEAST: usize = 2;

static CALL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"([A-Za-z_$][\w$]*)\s*(?:<[^<>()]*>)?\s*\(").ok());

/// Words that come before a bracket without being a call.
const NOT_CALLS: [&str; 16] = [
    "if", "for", "while", "switch", "catch", "function", "return", "typeof", "await", "new",
    "match", "fn", "def", "elif", "with", "assert",
];

/// The names a line calls.
fn calls(line: &str) -> BTreeSet<String> {
    let Some(re) = CALL.as_ref() else {
        return BTreeSet::new();
    };
    let code = line.split("//").next().unwrap_or(line);
    re.captures_iter(code)
        .map(|c| c[1].to_owned())
        .filter(|name| !NOT_CALLS.contains(&name.as_str()) && name.len() >= 3)
        // A capitalised name is a constructor, a variant or a type (`Some(`, `Response(`,
        // `Owned(`): building a value, not the call a refactor replaces.
        .filter(|name| !name.starts_with(|c: char| c.is_uppercase()))
        .collect()
}

/// The calls the change replaced in at least [`AT_LEAST`] blocks of changed lines, most first.
pub(super) fn replacements(files: &[FileDiff]) -> Vec<Replacement> {
    let mut counted: BTreeMap<(String, String), usize> = BTreeMap::new();
    for file in files {
        for hunk in &file.hunks {
            for part in &hunk.parts {
                let Part::Change(c) = *part else { continue };
                let side = |lines: &[String], at: usize, n: u32| -> BTreeSet<String> {
                    lines
                        .iter()
                        .skip(at)
                        .take(n as usize)
                        .flat_map(|l| calls(l))
                        .collect()
                };
                let was = side(&file.deletion_lines, c.deletion_index, c.deletions);
                let is = side(&file.addition_lines, c.addition_index, c.additions);
                let gone: Vec<&String> = was.difference(&is).collect();
                let came: Vec<&String> = is.difference(&was).collect();
                if let ([old], [new]) = (gone.as_slice(), came.as_slice()) {
                    *counted.entry(((*old).clone(), (*new).clone())).or_default() += 1;
                }
            }
        }
    }
    let mut out: Vec<Replacement> = counted
        .into_iter()
        .filter(|(_, n)| *n >= AT_LEAST)
        .map(|((old, new), replaced)| Replacement { old, new, replaced })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.replaced));
    out
}

/// Whether `line` calls `name`.
pub(super) fn calls_name(line: &str, name: &str) -> bool {
    calls(line).contains(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_replaced_in_two_blocks_is_the_changes_way_and_one_in_one_isnt() {
        let patch = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,5 +1,5 @@\n-const a = toCents(x);\n+const a = money(x);\n keep();\n-const b = toCents(y, 2);\n+const b = money(y);\n keep();\n-if (ready(z)) go(z);\n+if (set(z)) go(z);\n";
        let files = crate::patch::parse(patch);
        assert_eq!(
            replacements(&files),
            [Replacement {
                old: "toCents".into(),
                new: "money".into(),
                replaced: 2
            }]
        );
        assert!(calls_name("total = toCents(sum) // toCents", "toCents"));
        assert!(!calls_name("if (x) { }", "if"));
        assert!(!calls_name("Src::Owned(bytes)", "Owned"));
    }
}
