//! Code that moved: lines taken out in one place and put back in another. It finds a removed block
//! that matches an added block, and runs of three or more identical lines inside larger changes.
//! Small moves, and moves that stay within one change, are left out: those read better as the edit
//! they are.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use crate::cols::to_u32;
use crate::tokens::Change;

/// Lines a block must have before its move is worth showing.
const MIN_LINES: u32 = 3;
/// How alike a removed and an added block must be (by their characters) to be one block moved.
const MIN_SIMILARITY: f64 = 0.9;
/// A move must hold at least this much text, in at least this many lines of 2+ characters.
const MIN_CHARS: usize = 15;
const MIN_REAL_LINES: usize = 2;
/// A three-line window seen more often than this among the removed lines is filler (`},` in a
/// large JSON file): matching each copy against every other is quadratic, and none reads as a
/// move.
const MAX_REPEATS: usize = 32;

/// One moved block: its lines (1-based, inclusive) before and after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    pub old: (u32, u32),
    pub new: (u32, u32),
}

fn similarity(a: &[&str], b: &[&str]) -> f64 {
    let mut counts: HashMap<char, i64> = HashMap::new();
    let mut total = 0i64;
    for c in a
        .iter()
        .flat_map(|l| l.chars())
        .filter(|c| !c.is_whitespace())
    {
        *counts.entry(c).or_default() += 1;
        total += 1;
    }
    for c in b
        .iter()
        .flat_map(|l| l.chars())
        .filter(|c| !c.is_whitespace())
    {
        *counts.entry(c).or_default() -= 1;
        total += 1;
    }
    if total == 0 {
        return 0.0;
    }
    let differ: i64 = counts.values().map(|v| v.abs()).sum();
    #[allow(
        clippy::cast_precision_loss,
        reason = "character counts of a few blocks"
    )]
    let ratio = differ as f64 / total as f64;
    1.0 - ratio
}

/// Lines `start..start + count` (1-based).
fn slice<'s>(lines: &[&'s str], start: u32, count: u32) -> Vec<&'s str> {
    lines
        .get(start.saturating_sub(1) as usize..(start + count).saturating_sub(1) as usize)
        .unwrap_or_default()
        .to_vec()
}

/// The moved blocks among a file's changes.
#[must_use]
pub fn moves(old: &str, new: &str, changes: &[Change]) -> Vec<Move> {
    let old_lines: Vec<&str> = old.split('\n').collect();
    let new_lines: Vec<&str> = new.split('\n').collect();
    let (mut found, used) = whole_blocks(&old_lines, &new_lines, changes);
    found.extend(line_runs(&old_lines, &new_lines, changes, &used));
    tidy(found, &old_lines, changes)
}

/// Removed blocks that match an added block, and the changes they use up.
fn whole_blocks(
    old_lines: &[&str],
    new_lines: &[&str],
    changes: &[Change],
) -> (Vec<Move>, HashSet<usize>) {
    let mut found = Vec::new();
    let mut used = HashSet::new();
    let mut additions: Vec<usize> = (0..changes.len())
        .filter(|&i| {
            changes
                .get(i)
                .is_some_and(|c| c.deletions == 0 && c.additions >= MIN_LINES)
        })
        .collect();
    for (i, c) in changes.iter().enumerate() {
        if c.additions != 0 || c.deletions < MIN_LINES {
            continue;
        }
        let removed = slice(old_lines, c.old_line, c.deletions);
        let best = additions
            .iter()
            .enumerate()
            .filter_map(|(k, &j)| {
                let a = changes.get(j)?;
                Some((
                    k,
                    j,
                    similarity(&removed, &slice(new_lines, a.new_line, a.additions)),
                ))
            })
            .max_by(|x, y| x.2.total_cmp(&y.2));
        if let Some((k, j, score)) = best {
            if score > MIN_SIMILARITY {
                if let Some(a) = changes.get(j) {
                    found.push(Move {
                        old: (c.old_line, c.old_line + c.deletions - 1),
                        new: (a.new_line, a.new_line + a.additions - 1),
                    });
                }
                used.insert(i);
                used.insert(j);
                additions.remove(k);
            }
        }
    }

    (found, used)
}

