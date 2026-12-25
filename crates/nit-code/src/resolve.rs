//! Import specifiers resolved to files, for go to definition through imports: relative paths,
//! tsconfig "paths" (the nearest tsconfig to the importing file, with "extends"), package
//! "exports" and "imports", and workspace packages linked into `node_modules`, by
//! `oxc_resolver`. A compiled dependency then maps to its type declarations.

use std::path::{Path, PathBuf};

use oxc_resolver::{ResolveOptions, Resolver, TsconfigDiscovery};
use serde_json::Value;

const COMPILED_JS: [&str; 6] = [".js", ".jsx", ".mjs", ".mjsx", ".cjs", ".cjsx"];

/// How nit reads imports: Bun's extensions and conditions, so it agrees with the runtime most of
/// these projects use, and TypeScript's `./a.js` naming `./a.ts`. A project's tsconfig can stop
/// every import resolving when it extends a package that isn't installed (a fresh worktree), so a
/// second resolver that ignores tsconfig answers when the first cannot.
pub struct Imports {
    with_tsconfig: Resolver,
    without: Resolver,
}

impl Imports {
    #[must_use]
    pub fn new() -> Self {
        let list = |items: &[&str]| items.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
        let options = ResolveOptions {
            extensions: list(&[".tsx", ".jsx", ".ts", ".mjs", ".js", ".cjs", ".json"]),
            extension_alias: vec![
                (".js".into(), list(&[".ts", ".tsx", ".js"])),
                (".jsx".into(), list(&[".tsx", ".jsx"])),
                (".mjs".into(), list(&[".mts", ".mjs"])),
                (".cjs".into(), list(&[".cts", ".cjs"])),
            ],
            condition_names: list(&[
                "bun", "import", "node", "module", "require", "default", "types",
            ]),
            main_fields: list(&["module", "main"]),
            ..ResolveOptions::default()
        };
        let without = Resolver::new(options);
        let with_tsconfig = without.clone_with_options(ResolveOptions {
            tsconfig: Some(TsconfigDiscovery::Auto),
            ..without.options().clone()
        });
        Self {
            with_tsconfig,
            without,
        }
    }

    /// The real path of the file `spec` names when imported from the file `from`. A compiled
    /// JavaScript file is swapped for its declarations where it has them.
    #[must_use]
    pub fn resolve(&self, spec: &str, from: &Path) -> Option<PathBuf> {
        let found = self
            .with_tsconfig
            .resolve_file(from, spec)
            .or_else(|_| self.without.resolve_file(from, spec))
            .ok()?
            .into_path_buf();
        let target = std::fs::canonicalize(found).ok()?;
        Some(types_for(&target).unwrap_or(target))
    }

    /// Forgets what both saw of the file system: the tree has changed.
    pub fn clear(&self) {
        self.with_tsconfig.clear_cache();
        self.without.clear_cache();
    }
}

