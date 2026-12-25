//! A file's syntax as the diff compares it: lists, which keep their delimiters (`(` and `)`, `{`
//! and `}`), and atoms. Comments and the text of strings become lists of words, so a reworded
//! comment shows its changed words and a rewrapped one is unchanged. Built without recursion: a
//! generated file can nest deeper than a worker thread's stack.

use std::hash::{DefaultHasher, Hash, Hasher};

use ast_grep_language::SupportLang;

use crate::tokens::DiffSyntax;
use tree_sitter::{Node as TsNode, Point, Tree};

use crate::cols::{to_u32, utf16_col};

/// What an atom is, for how it compares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Class {
    /// An identifier, keyword, literal or bracket.
    Code,
    /// A word of a comment.
    Comment,
    /// A word of a string's text.
    Text,
    /// The spaces between words of a string: in a string they matter.
    Space,
}

impl Class {
    fn group(self) -> u8 {
        match self {
            Self::Code => 0,
            Self::Comment => 1,
            Self::Text | Self::Space => 2,
        }
    }

    pub(crate) fn prose(self) -> bool {
        matches!(self, Self::Comment | Self::Text)
    }
}

/// The smallest thing the diff matches. Its shown range ends at its line's end.
pub(crate) struct Atom<'s> {
    pub(crate) text: &'s str,
    pub(crate) class: Class,
    /// 1-based.
    pub(crate) line: u32,
    pub(crate) bytes: (usize, usize),
    /// UTF-16 units.
    pub(crate) col: u32,
    pub(crate) len: u32,
    /// A comma that only ends a list: removing it changes nothing but layout.
    pub(crate) trailing: bool,
}

pub(crate) enum Shape {
    Atom(u32),
    List {
        open: Option<u32>,
        close: Option<u32>,
        children: Vec<u32>,
    },
}

pub(crate) struct Node {
    pub(crate) shape: Shape,
    /// Equal for equal subtrees, whatever their position.
    pub(crate) content: u64,
    /// Nodes in the subtree, itself included.
    pub(crate) size: u32,
    /// Lists above it.
    pub(crate) depth: u32,
    /// Its atoms, a range of `Doc::atoms`.
    pub(crate) atoms: (u32, u32),
}

pub(crate) struct Doc<'s> {
    pub(crate) atoms: Vec<Atom<'s>>,
    pub(crate) nodes: Vec<Node>,
    /// The file's top-level nodes.
    pub(crate) top: Vec<u32>,
    /// The parser found syntax it couldn't read.
    pub(crate) errors: bool,
}

impl Doc<'_> {
    pub(crate) fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    pub(crate) fn atom(&self, id: u32) -> Option<&Atom<'_>> {
        self.atoms.get(id as usize)
    }

    /// The text of an atom node, for delimiters and punctuation.
    pub(crate) fn atom_text(&self, id: u32) -> Option<&str> {
        match self.node(id).map(|n| &n.shape) {
            Some(Shape::Atom(a)) => self.atom(*a).map(|a| a.text),
            _ => None,
        }
    }

    pub(crate) fn children(&self, id: u32) -> &[u32] {
        match self.node(id).map(|n| &n.shape) {
            Some(Shape::List { children, .. }) => children,
            _ => &[],
        }
    }

    /// A list's delimiters' text ("" where it has none).
    pub(crate) fn delimiters(&self, id: u32) -> Option<(&str, &str)> {
        let Some(Shape::List { open, close, .. }) = self.node(id).map(|n| &n.shape) else {
            return None;
        };
        let text = |a: &Option<u32>| a.and_then(|a| self.atom(a)).map_or("", |a| a.text);
        Some((text(open), text(close)))
    }
}

/// Which nodes a language's grammar makes into what. Every language pairs `()`, `[]` and `{}`;
/// strings are compared word by word; other atoms whole.
struct Config {
    delimiters: &'static [(&'static str, &'static str)],
    strings: &'static [&'static str],
    atoms: &'static [&'static str],
}

const BRACKETS: &[(&str, &str)] = &[("(", ")"), ("[", "]"), ("{", "}")];

