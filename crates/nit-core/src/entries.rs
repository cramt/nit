//! Files read as entries with keys rather than as code: the pairs of a JSON object, the
//! sections and blocks of a Markdown file. Where a conflict is whole entries on every side,
//! the merge is by key, not by line: both sides' new entries are kept, and only an entry both
//! sides changed is a conflict.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;

use tree_sitter::{Node, Parser};

use crate::EngineError;

/// A kind of file nit reads as entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Markdown,
    /// A gettext catalog. A tool extracts its messages, but people write its translations:
    /// it is merged by message, not made again.
    Po,
}

/// nit's own grammar for gettext catalogs (`grammars/po`), compiled by `build.rs`.
mod po {
    use tree_sitter_language::LanguageFn;

    #[allow(unsafe_code, reason = "the parser tree-sitter generated is C")]
    unsafe extern "C" {
        fn tree_sitter_po() -> *const ();
    }

    #[allow(unsafe_code, reason = "the parser tree-sitter generated is C")]
    pub(super) const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_po) };
}

/// One entry: its rows in the file (0-based, end not included) and what names it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    rows: Range<usize>,
    key: String,
    /// Named by a key of its own (a pair's key, a section's heading). An entry without one
    /// (a paragraph, a list item) is named by its text, so it can be added but not changed.
    keyed: bool,
    /// Follows the entry before it with no blank line (a list item).
    tight: bool,
}

/// A file's entries, outer before inner.
#[derive(Debug, Default)]
pub struct Entries(Vec<Entry>);

impl Format {
    #[must_use]
    pub fn from_path(path: &str) -> Option<Self> {
        match path.rsplit_once('.')?.1 {
            "json" => Some(Self::Json),
            "md" | "markdown" => Some(Self::Markdown),
            "po" | "pot" => Some(Self::Po),
            _ => None,
        }
    }

    fn parse(self, source: &str) -> Result<tree_sitter::Tree, EngineError> {
        let language = match self {
            Self::Json => tree_sitter_json::LANGUAGE.into(),
            Self::Markdown => tree_sitter_md::LANGUAGE.into(),
            Self::Po => po::LANGUAGE.into(),
        };
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .map_err(|source| EngineError::DiffLanguage {
                lang: format!("{self:?}"),
                source,
            })?;
        parser.parse(source, None).ok_or(EngineError::Parse)
    }

    /// Whether `source` is not a file of this format (Markdown always is).
    #[must_use]
    pub fn broken(self, source: &str) -> bool {
        self != Self::Markdown
            && self
                .parse(source)
                .map_or(true, |t| t.root_node().has_error())
    }

    /// The entries of `source`.
    ///
    /// # Errors
    /// When the grammar fails to load or the parse is abandoned.
    pub fn entries(self, source: &str) -> Result<Entries, EngineError> {
        let tree = self.parse(source)?;
        let mut out = Vec::new();
        collect(tree.root_node(), source, &mut out);
        Ok(Entries(out))
    }
}

fn rows(node: Node) -> Range<usize> {
    let end = node.end_position();
    node.start_position().row..end.row + usize::from(end.column > 0)
}

/// The messages of a catalog, each with the lines of comment right above it: they are part of
/// its entry.
fn catalog(node: Node, source: &str, out: &mut Vec<Entry>) {
    let text = |n: Node| source.get(n.byte_range()).unwrap_or_default().trim();
    let mut above: Option<Range<usize>> = None;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let lines = rows(child);
        let joined = above.take().filter(|a| a.end == lines.start);
        let from = joined.map_or(lines.start, |a| a.start);
        if child.kind() == "comment" {
            above = Some(from..lines.end);
        } else if child.kind() == "message" {
            let part = |name| child.child_by_field_name(name).map_or_default(text);
            out.push(Entry {
                rows: from..lines.end,
                key: format!("{}\0{}", part("context"), part("id")),
                keyed: true,
                tight: false,
            });
        }
    }
}

/// Puts the children of `node` on `todo`, last first, each with `node`'s kind and `path`; a
/// catalog's messages go straight to `out`.
fn open<'t>(
    node: Node<'t>,
    path: &str,
    source: &str,
    todo: &mut Vec<(Node<'t>, &'static str, String)>,
    out: &mut Vec<Entry>,
) {
    if node.kind() == "catalog" {
        catalog(node, source, out);
        return;
    }
    let mut cursor = node.walk();
    let children: Vec<Node> = node.named_children(&mut cursor).collect();
    todo.extend(
        children
            .into_iter()
            .rev()
            .map(|child| (child, node.kind(), path.to_owned())),
    );
}

