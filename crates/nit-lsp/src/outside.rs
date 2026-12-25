//! Which package a file outside the review belongs to, and at which version, read from where
//! each toolchain keeps its packages: cargo's registry and the Rust library, Go's module cache
//! and GOROOT, `node_modules`, Python's site-packages and typeshed, Maven's and Gradle's caches,
//! Ruby's gems, `NuGet`'s packages, Composer's vendor folder, and C/C++ include folders.

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

/// A place outside the review: the package it is in, when the path says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Outside {
    pub package: Option<String>,
    pub version: Option<String>,
}

fn parts(path: &Path) -> Vec<&str> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect()
}

fn found(package: impl Into<String>, version: Option<String>) -> Outside {
    Outside {
        package: Some(package.into()),
        version,
    }
}

/// `serde-1.0.219` is serde at 1.0.219: the first `-` that a semver version follows, so
/// `md-5-0.10.6` is md-5 and `toml_edit-0.25.19+spec-1.1.0` is `toml_edit`.
fn name_version(dir: &str) -> Option<(&str, &str)> {
    let semver = |s: &str| {
        let mut nums = s.splitn(3, '.');
        let digits =
            |n: Option<&str>| n.is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()));
        let (a, b, c) = (nums.next(), nums.next(), nums.next());
        a.is_some_and(|a| !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()))
            && digits(b)
            && digits(c)
    };
    let at = dir
        .match_indices('-')
        .map(|(i, _)| i)
        .find(|i| semver(&dir[i + 1..]))?;
    Some((&dir[..at], &dir[at + 1..]))
}

fn rust(p: &[&str]) -> Option<Outside> {
    // ~/.cargo/registry/src/<index>/<crate>-<version>/…
    if let Some(i) = p.windows(2).position(|w| w == ["registry", "src"]) {
        let (name, version) = name_version(p.get(i + 3)?)?;
        return Some(found(name, Some(version.to_owned())));
    }
    // ~/.cargo/git/checkouts/<name>-<hash>/<rev>/…
    if let Some(i) = p.windows(2).position(|w| w == ["git", "checkouts"]) {
        let dir = p.get(i + 2)?;
        let name = dir.rsplit_once('-').map_or(*dir, |(n, _)| n);
        return Some(found(name, p.get(i + 3).map(|r| (*r).to_owned())));
    }
    // …/toolchains/<toolchain>/lib/rustlib/src/rust/library/<crate>/…
    if let Some(i) = p
        .windows(3)
        .position(|w| w == ["rust", "library", w[2]] && w[0] == "rust")
    {
        let krate = p.get(i + 2)?;
        let version = p
            .iter()
            .position(|s| *s == "toolchains")
            .and_then(|t| p.get(t + 1))
            .and_then(|t| t.split('-').next())
            .map(str::to_owned);
        return Some(found(*krate, version));
    }
    None
}

/// Go escapes capitals in module paths: `!b!urnt!sushi` is `BurntSushi`.
fn unescape_go(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut up = false;
    for c in s.chars() {
        if c == '!' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn go(path: &Path, p: &[&str]) -> Option<Outside> {
    // $GOMODCACHE/<module path>@<version>/…
    if let Some(i) = p.windows(2).position(|w| w == ["pkg", "mod"]) {
        let rest = &p[i + 2..];
        let end = rest.iter().position(|s| s.contains('@'))?;
        let (last, version) = rest[end].split_once('@')?;
        let mut module: Vec<String> = rest[..end].iter().map(|s| unescape_go(s)).collect();
        module.push(unescape_go(last));
        return Some(found(module.join("/"), Some(version.to_owned())));
    }
    // GOROOT/src/<package>/…, GOROOT being the folder with a VERSION file.
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.file_name().is_some_and(|n| n == "src") {
            if let Some(root) = d.parent() {
                if let Ok(v) = std::fs::read_to_string(root.join("VERSION")) {
                    let package = path.parent()?.strip_prefix(d).ok()?.to_str()?.to_owned();
                    let version = v.lines().next().map(str::to_owned);
                    return Some(found(package, version));
                }
            }
        }
        dir = d.parent();
    }
    None
}

fn node(path: &Path, p: &[&str]) -> Option<Outside> {
    let i = p.iter().rposition(|s| *s == "node_modules")?;
    let first = p.get(i + 1)?;
    let package = if first.starts_with('@') {
        format!("{first}/{}", p.get(i + 2)?)
    } else {
        (*first).to_owned()
    };
    // The package's folder: everything up to its name, rebuilt from the path itself.
    let depth = p.len() - (i + 1 + package.matches('/').count() + 1);
    let mut dir = path.parent()?;
    for _ in 1..depth {
        dir = dir.parent()?;
    }
    let version = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|j| j["version"].as_str().map(str::to_owned));
    Some(found(package, version))
}