fn config(lang: DiffSyntax) -> Config {
    use SupportLang as L;
    let lang = match lang {
        DiffSyntax::Grammar(lang) => lang,
        // A literal is a string or a number; a keyword, a name and a comment are leaves already.
        DiffSyntax::Sql => {
            return Config {
                delimiters: BRACKETS,
                strings: &["literal"],
                atoms: &[],
            }
        }
        // `@import` is one name, not an `@` and a word.
        DiffSyntax::Zig => {
            return Config {
                delimiters: BRACKETS,
                strings: &["string", "multiline_string"],
                atoms: &["character", "builtin_identifier"],
            }
        }
    };
    let (strings, atoms): (&[&str], &[&str]) = match lang {
        L::Bash => (
            &["string", "raw_string", "heredoc_body"],
            &["simple_expansion"],
        ),
        L::C => (&["string_literal"], &["char_literal"]),
        L::CSharp => (
            &["string_literal", "verbatim_string_literal"],
            &["character_literal", "modifier"],
        ),
        L::Css => (
            &["string_value"],
            &["integer_value", "float_value", "color_value"],
        ),
        L::Elixir => (&["string"], &["sigil"]),
        L::Go => (&["interpreted_string_literal", "raw_string_literal"], &[]),
        L::Hcl => (&["string_lit", "heredoc_template"], &[]),
        L::Html => (
            &["quoted_attribute_value", "raw_text", "text"],
            &["doctype", "tag_name"],
        ),
        L::Java => (
            &["string_literal"],
            &[
                "bool",
                "boolean_type",
                "integral_type",
                "floating_point_type",
                "void_type",
            ],
        ),
        L::JavaScript => (&["string", "template_string", "jsx_text"], &["regex"]),
        L::TypeScript | L::Tsx => (
            &["string", "template_string", "jsx_text"],
            &["regex", "predefined_type"],
        ),
        L::Json | L::Lua | L::Python => (&["string"], &[]),
        L::Kotlin => (&["string_literal"], &["nullable_type", "character_literal"]),
        L::Nix => (&["string_expression", "indented_string_expression"], &[]),
        L::Php => (&["string", "encapsed_string"], &[]),
        L::Ruby => (&["string", "heredoc_body"], &["regex"]),
        L::Cpp | L::Rust => (&["string_literal", "raw_string_literal"], &["char_literal"]),
        L::Scala => (&["string", "interpolated_string_expression"], &[]),
        L::Solidity => (
            &["string", "hex_string_literal", "unicode_string_literal"],
            &[],
        ),
        L::Swift => (&["line_string_literal"], &[]),
        L::Yaml => (
            &[
                "string_scalar",
                "double_quote_scalar",
                "single_quote_scalar",
                "block_scalar",
            ],
            &[],
        ),
        L::Haskell => (&[], &[]),
    };
    let delimiters: &[(&str, &str)] = match lang {
        L::Html => &[
            ("<", ">"),
            ("<!", ">"),
            ("<!--", "-->"),
            ("(", ")"),
            ("[", "]"),
            ("{", "}"),
        ],
        _ => BRACKETS,
    };
    Config {
        delimiters,
        strings,
        atoms,
    }
}

fn utf16_len(text: &str) -> u32 {
    to_u32(if text.is_ascii() {
        text.len()
    } else {
        text.encode_utf16().count()
    })
}

fn hash(parts: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut h = DefaultHasher::new();
    parts(&mut h);
    h.finish()
}

/// Comment markers that open each line (`//`, `*`, `#`, `--`): rewrapping moves them.
fn marker(word: &str) -> bool {
    word.chars()
        .all(|c| matches!(c, '/' | '*' | '#' | '!' | '-' | ';' | '<' | '>'))
}

/// Tuples of one need their comma: `(1,)` isn't `(1)`.
fn single_tuple(kind: &str, named: usize) -> bool {
    named == 1
        && matches!(
            kind,
            "tuple" | "tuple_expression" | "tuple_type" | "tuple_pattern"
        )
}

struct Builder<'s> {
    source: &'s str,
    doc: Doc<'s>,
    /// Where each line starts, found the first time skipped text is met.
    lines: Option<Vec<usize>>,
}

impl<'s> Builder<'s> {
    fn push_atom(&mut self, atom: Atom<'s>) -> u32 {
        let id = to_u32(self.doc.atoms.len());
        let content = hash(|h| (atom.class.group(), atom.text).hash(h));
        self.doc.atoms.push(atom);
        let node = to_u32(self.doc.nodes.len());
        self.doc.nodes.push(Node {
            shape: Shape::Atom(id),
            content,
            size: 1,
            depth: 0,
            atoms: (id, id + 1),
        });
        node
    }

