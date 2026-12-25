//! Questions asked on a removed line. A removed line exists only in the base, which no language
//! server reads. When the change kept the name (the line was edited, or the file still declares or
//! imports it) the question is asked again where the name is now. Otherwise nit reads the base,
//! following its imports through the base; a declaration still in the branch is given where it is
//! now, and one this change removed is given in the base, marked as removed.

use std::collections::HashSet;

use serde_json::{json, Value};

use super::{blocking, Navigator};
use crate::patch::{FileDiff, Kind, Part};
use nit_app::types::Side;

/// A place in the working tree: path, line, column.
pub type Place = (String, u32, u32);

/// Lines that bring names in from another module, in the languages nit reads.
fn is_import(line: &str) -> bool {
    let line = line.trim_start();
    [
        "import ", "import{", "from ", "use ", "using ", "#include", "require", "export ",
    ]
    .iter()
    .any(|k| line.starts_with(k))
}

/// The file of the diff whose base path is `path`.
fn diff_of<'a>(files: &'a [FileDiff], path: &str) -> Option<&'a FileDiff> {
    files
        .iter()
        .find(|f| f.prev_name.as_deref().unwrap_or(&f.name) == path)
}

/// Where line `old` of the base is in the working tree: the one line, when the change kept it;
/// the lines that replaced it, nearest first, when it changed; none when it was only removed.
fn new_lines(file: &FileDiff, old: u32) -> Vec<u32> {
    let shift = |old_at: u32, new_at: u32| i64::from(old) + i64::from(new_at) - i64::from(old_at);
    let (mut o, mut n) = (1, 1);
    for hunk in &file.hunks {
        if old < hunk.deletion_start {
            break;
        }
        (o, n) = (hunk.deletion_start, hunk.addition_start);
        for part in &hunk.parts {
            match *part {
                Part::Context(count) => {
                    if old < o + count {
                        return vec![n + (old - o)];
                    }
                    (o, n) = (o + count, n + count);
                }
                Part::Change(c) => {
                    if old < o + c.deletions {
                        let at = i64::from(old - o);
                        let mut lines: Vec<u32> = (0..c.additions).map(|i| n + i).collect();
                        lines.sort_by_key(|l| (i64::from(*l - n) - at).abs());
                        return lines;
                    }
                    (o, n) = (o + c.deletions, n + c.additions);
                }
            }
        }
    }
    u32::try_from(shift(o, n))
        .ok()
        .filter(|l| *l >= 1)
        .into_iter()
        .collect()
}

/// Extensions tried for a relative import with none, as the languages' resolvers would.
const EXTENSIONS: [&str; 10] = [
    "ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs", "py", "rs",
];

/// `spec` relative to the file `from`, normalised; `None` when it isn't relative.
fn relative_to(from: &str, spec: &str) -> Option<String> {
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for piece in spec.split('/') {
        match piece {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(piece),
        }
    }
    Some(parts.join("/"))
}

impl Navigator {
    /// A relative import of the base followed to a file only the base has (the change deleted
    /// it, so the resolver, which reads the working tree, can't find it).
    async fn through_base_import(
        &self,
        name: &str,
        path: &str,
        here: &super::Parsed,
    ) -> Option<super::Found> {
        let binding = here.import(name)?;
        let base = relative_to(path, &binding.spec)?;
        let mut candidates = vec![base.clone()];
        candidates.extend(EXTENSIONS.iter().map(|e| format!("{base}.{e}")));
        candidates.extend(
            ["ts", "tsx", "js"]
                .iter()
                .map(|e| format!("{base}/index.{e}")),
        );
        for target in candidates {
            if self.source(&target, Side::Deletions).await.is_some() {
                let imported = binding.imported.clone();
                return self
                    .exported_on(target, imported, Side::Deletions, &mut HashSet::new())
                    .await;
            }
        }
        None
    }

    /// Where `name`, at `line` of the base's `path`, stands in the working tree when it is plainly
    /// the same symbol: on the line that replaced that one, declared by the file, or imported by
    /// it. `None` when the change took it away.
    pub async fn new_side_of(
        &self,
        name: &str,
        path: &str,
        line: u32,
        diff: &str,
    ) -> Option<Place> {
        if let Some(found) = self.live(name, path, line, diff).await {
            return Some(found);
        }
        // Still imported: the import is where a language server can be asked about it.
        let new_path = {
            let info = self.diff_info(diff);
            match diff_of(&info.files, path) {
                Some(f) if f.kind == Kind::Deleted => return None,
                Some(f) => f.name.clone(),
                None => path.to_owned(),
            }
        };
        let file = self.parsed(&new_path, Side::Additions).await?;
        file.import(name)?;
        let lines: Vec<u32> = file
            .source
            .split('\n')
            .enumerate()
            .filter(|(_, text)| is_import(text) && text.contains(name))
            .filter_map(|(i, _)| u32::try_from(i + 1).ok())
            .collect();
        for at in lines {
            if let Some(col) = self.column_of(&new_path, Side::Additions, at, name).await {
                return Some((new_path, at, col));
            }
        }
        None
    }

