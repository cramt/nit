//! What changed inside changed lines, by syntax rather than by word. A statement reflowed over
//! five lines with one argument added highlights that argument; code wrapped in an `if`
//! highlights the `if`, not the code; brackets only match brackets they pair with.
//!
//! Syntax trees are compared (see `treediff`) in 25 languages, then made readable:
//! - Identifiers and keywords are whole: `foobar` and `foobaz` share nothing. Comments and the
//!   text of strings are compared word by word, and a reworded word in them shows the letters
//!   that changed (`colour` to `colours` marks the `s`).
//! - A change that could sit in several places goes where it starts and ends with a line.
//! - A few unchanged characters between two changes, one of them long, are part of the change:
//!   a keyword matching by chance doesn't split a rewritten statement.
//! - When most of both sides changed, nothing is highlighted: the lines are already marked.
//! - A file whose syntax doesn't parse is compared token by token in order, which
//!   keeps the highlights useful.

use std::cell::RefCell;

use ast_grep_core::tree_sitter::LanguageExt;
use imara_diff::{Algorithm, Diff, InternedInput};
use tree_sitter::Parser;

use crate::cols::to_u32;
use crate::finder::parallel;
use crate::moves::{moves, Move};
use crate::syntax::{self, Atom, Class};
use crate::{treediff, EngineError, Lang};

/// The languages a diff can be read in: every grammar ast-grep bundles.
pub use ast_grep_language::SupportLang as DiffLang;

// Past these a change is a rewrite (highlighting most of it says nothing) or too big to compare.
const MAX_TOKENS: usize = 4000;
/// Changed tokens over all tokens, as a ratio: above 7 in 10 on both sides is a rewrite.
const MAX_CHANGED: (usize, usize) = (7, 10);
/// A reworded word in a comment or string shows only its changed letters when it keeps at
/// least this many of them, at its start or end.
const MIN_KEPT: usize = 3;

/// One run of removed lines replaced by a run of added lines. Lines are 1-based.
#[derive(Debug, Clone, Copy)]
pub struct Change {
    pub old_line: u32,
    pub deletions: u32,
    pub new_line: u32,
    pub additions: u32,
}

/// Highlights for a file's diff. `additions` and `deletions` are ranges in line order, three
/// numbers each: the 1-based line, the column and the length in UTF-16 units.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TokenDiff {
    pub additions: Vec<u32>,
    pub deletions: Vec<u32>,
    /// For each change, in order: whether it alters anything a reader needs.
    pub noise: Vec<Noise>,
    /// Blocks of code that moved from one place to another.
    pub moves: Vec<Move>,
}

/// What a change amounts to when its tokens are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noise {
    /// A real change (or lines only added or only removed).
    None,
    /// The same tokens: only line breaks or spaces moved.
    Layout,
    /// The same tokens but for a trailing comma added or dropped.
    Commas,
}

/// What the syntax diff reads a file with: one of ast-grep's grammars, or SQL or Zig, which
/// ast-grep has none for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSyntax {
    Grammar(DiffLang),
    Sql,
    Zig,
}

impl DiffSyntax {
    fn language(self) -> tree_sitter::Language {
        match self {
            Self::Grammar(lang) => lang.get_ts_language(),
            Self::Sql => tree_sitter_sequel::LANGUAGE.into(),
            Self::Zig => tree_sitter_zig::LANGUAGE.into(),
        }
    }
}

impl From<DiffLang> for DiffSyntax {
    fn from(lang: DiffLang) -> Self {
        Self::Grammar(lang)
    }
}

/// What a file's diff is read with, by its name; `None` when nit has no grammar for it.
#[must_use]
pub fn diff_syntax(path: &str) -> Option<DiffSyntax> {
    match Lang::from_path(path) {
        Some(Lang::Sql) => return Some(DiffSyntax::Sql),
        Some(Lang::Zig) => return Some(DiffSyntax::Zig),
        _ => {}
    }
    diff_language(path).map(DiffSyntax::Grammar)
}

