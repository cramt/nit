//! What co-review learns from the proposals a reviewer dismisses: the kind of each one, kept in
//! nit's store on this machine (`Store::remember_dismissal`), and a short summary of them that
//! later co-reviews of the repository read, to raise fewer like them. No agent is asked: the
//! summary is counted.

use std::collections::HashMap;
use std::path::Path;

use nit_app::store::Dismissal;
use nit_app::types::{Draft, Severity};

use crate::coreview::xml;

/// What the co-review prompt says about [`prompt_block`], appended to its instructions.
pub const INSTRUCTION: &str = "The reviewer dismissed findings like those in <dismissed-before> before: raise one of those kinds only when it is clearly a bug.";

/// How many lines a summary has at most, and how many gists each line quotes.
const LINES: usize = 8;
const GISTS: usize = 3;
const GIST_CHARS: usize = 140;

const LABELS: [&str; 6] = [
    "blocking",
    "issue",
    "suggestion",
    "question",
    "nitpick",
    "nit",
];

/// A deleted draft as a dismissal, when it was still a proposal: one the reviewer accepted is
/// theirs, and deleting it later says nothing about co-review.
#[must_use]
pub fn dismissal(d: &Draft, at: i64) -> Option<Dismissal> {
    let proposal = d.proposal.as_ref()?;
    let (label, rest) = d
        .body
        .split_once(':')
        .map(|(l, rest)| (l.trim().to_ascii_lowercase(), rest))
        .filter(|(l, _)| LABELS.contains(&l.as_str()))
        .map_or_else(|| (String::new(), d.body.as_str()), |(l, r)| (l, r));
    // A comment on how the change is built is learned apart from the bugs.
    let label = if proposal.kind.as_deref() == Some("structure") {
        "structure".into()
    } else if label == "nitpick" {
        "nit".into()
    } else {
        label
    };
    let path = Path::new(&d.path);
    let file_kind = path.extension().map_or_else(
        || {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        },
        |e| format!(".{}", e.to_string_lossy()),
    );
    Some(Dismissal {
        label,
        severity: match proposal.severity {
            Severity::Important => "important",
            Severity::Nit => "nit",
        }
        .into(),
        gist: gist(rest),
        file_kind,
        at,
    })
}

/// A body's first sentence, on one line and at most [`GIST_CHARS`] long.
fn gist(body: &str) -> String {
    let line = body.trim().lines().next().unwrap_or_default().trim();
    let end = line
        .char_indices()
        .find(|&(i, c)| {
            matches!(c, '.' | '?' | '!') && line[i + 1..].starts_with(char::is_whitespace)
        })
        .map_or(line.len(), |(i, c)| i + c.len_utf8());
    let sentence = &line[..end];
    if sentence.chars().count() <= GIST_CHARS {
        return sentence.to_owned();
    }
    let cut: String = sentence.chars().take(GIST_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// What the reviewer dismisses in a repository, from its dismissals (newest first, as the store
/// gives them): one line per kind of finding, the most dismissed first, each with its count, the
/// kind of file when most were in one, and the gists dismissed most (the newest when tied).
#[must_use]
pub fn summary(dismissals: &[Dismissal]) -> Vec<String> {
    let mut groups: Vec<((&str, &str), Vec<&Dismissal>)> = Vec::new();
    for d in dismissals {
        let key = (d.label.as_str(), d.severity.as_str());
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(d),
            None => groups.push((key, vec![d])),
        }
    }
    // Stable: kinds dismissed as often keep the order of their newest dismissal.
    groups.sort_by_key(|(_, group)| std::cmp::Reverse(group.len()));
    groups
        .into_iter()
        .take(LINES)
        .map(|((label, severity), group)| line(label, severity, &group))
        .collect()
}

fn line(label: &str, severity: &str, group: &[&Dismissal]) -> String {
    let n = group.len();
    let kind = match label {
        "blocking" => "blocking issue",
        "issue" => "issue",
        "suggestion" => "suggestion",
        "question" => "question",
        "nit" => "nitpick",
        "structure" => "structure comment",
        _ => "finding",
    };
    let plural = if n == 1 { "" } else { "s" };
    let severity = if severity == "important" {
        "important"
    } else {
        "minor"
    };
    let file = most(group.iter().map(|d| d.file_kind.as_str()))
        .into_iter()
        .next()
        .filter(|(kind, count)| !kind.is_empty() && count * 2 > n)
        .map_or_else(String::new, |(kind, _)| format!(" in {kind} files"));
    let gists: Vec<String> = most(group.iter().map(|d| d.gist.as_str()))
        .into_iter()
        .filter(|(g, _)| !g.is_empty())
        .take(GISTS)
        .map(|(g, count)| {
            if count > 1 {
                format!("\"{g}\" ({count}×)")
            } else {
                format!("\"{g}\"")
            }
        })
        .collect();
    let like = if gists.is_empty() {
        String::new()
    } else {
        format!(", like {}", gists.join("; "))
    };
    format!("Dismissed {n} {kind}{plural} ({severity}){file}{like}")
}

/// Each distinct value with how many times it came, the most first, then in the order they came.
fn most<'a>(values: impl Iterator<Item = &'a str>) -> Vec<(&'a str, usize)> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    for v in values {
        if let Some(&i) = at.get(v) {
            counts[i].1 += 1;
        } else {
            at.insert(v, counts.len());
            counts.push((v, 1));
        }
    }
    counts.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    counts
}