    /// Where a place of the base, at `line` of `path` where `name` is, stands in the working tree:
    /// the same line if the change kept it, a line that replaced it and still has the name, or
    /// else the file's own declaration of the name. `None` when the change removed it.
    async fn live(&self, name: &str, path: &str, line: u32, diff: &str) -> Option<Place> {
        let (new_path, candidates) = {
            let info = self.diff_info(diff);
            match diff_of(&info.files, path) {
                None => (path.to_owned(), vec![line]),
                Some(f) if f.kind == Kind::Deleted => return None,
                Some(f) => (f.name.clone(), new_lines(f, line)),
            }
        };
        for at in candidates {
            if let Some(col) = self.column_of(&new_path, Side::Additions, at, name).await {
                return Some((new_path, at, col));
            }
        }
        let file = self.parsed(&new_path, Side::Additions).await?;
        let sym = file.symbols.iter().find(|s| s.name == name)?;
        Some((new_path, sym.name_line, sym.name_col))
    }

    /// nit's own definition of `name` on a removed line, read in the base and following the base's
    /// imports. A declaration still in the branch is given where it is now; one this change removed
    /// is given in the base with `side: "deletions"` and `removed: true`.
    pub async fn base_definition(&self, name: &str, path: &str, line: u32, diff: &str) -> Value {
        let info = self.diff_info(diff);
        // Declarations in the base: (path, name line, location there).
        let mut found: Vec<(String, u32, Value)> = Vec::new();
        if let Some(here) = self.parsed(path, Side::Deletions).await {
            let (source, lang, wanted) = (here.source.clone(), here.lang, name.to_owned());
            if let Ok(Some((at, col))) =
                blocking(move || nit_core::local_definition(&source, lang, line, &wanted)).await
            {
                let text = here
                    .source
                    .split('\n')
                    .nth(at.saturating_sub(1) as usize)
                    .unwrap_or("");
                found.push((
                    path.to_owned(),
                    at,
                    json!(info.location(path, at, col, text)),
                ));
            }
            if found.is_empty() {
                let via = match self
                    .through_imports(name, path, Side::Deletions, line)
                    .await
                {
                    Some(via) => Some(via),
                    None => self.through_base_import(name, path, &here).await,
                };
                if let Some(via) = via {
                    let loc = info.definition(&via.path, &via.sym, &via.file.source);
                    found.push((via.path.clone(), via.sym.name_line, json!(loc)));
                }
            }
            if found.is_empty() {
                for sym in here.symbols.iter().filter(|s| s.name == name) {
                    let loc = info.definition(path, sym, &here.source);
                    found.push((path.to_owned(), sym.name_line, json!(loc)));
                }
            }
        }
        if found.is_empty() {
            // Not declared or imported in the base file: a name of the package, the module or the
            // language, looked for in the working tree as anywhere else.
            return self
                .definition(name, path, Side::Deletions, line, diff)
                .await;
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (at_path, at_line, mut base) in found {
            let loc = if let Some((now, now_line, now_col)) =
                self.live(name, &at_path, at_line, diff).await
            {
                let Some(file) = self.parsed(&now, Side::Additions).await else {
                    continue;
                };
                let text = file
                    .source
                    .split('\n')
                    .nth(now_line.saturating_sub(1) as usize);
                let declared = file
                    .symbols
                    .iter()
                    .find(|s| s.name == name && s.name_line == now_line);
                match declared {
                    Some(sym) => json!(info.definition(&now, sym, &file.source)),
                    None => json!(info.location(&now, now_line, now_col, text.unwrap_or(""))),
                }
            } else {
                if let Some(obj) = base.as_object_mut() {
                    obj.insert("side".into(), json!("deletions"));
                    obj.insert("removed".into(), json!(true));
                }
                base
            };
            if seen.insert((loc["path"].to_string(), loc["line"].to_string())) {
                out.push(loc);
            }
        }
        Value::Array(out)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use serde_json::Value;

    use super::super::Navigator;
    use nit_app::types::Side;

    /// A repo whose base commit has `before` and whose working tree has `after` (`None` deletes).
    async fn changed(
        before: &[(&str, &str)],
        after: &[(&str, Option<&str>)],
    ) -> (tempfile::TempDir, Navigator, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        let write = |path: &str, text: &str| {
            let p = root.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        git(&["init", "-q", "-b", "main"]);
        for (path, text) in before {
            write(path, text);
        }
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        for (path, text) in after {
            match text {
                Some(text) => write(path, text),
                None => std::fs::remove_file(root.join(path)).unwrap(),
            }
        }
        let out = Command::new("git")
            .args(["diff", "--no-color", "--no-ext-diff", "HEAD"])
            .current_dir(root)
            .output()
            .unwrap();
        let patch = String::from_utf8(out.stdout).unwrap();
        let nav = Navigator::open(Path::new(root), "HEAD").await.unwrap();
        (dir, nav, patch)
    }

    fn at(l: &Value) -> String {
        format!("{}:{}", l["path"].as_str().unwrap(), l["line"])
    }

    const PRICES: &str = "export function price(qty: number) {\n  return qty * 2;\n}\n\nexport function discount(qty: number) {\n  return qty > 10 ? 0.1 : 0;\n}\n";

    #[tokio::test]
    async fn an_edited_line_finds_its_name_again_on_the_new_side() {
        let (_d, nav, patch) = changed(
            &[("prices.ts", PRICES), ("cart.ts", "import { price } from \"./prices\";\n\nexport const total = price(1);\n")],
            &[("cart.ts", Some("import { price } from \"./prices\";\n\nexport const total = price(1) + price(2);\n"))],
        )
        .await;
        // `price` on removed line 3 of cart.ts is the one on the line that replaced it.
        assert_eq!(
            nav.new_side_of("price", "cart.ts", 3, &patch).await,
            Some(("cart.ts".into(), 3, 21))
        );
        // And the definition the base gives is the live one.
        let d = nav.base_definition("price", "cart.ts", 3, &patch).await;
        assert_eq!(
            d.as_array().unwrap().iter().map(at).collect::<Vec<_>>(),
            ["prices.ts:1"]
        );
        assert_eq!(d[0]["removed"], Value::Null);
    }

    #[tokio::test]
    async fn a_deleted_function_is_given_in_the_base_and_marked_removed() {
        let without = "export function price(qty: number) {\n  return qty * 2;\n}\n";
        let (_d, nav, patch) = changed(
            &[
                ("prices.ts", PRICES),
                (
                    "cart.ts",
                    "import { discount } from \"./prices\";\n\nexport const off = discount(20);\n",
                ),
            ],
            &[
                ("prices.ts", Some(without)),
                (
                    "cart.ts",
                    Some("import { price } from \"./prices\";\n\nexport const off = price(20);\n"),
                ),
            ],
        )
        .await;
        // The name is gone from the file: nothing to ask a language server.
        assert_eq!(
            nav.new_side_of("discount", "cart.ts", 3, &patch).await,
            None
        );
        let d = nav.base_definition("discount", "cart.ts", 3, &patch).await;
        assert_eq!(
            d.as_array().unwrap().iter().map(at).collect::<Vec<_>>(),
            ["prices.ts:5"]
        );
        assert_eq!(
            (&d[0]["side"], &d[0]["removed"]),
            (&"deletions".into(), &true.into())
        );
        // On the removed declaration itself, the same.
        let here = nav
            .base_definition("discount", "prices.ts", 5, &patch)
            .await;
        assert_eq!(at(&here[0]), "prices.ts:5");
        assert_eq!(here[0]["removed"], true);
    }

    #[tokio::test]
    async fn a_deleted_file_is_read_in_the_base() {
        let (_d, nav, patch) = changed(
            &[
                ("prices.ts", PRICES),
                (
                    "cart.ts",
                    "import { price } from \"./prices\";\n\nexport const total = price(1);\n",
                ),
            ],
            &[("prices.ts", None)],
        )
        .await;
        assert_eq!(nav.new_side_of("price", "prices.ts", 1, &patch).await, None);
        let d = nav.base_definition("price", "prices.ts", 2, &patch).await;
        assert_eq!(at(&d[0]), "prices.ts:1");
        assert_eq!(d[0]["removed"], true);
        // From a file that imported it, through the base's import of the deleted file.
        let d = nav.base_definition("price", "cart.ts", 3, &patch).await;
        assert_eq!(at(&d[0]), "prices.ts:1");
        assert_eq!(d[0]["removed"], true);
        // Its uses that remain are the working tree's: cart.ts still calls price.
        let refs = nav.references("price", &patch).await;
        let places: Vec<String> = ["changed", "untouched"]
            .iter()
            .flat_map(|k| {
                refs[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(at)
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(places.contains(&"cart.ts:3".to_owned()), "{refs}");
    }

    #[tokio::test]
    async fn a_local_on_a_removed_line_is_found_where_it_still_is() {
        let before =
            "export function f(qty: number) {\n  const n = qty + 1;\n  log(n);\n  return n;\n}\n";
        let after = "export function f(qty: number) {\n  const n = qty + 1;\n  return n;\n}\n";
        let (_d, nav, patch) = changed(&[("f.ts", before)], &[("f.ts", Some(after))]).await;
        // `n` on removed line 3: declared on line 2, which the change kept.
        let d = nav.base_definition("n", "f.ts", 3, &patch).await;
        assert_eq!(at(&d[0]), "f.ts:2");
        assert_eq!(d[0]["removed"], Value::Null);
        let _ = Side::Additions;
    }
}
