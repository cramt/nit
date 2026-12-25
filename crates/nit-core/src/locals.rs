//! A local that shadows a name from elsewhere: in the function around a line, the latest
//! declaration of the name before it (a parameter, `let`, `const`, `:=`, an assignment in
//! Python or Ruby, `$x =` in PHP, a typed declaration in Java, C# or C++).

use std::collections::HashMap;

use tree_sitter::Node;

use crate::cols::{to_u32, utf16_col};
use crate::symbols::{text, walk};
use crate::{EngineError, Lang};

/// Nodes that open a function's scope, in every grammar nit reads.
const SCOPES: &[&str] = &[
    "function_declaration",
    "function_definition",
    "function_item",
    "function_expression",
    "function",
    "generator_function_declaration",
    "arrow_function",
    "method_declaration",
    "method_definition",
    "method",
    "singleton_method",
    "constructor_declaration",
    "local_function_statement",
    "func_literal",
    "closure_expression",
    "lambda",
    "lambda_expression",
    "anonymous_function",
    "anonymous_function_creation_expression",
    "test_declaration",
];

/// Python's comprehensions: a scope of their own, whose names (bound by any `for` in it) are
/// read throughout it, the element before them included, and not outside it.
const COMPREHENSIONS: &[&str] = &[
    "list_comprehension",
    "set_comprehension",
    "dictionary_comprehension",
    "generator_expression",
];

/// (parent kind, the field that declares; `None`: any position; [`FIRST`]: its first named
/// child, for a grammar that gives the name no field).
const DECLARES: &[(&str, Option<&str>)] = &[
    ("variable_declaration", Some(FIRST)),
    ("payload", None),
    ("variable_declarator", Some("name")),
    ("required_parameter", Some("pattern")),
    ("optional_parameter", Some("pattern")),
    ("formal_parameters", None),
    ("formal_parameter", Some("name")),
    ("parameter", Some("name")),
    ("parameter", Some("pattern")),
    ("assignment", Some("left")),
    ("parameters", None),
    ("default_parameter", Some("name")),
    ("typed_parameter", None),
    ("typed_default_parameter", Some("name")),
    ("for_statement", Some("left")),
    ("for_in_statement", Some("left")),
    ("method_parameters", None),
    ("short_var_declaration", Some("left")),
    ("var_spec", Some("name")),
    ("parameter_declaration", Some("name")),
    ("parameter_declaration", Some("declarator")),
    ("let_declaration", Some("pattern")),
    ("closure_parameters", None),
    ("init_declarator", Some("declarator")),
    ("declaration", Some("declarator")),
    ("assignment_expression", Some("left")),
    ("simple_parameter", Some("name")),
    ("pair_pattern", Some("value")),
    ("arrow_function", Some("parameter")),
    ("assignment_pattern", Some("left")),
    ("object_assignment_pattern", Some("left")),
    ("catch_clause", Some("parameter")),
    ("lambda_parameters", None),
    ("for_in_clause", Some("left")),
];

/// Not a field: the declaring node's first named child (Zig's `const x = …`).
const FIRST: &str = "<first>";

/// Declarations that hold the code the local is read in (`x => x`, `catch (e) { e }`, a loop's
/// `for (const x of xs) { x }` or Python's `for x in xs: x`): the local starts where its name
/// ends, not where they do.
const AROUND_BODY: &[&str] = &[
    "arrow_function",
    "catch_clause",
    "for_in_statement",
    "for_statement",
];

/// Wrappers between a declared name and the node that declares it: Go's `a, b :=`, PHP's `$`,
/// Python's `a, b =`.
const THROUGH: &[&str] = &[
    "expression_list",
    "variable_name",
    "pattern_list",
    "tuple_pattern",
    "object_pattern",
    "array_pattern",
    "rest_pattern",
];

/// The node that declares `node` as a local, when one does, or where it does: the local is
/// read after it ends. `ancestors`: the nodes around `node`, its parent first.
fn declaring<'t>(
    node: Node<'t>,
    mut ancestors: impl Iterator<Item = Node<'t>>,
) -> Option<Node<'t>> {
    let (mut child, mut parent) = (node, ancestors.next());
    while let Some(p) = parent.filter(|p| THROUGH.contains(&p.kind())) {
        child = p;
        parent = ancestors.next();
    }
    let parent = parent?;
    DECLARES
        .iter()
        .any(|(kind, field)| {
            *kind == parent.kind()
                && field.is_none_or(|f| {
                    let declares = if f == FIRST {
                        parent.named_child(0)
                    } else {
                        parent.child_by_field_name(f)
                    };
                    declares == Some(child)
                })
        })
        .then_some(if AROUND_BODY.contains(&parent.kind()) {
            child
        } else {
            parent
        })
}