    fn list(&mut self, open: Option<u32>, close: Option<u32>, children: Vec<u32>) -> u32 {
        let atom_of = |b: &Self, n: u32| match b.doc.node(n).map(|n| &n.shape) {
            Some(Shape::Atom(a)) => Some(*a),
            _ => None,
        };
        let (open_atom, close_atom) = (
            open.and_then(|n| atom_of(self, n)),
            close.and_then(|n| atom_of(self, n)),
        );
        let text = |a: Option<u32>| a.and_then(|a| self.doc.atom(a)).map_or("", |a| a.text);
        let child = |n: &u32| self.doc.node(*n);
        let content = hash(|h| {
            (text(open_atom), text(close_atom)).hash(h);
            for c in children.iter().filter_map(child) {
                c.content.hash(h);
            }
        });
        let size = 1 + children
            .iter()
            .filter_map(child)
            .map(|c| c.size)
            .sum::<u32>();
        let first = open
            .or_else(|| children.first().copied())
            .and_then(|n| self.doc.node(n))
            .map_or(0, |n| n.atoms.0);
        let last = close
            .or_else(|| children.last().copied())
            .and_then(|n| self.doc.node(n))
            .map_or(first, |n| n.atoms.1);
        let id = to_u32(self.doc.nodes.len());
        self.doc.nodes.push(Node {
            shape: Shape::List {
                open: open_atom,
                close: close_atom,
                children,
            },
            content,
            size,
            depth: 0,
            atoms: (first, last),
        });
        id
    }

    /// A subtree far from the changes: one node with no atoms, equal to another of the same text.
    fn opaque(&mut self, node: TsNode) -> Option<u32> {
        let text = self.source.get(node.start_byte()..node.end_byte())?;
        let at = to_u32(self.doc.atoms.len());
        let id = to_u32(self.doc.nodes.len());
        self.doc.nodes.push(Node {
            shape: Shape::List {
                open: None,
                close: None,
                children: Vec::new(),
            },
            content: hash(|h| ("opaque", text).hash(h)),
            size: to_u32(node.descendant_count()),
            depth: 0,
            atoms: (at, at),
        });
        Some(id)
    }

    /// Text the grammar left out of its tree, or could make nothing of, as one atom per word
    /// on the lines near a change: it lost its way, but the text is still there and a change
    /// in it is still a change. The tree around it can no longer be trusted.
    fn skipped(&mut self, from: usize, to: usize, rows: &[(usize, usize)]) -> Vec<u32> {
        let source = self.source;
        let Some(text) = source.get(from..to).filter(|t| !t.trim().is_empty()) else {
            return Vec::new();
        };
        self.doc.errors = true;
        let lines = self.lines.take().unwrap_or_else(|| {
            let starts = source.match_indices('\n').map(|(at, _)| at + 1);
            std::iter::once(0).chain(starts).collect()
        });
        let (mut out, mut at) = (Vec::new(), from);
        for chunk in text.split_inclusive(char::is_whitespace) {
            let word = chunk.trim_end_matches(char::is_whitespace);
            let row = lines
                .partition_point(|&start| start <= at)
                .saturating_sub(1);
            let near = near(rows, row, row);
            if !word.is_empty() && near {
                let line_start = lines.get(row).copied().unwrap_or_default();
                out.push(self.push_atom(Atom {
                    text: word,
                    class: Class::Code,
                    line: to_u32(row + 1),
                    bytes: (at, at + word.len()),
                    col: source.get(line_start..at).map_or(0, utf16_len),
                    len: utf16_len(word),
                    trailing: false,
                }));
            }
            at += chunk.len();
        }
        self.lines = Some(lines);
        out
    }

