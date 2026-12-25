//! Symbols from a tags-style query: definitions (for navigation) and the outline.

use std::collections::{HashMap, HashSet};

use tree_sitter::{Node, QueryCursor, StreamingIterator};

use crate::cols::{to_u32, utf16_col};
use crate::lang::{Exports, Role, Tags};
use crate::Lang;

/// A named thing in a file. Lines are 1-based; columns are 0-based UTF-16 units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    pub line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub name_line: u32,
    pub name_col: u32,
    /// In the outline, whether the file exports it, where the language's syntax says so
    /// (nit's exported-*.scm queries). `None` where it doesn't: other languages, tests, and in
    /// JavaScript and TypeScript anything nested in a declaration.
    pub exported: Option<bool>,
}

impl Symbol {
    /// Whether another of `all` holds this one.
    #[must_use]
    pub fn is_nested(&self, all: &[Self]) -> bool {
        let span = (self.line, self.end_line);
        all.iter().any(|o| {
            (o.line, o.end_line) != span && o.line <= self.line && self.end_line <= o.end_line
        })
    }
}

/// The node's source text.
pub(crate) fn text<'a>(node: Node, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

/// Calls `f` for `root` and every named node under it in document order, going into a node's
/// children when `f` says so. Without recursion: a generated file can nest far deeper than a
/// thread's stack.
pub(crate) fn walk<'t>(root: Node<'t>, mut f: impl FnMut(Node<'t>) -> bool) {
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if node.is_named() && f(node) && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// What a file exports, read with the language's exported query: the declarations (or their
/// names) it marks, and local names exported from elsewhere in the file.
#[derive(Default)]
pub(crate) struct Exported<'s> {
    nodes: HashSet<usize>,
    names: HashSet<&'s str>,
    /// The language marks whole declarations only (JavaScript, TypeScript): what is nested in
    /// one, a class's members say, carries no flag of its own.
    module_level_only: bool,
}