/// The entries under `root`, outer before inner. Without recursion: a generated file can nest
/// far deeper than a thread's stack.
fn collect(root: Node, source: &str, out: &mut Vec<Entry>) {
    let text = |n: Node| source.get(n.byte_range()).unwrap_or_default().trim();
    // The nodes still to read, the next one last: each with its parent's kind and the key of
    // the entry it is in.
    let mut todo = Vec::new();
    open(root, "", source, &mut todo, out);
    while let Some((child, parent, path)) = todo.pop() {
        let named = match child.kind() {
            "pair" => child.child_by_field_name("key"),
            // A section with no heading is what comes before the first one: not an entry.
            "section" => child
                .named_child(0)
                .filter(|h| h.kind().ends_with("heading")),
            _ => None,
        };
        let entry = |key: String, keyed| Entry {
            rows: rows(child),
            key,
            keyed,
            tight: child.kind() == "list_item",
        };
        match child.kind() {
            "pair" | "section" => {
                let Some(name) = named else {
                    open(child, &path, source, &mut todo, out);
                    continue;
                };
                let key = format!("{path}\0{}", text(name));
                out.push(entry(key.clone(), true));
                open(child, &key, source, &mut todo, out);
            }
            // A JSON value and a list hold entries; they are not one.
            "object" | "document" | "list" => open(child, &path, source, &mut todo, out),
            // A heading belongs to its section; a value to its pair.
            kind if kind.ends_with("heading") || parent == "pair" => {
                open(child, &path, source, &mut todo, out);
            }
            _ if parent == "section" || parent == "list" => {
                out.push(entry(format!("{path}\0\0{}", text(child)), false));
            }
            _ => {}
        }
    }
}

/// A side's entries that make up the lines `from..to` of its file, with each one's text;
/// `None` when those lines are not whole entries.
fn within<'a>(all: &'a Entries, region: &'a str, from: usize) -> Option<Vec<(&'a Entry, String)>> {
    let lines: Vec<&str> = region.split_inclusive('\n').collect();
    let to = from + lines.len();
    let mut inside: Vec<&Entry> = all
        .0
        .iter()
        .filter(|e| from <= e.rows.start && e.rows.end <= to)
        .collect();
    // Outer first: an entry is inside another exactly when one before it reaches as far.
    inside.sort_by_key(|e| (e.rows.start, Reverse(e.rows.end)));
    let mut top: Vec<&Entry> = Vec::new();
    let (mut reach, mut last): (Option<usize>, Option<&Range<usize>>) = (None, None);
    for entry in inside {
        // The same lines as the one before: kept once, or not at all.
        if last == Some(&entry.rows) {
            continue;
        }
        reach = reach.max(last.map(|l| l.end));
        last = Some(&entry.rows);
        if reach.is_none_or(|r| r < entry.rows.end) {
            top.push(entry);
        }
    }
    let blank = |rows: Range<usize>| {
        let rows = rows.start - from..rows.end - from;
        lines
            .get(rows)
            .is_some_and(|l| l.iter().all(|l| l.trim().is_empty()))
    };
    // Nothing but blank lines before the first entry, between two, or after the last.
    let mut at = from;
    for entry in &top {
        if entry.rows.start < at || !blank(at..entry.rows.start) {
            return None;
        }
        at = entry.rows.end;
    }
    blank(at..to).then(|| {
        top.iter()
            .map(|e| (*e, lines[e.rows.start - from..e.rows.end - from].concat()))
            .collect()
    })
}