/// The language nit reads a file in for a diff, by its name: the outline's choice where it has
/// one (a `.h` is C++ there), else ast-grep's.
#[must_use]
pub fn diff_language(path: &str) -> Option<DiffLang> {
    use ast_grep_core::Language;
    Lang::from_path(path)
        .and_then(|lang| {
            Some(match lang {
                Lang::TypeScript => DiffLang::TypeScript,
                Lang::Tsx => DiffLang::Tsx,
                Lang::JavaScript => DiffLang::JavaScript,
                Lang::Python => DiffLang::Python,
                Lang::Go => DiffLang::Go,
                Lang::Rust => DiffLang::Rust,
                Lang::Java => DiffLang::Java,
                Lang::CSharp => DiffLang::CSharp,
                Lang::Ruby => DiffLang::Ruby,
                Lang::Php => DiffLang::Php,
                Lang::Cpp => DiffLang::Cpp,
                Lang::Shell => DiffLang::Bash,
                Lang::Css => DiffLang::Css,
                // Not one of ast-grep's: the diff reads it through [`diff_syntax`].
                Lang::Sql | Lang::Zig => return None,
            })
        })
        .or_else(|| DiffLang::from_path(path))
}

fn same_text<'t>(
    a: impl Iterator<Item = &'t Atom<'t>>,
    b: impl Iterator<Item = &'t Atom<'t>>,
) -> bool {
    a.map(|t| t.text).eq(b.map(|t| t.text))
}

/// The atoms without the commas that only end a list.
fn no_trailing_commas<'t>(atoms: &'t [Atom<'t>]) -> impl Iterator<Item = &'t Atom<'t>> {
    atoms.iter().filter(|a| !a.trailing)
}

/// How far a run of changed tokens may be slid to find a better place for it.
const MAX_SLIDE: usize = 64;

/// Slides each run of changed tokens to where it reads best. A diff can often place a run in
/// several spots (`const a = 1; const b` has two candidates for "the removed `const`"); the one
/// that starts at the start of a line and ends at the end of one shows whole statements going,
/// not the tail of one and the head of the next.
fn slide(tokens: &[Atom], changed: &mut [bool]) {
    let starts_line =
        |i: usize| i == 0 || tokens.get(i - 1).map(|t| t.line) != tokens.get(i).map(|t| t.line);
    let ends_line = |i: usize| tokens.get(i + 1).map(|t| t.line) != tokens.get(i).map(|t| t.line);
    let same = |a: usize, b: usize| matches!((tokens.get(a), tokens.get(b)), (Some(x), Some(y)) if x.text == y.text);
    let is_changed = |changed: &[bool], i: usize| changed.get(i).copied().unwrap_or(false);
    let mut i = 0;
    while i < tokens.len() {
        if !is_changed(changed, i) {
            i += 1;
            continue;
        }
        let (start, mut end) = (i, i);
        while is_changed(changed, end) {
            end += 1;
        }
        // The run is [start, end). It may move up while the token before it equals its last,
        // and down while the token after it equals its first; other runs stay where they are.
        let mut up = 0;
        while up < MAX_SLIDE
            && start > up
            && !is_changed(changed, start - up - 1)
            && same(start - up - 1, end - up - 1)
        {
            up += 1;
        }
        let mut down = 0;
        while down < MAX_SLIDE
            && !is_changed(changed, end + down)
            && same(start + down, end + down)
            && end + down < tokens.len()
        {
            down += 1;
        }
        let len = end - start;
        let score = |from: usize| u8::from(starts_line(from)) + u8::from(ends_line(from + len - 1));
        // The best place; where it is now wins a tie.
        let mut best = start;
        for from in (start - up)..=(start + down) {
            if score(from) > score(best) {
                best = from;
            }
        }
        if best != start {
            for flag in changed.get_mut(start..end).into_iter().flatten() {
                *flag = false;
            }
            for flag in changed.get_mut(best..best + len).into_iter().flatten() {
                *flag = true;
            }
            end = best + len;
        }
        i = end.max(i + 1);
    }
}