impl<'s> Exported<'s> {
    pub(crate) fn read(exports: &Exports, lang: Lang, root: Node, source: &'s str) -> Self {
        let mut found = Self {
            module_level_only: lang.is_js_like(),
            ..Self::default()
        };
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&exports.query, root, source.as_bytes());
        while let Some(m) = matches.next() {
            for capture in m.captures {
                if Some(capture.index) == exports.node {
                    found.nodes.insert(capture.node.id());
                } else if Some(capture.index) == exports.name {
                    found.names.insert(text(capture.node, source));
                }
            }
        }
        if lang == Lang::Ruby {
            found.ruby_private(root, source);
        }
        found
    }

    /// Ruby's visibility is a statement, not a keyword on the method: in a class body, a bare
    /// `private` or `protected` makes the methods after it private until a bare `public`, and
    /// `private def x` makes that one private.
    fn ruby_private(&mut self, root: Node, source: &str) {
        walk(root, |node| {
            if node.kind() == "body_statement" {
                self.ruby_visibility(node, source);
            }
            true
        });
    }

    fn ruby_visibility(&mut self, body: Node, source: &str) {
        let mut private = false;
        let mut cursor = body.walk();
        for child in body.named_children(&mut cursor) {
            match child.kind() {
                "identifier" => match text(child, source) {
                    "private" | "protected" => private = true,
                    "public" => private = false,
                    _ => {}
                },
                "method" if private => {
                    self.nodes.remove(&child.id());
                }
                "call" => {
                    let marks = child
                        .child_by_field_name("method")
                        .is_some_and(|m| matches!(text(m, source), "private" | "protected"));
                    let args = child.child_by_field_name("arguments");
                    if let (true, Some(args)) = (marks, args) {
                        let mut inner = args.walk();
                        for m in args.named_children(&mut inner) {
                            if m.kind() == "method" {
                                self.nodes.remove(&m.id());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn has(&self, node: Node, name: Node, label: &str) -> bool {
        self.nodes.contains(&node.id())
            || self.nodes.contains(&name.id())
            || self.names.contains(label)
    }
}

/// Test blocks are named by their string: one quote off each end.
fn unquote(name: &str) -> &str {
    const QUOTES: [char; 3] = ['`', '\'', '"'];
    let name = name.strip_prefix(QUOTES).unwrap_or(name);
    name.strip_suffix(QUOTES).unwrap_or(name)
}

/// A C or C++ declarator that reads as a function but is a local variable: `Explorer exp(shape,
/// FACE);` in a function's body is the "most vexing parse", a variable built with arguments. A
/// declaration in a body is one unless it is in a class declared there.
fn is_local_variable(node: Node) -> bool {
    if node.kind() != "function_declarator" {
        return false;
    }
    let mut up = node.parent();
    while let Some(n) = up {
        match n.kind() {
            "compound_statement" => return true,
            "field_declaration_list" | "translation_unit" | "declaration_list" => return false,
            _ => up = n.parent(),
        }
    }
    false
}

/// Where a symbol ends: a C or C++ function's at its body's end, not its declarator's, through
/// the declarators a return type wraps it in (`Shape *make()`, `const T &get()`).
fn definition_of(node: Node) -> Node {
    if node.kind() != "function_declarator" {
        return node;
    }
    let mut up = node.parent();
    while let Some(n) = up {
        match n.kind() {
            "function_definition" => return n,
            "pointer_declarator" | "reference_declarator" => up = n.parent(),
            _ => break,
        }
    }
    node
}

/// Each match's symbol node with its `@name`, one per node, ordered by position with outer
/// symbols before the ones inside them.
pub(crate) fn collect(
    tags: &Tags,
    root: Node,
    source: &str,
    exported: Option<&Exported>,
) -> Vec<Symbol> {
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&tags.query, root, source.as_bytes());
    let mut seen: HashMap<usize, usize> = HashMap::new(); // symbol node → index in out
    let mut out: Vec<Symbol> = Vec::new();
    while let Some(m) = matches.next() {
        let (mut symbol, mut name, mut callee) = (None, None, None);
        for capture in m.captures {
            match tags.roles.get(capture.index as usize) {
                Some(Role::Symbol(kind)) if symbol.is_none() => {
                    symbol = Some((capture.node, *kind));
                }
                Some(Role::Name) if name.is_none() => name = Some(capture.node),
                Some(Role::Fn) if callee.is_none() => callee = Some(capture.node),
                _ => {}
            }
        }
        let (Some((node, mut kind)), Some(name)) = (symbol, name) else {
            continue;
        };
        // A C++ declarator only error recovery made: a macro like OCCT's `Handle(T)` read as one.
        if is_local_variable(node)
            || (node.kind() == "function_declarator" && node.parent().is_some_and(|p| p.is_error()))
        {
            continue;
        }
        if kind == "test"
            && callee.is_some_and(|c| matches!(text(c, source), "describe" | "context" | "suite"))
        {
            kind = "suite";
        }
        if let Some(&at) = seen.get(&node.id()) {
            // A const holding a function matches as both; "function" says more.
            if let Some(first) = out.get_mut(at) {
                if first.kind == tags.weak && kind != tags.weak {
                    first.kind = kind;
                }
            }
            continue;
        }
        seen.insert(node.id(), out.len());
        // The name without the quotes it may be written in, and where that starts.
        let named = if tags.quoted_names {
            crate::identifiers::name_bytes(name, source)
        } else {
            name.byte_range()
        };
        let label = source.get(named.clone()).unwrap_or_default();
        let whole = definition_of(node);
        let (start, end, mut name_start) = (
            node.start_position(),
            whole.end_position(),
            name.start_position(),
        );
        name_start.column += named.start - name.start_byte();
        let label = if matches!(kind, "test" | "suite") {
            unquote(label)
        } else {
            label
        };
        out.push(Symbol {
            // A name written over several lines (a list of selectors) reads as one.
            name: if label.contains('\n') {
                label.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                label.to_owned()
            },
            kind,
            line: to_u32(start.row + 1),
            start_col: utf16_col(source, node.start_byte(), start),
            end_line: to_u32(end.row + 1),
            end_col: utf16_col(source, whole.end_byte(), end),
            name_line: to_u32(name_start.row + 1),
            name_col: utf16_col(source, named.start, name_start),
            exported: exported.map(|e| e.has(node, name, label)),
        });
    }
    // Stable, so symbols at the same position keep match order.
    out.sort_by(|a, b| (a.line, a.start_col, b.end_line).cmp(&(b.line, b.start_col, a.end_line)));
    if exported.is_some_and(|e| e.module_level_only) {
        // Sorted outer first: a symbol that starts before the last module-level one ends is inside it.
        let mut outer_end = (0, 0);
        for symbol in &mut out {
            if (symbol.line, symbol.start_col) < outer_end {
                symbol.exported = None;
                continue;
            }
            outer_end = (symbol.end_line, symbol.end_col);
            if matches!(symbol.kind, "test" | "suite") {
                symbol.exported = None;
            }
        }
    }
    out
}

/// SQL `CREATE` statements tree-sitter-sequel lost: a PL/pgSQL body it can't read drops the
/// whole statement, and a function no outline, definition or blast radius then sees. Found by
/// their text, each from its `CREATE` line to the end of its dollar-quoted body (or its first
/// `;`), and added where no definition already starts on that line.
pub(crate) fn sql_by_text(source: &str, found: &mut Vec<Symbol>) {
    static CREATE: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r#"(?i)^\s*create\s+(?:or\s+replace\s+)?(?:(materialized\s+view|view)|function|procedure|(trigger))\s+(?:if\s+not\s+exists\s+)?(?:"?\w+"?\.)?"?(\w+)"?"#,
        )
        .ok()
    });
    let Some(create) = CREATE.as_ref() else {
        return;
    };
    let lines: Vec<&str> = source.split('\n').collect();
    let mut at = 0;
    while at < lines.len() {
        let Some(c) = create.captures(lines[at]) else {
            at += 1;
            continue;
        };
        let end = sql_statement_end(&lines, at);
        let line = to_u32(at + 1);
        let kind = match (c.get(1), c.get(2)) {
            (Some(_), _) => "view",
            (_, Some(_)) => "trigger",
            _ => "function",
        };
        if let Some(name) = c.get(3).filter(|_| !found.iter().any(|s| s.line == line)) {
            let col = |byte: usize| to_u32(lines[at][..byte].encode_utf16().count());
            found.push(Symbol {
                name: name.as_str().to_owned(),
                kind,
                line,
                start_col: 0,
                end_line: to_u32(end + 1),
                end_col: to_u32(lines[end].encode_utf16().count()),
                name_line: line,
                name_col: col(name.start()),
                exported: None,
            });
        }
        at = end + 1;
    }
    found.sort_by_key(|s| (s.line, s.start_col));
}

/// The last line (0-based) of the SQL statement starting at line `from`: where its dollar-quoted
/// body (`$$ … $$`, `$fn$ … $fn$`) closes, or its first `;` before any body opens.
fn sql_statement_end(lines: &[&str], from: usize) -> usize {
    let mut open: Option<String> = None;
    for (i, line) in lines.iter().enumerate().skip(from) {
        let mut rest = *line;
        loop {
            let tag = rest.find('$').and_then(|start| {
                let len = rest[start + 1..].find('$')?;
                let tag = &rest[start..start + len + 2];
                tag[1..tag.len() - 1]
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_')
                    .then_some((start, tag))
            });
            let semi = rest.find(';');
            match (&open, tag) {
                (None, Some((start, _))) if semi.is_some_and(|s| s < start) => return i,
                (None, Some((start, tag))) => {
                    open = Some(tag.to_owned());
                    rest = &rest[start + tag.len()..];
                }
                (None, None) if semi.is_some() => return i,
                (Some(want), Some((start, tag))) if tag == want => {
                    open = None;
                    rest = &rest[start + tag.len()..];
                }
                (Some(_), Some((start, tag))) => rest = &rest[start + tag.len()..],
                (_, None) => break,
            }
        }
    }
    lines.len().saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::unquote;
    use crate::{analyze, local_definition, Format, Lang};

    #[test]
    fn unquote_takes_one_quote_off_each_end() {
        assert_eq!(unquote("\"a 'b'\""), "a 'b'");
        assert_eq!(unquote("`x ${y}`"), "x ${y}");
        assert_eq!(unquote("plain"), "plain");
    }

    /// tree-sitter-sequel drops a whole `CREATE FUNCTION` whose PL/pgSQL body it can't read, so a
    /// caller inside it, and the function itself, went unseen.
    #[test]
    fn sql_definitions_the_grammar_loses_are_found_by_their_text() {
        let sql = "CREATE OR REPLACE FUNCTION public.lost(p TEXT)\nRETURNS void\nLANGUAGE plpgsql\nAS $fn$\nBEGIN\n  PERFORM 2;\nEND;\n$fn$;\n\nCREATE OR REPLACE FUNCTION public.read(p TEXT)\nRETURNS void\nLANGUAGE plpgsql\nAS $$\nBEGIN\n  PERFORM lost(p);\n  RETURN;\nEND;\n$$;\n\ncreate view \"open_jobs\" as\n  select 1;\n";
        let analysis = analyze(sql, Lang::Sql).unwrap();
        let found: Vec<(&str, &str, u32, u32, u32)> = analysis
            .definitions
            .iter()
            .map(|s| (s.name.as_str(), s.kind, s.line, s.end_line, s.name_col))
            .collect();
        assert_eq!(
            found,
            [
                ("lost", "function", 1, 8, 34),
                ("read", "function", 10, 18, 34),
                ("open_jobs", "view", 20, 21, 13)
            ]
        );
    }

    #[test]
    fn a_cpp_local_built_with_arguments_is_not_a_function() {
        let cpp = "void mesh(const TopoDS_Shape& shape) {\n  TopExp_Explorer exp(shape, TopAbs_FACE);\n  gp_Pnt p(1, 2, 3);\n  struct Local { void b(); };\n}\nint area(int face);\nclass Mesher { void run(); };\n";
        let analysis = analyze(cpp, Lang::Cpp).unwrap();
        let names: Vec<String> = analysis
            .definitions
            .iter()
            .chain(analysis.outline.iter().flatten())
            .map(|s| s.name.clone())
            .collect();
        assert!(names.contains(&"mesh".to_owned()), "{names:?}");
        assert!(
            names.contains(&"area".to_owned()) && names.contains(&"run".to_owned()),
            "{names:?}"
        );
        assert!(
            names.contains(&"b".to_owned()),
            "a local class's method is still one: {names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "exp" || n == "p" || n == "face"),
            "{names:?}"
        );
    }

    #[test]
    fn a_cpp_macro_in_a_return_type_is_not_a_function() {
        let cpp = "const Handle(TDocStd_Application) & xcaf_app() {\n  return app;\n}\n";
        let analysis = analyze(cpp, Lang::Cpp).unwrap();
        let names: Vec<&str> = analysis
            .definitions
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["xcaf_app"]);
        assert_eq!(analysis.definitions[0].end_line, 3, "it ends with its body");
    }

    #[test]
    fn a_deeply_nested_file_is_read_on_a_small_stack() {
        let chain = vec!["\"a\""; 20_000].join(" + ");
        assert!(analyze(&format!("x = {chain}\n"), Lang::Python).is_ok());
        assert!(analyze(&format!("class A\n  x = {chain}\nend\n"), Lang::Ruby).is_ok());
        let ts = format!("function f() {{\n  const x = {chain};\n  return x;\n}}\n");
        assert_eq!(
            local_definition(&ts, Lang::TypeScript, 3, "x").unwrap(),
            Some((2, 8))
        );
        let json = format!("{}1{}", "{\"a\":".repeat(20_000), "}".repeat(20_000));
        assert!(Format::Json.entries(&json).is_ok());
    }
}