impl Default for Imports {
    fn default() -> Self {
        Self::new()
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// For a compiled dependency file, its type declarations: a sibling .d.ts, or the package's
/// "types".
fn types_for(js: &Path) -> Option<PathBuf> {
    let name = js.to_str()?;
    let ext = COMPILED_JS.iter().find(|e| name.ends_with(*e))?;
    let stem = &name[..name.len() - ext.len()];
    let mut siblings = vec![format!("{stem}.d.ts")];
    siblings.extend(name.strip_suffix(".mjs").map(|s| format!("{s}.d.mts")));
    siblings.extend(name.strip_suffix(".cjs").map(|s| format!("{s}.d.cts")));
    if let Some(found) = siblings.into_iter().map(PathBuf::from).find(|p| p.exists()) {
        return Some(found);
    }
    // The nearest package.json decides, not the filesystem root's.
    let dir = js
        .ancestors()
        .skip(1)
        .filter(|d| d.parent().is_some())
        .find(|d| d.join("package.json").exists())?;
    let json = read_json(&dir.join("package.json"))?;
    let types = json
        .get("types")
        .or_else(|| json.get("typings"))?
        .as_str()?;
    Some(dir.join(types)).filter(|p| p.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(spec: &str, from: &Path) -> Option<PathBuf> {
        Imports::new().resolve(spec, from)
    }

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, text) in files {
            let p = root.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    #[test]
    fn packages_resolve_by_exports_and_land_on_their_declarations() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        write(
            &root,
            &[
                ("node_modules/lib/package.json", r#"{"exports": {".": {"import": "./dist/index.js"}, "./sub/*": "./dist/sub/*.js"}}"#),
                ("node_modules/lib/dist/index.js", ""),
                ("node_modules/lib/dist/index.d.ts", ""),
                ("node_modules/lib/dist/sub/a.js", ""),
                ("node_modules/old/package.json", r#"{"main": "lib/main.js", "types": "types/main.d.ts"}"#),
                ("node_modules/old/lib/main.js", ""),
                ("node_modules/old/types/main.d.ts", ""),
                ("src/a.ts", ""),
                // A tsconfig with comments and trailing commas, as they are written.
                ("tsconfig.json", "{\n  // aliases\n  \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"], }, },\n}"),
            ],
        );
        let from = root.join("src/index.ts");
        assert_eq!(
            resolve("lib", &from),
            Some(root.join("node_modules/lib/dist/index.d.ts"))
        );
        assert_eq!(
            resolve("lib/sub/a", &from),
            Some(root.join("node_modules/lib/dist/sub/a.js"))
        );
        assert_eq!(resolve("lib/missing", &from), None);
        assert_eq!(
            resolve("old", &from),
            Some(root.join("node_modules/old/types/main.d.ts"))
        );
        assert_eq!(resolve("@/a", &from), Some(root.join("src/a.ts")));
        assert_eq!(resolve("./a.js", &from), Some(root.join("src/a.ts")));
        assert_eq!(resolve("node:fs", &from), None);
    }

    #[test]
    fn tsconfig_extends_paths_and_the_nearest_project_in_a_monorepo() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        write(
            &root,
            &[
                (
                    "tsconfig.base.json",
                    r#"{"compilerOptions": {"baseUrl": ".", "paths": {"@shared/*": ["packages/shared/src/*"]}}}"#,
                ),
                ("packages/shared/src/money.ts", ""),
                (
                    "packages/app/tsconfig.json",
                    r#"{"extends": "../../tsconfig.base.json", "compilerOptions": {"baseUrl": ".", "paths": {"~/*": ["./src/*"], "@shared/*": ["../shared/src/*"]}}}"#,
                ),
                ("packages/app/src/routes/home.ts", ""),
                ("packages/app/src/index.ts", ""),
                (
                    "packages/web/tsconfig.json",
                    r#"{"compilerOptions": {"paths": {"~/*": ["./app/*"]}}}"#,
                ),
                ("packages/web/app/home.ts", ""),
                ("packages/web/app/index.ts", ""),
            ],
        );
        let app = root.join("packages/app/src/index.ts");
        let web = root.join("packages/web/app/index.ts");
        assert_eq!(
            resolve("~/routes/home", &app),
            Some(root.join("packages/app/src/routes/home.ts"))
        );
        assert_eq!(
            resolve("~/home", &web),
            Some(root.join("packages/web/app/home.ts")),
            "each package's own tsconfig"
        );
        assert_eq!(
            resolve("@shared/money", &app),
            Some(root.join("packages/shared/src/money.ts"))
        );
    }

    #[test]
    fn exports_conditions_workspace_links_and_package_imports() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        write(
            &root,
            &[
                (
                    "node_modules/esm/package.json",
                    r#"{"exports": {".": {"import": {"types": "./dist/index.d.mts", "default": "./dist/index.mjs"}, "require": "./dist/index.cjs"}}}"#,
                ),
                ("node_modules/esm/dist/index.mjs", ""),
                ("node_modules/esm/dist/index.d.mts", ""),
                ("node_modules/esm/dist/index.cjs", ""),
                (
                    "packages/ui/package.json",
                    r#"{"name": "@acme/ui", "exports": {".": "./src/index.ts", "./button": "./src/button.tsx"}}"#,
                ),
                ("packages/ui/src/index.ts", ""),
                ("packages/ui/src/button.tsx", ""),
                (
                    "package.json",
                    r##"{"name": "app", "imports": {"#db/*": "./src/db/*.ts"}}"##,
                ),
                ("src/db/users.ts", ""),
                ("src/index.ts", ""),
            ],
        );
        std::fs::create_dir_all(root.join("node_modules/@acme")).unwrap();
        std::os::unix::fs::symlink(root.join("packages/ui"), root.join("node_modules/@acme/ui"))
            .unwrap();
        let from = root.join("src/index.ts");
        assert_eq!(
            resolve("esm", &from),
            Some(root.join("node_modules/esm/dist/index.d.mts"))
        );
        assert_eq!(
            resolve("@acme/ui", &from),
            Some(root.join("packages/ui/src/index.ts")),
            "a workspace package, by its real path"
        );
        assert_eq!(
            resolve("@acme/ui/button", &from),
            Some(root.join("packages/ui/src/button.tsx"))
        );
        assert_eq!(
            resolve("#db/users", &from),
            Some(root.join("src/db/users.ts"))
        );
    }

    #[test]
    fn a_tsconfig_extending_a_package_not_installed_still_resolves_relative_imports() {
        // A fresh worktree (a pull request nit checked out) has no node_modules yet.
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        write(
            &root,
            &[
                (
                    "packages/jobs/tsconfig.json",
                    r#"{"extends": "@acme/config/tsconfig/base.json", "compilerOptions": {"allowImportingTsExtensions": true}}"#,
                ),
                ("packages/jobs/src/db.ts", ""),
                ("packages/jobs/src/types.ts", ""),
                ("packages/jobs/src/tasks/export.ts", ""),
            ],
        );
        let from = root.join("packages/jobs/src/tasks/export.ts");
        assert_eq!(
            resolve("../db", &from),
            Some(root.join("packages/jobs/src/db.ts"))
        );
        assert_eq!(
            resolve("../types.ts", &from),
            Some(root.join("packages/jobs/src/types.ts"))
        );
    }
}