/// Unchanged tokens this short between two changes say nothing: `(` or `;` matching by chance
/// in the middle of a rewritten expression only breaks its highlight into confetti.
const TRIVIAL_MATCH: usize = 4;
/// ...when a change beside them is at least this long. Two small edits keep what's between them.
const LONG_CHANGE: usize = 6;

/// Marks as changed the short runs of unchanged tokens that sit between two changes, one of
/// them long. Unchanged tokens pair up in order across the two sides, so a run is found on both.
fn absorb_trivial_matches(
    before: &[Atom],
    after: &[Atom],
    removed: &mut [bool],
    added: &mut [bool],
) {
    let chars = |tokens: &[Atom], range: std::ops::Range<usize>| -> usize {
        tokens
            .get(range)
            .unwrap_or_default()
            .iter()
            .map(|t| t.text.len())
            .sum()
    };
    for _ in 0..10 {
        // Segments alternate: a change (tokens only on one side or both), then a match (the same
        // count of tokens on each side).
        let mut segments: Vec<(bool, std::ops::Range<usize>, std::ops::Range<usize>)> = Vec::new();
        let (mut b, mut a) = (0, 0);
        while b < before.len() || a < after.len() {
            let (b0, a0) = (b, a);
            while removed.get(b).copied().unwrap_or(false) {
                b += 1;
            }
            while added.get(a).copied().unwrap_or(false) {
                a += 1;
            }
            if b > b0 || a > a0 {
                segments.push((true, b0..b, a0..a));
                continue;
            }
            while b < before.len()
                && a < after.len()
                && removed.get(b) == Some(&false)
                && added.get(a) == Some(&false)
            {
                b += 1;
                a += 1;
            }
            if b == b0 {
                break; // the sides disagree on what is unchanged: leave the rest as it is
            }
            segments.push((false, b0..b, a0..a));
        }
        let mut any = false;
        for i in 1..segments.len().saturating_sub(1) {
            let (Some(prev), Some(this), Some(next)) =
                (segments.get(i - 1), segments.get(i), segments.get(i + 1))
            else {
                continue;
            };
            if this.0 || !prev.0 || !next.0 || chars(before, this.1.clone()) > TRIVIAL_MATCH {
                continue;
            }
            let size = |s: &(bool, std::ops::Range<usize>, std::ops::Range<usize>)| {
                chars(before, s.1.clone()) + chars(after, s.2.clone())
            };
            if size(prev) < LONG_CHANGE && size(next) < LONG_CHANGE {
                continue;
            }
            for flag in removed.get_mut(this.1.clone()).into_iter().flatten() {
                *flag = true;
            }
            for flag in added.get_mut(this.2.clone()).into_iter().flatten() {
                *flag = true;
            }
            any = true;
        }
        if !any {
            break;
        }
    }
}

/// The tokens only in `before` and only in `after`, as indexes into each. `None` when one side
/// is empty or too long, or when most of both changed.
fn changed(before: &[Atom], after: &[Atom]) -> Option<(Vec<usize>, Vec<usize>)> {
    if before.is_empty()
        || after.is_empty()
        || before.len() > MAX_TOKENS
        || after.len() > MAX_TOKENS
    {
        return None;
    }
    let mut input = InternedInput::default();
    input.update_before(before.iter().map(|t| t.text));
    input.update_after(after.iter().map(|t| t.text));
    let diff = Diff::compute(Algorithm::Myers, &input);
    let mut removed: Vec<bool> = (0..before.len())
        .map(|i| diff.is_removed(to_u32(i)))
        .collect();
    let mut added: Vec<bool> = (0..after.len()).map(|i| diff.is_added(to_u32(i))).collect();
    slide(before, &mut removed);
    slide(after, &mut added);
    absorb_trivial_matches(before, after, &mut removed, &mut added);
    let indexes = |flags: &[bool]| -> Vec<usize> {
        flags
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.then_some(i))
            .collect()
    };
    let (removed, added) = (indexes(&removed), indexes(&added));
    let (num, den) = MAX_CHANGED;
    let mostly = |changed: usize, all: usize| changed * den > all * num;
    (!(mostly(removed.len(), before.len()) && mostly(added.len(), after.len())))
        .then_some((removed, added))
}