/// The entries of a conflict merged by key: `lines` is where the conflict starts (1-based) in
/// the base, in ours and in theirs, `files` the entries of each whole version, and `texts` the
/// conflict's lines in each. `None` when the lines are not whole entries on every side, or an
/// entry was changed two ways.
#[must_use]
pub fn merge_entries(
    format: Format,
    files: [&Entries; 3],
    lines: [usize; 3],
    texts: [&str; 3],
) -> Option<String> {
    let side = |n: usize| within(files[n], texts[n], lines[n].checked_sub(1)?);
    let (base, ours, theirs) = (side(0)?, side(1)?, side(2)?);
    let by_key = |side: &[(&Entry, String)]| {
        let map: HashMap<String, String> = side
            .iter()
            .map(|(e, text)| (e.key.clone(), bare(format, text)))
            .collect();
        (map.len() == side.len()).then_some(map)
    };
    let (in_base, in_ours, in_theirs) = (by_key(&base)?, by_key(&ours)?, by_key(&theirs)?);
    // An entry named by its text can only have been added: one that is gone was changed, and
    // how is not something a key can say.
    let kept =
        |e: &Entry| e.keyed || (in_ours.contains_key(&e.key) && in_theirs.contains_key(&e.key));
    if !base.iter().all(|(e, _)| kept(e)) {
        return None;
    }
    let mut out: Vec<(&Entry, &str)> = Vec::new();
    for (entry, text) in &ours {
        let mine = &in_ours[&entry.key];
        match (in_base.get(&entry.key), in_theirs.get(&entry.key)) {
            // Theirs removed it: gone, unless ours changed it.
            (Some(was), None) if was == mine => {}
            (Some(_), None) => return None,
            (was, Some(theirs_text)) if theirs_text != mine => {
                let other = theirs.iter().find(|(e, _)| e.key == entry.key)?;
                if was == Some(mine) {
                    out.push((other.0, &other.1));
                } else if was == Some(theirs_text) {
                    out.push((entry, text));
                } else {
                    return None;
                }
            }
            _ => out.push((entry, text)),
        }
    }
    for (entry, text) in &theirs {
        match (in_base.get(&entry.key), in_ours.contains_key(&entry.key)) {
            (None, false) => out.push((entry, text)),
            // Ours removed what theirs changed.
            (Some(was), false) if *was != bare(format, text) => return None,
            _ => {}
        }
    }
    Some(join(format, &out, [&ours, &theirs]))
}

/// An entry's text as compared: without the blank lines after it, or the comma after a pair.
fn bare(format: Format, text: &str) -> String {
    let text = text.trim_end();
    match format {
        Format::Json => text.trim_end_matches(',').trim_end().to_owned(),
        Format::Markdown | Format::Po => text.to_owned(),
    }
}