/// The names `comprehension` binds, in its `for` clauses.
fn bound(comprehension: Node<'_>) -> Vec<Node<'_>> {
    let mut names = Vec::new();
    let mut cursor = comprehension.walk();
    for clause in comprehension.named_children(&mut cursor) {
        let Some(left) = clause
            .child_by_field_name("left")
            .filter(|_| clause.kind() == "for_in_clause")
        else {
            continue;
        };
        walk(left, |node| {
            if node.kind() == "identifier"
                && declaring(node, std::iter::successors(node.parent(), Node::parent))
                    == Some(clause)
            {
                names.push(node);
            }
            true
        });
    }
    names
}

/// Whether `node` is in `comprehension`'s first iterable (`z` in `[y for y in z]`), which is
/// read in the scope around the comprehension.
fn in_first_iterable(comprehension: Node, node: Node) -> bool {
    let mut cursor = comprehension.walk();
    let first = comprehension
        .named_children(&mut cursor)
        .find(|c| c.kind() == "for_in_clause");
    first
        .and_then(|clause| Some((clause.child_by_field_name("right")?, clause)))
        .is_some_and(|(right, clause)| {
            right.start_byte() <= node.start_byte() && node.end_byte() <= clause.end_byte()
        })
}

/// The locals declared so far in each function of a file read front to back: what tells a
/// local's name from the same name declared elsewhere.
#[derive(Default)]
pub(crate) struct Locals<'s> {
    /// By the function's node and the local's name: where its first declaration there ends.
    declared: HashMap<(usize, &'s str), usize>,
    /// By the comprehension's node: the names it binds.
    comprehensions: HashMap<usize, Vec<&'s str>>,
}

impl<'s> Locals<'s> {
    /// Whether `node` declares a local of the function around it, or names one declared before
    /// it there or in a function around that one (a closure reads its maker's locals). A name
    /// inside its own declaration (`let x = x()`) is not yet the local. `parents`: the nodes
    /// around `node`, the root first.
    pub(crate) fn names_local(&mut self, node: Node, parents: &[Node], source: &'s str) -> bool {
        let variable = match node.kind() {
            // `{ name }` takes a local's value (or, in a pattern, makes the local).
            "identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
            | "shorthand_field_identifier" => true,
            // PHP: only `$name` is a variable; a bare name is a function or a constant.
            "name" => parents.last().is_some_and(|p| p.kind() == "variable_name"),
            _ => false,
        };
        if !variable {
            return false;
        }
        let name = text(node, source);
        // A comprehension's own names, the innermost first, even in a lambda in it; not in its
        // first iterable, which is read around it.
        for &comprehension in parents.iter().rev() {
            if COMPREHENSIONS.contains(&comprehension.kind())
                && !in_first_iterable(comprehension, node)
                && self
                    .comprehensions
                    .entry(comprehension.id())
                    .or_insert_with(|| {
                        bound(comprehension)
                            .into_iter()
                            .map(|n| text(n, source))
                            .collect()
                    })
                    .contains(&name)
            {
                return true;
            }
        }
        let mut scopes = parents.iter().rev().filter(|p| SCOPES.contains(&p.kind()));
        let Some(scope) = scopes.next() else {
            return false;
        };
        if let Some(by) = declaring(node, parents.iter().rev().copied()) {
            let end = by.end_byte();
            self.declared
                .entry((scope.id(), name))
                .and_modify(|at| *at = (*at).min(end))
                .or_insert(end);
            return true;
        }
        let mut scope = Some(scope);
        while let Some(function) = scope {
            if self
                .declared
                .get(&(function.id(), name))
                .is_some_and(|&from| from <= node.start_byte())
            {
                return true;
            }
            // A Rust `fn` inside a function reads none of that function's locals.
            scope = scopes.next().filter(|_| function.kind() != "function_item");
        }
        false
    }
}

/// The innermost function around `row`.
fn scope_at(root: Node, row: usize) -> Option<Node> {
    let mut node = root;
    let mut scope = None;
    'down: loop {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.start_position().row <= row && row <= child.end_position().row {
                if SCOPES.contains(&child.kind()) {
                    scope = Some(child);
                }
                node = child;
                continue 'down;
            }
        }
        return scope;
    }
}

/// The comprehensions in `scope` around `row`, each before those inside it.
fn comprehensions_at(scope: Node, row: usize) -> Vec<Node> {
    let mut found = Vec::new();
    walk(scope, |node| {
        let around = node.start_position().row <= row && row <= node.end_position().row;
        if around && COMPREHENSIONS.contains(&node.kind()) {
            found.push(node);
        }
        around
    });
    found
}