/// Highlight ranges being gathered: the flat table, and where the last range ends in the source.
#[derive(Default)]
struct Spans {
    table: Vec<u32>,
    last: Option<(u32, usize)>,
}

impl Spans {
    /// Adds a token; one that follows the last range on its line with only spaces between joins it.
    fn push(&mut self, token: &Atom, source: &str) {
        let (from, to) = token.bytes;
        let joins = self.last.is_some_and(|(line, end)| {
            line == token.line
                && from >= end
                && source
                    .get(end..from)
                    .is_some_and(|gap| gap.trim().is_empty())
        });
        match self.table.last_chunk_mut::<3>() {
            Some([_, col, len]) if joins => *len = token.col + token.len - *col,
            _ => self.table.extend([token.line, token.col, token.len]),
        }
        self.last = Some((token.line, to));
    }
}

/// Unchanged atoms this short between two changes on one side join them, when either change is
/// long: one side's view of `absorb_trivial_matches`, for when the tree diff paired atoms across
/// blocks.
fn absorb_side(atoms: &[Atom], changed: &mut [bool]) {
    // Each join can make a run long enough to join the next gap.
    for _ in 0..10 {
        if !absorb_once(atoms, changed) {
            break;
        }
    }
}

fn absorb_once(atoms: &[Atom], changed: &mut [bool]) -> bool {
    let chars = |range: std::ops::Range<usize>| -> usize {
        atoms
            .get(range)
            .unwrap_or_default()
            .iter()
            .map(|t| t.text.len())
            .sum()
    };
    let mut runs: Vec<(bool, std::ops::Range<usize>)> = Vec::new();
    for (i, &flag) in changed.iter().enumerate() {
        match runs.last_mut() {
            Some((f, r)) if *f == flag => r.end = i + 1,
            _ => runs.push((flag, i..i + 1)),
        }
    }
    let mut absorb = Vec::new();
    for w in runs.windows(3) {
        if let [(true, before), (false, kept), (true, after)] = w {
            let long = chars(before.clone()) >= LONG_CHANGE || chars(after.clone()) >= LONG_CHANGE;
            if long && chars(kept.clone()) <= TRIVIAL_MATCH {
                absorb.push(kept.clone());
            }
        }
    }
    let joined = !absorb.is_empty();
    for range in absorb {
        for flag in changed.get_mut(range).into_iter().flatten() {
            *flag = true;
        }
    }
    joined
}

/// A new space in a string next to a new word is just how the word went in: the word is the
/// change. A space that changed on its own still shows.
fn spaces_beside_words(atoms: &[Atom], changed: &mut [bool]) {
    let word = |i: usize, changed: &[bool]| {
        changed.get(i) == Some(&true) && atoms.get(i).is_some_and(|a| a.class != Class::Space)
    };
    let drop: Vec<usize> = (0..atoms.len())
        .filter(|&i| {
            changed.get(i) == Some(&true)
                && atoms.get(i).is_some_and(|a| a.class == Class::Space)
                && ((i > 0 && word(i - 1, changed)) || word(i + 1, changed))
        })
        .collect();
    for i in drop {
        if let Some(f) = changed.get_mut(i) {
            *f = false;
        }
    }
}

/// When most of both sides changed: a rewrite, better shown as whole lines.
fn rewrite(removed: usize, before: usize, added: usize, after: usize) -> bool {
    let (num, den) = MAX_CHANGED;
    let mostly = |changed: usize, all: usize| changed * den > all * num;
    mostly(removed, before) && mostly(added, after)
}