fn join(format: Format, entries: &[(&Entry, &str)], sides: [&[(&Entry, String)]; 2]) -> String {
    // The last pair of an object has no comma: so on a side, the conflict ends its object.
    let ends_object = sides.iter().any(|side| {
        side.last()
            .is_some_and(|(_, text)| !text.trim_end().ends_with(','))
    });
    let mut out = String::new();
    for (i, (_, text)) in entries.iter().enumerate() {
        let last = i + 1 == entries.len();
        out.push_str(&bare(format, text));
        match format {
            Format::Json if last && ends_object => {}
            Format::Json => out.push(','),
            // A blank line between blocks; none between the items of a list.
            Format::Markdown | Format::Po if !last && !entries[i + 1].0.tight => out.push('\n'),
            Format::Markdown | Format::Po => {}
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The conflict `lines` of each version, merged by key.
    fn merged(format: Format, files: [&str; 3], lines: &[Range<usize>; 3]) -> Option<String> {
        let entries = files.map(|f| format.entries(f).unwrap());
        let text = |n: usize| {
            let all: Vec<&str> = files[n].split_inclusive('\n').collect();
            all[lines[n].start - 1..lines[n].end - 1].concat()
        };
        let texts = [text(0), text(1), text(2)];
        merge_entries(
            format,
            [&entries[0], &entries[1], &entries[2]],
            [lines[0].start, lines[1].start, lines[2].start],
            [&texts[0], &texts[1], &texts[2]],
        )
    }

    #[test]
    fn only_the_outermost_entries_of_a_region_are_its_own() {
        let entry = |rows: Range<usize>, key: &str| Entry {
            rows,
            key: key.to_owned(),
            keyed: true,
            tight: false,
        };
        let all = Entries(vec![
            entry(0..3, "a"),
            entry(1..2, "a.b"),
            entry(1..2, "a.b.c"),
            entry(3..4, "d"),
            entry(3..4, "d again"),
            entry(4..6, "e"),
            entry(4..5, "e.f"),
        ]);
        let keys = |found: Vec<(&Entry, String)>| -> Vec<String> {
            found.into_iter().map(|(e, _)| e.key.clone()).collect()
        };
        assert_eq!(
            within(&all, "1\n2\n3\n4\n5\n6\n", 0).map(keys),
            Some(vec!["a".into(), "d".into(), "e".into()])
        );
        assert_eq!(within(&all, "2\n", 1).map(keys), Some(vec!["a.b".into()]));
    }

    #[test]
    fn both_sides_entries_are_kept_by_key() {
        // Each side added a pair at the end of an object.
        let json = |extra: &str| format!("{{\n  \"deps\": {{\n    \"a\": \"1\"{extra}\n  }}\n}}\n");
        let (base, ours, theirs) = (
            json(""),
            json(",\n    \"b\": \"2\""),
            json(",\n    \"c\": \"3\""),
        );
        assert_eq!(
            merged(Format::Json, [&base, &ours, &theirs], &[3..4, 3..5, 3..5]).as_deref(),
            Some("    \"a\": \"1\",\n    \"b\": \"2\",\n    \"c\": \"3\"\n")
        );
        // One pair changed two ways is still a conflict; changed on one side, that side's.
        let (ours, theirs) = (json(",\n    \"b\": \"2\""), json(",\n    \"b\": \"9\""));
        assert_eq!(
            merged(Format::Json, [&base, &ours, &theirs], &[3..4, 3..5, 3..5]),
            None
        );
        let pair = |v: &str| format!("{{\n  \"a\": {v},\n  \"z\": 0\n}}\n");
        assert_eq!(
            merged(
                Format::Json,
                [&pair("1"), &pair("1"), &pair("2")],
                &[2..3, 2..3, 2..3]
            )
            .as_deref(),
            Some("  \"a\": 2,\n")
        );
        assert!(Format::Json.broken("{\n  \"a\": 1,\n}\n<<<<<<<\n"));

        // Each side added a section at the end of a file of notes.
        let notes = |extra: &str| format!("# Lessons\n\n## One\n\nfirst\n{extra}");
        let (ours, theirs) = (
            notes("\n## Two\n\nsecond\n"),
            notes("\n## Three\n\nthird\n"),
        );
        assert_eq!(
            merged(
                Format::Markdown,
                [&notes(""), &ours, &theirs],
                &[6..6, 6..10, 6..10]
            )
            .as_deref(),
            Some("## Two\n\nsecond\n\n## Three\n\nthird\n")
        );
        // Items added to one list stay one list.
        let list = |extra: &str| format!("# Todo\n\n- a\n{extra}");
        assert_eq!(
            merged(
                Format::Markdown,
                [&list(""), &list("- b\n"), &list("- c\n")],
                &[4..4, 4..5, 4..5]
            )
            .as_deref(),
            Some("- b\n- c\n")
        );
        // Each side added a message to a catalog, with its comments; one side translated another.
        let po = |hello: &str, extra: &str| {
            format!("msgid \"\"\nmsgstr \"\"\n\nmsgid \"Hello\"\nmsgstr \"{hello}\"\n{extra}")
        };
        let ours = po("Hallo", "\n#: a.ts:1\nmsgid \"Open\"\nmsgstr \"Öffnen\"\n");
        let theirs = po(
            "",
            "\n#: b.ts:2\nmsgctxt \"menu\"\nmsgid \"Close\"\nmsgstr \"\"\n",
        );
        assert_eq!(
            merged(Format::Po, [&po("", ""), &ours, &theirs], &[4..6, 4..10, 4..11]).as_deref(),
            Some(
                "msgid \"Hello\"\nmsgstr \"Hallo\"\n\n#: a.ts:1\nmsgid \"Open\"\nmsgstr \"Öffnen\"\n\n#: b.ts:2\nmsgctxt \"menu\"\nmsgid \"Close\"\nmsgstr \"\"\n"
            )
        );
        // One message translated two ways is still a conflict.
        assert_eq!(
            merged(
                Format::Po,
                [&po("", ""), &po("Hallo", ""), &po("Servus", "")],
                &[4..6, 4..6, 4..6]
            ),
            None
        );
        assert!(Format::Po.broken("msgid \"a\"\n<<<<<<< ours\nmsgstr \"b\"\n"));

        // A paragraph both sides rewrote has no key to merge by.
        let para = |text: &str| format!("# Note\n\n{text}\n");
        assert_eq!(
            merged(
                Format::Markdown,
                [&para("old"), &para("ours"), &para("theirs")],
                &[3..4, 3..4, 3..4]
            ),
            None
        );
    }
}