/// The installed version of `module` in `site`, from its `.dist-info` folder.
fn dist_version(site: &Path, module: &str) -> Option<String> {
    let want = module.to_lowercase().replace('-', "_");
    std::fs::read_dir(site).ok()?.flatten().find_map(|e| {
        let name = e.file_name().to_str()?.to_owned();
        let stem = name.strip_suffix(".dist-info")?;
        let (pkg, version) = stem.rsplit_once('-')?;
        (pkg.to_lowercase().replace('-', "_") == want).then(|| version.to_owned())
    })
}

fn python(path: &Path, p: &[&str]) -> Option<Outside> {
    if let Some(i) = p
        .iter()
        .rposition(|s| *s == "site-packages" || *s == "dist-packages")
    {
        let top = p.get(i + 1)?;
        let module = top
            .strip_suffix(".pyi")
            .or_else(|| top.strip_suffix(".py"))
            .unwrap_or(top);
        let module = module.strip_suffix("-stubs").unwrap_or(module);
        let mut site = path;
        for _ in 0..p.len() - i - 1 {
            site = site.parent()?;
        }
        return Some(found(module, dist_version(site, module)));
    }
    if let Some(i) = p.iter().rposition(|s| *s == "typeshed") {
        let kind = p.get(i + 1)?;
        return Some(if *kind == "stdlib" {
            found("python", None)
        } else {
            found(*p.get(i + 2)?, None)
        });
    }
    // …/lib/python3.12/<module>.py: the standard library.
    let i = p.iter().rposition(|s| s.starts_with("python3"))?;
    (i > 0 && p[i - 1] == "lib")
        .then(|| found("python", p[i].strip_prefix("python").map(str::to_owned)))
}

fn java(p: &[&str]) -> Option<Outside> {
    // ~/.m2/repository/<group as folders>/<artifact>/<version>/<artifact>-<version>.jar
    if let Some(i) = p.windows(2).position(|w| w == [".m2", "repository"]) {
        let rest = &p[i + 2..];
        // The last part is the file (a jar, or a source in one).
        let jar = rest.len().checked_sub(1)?;
        if jar < 3 {
            return None;
        }
        let (group, artifact, version) = (&rest[..jar - 2], rest[jar - 2], rest[jar - 1]);
        return Some(found(
            format!("{}:{artifact}", group.join(".")),
            Some(version.to_owned()),
        ));
    }
    // ~/.gradle/caches/modules-2/files-2.1/<group>/<artifact>/<version>/<hash>/<file>
    let i = p.iter().position(|s| *s == "files-2.1")?;
    let (group, artifact, version) = (p.get(i + 1)?, p.get(i + 2)?, p.get(i + 3)?);
    Some(found(
        format!("{group}:{artifact}"),
        Some((*version).to_owned()),
    ))
}

fn ruby(p: &[&str]) -> Option<Outside> {
    // …/gems/<name>-<version>/…, under a gem home or bundler's vendor/bundle.
    let i = p.iter().rposition(|s| *s == "gems")?;
    let (name, version) = name_version(p.get(i + 1)?)?;
    Some(found(name, Some(version.to_owned())))
}

