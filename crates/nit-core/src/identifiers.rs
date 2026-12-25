//! The identifier index: what `identifierAt`, `identifiersOnLine` and `namespaceOf` read.

use tree_sitter::Node;

use crate::cols::{to_u32, utf16_col};

/// Numbers per identifier: row, column, length, namespace.
pub const FIELDS: usize = 4;

/// Keywords, literals and punctuation aren't identifiers; these leaves are.
pub(crate) fn is_identifier(node: Node) -> bool {
    let kind = node.kind();
    node.child_count() == 0
        && (kind.contains("identifier")
            || matches!(kind, "name" | "constant" | "field" | "property"))
}

/// The bytes of `node` that are a name: without the quotes SQL lets a name be written in
/// (`"invoice"`), which are no part of it.
pub(crate) fn name_bytes(node: Node, source: &str) -> std::ops::Range<usize> {
    let all = node.byte_range();
    let text = source.get(all.clone()).unwrap_or_default();
    let quoted = text.len() > 2
        && ["\"", "`"]
            .iter()
            .any(|q| text.starts_with(q) && text.ends_with(q));
    if quoted {
        all.start + 1..all.end - 1
    } else {
        all
    }
}

/// For the property of `object.property` where the object is a plain identifier: one more than
/// the object's row in `table`. The object was emitted just before, so the search is short.
fn namespace(table: &[u32], parent: Option<Node>, source: &str) -> u32 {
    let object = parent
        .filter(|p| p.kind() == "member_expression")
        .and_then(|p| p.child_by_field_name("object"))
        .filter(|o| o.kind() == "identifier");
    let Some(object) = object else { return 0 };
    let start = object.start_position();
    let at = [
        to_u32(start.row),
        utf16_col(source, object.start_byte(), start),
    ];
    let (rows, _) = table.as_chunks::<FIELDS>();
    let count = rows.len();
    rows.iter()
        .rev()
        .position(|row| row[..2] == at)
        .map_or(0, |back| to_u32(count - back))
}

/// Calls `f` for every identifier in document order, with whether it sits in a `property`
/// field, its ancestors (the root first), and the two siblings before it (the nearest first).
pub(crate) fn each<'t>(
    root: Node<'t>,
    mut f: impl FnMut(Node<'t>, bool, &[Node<'t>], [Option<Node<'t>>; 2]),
) {
    let mut cursor = root.walk();
    // The cursor's ancestors, and the siblings before it at each level: asking a node for its
    // parent or its sibling would search from the root each time.
    let mut parents: Vec<Node> = Vec::new();
    let mut before: Vec<[Option<Node>; 2]> = vec![[None; 2]];
    loop {
        let node = cursor.node();
        if is_identifier(node) {
            let siblings = before.last().copied().unwrap_or_default();
            f(
                node,
                cursor.field_name() == Some("property"),
                &parents,
                siblings,
            );
        } else if cursor.goto_first_child() {
            parents.push(node);
            before.push([None; 2]);
            continue;
        }
        loop {
            let node = cursor.node();
            if cursor.goto_next_sibling() {
                if let Some(at) = before.last_mut() {
                    *at = [Some(node), at[0]];
                }
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
            parents.pop();
            before.pop();
        }
    }
}

pub(crate) fn index(root: Node, source: &str) -> Vec<u32> {
    let mut table = Vec::new();
    each(root, |node, property, parents, _| {
        let (mut start, name) = (node.start_position(), name_bytes(node, source));
        start.column += name.start - node.start_byte();
        let col = utf16_col(source, name.start, start);
        let len = source.get(name).map_or(0, |text| {
            if text.is_ascii() {
                text.len()
            } else {
                text.encode_utf16().count()
            }
        });
        let ns = if property {
            namespace(&table, parents.last().copied(), source)
        } else {
            0
        };
        table.extend([to_u32(start.row), col, to_u32(len), ns]);
    });
    table
}

#[cfg(test)]
mod tests {
    use super::each;
    use crate::Lang;

    #[test]
    fn each_identifier_comes_with_its_parent_and_the_siblings_before_it() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let source = std::fs::read_to_string(&path).unwrap();
            let lang = Lang::from_path(path.to_str().unwrap()).unwrap();
            let tree = crate::lang::parse(crate::lang::grammar(lang).unwrap(), &source).unwrap();
            each(tree.root_node(), |node, _, parents, [one, two]| {
                assert_eq!(parents.last().copied(), node.parent());
                assert_eq!(one, node.prev_sibling());
                assert_eq!(two, one.and_then(|n| n.prev_sibling()));
            });
        }
    }
}
