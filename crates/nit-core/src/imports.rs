//! What a JavaScript or TypeScript module imports and exports, read from its top-level statements.

use tree_sitter::Node;

use crate::cols::to_u32;
use crate::symbols::text;

/// A local name and where it comes from: a module specifier and the name it has there
/// ("default", "*", or a name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub local: String,
    pub spec: String,
    pub imported: String,
}

/// `export … from "spec"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reexport {
    pub spec: String,
    /// (exported, imported) pairs; `None` for a bare `export *`.
    pub names: Option<Vec<(String, String)>>,
    /// `export * as namespace`.
    pub namespace: Option<String>,
}

/// `export default x` (a local name) or `export default function f` (its name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultExport {
    pub name: Option<String>,
    /// 1-based.
    pub line: u32,
}

/// Lists are in source order and may repeat a key; the last entry for a key is the one in force.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ModuleShape {
    pub imports: Vec<Import>,
    /// (exported, local) from `export { a as b }` without a source.
    pub local_exports: Vec<(String, String)>,
    pub reexports: Vec<Reexport>,
    pub default_export: Option<DefaultExport>,
    /// The lines (1-based, first and last) of each `import` and `export … from` statement.
    pub import_lines: Vec<(u32, u32)>,
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    let all: Vec<Node> = node.children(&mut cursor).collect();
    all.into_iter()
}

fn child_of_kind<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    children(node).find(|c| c.kind() == kind)
}

fn field_text<'a>(node: Node, field: &str, source: &'a str) -> Option<&'a str> {
    node.child_by_field_name(field).map(|n| text(n, source))
}

/// The statement's module specifier without its quotes; an empty one counts as none.
fn spec_of<'a>(statement: Node, source: &'a str) -> Option<&'a str> {
    let quoted = field_text(statement, "source", source)?;
    let mut chars = quoted.chars();
    chars.next();
    chars.next_back();
    Some(chars.as_str()).filter(|spec| !spec.is_empty())
}

/// (alias or name, name) for each `import_specifier` / `export_specifier` under `list`.
fn specifiers<'a, 't: 'a>(
    list: Node<'t>,
    kind: &'static str,
    source: &'a str,
) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
    children(list)
        .filter(move |s| s.kind() == kind)
        .filter_map(move |s| {
            let name = field_text(s, "name", source).filter(|n| !n.is_empty())?;
            Some((field_text(s, "alias", source).unwrap_or(name), name))
        })
}

fn import(shape: &mut ModuleShape, statement: Node, source: &str) {
    let (Some(spec), Some(clause)) = (
        spec_of(statement, source),
        child_of_kind(statement, "import_clause"),
    ) else {
        return; // a side-effect import binds nothing
    };
    let mut bind = |local: &str, imported: &str| {
        shape.imports.push(Import {
            local: local.to_owned(),
            spec: spec.to_owned(),
            imported: imported.to_owned(),
        });
    };
    for part in children(clause) {
        match part.kind() {
            "identifier" => bind(text(part, source), "default"),
            "namespace_import" => {
                if let Some(id) = child_of_kind(part, "identifier") {
                    bind(text(id, source), "*");
                }
            }
            "named_imports" => {
                for (local, name) in specifiers(part, "import_specifier", source) {
                    bind(local, name);
                }
            }
            _ => {}
        }
    }
}

fn export(shape: &mut ModuleShape, statement: Node, source: &str) {
    let clause = child_of_kind(statement, "export_clause");
    let pairs = clause.map(|clause| {
        specifiers(clause, "export_specifier", source)
            .map(|(exported, name)| (exported.to_owned(), name.to_owned()))
            .collect::<Vec<_>>()
    });
    if let Some(spec) = spec_of(statement, source) {
        let namespace = child_of_kind(statement, "namespace_export")
            .and_then(|ns| child_of_kind(ns, "identifier"))
            .map(|id| text(id, source).to_owned());
        shape.reexports.push(Reexport {
            spec: spec.to_owned(),
            // `export * as ns` passes no names through; a bare `export *` passes all of them.
            names: pairs.or_else(|| namespace.as_ref().map(|_| Vec::new())),
            namespace,
        });
        return;
    }
    shape.local_exports.extend(pairs.unwrap_or_default());
    if child_of_kind(statement, "default").is_some() {
        let declared = statement
            .child_by_field_name("declaration")
            .and_then(|d| field_text(d, "name", source));
        let value = statement
            .child_by_field_name("value")
            .filter(|v| v.kind() == "identifier")
            .map(|v| text(v, source));
        shape.default_export = Some(DefaultExport {
            name: declared.or(value).map(str::to_owned),
            line: to_u32(statement.start_position().row + 1),
        });
    }
}

pub(crate) fn module_shape(root: Node, source: &str) -> ModuleShape {
    let mut shape = ModuleShape::default();
    for statement in children(root) {
        let lines = (
            to_u32(statement.start_position().row + 1),
            to_u32(statement.end_position().row + 1),
        );
        match statement.kind() {
            "import_statement" => {
                shape.import_lines.push(lines);
                import(&mut shape, statement, source);
            }
            "export_statement" => {
                if spec_of(statement, source).is_some() {
                    shape.import_lines.push(lines);
                }
                export(&mut shape, statement, source);
            }
            _ => {}
        }
    }
    shape
}
