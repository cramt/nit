//! A dependency's own source, for an agent checking a claim against the code that makes it: the
//! copy the checkout has installed (`node_modules`, the cargo registry, Go's module cache, a
//! virtualenv's site-packages), at the version it uses; else, when you allow it, the package's
//! repository at that version's tag, cloned once into nit's own folder.

use std::path::{Path, PathBuf};

/// Where a package's source is, and how nit came by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub dir: PathBuf,
    pub eco: &'static str,
    pub name: String,
    pub version: String,
    /// Installed in the checkout (or this machine's caches), or fetched by nit.
    pub fetched: bool,
    /// Something to know first: the version is a guess, or the clone isn't at its tag.
    pub note: Option<String>,
}

/// `npm:react@18.3.1`, `cargo:serde`, `go:golang.org/x/sync`, `pypi:requests` or a bare name:
/// (ecosystem, name, version).
#[must_use]
pub fn parse(spec: &str) -> (Option<&'static str>, String, Option<String>) {
    let spec = spec.trim();
    let (eco, rest) = match spec.split_once(':') {
        Some((e, rest)) => match e {
            "npm" => (Some("npm"), rest),
            "cargo" | "crates" | "rust" => (Some("cargo"), rest),
            "go" => (Some("go"), rest),
            "pypi" | "pip" | "python" => (Some("pypi"), rest),
            _ => (None, spec),
        },
        None => (None, spec),
    };
    // `@scope/name@1.2.3`: the version is after the last `@` that isn't the first character.
    match rest.rfind('@').filter(|&at| at > 0) {
        Some(at) => (eco, rest[..at].to_owned(), Some(rest[at + 1..].to_owned())),
        None => (eco, rest.to_owned(), None),
    }
}

/// The ecosystem a bare name most likely belongs to, by the checkout's manifests.
#[must_use]
pub fn guess(root: &Path) -> &'static str {
    let has = |f: &str| root.join(f).exists();
    if has("package.json") {
        "npm"
    } else if has("Cargo.toml") || has("crates/Cargo.toml") {
        "cargo"
    } else if has("go.mod") {
        "go"
    } else if has("pyproject.toml") || has("requirements.txt") || has("setup.py") {
        "pypi"
    } else {
        "npm"
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The version `package.json` at `dir` gives.
fn json_version(dir: &Path) -> Option<String> {
    let doc: serde_json::Value = serde_json::from_str(&read(&dir.join("package.json"))?).ok()?;
    doc["version"].as_str().map(str::to_owned)
}

/// An npm package installed in the checkout: `node_modules/<name>`, or pnpm's store when only a
/// dependency of a dependency has it.
fn npm_installed(root: &Path, name: &str) -> Option<(PathBuf, String)> {
    let direct = root.join("node_modules").join(name);
    if let Some(v) = json_version(&direct) {
        return Some((direct, v));
    }
    let store = root.join("node_modules/.pnpm");
    let prefix = format!("{}@", name.replace('/', "+"));
    let mut found: Vec<PathBuf> = std::fs::read_dir(&store)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix))
        })
        .collect();
    found.sort();
    let dir = found.pop()?.join("node_modules").join(name);
    json_version(&dir).map(|v| (dir, v))
}

/// The version a lockfile pins: `package-lock.json`, `Cargo.lock` (at the root or in `crates/`),
/// `go.mod`.
#[must_use]
pub fn locked(root: &Path, eco: &str, name: &str) -> Option<String> {
    match eco {
        "npm" => {
            let doc: serde_json::Value =
                serde_json::from_str(&read(&root.join("package-lock.json"))?).ok()?;
            doc["packages"][format!("node_modules/{name}")]["version"]
                .as_str()
                .map(str::to_owned)
        }
        "cargo" => ["Cargo.lock", "crates/Cargo.lock"].iter().find_map(|f| {
            let text = read(&root.join(f))?;
            let wanted = format!("name = \"{name}\"");
            let mut lines = text.lines();
            while let Some(line) = lines.next() {
                if line.trim() == wanted {
                    let v = lines.next()?.trim().strip_prefix("version = \"")?;
                    return v.strip_suffix('"').map(str::to_owned);
                }
            }
            None
        }),
        "go" => read(&root.join("go.mod"))?.lines().find_map(|l| {
            let mut words = l.trim().trim_start_matches("require ").split_whitespace();
            (words.next()? == name).then(|| words.next().map(str::to_owned))?
        }),
        _ => None,
    }
}