fn nuget(p: &[&str]) -> Option<Outside> {
    // ~/.nuget/packages/<id>/<version>/…
    let i = p.windows(2).position(|w| w == [".nuget", "packages"])?;
    Some(found(*p.get(i + 2)?, p.get(i + 3).map(|v| (*v).to_owned())))
}

fn composer(path: &Path, p: &[&str]) -> Option<Outside> {
    // vendor/<vendor>/<package>/…, its version in vendor/composer/installed.json.
    let i = p.iter().rposition(|s| *s == "vendor")?;
    let package = format!("{}/{}", p.get(i + 1)?, p.get(i + 2)?);
    if package.starts_with("composer/") || p.len() < i + 4 {
        return None;
    }
    let mut vendor = path;
    for _ in 0..p.len() - i - 1 {
        vendor = vendor.parent()?;
    }
    let version = std::fs::read_to_string(vendor.join("composer/installed.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|j| {
            let list = j.get("packages").unwrap_or(&j).as_array()?.clone();
            list.iter()
                .find(|e| e["name"] == package.as_str())
                .and_then(|e| e["version"].as_str().map(str::to_owned))
        });
    Some(found(package, version))
}

fn c_header(path: &Path, p: &[&str]) -> Option<Outside> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if !matches!(ext, "h" | "hh" | "hpp" | "hxx" | "inc" | "ipp" | "tcc") && !p.contains(&"include")
    {
        return None;
    }
    let dir = path.parent()?.to_str()?;
    Some(found(dir, None))
}