/// Runs of three or more identical lines inside the changes not moved whole, found by
/// three-line windows.
fn line_runs(
    old_lines: &[&str],
    new_lines: &[&str],
    changes: &[Change],
    used: &HashSet<usize>,
) -> Vec<Move> {
    let mut found = Vec::new();
    let key = |lines: &[&str], at: u32| -> Option<String> {
        let w = slice(lines, at, 3);
        (w.len() == 3).then(|| w.iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n"))
    };
    let rest: Vec<(usize, &Change)> = changes
        .iter()
        .enumerate()
        .filter(|(i, _)| !used.contains(i))
        .collect();
    let mut windows: HashMap<String, Vec<u32>> = HashMap::new();
    for (_, c) in &rest {
        for at in c.old_line..(c.old_line + c.deletions).saturating_sub(2) {
            if let Some(k) = key(old_lines, at) {
                windows.entry(k).or_default().push(at);
            }
        }
    }
    windows.retain(|_, at| at.len() <= MAX_REPEATS);
    // Candidate runs: (old start, new start, length), grown while windows keep matching.
    let mut runs: Vec<(u32, u32, u32)> = Vec::new();
    // The run each pair of windows would lengthen, by where its next windows start: looking
    // through every run for it is quadratic in a file of repeated lines.
    let mut growing: HashMap<(u32, u32), usize> = HashMap::new();
    for (_, c) in &rest {
        for at in c.new_line..(c.new_line + c.additions).saturating_sub(2) {
            let Some(k) = key(new_lines, at) else {
                continue;
            };
            for &o in windows.get(&k).into_iter().flatten() {
                let run = growing.remove(&(o, at)).unwrap_or_else(|| {
                    runs.push((o, at, 2));
                    runs.len() - 1
                });
                runs[run].2 += 1;
                growing.insert((o + 1, at + 1), run);
            }
        }
    }
    runs.sort_by_key(|r| Reverse(r.2));
    let (mut old_used, mut new_used) = (HashSet::new(), HashSet::new());
    for (o, n, len) in runs {
        let free = (0..len)
            .take_while(|d| !old_used.contains(&(o + d)) && !new_used.contains(&(n + d)))
            .count();
        let free = to_u32(free);
        if free < MIN_LINES {
            continue;
        }
        for d in 0..free {
            old_used.insert(o + d);
            new_used.insert(n + d);
        }
        found.push(Move {
            old: (o, o + free - 1),
            new: (n, n + free - 1),
        });
    }

    found
}

/// Runs of three or more identical lines inside the changes not moved whole, found by
/// three-line windows.
/// Joins moves that run on with a line or two between, then drops the small ones and those
/// that never leave their change.
fn tidy(mut found: Vec<Move>, old_lines: &[&str], changes: &[Change]) -> Vec<Move> {
    found.sort_by_key(|m| m.old.0);
    let mut joined: Vec<Move> = Vec::new();
    for m in found {
        if let Some(last) = joined.last_mut() {
            let (og, ng) = (
                i64::from(m.old.0) - i64::from(last.old.1) - 1,
                i64::from(m.new.0) - i64::from(last.new.1) - 1,
            );
            if og >= 0 && ng >= 0 && og + ng <= 2 {
                last.old.1 = m.old.1;
                last.new.1 = m.new.1;
                continue;
            }
        }
        joined.push(m);
    }
    let change_of = |old_side: bool, line: u32| {
        changes.iter().position(|c| {
            let (start, count) = if old_side {
                (c.old_line, c.deletions)
            } else {
                (c.new_line, c.additions)
            };
            line >= start && line < start + count
        })
    };
    joined.retain(|m| {
        let text: Vec<&str> = slice(old_lines, m.old.0, m.old.1 - m.old.0 + 1);
        let chars = text.iter().map(|l| l.trim().len()).sum::<usize>();
        let real = text.iter().filter(|l| l.trim().len() >= 2).count();
        chars >= MIN_CHARS
            && real >= MIN_REAL_LINES
            && change_of(true, m.old.0) != change_of(false, m.new.0)
    });
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filler_repeated_many_times_is_not_matched_copy_by_copy() {
        let block = "let first = one();\nlet second = two();\nlet third = three();";
        let filler = vec!["  },"; 200].join("\n");
        let old = format!("{block}\n{filler}\nend");
        let new = format!("start\n{filler}\n{block}");
        let (old, new): (Vec<&str>, Vec<&str>) =
            (old.split('\n').collect(), new.split('\n').collect());
        let changes = [
            Change {
                old_line: 1,
                deletions: 203,
                new_line: 1,
                additions: 201,
            },
            Change {
                old_line: 204,
                deletions: 1,
                new_line: 202,
                additions: 3,
            },
        ];
        assert_eq!(
            line_runs(&old, &new, &changes, &HashSet::new()),
            [Move {
                old: (1, 3),
                new: (202, 204)
            }]
        );
    }
}