/// Go's escaping of a module path in its cache: an upper-case letter is `!` and the lower one.
fn go_escaped(path: &str) -> String {
    let mut out = String::new();
    for c in path.chars() {
        if c.is_ascii_uppercase() {
            out.push('!');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// A Python package in a virtualenv of the checkout (`.venv`, `venv`), or `None`.
fn pypi_installed(root: &Path, name: &str) -> Option<(PathBuf, String)> {
    let module = name.to_lowercase().replace('-', "_");
    for venv in [".venv", "venv", "env"] {
        let lib = root.join(venv).join("lib");
        for python in std::fs::read_dir(&lib).into_iter().flatten().flatten() {
            let site = python.path().join("site-packages");
            let dir = site.join(&module);
            if !dir.is_dir() {
                continue;
            }
            let version = std::fs::read_dir(&site)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .find_map(|n| {
                    let rest = n.strip_suffix(".dist-info")?;
                    let (pkg, v) = rest.split_once('-')?;
                    (pkg.to_lowercase().replace('-', "_") == module).then(|| v.to_owned())
                })
                .unwrap_or_default();
            return Some((dir, version));
        }
    }
    None
}

/// Where this machine keeps packages outside the checkout.
pub struct Caches {
    /// Cargo's unpacked crates: `$CARGO_HOME/registry/src`.
    pub cargo: PathBuf,
    /// Go's modules: `$GOMODCACHE`, else `$GOPATH/pkg/mod`.
    pub go: PathBuf,
}

impl Caches {
    /// This machine's, by the tools' own variables, else their defaults under `home`.
    #[must_use]
    pub fn here(home: &Path) -> Self {
        let env_dir = |var: &str, or: PathBuf| std::env::var_os(var).map_or(or, PathBuf::from);
        Self {
            cargo: env_dir("CARGO_HOME", home.join(".cargo")).join("registry/src"),
            go: env_dir(
                "GOMODCACHE",
                env_dir("GOPATH", home.join("go")).join("pkg/mod"),
            ),
        }
    }
}

/// The package as this machine has it installed for the checkout.
#[must_use]
pub fn installed(root: &Path, eco: &'static str, name: &str, caches: &Caches) -> Option<Located> {
    let (dir, version) = match eco {
        "npm" => npm_installed(root, name)?,
        "cargo" => {
            let version = locked(root, eco, name)?;
            let dir = std::fs::read_dir(&caches.cargo)
                .ok()?
                .flatten()
                .map(|index| index.path().join(format!("{name}-{version}")))
                .find(|d| d.is_dir())?;
            (dir, version)
        }
        "go" => {
            let version = locked(root, eco, name)?;
            let dir = caches.go.join(format!("{}@{version}", go_escaped(name)));
            if !dir.is_dir() {
                return None;
            }
            (dir, version)
        }
        "pypi" => pypi_installed(root, name)?,
        _ => return None,
    };
    Some(Located {
        dir,
        eco,
        name: name.to_owned(),
        version,
        fetched: false,
        note: None,
    })
}

/// A repository's address as nit will clone it: https on GitHub, GitLab or Bitbucket, owner and
/// name only. Anything else a registry says is not cloned.
#[must_use]
pub fn repository(url: &str) -> Option<String> {
    let rest = url
        .trim()
        .trim_start_matches("git+")
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("git://"))?;
    let mut parts = rest.split('/');
    let host = parts.next()?;
    if !matches!(host, "github.com" | "gitlab.com" | "bitbucket.org") {
        return None;
    }
    let owner = parts.next()?;
    let repo = parts.next()?.trim_end_matches(".git");
    let ok = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (ok(owner) && ok(repo)).then(|| format!("https://{host}/{owner}/{repo}"))
}

/// The tags a release of `version` is likely under, most likely first.
fn tags(name: &str, version: &str) -> Vec<String> {
    let short = name.rsplit('/').next().unwrap_or(name);
    vec![
        format!("v{version}"),
        version.to_owned(),
        format!("{name}@{version}"),
        format!("{short}@{version}"),
        format!("{short}-v{version}"),
    ]
}

/// The folder a fetched package is kept in, under `cache`.
fn kept(cache: &Path, eco: &str, name: &str, version: &str) -> PathBuf {
    let safe = |s: &str| s.replace(['/', '\\', ':'], "+");
    cache
        .join(eco)
        .join(format!("{}@{}", safe(name), safe(version)))
}

/// The package's repository at `version`'s tag, cloned shallow into `cache` (once: a second ask
/// finds it there). The default branch, said so, when no tag is found.
///
/// # Errors
/// With words for the agent: no repository nit can clone, or git failing to.
pub async fn fetch(
    eco: &'static str,
    name: &str,
    version: &str,
    repo: &str,
    cache: &Path,
) -> Result<Located, String> {
    let dir = kept(cache, eco, name, version);
    let located = |note: Option<String>| Located {
        dir: dir.clone(),
        eco,
        name: name.to_owned(),
        version: version.to_owned(),
        fetched: true,
        note,
    };
    if dir.join(".nit-fetched").exists() {
        let note = read(&dir.join(".nit-fetched")).filter(|n| !n.trim().is_empty());
        return Ok(located(note));
    }
    let parent = dir.parent().ok_or("no folder for it")?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|e| format!("Couldn't make {}: {e}", parent.display()))?;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let target = dir.to_string_lossy().into_owned();
    let clone = |tag: Option<String>| {
        let mut args: Vec<String> = ["clone", "--quiet", "--depth", "1", "--single-branch"]
            .map(str::to_owned)
            .to_vec();
        if let Some(tag) = tag {
            args.extend(["--branch".to_owned(), tag]);
        }
        args.extend([repo.to_owned(), target.clone()]);
        nit_repo::git::run(parent, args)
    };
    let mut note = None;
    let mut done = false;
    for tag in tags(name, version) {
        if clone(Some(tag)).await.is_some_and(|o| o.status.success()) {
            done = true;
            break;
        }
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
    if !done {
        if !clone(None).await.is_some_and(|o| o.status.success()) {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(format!("Couldn't clone {repo}."));
        }
        note = Some(format!(
            "{repo} has no tag for {version}: this is its default branch, which may be newer."
        ));
    }
    let _ = tokio::fs::write(dir.join(".nit-fetched"), note.as_deref().unwrap_or("")).await;
    Ok(located(note))
}

/// The most files a search inside a package reads, and the most lines it lists.
const MOST_FILES: usize = 20_000;
const MOST_HITS: usize = 60;

/// Lines of the package at `dir` that contain `query`, as `path:line  text`: build output and
/// vendored folders left out, a file over a megabyte or not text skipped.
#[must_use]
pub fn search(dir: &Path, query: &str) -> Vec<String> {
    let mut hits = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut files = 0;
    while let Some(folder) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !matches!(
                    name.as_ref(),
                    ".git" | "node_modules" | "target" | "__pycache__"
                ) {
                    stack.push(path);
                }
                continue;
            }
            files += 1;
            if files > MOST_FILES || hits.len() >= MOST_HITS {
                return hits;
            }
            if entry.metadata().map_or(true, |m| m.len() > 1_000_000) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let rel = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .display()
                .to_string();
            for (n, line) in text.lines().enumerate().filter(|(_, l)| l.contains(query)) {
                let line = line.trim();
                let line: String = line.chars().take(200).collect();
                hits.push(format!("{rel}:{}  {line}", n + 1));
                if hits.len() >= MOST_HITS {
                    break;
                }
            }
        }
    }
    hits
}