/// The package `path` is in, by its toolchain's layout; nothing known for a path of no shape.
#[must_use]
pub fn package_of(path: &Path) -> Outside {
    let p = parts(path);
    rust(&p)
        .or_else(|| go(path, &p))
        .or_else(|| node(path, &p))
        .or_else(|| python(path, &p))
        .or_else(|| java(&p))
        .or_else(|| nuget(&p))
        .or_else(|| ruby(&p))
        .or_else(|| composer(path, &p))
        .or_else(|| c_header(path, &p))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(root: &Path, rel: &str, body: &str) -> std::path::PathBuf {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        p
    }

    fn is(o: &Outside, package: &str, version: Option<&str>) {
        assert_eq!(o.package.as_deref(), Some(package), "{o:?}");
        assert_eq!(o.version.as_deref(), version, "{o:?}");
    }

    #[test]
    fn rust_crates_and_the_standard_library() {
        is(
            &package_of(Path::new("/h/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde_core-1.0.228/src/ser/mod.rs")),
            "serde_core",
            Some("1.0.228"),
        );
        is(
            &package_of(Path::new(
                "/h/.cargo/registry/src/index.crates.io-x/toml_edit-0.25.19+spec-1.1.0/src/lib.rs",
            )),
            "toml_edit",
            Some("0.25.19+spec-1.1.0"),
        );
        is(
            &package_of(Path::new("/h/.cargo/registry/src/i/md-5-0.10.6/src/lib.rs")),
            "md-5",
            Some("0.10.6"),
        );
        is(
            &package_of(Path::new(
                "/h/.cargo/git/checkouts/zed-5e2b7a1c/0a1b2c3/crates/x.rs",
            )),
            "zed",
            Some("0a1b2c3"),
        );
        is(
            &package_of(Path::new("/h/.rustup/toolchains/1.100.0-aarch64-apple-darwin/lib/rustlib/src/rust/library/core/src/option.rs")),
            "core",
            Some("1.100.0"),
        );
    }

    #[test]
    fn go_modules_and_goroot() {
        is(
            &package_of(Path::new(
                "/h/go/pkg/mod/github.com/!burnt!sushi/toml@v1.4.0/decode.go",
            )),
            "github.com/BurntSushi/toml",
            Some("v1.4.0"),
        );
        let dir = tempfile::tempdir().unwrap();
        at(dir.path(), "go/VERSION", "go1.23.4\ntime 2024\n");
        let f = at(dir.path(), "go/src/net/http/server.go", "");
        is(&package_of(&f), "net/http", Some("go1.23.4"));
    }

    #[test]
    fn node_packages_scoped_or_not_with_their_version() {
        let dir = tempfile::tempdir().unwrap();
        at(
            dir.path(),
            "node_modules/react/package.json",
            r#"{"version":"19.1.0"}"#,
        );
        let f = at(
            dir.path(),
            "node_modules/react/cjs/react.development.js",
            "",
        );
        is(&package_of(&f), "react", Some("19.1.0"));
        at(
            dir.path(),
            "node_modules/@types/node/package.json",
            r#"{"version":"22.0.1"}"#,
        );
        let f = at(dir.path(), "node_modules/@types/node/fs.d.ts", "");
        is(&package_of(&f), "@types/node", Some("22.0.1"));
        // The innermost node_modules wins.
        at(
            dir.path(),
            "node_modules/a/node_modules/b/package.json",
            r#"{"version":"2.0.0"}"#,
        );
        let f = at(dir.path(), "node_modules/a/node_modules/b/index.js", "");
        is(&package_of(&f), "b", Some("2.0.0"));
        at(
            dir.path(),
            "node_modules/typescript/package.json",
            r#"{"version":"5.9.2"}"#,
        );
        let f = at(dir.path(), "node_modules/typescript/lib/lib.dom.d.ts", "");
        is(&package_of(&f), "typescript", Some("5.9.2"));
    }

    #[test]
    fn python_site_packages_typeshed_and_the_standard_library() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(
            dir.path()
                .join("venv/lib/python3.12/site-packages/Requests-2.32.3.dist-info"),
        )
        .unwrap();
        let f = at(
            dir.path(),
            "venv/lib/python3.12/site-packages/requests/api.py",
            "",
        );
        is(&package_of(&f), "requests", Some("2.32.3"));
        is(
            &package_of(Path::new("/x/typeshed/stdlib/os/__init__.pyi")),
            "python",
            None,
        );
        is(
            &package_of(Path::new("/x/typeshed/stubs/requests/requests/api.pyi")),
            "requests",
            None,
        );
        is(
            &package_of(Path::new("/usr/lib/python3.12/json/__init__.py")),
            "python",
            Some("3.12"),
        );
    }

    #[test]
    fn java_ruby_csharp_and_php_packages() {
        is(
            &package_of(Path::new(
                "/h/.m2/repository/com/google/guava/guava/33.0.0-jre/guava-33.0.0-jre-sources.jar",
            )),
            "com.google.guava:guava",
            Some("33.0.0-jre"),
        );
        is(
            &package_of(Path::new("/h/.gradle/caches/modules-2/files-2.1/org.slf4j/slf4j-api/2.0.9/ab12/slf4j-api-2.0.9.jar")),
            "org.slf4j:slf4j-api",
            Some("2.0.9"),
        );
        is(
            &package_of(Path::new("/h/.gem/ruby/3.3.0/gems/rack-3.1.8/lib/rack.rb")),
            "rack",
            Some("3.1.8"),
        );
        is(
            &package_of(Path::new(
                "/h/.nuget/packages/newtonsoft.json/13.0.3/lib/net6.0/x.cs",
            )),
            "newtonsoft.json",
            Some("13.0.3"),
        );
        let dir = tempfile::tempdir().unwrap();
        at(
            dir.path(),
            "vendor/composer/installed.json",
            r#"{"packages":[{"name":"guzzlehttp/guzzle","version":"7.9.2"}]}"#,
        );
        let f = at(dir.path(), "vendor/guzzlehttp/guzzle/src/Client.php", "");
        is(&package_of(&f), "guzzlehttp/guzzle", Some("7.9.2"));
    }

    #[test]
    fn c_headers_are_their_folder_and_other_paths_are_unknown() {
        is(
            &package_of(Path::new("/usr/include/stdio.h")),
            "/usr/include",
            None,
        );
        is(
            &package_of(Path::new("/opt/sdk/usr/include/c++/v1/vector")),
            "/opt/sdk/usr/include/c++/v1",
            None,
        );
        assert_eq!(
            package_of(Path::new("/somewhere/else/file.txt")),
            Outside::default()
        );
    }
}