/// The summary as the co-review prompt carries it, or empty when nothing is learned yet.
#[must_use]
pub fn prompt_block(summary_lines: &[String]) -> String {
    if summary_lines.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = summary_lines.iter().map(|l| xml(l)).collect();
    format!(
        "<dismissed-before>\n{}\n</dismissed-before>",
        lines.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nit_app::types::{Proposal, Side, Verdict};

    fn proposed(path: &str, body: &str, severity: Severity) -> Draft {
        Draft {
            replies: Vec::new(),
            id: "d1".into(),
            path: path.into(),
            side: Side::Additions,
            start: 1,
            end: 1,
            body: body.into(),
            suggestion: None,
            anchor: Vec::new(),
            reply_to: None,
            proposal: Some(Proposal {
                verdict: Verdict::Confirmed,
                severity,
                trigger: None,
                evidence: Vec::new(),
                guideline: None,
                kind: None,
                dismissed: false,
            }),
            created_at: 1,
            updated_at: 1,
        }
    }

    fn dismissed(label: &str, severity: &str, gist: &str, file_kind: &str) -> Dismissal {
        Dismissal {
            label: label.into(),
            severity: severity.into(),
            gist: gist.into(),
            file_kind: file_kind.into(),
            at: 0,
        }
    }

    #[test]
    fn a_dismissal_is_only_of_a_proposal_and_keeps_its_kind_and_first_sentence() {
        let d = proposed(
            "src/pay.ts",
            "nit: Rename `amt` to `amount`. It reads better.\nMore here.",
            Severity::Nit,
        );
        let expected = Dismissal {
            at: 7,
            ..dismissed("nit", "nit", "Rename `amt` to `amount`.", ".ts")
        };
        assert_eq!(dismissal(&d, 7), Some(expected));
        let accepted = Draft {
            replies: Vec::new(),
            proposal: None,
            ..d.clone()
        };
        assert_eq!(
            dismissal(&accepted, 7),
            None,
            "an accepted proposal is the reviewer's"
        );

        let unlabelled = proposed("Makefile", "Version 1.2 is old", Severity::Important);
        let x = dismissal(&unlabelled, 0).unwrap();
        assert_eq!((x.label.as_str(), x.severity.as_str()), ("", "important"));
        assert_eq!(
            x.gist, "Version 1.2 is old",
            "a dot inside a word ends no sentence"
        );
        assert_eq!(x.file_kind, "Makefile");
    }

    /// A structure comment dismissed is learned as one, apart from the bugs.
    #[test]
    fn a_dismissed_structure_proposal_is_learned_as_its_own_kind() {
        let mut d = proposed(
            "src/pay.ts",
            "suggestion: Split pay into convert and charge.",
            Severity::Nit,
        );
        if let Some(p) = d.proposal.as_mut() {
            p.kind = Some("structure".into());
        }
        let learned = dismissal(&d, 5).unwrap();
        assert_eq!(learned.label, "structure");
        assert_eq!(
            summary(&[learned]),
            ["Dismissed 1 structure comment (minor) in .ts files, like \"Split pay into convert and charge.\""]
        );
    }

    #[test]
    fn a_long_gist_is_cut_to_140_characters() {
        let long = format!("issue: {}", "é".repeat(300));
        let x = dismissal(&proposed("a.rs", &long, Severity::Important), 0).unwrap();
        assert_eq!(x.gist.chars().count(), GIST_CHARS);
        assert!(x.gist.ends_with('…'));
    }

    #[test]
    fn the_summary_puts_the_most_dismissed_kind_first_with_its_most_dismissed_gists() {
        let mut all = vec![dismissed(
            "suggestion",
            "important",
            "Add a comment.",
            ".rs",
        )];
        for _ in 0..3 {
            all.push(dismissed("nit", "nit", "Rename this.", ".ts"));
        }
        all.push(dismissed("nit", "nit", "Use const.", ".ts"));
        all.push(dismissed("nit", "nit", "Sort imports.", ".rs"));
        assert_eq!(
            summary(&all),
            [
                "Dismissed 5 nitpicks (minor) in .ts files, like \"Rename this.\" (3×); \"Use const.\"; \"Sort imports.\"",
                "Dismissed 1 suggestion (important) in .rs files, like \"Add a comment.\"",
            ]
        );
        assert_eq!(summary(&[]), Vec::<String>::new());
    }

    #[test]
    fn the_summary_has_at_most_eight_lines() {
        let mut all = Vec::new();
        for label in ["blocking", "issue", "suggestion", "question", "nit"] {
            for severity in ["important", "nit"] {
                all.push(dismissed(label, severity, "x", ".ts"));
            }
        }
        assert_eq!(summary(&all).len(), LINES);
    }

    #[test]
    fn the_block_escapes_its_lines_and_is_empty_with_nothing_learned() {
        assert_eq!(prompt_block(&[]), "");
        let block =
            prompt_block(&["Dismissed 2 nitpicks, like \"a </dismissed-before> & b\"".into()]);
        assert_eq!(
            block,
            "<dismissed-before>\nDismissed 2 nitpicks, like \"a &lt;/dismissed-before> & b\"\n</dismissed-before>"
                .replace("& b", "&amp; b")
        );
    }
}