/// The package's top level: its folders (with `/`) and files.
#[must_use]
pub fn top(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if name == ".git" || name == ".nit-fetched" {
                return None;
            }
            Some(if e.path().is_dir() {
                format!("{name}/")
            } else {
                name
            })
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spec_names_its_ecosystem_name_and_version() {
        assert_eq!(parse("react"), (None, "react".into(), None));
        assert_eq!(
            parse("npm:@scope/pkg@1.2.3"),
            (Some("npm"), "@scope/pkg".into(), Some("1.2.3".into()))
        );
        assert_eq!(parse("@scope/pkg"), (None, "@scope/pkg".into(), None));
        assert_eq!(
            parse("cargo:serde@1.0.200"),
            (Some("cargo"), "serde".into(), Some("1.0.200".into()))
        );
        assert_eq!(parse("go:golang.org/x/sync").0, Some("go"));
    }

    #[test]
    fn only_a_plain_repository_on_a_known_host_is_cloned() {
        assert_eq!(
            repository("git+https://github.com/inngest/inngest-js.git").as_deref(),
            Some("https://github.com/inngest/inngest-js")
        );
        assert_eq!(
            repository("https://github.com/facebook/react/tree/main/packages/react").as_deref(),
            Some("https://github.com/facebook/react")
        );
        assert_eq!(repository("https://evil.example/a/b"), None);
        assert_eq!(repository("file:///etc"), None);
        assert_eq!(repository("https://github.com/a/--upload-pack=x"), None);
    }

    #[test]
    fn installed_packages_are_found_where_their_tools_put_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let home = dir.path().join("home");
        let write = |p: PathBuf, text: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        write(
            root.join("node_modules/react/package.json"),
            r#"{"version":"18.3.1"}"#,
        );
        write(
            root.join("node_modules/.pnpm/@scope+deep@2.0.0/node_modules/@scope/deep/package.json"),
            r#"{"version":"2.0.0"}"#,
        );
        write(
            root.join("Cargo.lock"),
            "[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\n",
        );
        write(
            home.join(".cargo/registry/src/index-abc/serde-1.0.200/src/lib.rs"),
            "pub trait Serialize {}\n",
        );
        write(
            root.join("go.mod"),
            "module x\n\nrequire (\n\tgithub.com/BurntSushi/toml v1.3.2\n)\n",
        );
        write(
            home.join("go/pkg/mod/github.com/!burnt!sushi/toml@v1.3.2/decode.go"),
            "package toml\n",
        );
        write(
            root.join(".venv/lib/python3.12/site-packages/requests/__init__.py"),
            "",
        );
        write(
            root.join(".venv/lib/python3.12/site-packages/requests-2.32.3.dist-info/METADATA"),
            "",
        );

        let caches = Caches {
            cargo: home.join(".cargo/registry/src"),
            go: home.join("go/pkg/mod"),
        };
        let at = |eco, name: &str| installed(&root, eco, name, &caches).map(|l| l.version);
        assert_eq!(at("npm", "react").as_deref(), Some("18.3.1"));
        assert_eq!(at("npm", "@scope/deep").as_deref(), Some("2.0.0"));
        assert_eq!(at("cargo", "serde").as_deref(), Some("1.0.200"));
        assert_eq!(
            at("go", "github.com/BurntSushi/toml").as_deref(),
            Some("v1.3.2")
        );
        assert_eq!(at("pypi", "requests").as_deref(), Some("2.32.3"));
        assert_eq!(at("npm", "absent"), None);

        let serde = installed(&root, "cargo", "serde", &caches).unwrap();
        assert_eq!(
            search(&serde.dir, "Serialize"),
            ["src/lib.rs:1  pub trait Serialize {}"]
        );
        assert_eq!(top(&serde.dir), ["src/"]);
    }

    #[test]
    fn a_lockfile_pins_the_version_a_fetch_asks_for() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package-lock.json"),
            r#"{"packages":{"node_modules/inngest":{"version":"3.21.0"}}}"#,
        )
        .unwrap();
        assert_eq!(
            locked(dir.path(), "npm", "inngest").as_deref(),
            Some("3.21.0")
        );
        assert_eq!(tags("@inngest/sdk", "3.21.0")[2], "@inngest/sdk@3.21.0");
        assert_eq!(
            kept(Path::new("/c"), "npm", "@a/b", "1.0.0"),
            Path::new("/c/npm/@a+b@1.0.0")
        );
    }
}
