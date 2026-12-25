//! Imports under another name in languages without JavaScript's module shape: Rust's `use a::b
//! as c`, Python's `from m import b as c`, C#'s `using C = N.B;`, PHP's `use N\B as C` and
//! Zig's `const c = a.b;` outside a function. Each is (local name, the name it stands for).

use tree_sitter::Node;

use crate::symbols::{text, walk};
use crate::Lang;

/// The last name in a path: `b` in `a::b`, `N.B` or `N\B`.
fn last_name(node: Node, source: &str) -> Option<String> {
    if let Some(name) = node.child_by_field_name("name") {
        return last_name(name, source);
    }
    if node.named_child_count() == 0 {
        return Some(text(node, source).to_owned()).filter(|s| !s.is_empty());
    }
    let last = node.named_child(node.named_child_count().checked_sub(1)?)?;
    last_name(last, source)
}

fn alias(node: Node, lang: Lang, source: &str, out: &mut Vec<(String, String)>) {
    let pair = match (lang, node.kind()) {
        (Lang::Rust, "use_as_clause") | (Lang::Php, "namespace_use_clause") => {
            node.child_by_field_name("alias").zip(match lang {
                Lang::Rust => node.child_by_field_name("path"),
                _ => node.named_child(0),
            })
        }
        (Lang::Python, "aliased_import") => node
            .child_by_field_name("alias")
            .zip(node.child_by_field_name("name")),
        (Lang::CSharp, "using_directive") => {
            let name = node.child_by_field_name("name");
            let mut cursor = node.walk();
            let target = node.named_children(&mut cursor).find(|c| name != Some(*c));
            name.zip(target)
        }
        // A file's or a type's own constant that names another's declaration; in a function it
        // is a local.
        (Lang::Zig, "variable_declaration")
            if node.parent().is_some_and(|p| {
                matches!(
                    p.kind(),
                    "source_file"
                        | "struct_declaration"
                        | "union_declaration"
                        | "enum_declaration"
                        | "opaque_declaration"
                )
            }) =>
        {
            let value = node
                .named_child_count()
                .checked_sub(1)
                .and_then(|last| node.named_child(last));
            let member = value
                .filter(|v| v.kind() == "field_expression")
                .and_then(|v| v.child_by_field_name("member"));
            node.named_child(0).zip(member)
        }
        _ => None,
    };
    if let Some((local, target)) = pair {
        if let Some(target) = last_name(target, source) {
            out.push((text(local, source).to_owned(), target));
        }
    }
}

/// Every (local, original) pair the file imports under another name.
#[must_use]
pub fn aliases(root: Node, lang: Lang, source: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if matches!(
        lang,
        Lang::Rust | Lang::Python | Lang::CSharp | Lang::Php | Lang::Zig
    ) {
        walk(root, |node| {
            alias(node, lang, source, &mut out);
            true
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::{analyze, Lang};

    fn of(lang: Lang, src: &str) -> Vec<(String, String)> {
        analyze(src, lang).unwrap().aliases
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect()
    }

    #[test]
    fn an_import_under_another_name_points_at_the_original() {
        assert_eq!(
            of(
                Lang::Rust,
                "use crate::a::{helper, other as renamed};\nuse x::y as z;\nuse w as v;\n"
            ),
            pairs(&[("renamed", "other"), ("z", "y"), ("v", "w")])
        );
        assert_eq!(
            of(
                Lang::Python,
                "from pkg.a import helper, other as renamed\nimport os.path as p\n"
            ),
            pairs(&[("renamed", "other"), ("p", "path")])
        );
        assert_eq!(
            of(
                Lang::CSharp,
                "using Renamed = P.Helpers;\nusing static P.Helpers;\nusing Short = Box;\n"
            ),
            pairs(&[("Renamed", "Helpers"), ("Short", "Box")])
        );
        assert_eq!(
            of(
                Lang::Php,
                "<?php\nuse function P\\other as renamed;\nuse P\\Box as B;\nuse P\\Plain;\n"
            ),
            pairs(&[("renamed", "other"), ("B", "Box")])
        );
        assert_eq!(of(Lang::Go, "package a\nimport al \"x/y\"\n"), pairs(&[]));
        let zig = "const a = @import(\"a.zig\");\nconst renamed = a.other;\nfn f() void {\n    const local = a.x;\n}\n";
        assert_eq!(of(Lang::Zig, zig), pairs(&[("renamed", "other")]));
    }
}
