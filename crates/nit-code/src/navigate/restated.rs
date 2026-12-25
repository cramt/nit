//! A SQL function or view a migration restates (`CREATE OR REPLACE`, or `DROP` then `CREATE`),
//! against the definition it replaces: the newest earlier one by the files' dates, or one dated
//! after it that the base already has (which then overrides it). A restatement copies hundreds of
//! lines to change a few, and these are the few.

use std::fmt::Write as _;

use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};
use nit_app::types::Side;
use nit_core::{stamp, Lang, Symbol};
use serde_json::{json, Value};

use super::{blocking, Navigator};

/// The most lines of difference shown for one definition; past them, `cut` says how many more.
const MOST_LINES: usize = 120;

/// A definition's lines, `first` and `last` 1-based.
fn lines(source: &str, symbol: &Symbol) -> String {
    let (first, last) = (symbol.line as usize, symbol.end_line as usize);
    source
        .split('\n')
        .skip(first.saturating_sub(1))
        .take(last + 1 - first)
        .fold(String::new(), |all, l| all + l + "\n")
}

/// `before` against `after` as a unified diff, two lines of context, with the hunk headers in
/// each file's own line numbers (`at` is each one's first line), and the lines cut past
/// [`MOST_LINES`].
fn unified(before: &str, after: &str, at: (u32, u32)) -> (String, usize) {
    let input = InternedInput::new(before, after);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let mut config = UnifiedDiffConfig::default();
    config.context_len(2);
    let text = diff
        .unified_diff(&BasicLineDiffPrinter(&input.interner), config, &input)
        .to_string();
    let header = regex::Regex::new(r"^@@ -(\d+),(\d+) \+(\d+),(\d+) @@").ok();
    let mut out = String::new();
    let all: Vec<&str> = text.lines().collect();
    for line in all.iter().take(MOST_LINES) {
        let moved = header.as_ref().and_then(|h| h.captures(line)).map(|c| {
            let n = |i: usize| c[i].parse::<u32>().unwrap_or(0);
            format!(
                "@@ -{},{} +{},{} @@",
                n(1) + at.0 - 1,
                n(2),
                n(3) + at.1 - 1,
                n(4)
            )
        });
        let _ = writeln!(out, "{}", moved.as_deref().unwrap_or(line));
    }
    (out, all.len().saturating_sub(MOST_LINES))
}

impl Navigator {
    /// For each SQL function or view in `path` that the change touches: `{name, line, end,
    /// earlier: {path, line} | null, overridden, diff, cut}`, `diff` the lines that differ from
    /// the newest earlier definition of the name, as the base has it. `earlier` is null for a
    /// name defined nowhere before. `overridden` when a definition dated after this file exists:
    /// that one is `earlier`, since it is what a database that ran it has.
    pub async fn restated(&self, path: &str, diff: &str) -> Value {
        if Lang::from_path(path) != Some(Lang::Sql) {
            return json!([]);
        }
        let info = self.diff_info(diff);
        self.ready.clone().await;
        let Some(file) = self.parsed(path, Side::Additions).await else {
            return json!([]);
        };
        let changed = info.added.get(path);
        let here = stamp(path);
        let mut out = Vec::new();
        for symbol in &file.symbols {
            // Restated by CREATE OR REPLACE, or by DROP then CREATE: either way, a definition of
            // the name elsewhere is what it replaces.
            let definition = matches!(symbol.kind, "function" | "view");
            let touched =
                changed.is_some_and(|c| (symbol.line..=symbol.end_line).any(|l| c.contains(&l)));
            if !definition || !touched {
                continue;
            }
            let (finder, name) = (self.finder.clone(), symbol.name.clone());
            let found = blocking(move || finder.definitions(&name, false))
                .await
                .unwrap_or_default();
            let dated: Vec<_> = found
                .into_iter()
                .filter(|d| d.path != path && Lang::from_path(&d.path) == Some(Lang::Sql))
                .filter_map(|d| Some((stamp(&d.path)?, d)))
                .collect();
            // One dated after this file that the base already has overrides it (a later one
            // the change adds too is just the next step); else the newest dated before it (for
            // an undated file, the newest).
            let mut later: Option<&(String, _)> = None;
            if let Some(here) = &here {
                for dated in dated.iter().filter(|(s, _)| s > here) {
                    let newer = later.is_none_or(|(l, _)| dated.0 > *l);
                    if newer && self.source(&dated.1.path, Side::Deletions).await.is_some() {
                        later = Some(dated);
                    }
                }
            }
            let overridden = later.is_some();
            let earlier = later
                .or_else(|| {
                    dated
                        .iter()
                        .filter(|(s, _)| here.as_ref().is_none_or(|here| s < here))
                        .max_by(|a, b| a.0.cmp(&b.0))
                })
                .map(|(_, d)| d);
            let Some(earlier) = earlier else {
                out.push(json!({"name": symbol.name, "line": symbol.line, "end": symbol.end_line, "earlier": null, "overridden": false, "diff": "", "cut": 0}));
                continue;
            };
            // As the base has it; a file the change adds is read as it is now.
            let mut source = self.source(&earlier.path, Side::Deletions).await;
            if source.is_none() {
                source = self.source(&earlier.path, Side::Additions).await;
            }
            let parsed = match source {
                Some(source) => self.parse(&earlier.path, source).await,
                None => None,
            };
            let before = parsed.as_ref().and_then(|p| {
                let s = p.symbols.iter().find(|s| s.name == symbol.name)?;
                Some((lines(&p.source, s), s.line))
            });
            let Some((before, first)) = before else {
                continue;
            };
            let (diff, cut) = unified(&before, &lines(&file.source, symbol), (first, symbol.line));
            out.push(json!({
                "name": symbol.name,
                "line": symbol.line,
                "end": symbol.end_line,
                "earlier": {"path": earlier.path, "line": first},
                "overridden": overridden,
                "diff": diff,
                "cut": cut,
            }));
        }
        json!(out)
    }
}