    /// A node read as one thing (a leaf, a comment, a string, a subtree far from the changes),
    /// with the words the grammar skipped between `after` and it; `None` for a node read
    /// through its children.
    fn read(
        &mut self,
        node: TsNode,
        cfg: &Config,
        after: usize,
        rows: &[(usize, usize)],
    ) -> Option<(Vec<u32>, Option<u32>)> {
        let kind = node.kind();
        let (first, last) = (node.start_position().row, node.end_position().row);
        let near = near(rows, first, last);
        let leaf = node.child_count() == 0;
        let comment = kind.contains("comment");
        let string = cfg.strings.contains(&kind)
            || (leaf && (kind.contains("string") || kind == "string_fragment"));
        if near && !comment && !string && !leaf && !cfg.atoms.contains(&kind) {
            return None;
        }
        let mut words = self.skipped(after, node.start_byte(), rows);
        let id = if !near {
            self.opaque(node)
        } else if comment {
            self.prose(node, Class::Comment)
        } else if string {
            self.prose(node, Class::Text)
        } else if node.is_error() {
            // Text the grammar took for nothing it knows: its words, not one long atom.
            words.extend(self.skipped(node.start_byte(), node.end_byte(), rows));
            None
        } else {
            self.code(node)
        };
        Some((words, id))
    }

    /// A leaf, or a node compared whole, as one atom (its shown range clipped to its first line).
    fn code(&mut self, node: TsNode) -> Option<u32> {
        let (from, to) = (node.start_byte(), node.end_byte());
        let text = self.source.get(from..to).filter(|t| !t.is_empty())?;
        let shown = text.split('\n').next().unwrap_or_default();
        let start = node.start_position();
        Some(self.push_atom(Atom {
            text,
            class: Class::Code,
            line: to_u32(start.row + 1),
            bytes: (from, from + shown.len()),
            col: utf16_col(self.source, from, start),
            len: utf16_len(shown),
            trailing: false,
        }))
    }

    /// A comment's words or a string's words and spaces, as atoms in a list (or one atom).
    fn prose(&mut self, node: TsNode, class: Class) -> Option<u32> {
        let (from, to) = (node.start_byte(), node.end_byte());
        let text = self.source.get(from..to)?;
        let start: Point = node.start_position();
        let mut atoms = Vec::new();
        let mut line_start = from.saturating_sub(start.column);
        let mut at = from;
        let lines: Vec<&str> = text.split('\n').collect();
        let last_line = lines.len().saturating_sub(1);
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                line_start = at;
            }
            let row = to_u32(start.row + i + 1);
            let mut pieces = Vec::new();
            let mut offset = 0;
            // Runs of spaces and of anything else, in order.
            for run in line
                .split_inclusive(|c: char| c.is_whitespace())
                .flat_map(|chunk| {
                    let word = chunk.trim_end_matches(char::is_whitespace);
                    [word, &chunk[word.len()..]]
                })
            {
                if !run.is_empty() {
                    pieces.push((offset, run));
                }
                offset += run.len();
            }
            let count = pieces.len();
            for (k, (begin, piece)) in pieces.into_iter().enumerate() {
                let space = piece.chars().all(char::is_whitespace);
                if space && (class == Class::Comment || k == 0 || k + 1 == count) {
                    continue; // a comment's spacing and a line's indentation aren't content
                }
                if class == Class::Comment && marker(piece) {
                    continue;
                }
                // A string's quotes are code, apart from its words.
                let mut parts = vec![(begin, piece, if space { Class::Space } else { class })];
                if class == Class::Text && !space {
                    let quote = |c: char| matches!(c, '"' | '\'' | '`');
                    let lead = if i == 0 && k == 0 {
                        piece.len() - piece.trim_start_matches(quote).len()
                    } else {
                        0
                    };
                    let rest = &piece[lead..];
                    let trail = if i == last_line && k + 1 == count {
                        rest.len() - rest.trim_end_matches(quote).len()
                    } else {
                        0
                    };
                    let middle = &rest[..rest.len() - trail];
                    parts = [
                        (begin, &piece[..lead], Class::Code),
                        (begin + lead, middle, class),
                        (
                            begin + lead + middle.len(),
                            &rest[rest.len() - trail..],
                            Class::Code,
                        ),
                    ]
                    .into_iter()
                    .filter(|(_, t, _)| !t.is_empty())
                    .collect();
                }
                for (b, t, c) in parts {
                    let word_from = at + b;
                    atoms.push(self.push_atom(Atom {
                        text: t,
                        class: c,
                        line: row,
                        bytes: (word_from, word_from + t.len()),
                        col: self.source.get(line_start..word_from).map_or(0, utf16_len),
                        len: utf16_len(t),
                        trailing: false,
                    }));
                }
            }
            at += line.len() + 1;
        }
        match atoms.len() {
            0 => None,
            1 => atoms.pop(),
            _ => Some(self.list(None, None, atoms)),
        }
    }

    /// A node's children as a list, with its delimiters found among them.
    fn finish(&mut self, frame: Frame, delimiters: &[(&str, &str)]) -> Option<u32> {
        let Frame {
            kind,
            named,
            children,
        } = frame;
        let text = |b: &Self, n: u32| b.doc.atom_text(n).map(str::to_owned);
        let mut found = None;
        'search: for (i, &c) in children.iter().enumerate() {
            let Some(open) = text(self, c) else { continue };
            for &(o, cl) in delimiters {
                if o == open {
                    if let Some(j) = children
                        .iter()
                        .skip(i + 1)
                        .position(|&d| text(self, d).as_deref() == Some(cl))
                    {
                        found = Some((i, i + 1 + j));
                        break 'search;
                    }
                }
            }
        }
        let Some((i, j)) = found else {
            return match children.len() {
                0 => None,
                1 => children.first().copied(),
                _ => Some(self.list(None, None, children)),
            };
        };
        let (open, close) = (children.get(i).copied(), children.get(j).copied());
        let inner: Vec<u32> = children.get(i + 1..j).unwrap_or_default().to_vec();
        if !single_tuple(kind, named) {
            if let Some(&last) = inner.last() {
                if let Some(Shape::Atom(a)) = self.doc.node(last).map(|n| &n.shape) {
                    let a = *a as usize;
                    if self.doc.atoms.get(a).is_some_and(|a| a.text == ",") {
                        if let Some(atom) = self.doc.atoms.get_mut(a) {
                            atom.trailing = true;
                        }
                    }
                }
            }
        }
        let list = self.list(open, close, inner);
        let before = children.get(..i).unwrap_or_default();
        let after = children.get(j + 1..).unwrap_or_default();
        if before.is_empty() && after.is_empty() {
            return Some(list);
        }
        let all = before
            .iter()
            .copied()
            .chain([list])
            .chain(after.iter().copied())
            .collect();
        Some(self.list(None, None, all))
    }
}