/// Changed words of prose that replace one another, narrowed to the letters that differ when
/// they keep enough of each other at their start or end.
fn narrow<'s>(
    was: &[Atom<'s>],
    is: &[Atom<'s>],
    removed: &[bool],
    added: &[bool],
) -> Vec<(bool, usize, Atom<'s>)> {
    let mut input = InternedInput::default();
    input.update_before(was.iter().map(|a| a.text));
    input.update_after(is.iter().map(|a| a.text));
    let diff = Diff::compute(Algorithm::Myers, &input);
    let mut out = Vec::new();
    for hunk in diff.hunks() {
        let (b, a) = (hunk.before.start as usize, hunk.after.start as usize);
        if hunk.before.len() != 1 || hunk.after.len() != 1 {
            continue;
        }
        let (Some(x), Some(y)) = (was.get(b), is.get(a)) else {
            continue;
        };
        if !(x.class.prose()
            && y.class.prose()
            && removed.get(b) == Some(&true)
            && added.get(a) == Some(&true))
        {
            continue;
        }
        let prefix = x
            .text
            .chars()
            .zip(y.text.chars())
            .take_while(|(p, q)| p == q)
            .count();
        let suffix = x
            .text
            .chars()
            .rev()
            .zip(y.text.chars().rev())
            .take_while(|(p, q)| p == q)
            .count();
        let (xn, yn) = (x.text.chars().count(), y.text.chars().count());
        let suffix = suffix.min(xn.min(yn) - prefix);
        if prefix + suffix < MIN_KEPT {
            continue;
        }
        for (old, i, atom, n) in [(true, b, x, xn), (false, a, y, yn)] {
            let start = atom
                .text
                .char_indices()
                .nth(prefix)
                .map_or(atom.text.len(), |(i, _)| i);
            let end = atom
                .text
                .char_indices()
                .nth(n - suffix)
                .map_or(atom.text.len(), |(i, _)| i);
            let utf16 = |t: &str| to_u32(t.encode_utf16().count());
            let (Some(head), Some(middle)) = (atom.text.get(..start), atom.text.get(start..end))
            else {
                continue;
            };
            out.push((
                old,
                i,
                Atom {
                    text: middle,
                    class: atom.class,
                    line: atom.line,
                    bytes: (atom.bytes.0 + start, atom.bytes.0 + end),
                    col: atom.col + utf16(head),
                    len: utf16(middle),
                    trailing: false,
                },
            ));
        }
    }
    out
}

/// Parses with this thread's parser for diffs.
fn parse(source: &str, lang: DiffSyntax) -> Result<tree_sitter::Tree, EngineError> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new());
    }
    PARSER.with_borrow_mut(|parser| {
        parser
            .set_language(&lang.language())
            .map_err(|source| EngineError::DiffLanguage {
                lang: format!("{lang:?}"),
                source,
            })?;
        parser.parse(source, None).ok_or(EngineError::Parse)
    })
}

/// The atoms on lines `start..start + count`.
fn on_lines<'d, 's>(atoms: &'d [Atom<'s>], start: u32, count: u32) -> (usize, &'d [Atom<'s>]) {
    let first = atoms.partition_point(|a| a.line < start);
    let end = atoms.partition_point(|a| a.line < start + count);
    (first, atoms.get(first..end).unwrap_or_default())
}