/// The latest declaration of `name` in `scope` before row `before`, outside the functions and
/// comprehensions in it.
fn collect<'t>(scope: Node<'t>, name: &str, before: usize, source: &str) -> Option<Node<'t>> {
    let mut found = None;
    walk(scope, |node| {
        let nested = SCOPES.contains(&node.kind()) || COMPREHENSIONS.contains(&node.kind());
        if (node != scope && nested) || node.start_position().row >= before {
            return false;
        }
        if node.named_child_count() == 0
            && matches!(node.kind(), "identifier" | "name")
            && text(node, source) == name
            && declaring(node, std::iter::successors(node.parent(), Node::parent)).is_some()
        {
            found = Some(node);
        }
        true
    });
    found
}

/// Where `name`, used on 1-based `line`, is declared as a local of the function around it, as
/// (1-based line, UTF-16 column); `None` when it isn't a local there.
///
/// # Errors
/// When the grammar fails to load or the parse is abandoned.
pub fn local_definition(
    source: &str,
    lang: Lang,
    line: u32,
    name: &str,
) -> Result<Option<(u32, u32)>, EngineError> {
    let grammar = crate::lang::grammar(lang)?;
    let tree = crate::lang::parse(grammar, source)?;
    let row = line.saturating_sub(1) as usize;
    let scope = scope_at(tree.root_node(), row);
    let found = comprehensions_at(scope.unwrap_or(tree.root_node()), row)
        .into_iter()
        .rev()
        .find_map(|c| bound(c).into_iter().find(|n| text(*n, source) == name))
        .or_else(|| collect(scope?, name, row, source));
    Ok(found.map(|n| {
        let at = n.start_position();
        (to_u32(at.row + 1), utf16_col(source, n.start_byte(), at))
    }))
}

#[cfg(test)]
mod tests {
    use super::local_definition;
    use crate::Lang;

    #[test]
    fn a_local_is_found_in_its_function_and_nowhere_else() {
        let ts = "import { helper } from \"./a\";\nfunction f(p: number) {\n  const helper = 5;\n  return helper + p;\n}\nhelper();\n";
        assert_eq!(
            local_definition(ts, Lang::TypeScript, 4, "helper").unwrap(),
            Some((3, 8))
        );
        assert_eq!(
            local_definition(ts, Lang::TypeScript, 4, "p").unwrap(),
            Some((2, 11)),
            "a parameter"
        );
        assert_eq!(
            local_definition(ts, Lang::TypeScript, 6, "helper").unwrap(),
            None,
            "module level"
        );
        let go = "package b\nfunc G(p int) int {\n\ta, b := 5, 6\n\treturn a + b\n}\n";
        assert_eq!(
            local_definition(go, Lang::Go, 4, "b").unwrap(),
            Some((3, 4))
        );
        let php = "<?php\nfunction g($p) {\n    $helper = 5;\n    return $helper;\n}\n";
        assert_eq!(
            local_definition(php, Lang::Php, 4, "helper").unwrap(),
            Some((3, 5))
        );
        let py = "def f(p):\n    def inner():\n        x = 1\n    return x\n";
        assert_eq!(
            local_definition(py, Lang::Python, 4, "x").unwrap(),
            None,
            "not from a nested function"
        );
        let zig =
            "fn g() i32 {\n    const x = helper();\n    for (items) |item| {}\n    return x;\n}\n";
        assert_eq!(
            local_definition(zig, Lang::Zig, 4, "x").unwrap(),
            Some((2, 10)),
            "the name a const declares, not the names in its value"
        );
        assert_eq!(local_definition(zig, Lang::Zig, 4, "helper").unwrap(), None);
        let rs = "fn g() -> i32 {\n    let x = 1;\n    let x = x + 1;\n    x\n}\n";
        assert_eq!(
            local_definition(rs, Lang::Rust, 4, "x").unwrap(),
            Some((3, 8)),
            "the latest one"
        );
    }

    #[test]
    fn a_comprehension_name_is_found_in_it_and_nowhere_else() {
        let py = "def f(z):\n    a = [y for y in z]\n    b = [\n        y + 1\n        for y in z\n    ]\n    return y\n";
        let at = |line| local_definition(py, Lang::Python, line, "y").unwrap();
        assert_eq!(at(2), Some((2, 15)));
        assert_eq!(at(4), Some((5, 12)), "a name bound below the element");
        assert_eq!(at(7), None, "not after it");
    }
}