/// `rows` sorted and with the ranges that overlap joined: what [`near`] searches.
fn merged(rows: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut sorted = rows.to_vec();
    sorted.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(sorted.len());
    for (a, b) in sorted {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Whether rows `first..=last` meet a range of `rows`, which [`merged`] made.
fn near(rows: &[(usize, usize)], first: usize, last: usize) -> bool {
    let at = rows.partition_point(|&(_, b)| b < first);
    rows.get(at).is_some_and(|&(a, _)| a <= last)
}

struct Frame {
    kind: &'static str,
    named: usize,
    children: Vec<u32>,
}

/// A file's syntax. Subtrees on no row of `rows` (0-based, inclusive ranges) become one node each,
/// compared by their text: far from the changes, only whether they're the same matters.
pub(crate) fn build<'s>(
    tree: &Tree,
    source: &'s str,
    lang: DiffSyntax,
    rows: &[(usize, usize)],
) -> Doc<'s> {
    let cfg = config(lang);
    let rows = &merged(rows);
    let mut b = Builder {
        source,
        doc: Doc {
            atoms: Vec::new(),
            nodes: Vec::new(),
            top: Vec::new(),
            errors: false,
        },
        lines: None,
    };
    // The end of the last text that was read: what lies between it and the next is skipped.
    let mut read = 0;
    let mut stack = vec![Frame {
        kind: "",
        named: 0,
        children: Vec::new(),
    }];
    let mut cursor = tree.walk();
    'walk: loop {
        let node = cursor.node();
        if node.is_error() || node.is_missing() {
            b.doc.errors = true;
        }
        let kind = node.kind();
        if let Some((mut made, id)) = b.read(node, &cfg, read, rows) {
            read = node.end_byte();
            made.extend(id);
            if let Some(top) = stack.last_mut() {
                top.children.extend(made);
            }
        } else {
            stack.push(Frame {
                kind,
                named: node.named_child_count(),
                children: Vec::new(),
            });
            if cursor.goto_first_child() {
                continue;
            }
            // A node that said it had children and has none: close it at once.
            let frame = stack.pop();
            let id = frame.and_then(|f| b.finish(f, cfg.delimiters));
            if let (Some(id), Some(top)) = (id, stack.last_mut()) {
                top.children.push(id);
            }
        }
        loop {
            if cursor.goto_next_sibling() {
                continue 'walk;
            }
            if !cursor.goto_parent() {
                break 'walk;
            }
            let frame = stack.pop();
            let id = frame.and_then(|f| b.finish(f, cfg.delimiters));
            if let (Some(id), Some(top)) = (id, stack.last_mut()) {
                top.children.push(id);
            }
        }
    }
    let rest = b.skipped(read, source.len(), rows);
    if let Some(top) = stack.last_mut() {
        top.children.extend(rest);
    }
    let mut top = stack.pop().map_or_default(|f| f.children);
    // The file's own node: its children are the top level.
    if let [only] = top[..] {
        if matches!(
            b.doc.node(only).map(|n| &n.shape),
            Some(Shape::List {
                open: None,
                close: None,
                ..
            })
        ) {
            top = b.doc.children(only).to_vec();
        }
    }
    let mut doc = b.doc;
    let mut todo: Vec<(u32, u32)> = top.iter().map(|&n| (n, 0)).collect();
    while let Some((id, depth)) = todo.pop() {
        if let Some(node) = doc.nodes.get_mut(id as usize) {
            node.depth = depth;
            if let Shape::List { children, .. } = &node.shape {
                todo.extend(children.iter().map(|&c| (c, depth + 1)));
            }
        }
    }
    doc.top = top;
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_near_the_changes_it_meets() {
        let rows = merged(&[(10, 12), (0, 2), (11, 15), (20, 20)]);
        assert_eq!(rows, [(0, 2), (10, 15), (20, 20)]);
        let all = [(0, 2), (10, 12), (11, 15), (20, 20)];
        for first in 0..25 {
            for last in first..25 {
                let any = all.iter().any(|&(a, b)| first <= b && last >= a);
                assert_eq!(near(&rows, first, last), any, "{first}..={last}");
            }
        }
    }

    /// How much of a folder's SQL the grammar leaves out of its tree, and how much of that the
    /// diff still has as words. Run with
    /// `NIT_SQL_CORPUS=<folder> cargo test -p nit-core skipped_text -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the folder NIT_SQL_CORPUS names"]
    fn skipped_text_is_still_in_the_diff() {
        let Ok(root) = std::env::var("NIT_SQL_CORPUS") else {
            return;
        };
        let mut parser = tree_sitter::Parser::new();
        let language = tree_sitter_sequel::LANGUAGE.into();
        parser.set_language(&language).unwrap_or_default();
        let (mut files, mut solid, mut left_out, mut lost) = (0, 0_u32, 0_u32, 0_u32);
        let mut folders = vec![std::path::PathBuf::from(root)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if path.is_dir() && name != "node_modules" && !name.starts_with('.') {
                    folders.push(path);
                    continue;
                }
                let sql = path.extension().is_some_and(|e| e == "sql");
                let Some(source) = sql.then(|| std::fs::read_to_string(&path).ok()).flatten()
                else {
                    continue;
                };
                let Some(tree) = parser.parse(&source, None) else {
                    continue;
                };
                // The bytes inside a leaf of the tree, and the bytes inside an atom of the diff.
                let mut in_tree = vec![false; source.len()];
                let mut cursor = tree.walk();
                'walk: loop {
                    let node = cursor.node();
                    if node.child_count() == 0 && !node.is_error() {
                        in_tree[node.byte_range()].fill(true);
                    } else if cursor.goto_first_child() {
                        continue;
                    }
                    while !cursor.goto_next_sibling() {
                        if !cursor.goto_parent() {
                            break 'walk;
                        }
                    }
                }
                let doc = build(&tree, &source, DiffSyntax::Sql, &[(0, usize::MAX)]);
                let mut in_diff = vec![false; source.len()];
                for atom in &doc.atoms {
                    in_diff[atom.bytes.0..atom.bytes.1].fill(true);
                }
                files += 1;
                for (i, byte) in source.bytes().enumerate() {
                    if byte.is_ascii_whitespace() {
                        continue;
                    }
                    solid += 1;
                    if !in_tree[i] {
                        left_out += 1;
                        lost += u32::from(!in_diff[i]);
                    }
                }
            }
        }
        println!(
            "{files} files, {solid} bytes of text; the grammar left out {left_out} ({:.1}%), the diff lost {lost}",
            100.0 * f64::from(left_out) / f64::from(solid.max(1))
        );
        assert_eq!(lost, 0);
    }
}