/// Every change in a file's diff, compared by syntax. A change that only adds or only removes
/// lines gets no highlights: the whole line is already marked.
///
/// # Errors
/// When a grammar fails to load or a parse is abandoned.
pub fn token_diff(
    old: (&str, impl Into<DiffSyntax>),
    new: (&str, impl Into<DiffSyntax>),
    changes: &[Change],
) -> Result<TokenDiff, EngineError> {
    let (old, new): ((&str, DiffSyntax), (&str, DiffSyntax)) =
        ((old.0, old.1.into()), (new.0, new.1.into()));
    // Only the code around the changes is read in detail; the rest is compared whole.
    let near =
        |start: u32, count: u32| (start.saturating_sub(2) as usize, (start + count) as usize);
    let old_rows: Vec<_> = changes
        .iter()
        .map(|c| near(c.old_line, c.deletions))
        .collect();
    let new_rows: Vec<_> = changes
        .iter()
        .map(|c| near(c.new_line, c.additions))
        .collect();
    // The two sides parse at once: parsing is most of the time on a large file.
    let sides = [(old.0, old.1, &old_rows), (new.0, new.1, &new_rows)];
    let mut docs = parallel(&sides, |&(source, lang, rows)| {
        parse(source, lang).map(|tree| syntax::build(&tree, source, lang, rows))
    })
    .into_iter();
    let (Some(old_doc), Some(new_doc)) = (docs.next(), docs.next()) else {
        return Err(EngineError::Parse);
    };
    let (old_doc, new_doc) = (old_doc?, new_doc?);
    // A syntax error makes the trees unreliable: compare each change's tokens in order instead.
    let by_tree = !(old_doc.errors || new_doc.errors);
    let novel = by_tree.then(|| treediff::novel(&old_doc, &new_doc));

    let (mut deletions, mut additions) = (Spans::default(), Spans::default());
    let mut noise = Vec::with_capacity(changes.len());
    for change in changes {
        let (b0, was) = on_lines(&old_doc.atoms, change.old_line, change.deletions);
        let (a0, is) = on_lines(&new_doc.atoms, change.new_line, change.additions);
        let paired = change.deletions > 0 && change.additions > 0;
        noise.push(if !paired {
            Noise::None
        } else if same_text(was.iter(), is.iter()) {
            Noise::Layout
        } else if same_text(no_trailing_commas(was), no_trailing_commas(is)) {
            Noise::Commas
        } else {
            Noise::None
        });
        if !paired {
            continue;
        }
        let flags = match &novel {
            Some(n) => Some((
                n.old.get(b0..b0 + was.len()).unwrap_or_default().to_vec(),
                n.new.get(a0..a0 + is.len()).unwrap_or_default().to_vec(),
            )),
            None => {
                changed(was, is).map(|(r, a)| (as_flags(was.len(), &r), as_flags(is.len(), &a)))
            }
        };
        let Some((mut removed, mut added)) = flags else {
            continue;
        };
        if novel.is_some() && !readable(was, is, &mut removed, &mut added) {
            continue;
        }
        let narrowed = narrow(was, is, &removed, &added);
        let pick = |old: bool, i: usize| {
            narrowed
                .iter()
                .find(|(o, j, _)| *o == old && *j == i)
                .map(|(_, _, a)| a)
        };
        // A word that only gained letters keeps nothing to mark on the side that has fewer.
        for (i, atom) in was
            .iter()
            .enumerate()
            .filter(|(i, _)| removed.get(*i) == Some(&true))
        {
            let atom = pick(true, i).unwrap_or(atom);
            if atom.len > 0 {
                deletions.push(atom, old.0);
            }
        }
        for (i, atom) in is
            .iter()
            .enumerate()
            .filter(|(i, _)| added.get(*i) == Some(&true))
        {
            let atom = pick(false, i).unwrap_or(atom);
            if atom.len > 0 {
                additions.push(atom, new.0);
            }
        }
    }
    Ok(TokenDiff {
        additions: additions.table,
        deletions: deletions.table,
        noise,
        moves: moves(old.0, new.0, changes),
    })
}

/// Indexes as flags over `n` atoms.
fn as_flags(n: usize, on: &[usize]) -> Vec<bool> {
    let mut flags = vec![false; n];
    for &i in on {
        if let Some(f) = flags.get_mut(i) {
            *f = true;
        }
    }
    flags
}

/// The readability passes over one change's tree-diff result; false when it is a rewrite,
/// better shown as whole lines.
fn readable(was: &[Atom], is: &[Atom], removed: &mut [bool], added: &mut [bool]) -> bool {
    spaces_beside_words(was, removed);
    spaces_beside_words(is, added);
    slide(was, removed);
    slide(is, added);
    absorb_side(was, removed);
    absorb_side(is, added);
    let count = |f: &[bool]| f.iter().filter(|&&x| x).count();
    !rewrite(count(removed), was.len(), count(added), is.len())
}
