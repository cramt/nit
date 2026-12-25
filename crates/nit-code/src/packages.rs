//! What a package registry says about a package: npm, crates.io, the Go module proxy, `PyPI`.
//!
//! Asked only when a package's card is opened in the page (⌘-click on a dependency or a bare
//! import). The request carries the package's name and nothing else: nothing about the
//! repository, the file or the machine.

use std::sync::LazyLock;
use std::time::Duration;

use serde_json::{json, Value};

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        // crates.io refuses requests without one.
        .user_agent(concat!("nit/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_default()
});

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn link(label: &str, url: impl Into<String>) -> Value {
    json!({"label": label, "url": url.into()})
}

/// A web address a person can open, from what a manifest's repository field holds
/// (`git+https://github.com/a/b.git`, `github:a/b`, `git@github.com:a/b.git`).
fn web(url: &str) -> Option<String> {
    let url = url.trim().trim_start_matches("git+");
    let url = match url.strip_prefix("github:") {
        Some(rest) => format!("https://github.com/{rest}"),
        None => match url.strip_prefix("git@") {
            Some(rest) => format!("https://{}", rest.replacen(':', "/", 1)),
            None => url.replacen("git://", "https://", 1),
        },
    };
    let url = url.trim_end_matches(".git").to_owned();
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

/// An exact version ("1.2.3", "v1.8.0", "==2.31.0"), as opposed to a range; without its prefix.
fn exact(spec: &str) -> Option<&str> {
    let v = spec.trim().trim_start_matches('=').trim();
    let digits = v.strip_prefix('v').unwrap_or(v);
    let ok = digits.split('.').count() >= 2
        && digits.starts_with(|c: char| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c));
    ok.then_some(v)
}

fn npm(name: &str, spec: &str, doc: &Value) -> Value {
    let version = text(doc, "version");
    let at = exact(spec).map(str::to_owned).or_else(|| version.clone());
    let mut links = vec![link(
        "npmx",
        at.map_or_else(
            || format!("https://npmx.dev/package/{name}"),
            |v| format!("https://npmx.dev/package/{name}/v/{v}"),
        ),
    )];
    let repo = doc.get("repository").and_then(|r| {
        r.as_str()
            .map(str::to_owned)
            .or_else(|| text(r, "url"))
            .and_then(|u| web(&u))
    });
    if let Some(repo) = &repo {
        links.push(link("Repository", repo));
    }
    if let Some(home) = text(doc, "homepage").filter(|h| Some(h) != repo.as_ref()) {
        links.push(link("Homepage", home));
    }
    json!({
        "latest": version,
        "description": text(doc, "description"),
        "license": text(doc, "license"),
        "deprecated": text(doc, "deprecated"),
        "links": links,
    })
}

fn cargo(name: &str, spec: &str, doc: &Value) -> Value {
    let krate = &doc["crate"];
    let latest = text(krate, "max_stable_version").or_else(|| text(krate, "max_version"));
    let at = exact(spec).map(str::to_owned).or_else(|| latest.clone());
    let v = at.as_deref().unwrap_or("latest");
    let mut links = vec![
        link("crates.io", format!("https://crates.io/crates/{name}")),
        link("docs.rs", format!("https://docs.rs/{name}/{v}")),
    ];
    if let Some(repo) = text(krate, "repository") {
        links.push(link("Repository", repo));
    }
    let newest = doc["versions"]
        .as_array()
        .and_then(|vs| vs.iter().find(|x| text(x, "num") == latest));
    json!({
        "latest": latest,
        "description": text(krate, "description"),
        "license": newest.and_then(|x| text(x, "license")),
        "deprecated": newest
            .filter(|x| x["yanked"] == json!(true))
            .map(|_| "This version was yanked."),
        "links": links,
    })
}

fn pypi(name: &str, spec: &str, doc: &Value) -> Value {
    let info = &doc["info"];
    let latest = text(info, "version");
    let page = exact(spec).map_or_else(
        || format!("https://pypi.org/project/{name}/"),
        |v| format!("https://pypi.org/project/{name}/{v}/"),
    );
    let mut links = vec![link("PyPI", page)];
    let urls = info["project_urls"].as_object();
    let find = |keys: &[&str]| {
        urls?.iter().find_map(|(k, v)| {
            keys.contains(&k.to_lowercase().as_str())
                .then(|| v.as_str())
                .flatten()
        })
    };
    if let Some(repo) = find(&["source", "repository", "source code", "github", "code"]) {
        links.push(link("Repository", repo));
    }
    if let Some(home) = find(&["documentation", "docs", "homepage"]) {
        links.push(link("Docs", home));
    }
    // The old licence field often holds the whole licence text.
    let license = text(info, "license_expression")
        .or_else(|| text(info, "license").filter(|l| l.len() <= 40 && !l.contains('\n')));
    json!({
        "latest": latest,
        "description": text(info, "summary"),
        "license": license,
        "deprecated": (info["yanked"] == json!(true))
            .then(|| text(info, "yanked_reason").unwrap_or_else(|| "This release was yanked.".into())),
        "links": links,
    })
}

/// A module path as the Go proxy wants it: an upper-case letter is `!` and its lower case.
fn go_escaped(module: &str) -> String {
    let mut out = String::with_capacity(module.len());
    for c in module.chars() {
        if c.is_ascii_uppercase() {
            out.push('!');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether this is an ecosystem nit knows and a name its registry could hold: checked before
/// anything is asked, so only a package's name ever reaches a registry's address.
#[must_use]
pub fn valid(eco: &str, name: &str) -> bool {
    let chars = |extra: &str| {
        !name.is_empty()
            && name.len() <= 214
            && !name.contains("..")
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    match eco {
        "npm" => chars("@/._~-") && name.matches('/').count() <= usize::from(name.starts_with('@')),
        "cargo" => chars("_-"),
        "pypi" => chars("._-"),
        "go" => chars("/._~-") && !name.starts_with('/'),
        _ => false,
    }
}

const NO_SUCH_PACKAGE: &str = "The registry has no such package.";

async fn fetch(url: &str) -> Result<Value, String> {
    let res = HTTP
        .get(url)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|_| "The registry couldn't be reached.".to_owned())?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(NO_SUCH_PACKAGE.into());
    }
    if !res.status().is_success() {
        return Err(format!("The registry answered {}.", res.status().as_u16()));
    }
    res.json()
        .await
        .map_err(|_| "The registry's answer couldn't be read.".into())
}

/// The package's card: its latest version, what it is, its licence, and where to read more.
///
/// # Errors
/// With words for the page: an unknown ecosystem or name, or a registry that didn't answer.
pub async fn lookup(eco: &str, name: &str, spec: &str) -> Result<Value, String> {
    if !valid(eco, name) {
        return Err("That isn't a package name.".into());
    }
    let mut card = match eco {
        "npm" => {
            let path = name.replace('/', "%2F");
            let doc = fetch(&format!("https://registry.npmjs.org/{path}/latest")).await?;
            npm(name, spec, &doc)
        }
        "cargo" => cargo(
            name,
            spec,
            &fetch(&format!("https://crates.io/api/v1/crates/{name}")).await?,
        ),
        "pypi" => pypi(
            name,
            spec,
            &fetch(&format!("https://pypi.org/pypi/{name}/json")).await?,
        ),
        _ => {
            // An import names a package inside a module: when the proxy has no such module, try
            // the path's parents. Any other failure (no network, a timeout) is said at once.
            let mut module = name;
            let mut tries = 0;
            let doc = loop {
                let url = format!("https://proxy.golang.org/{}/@latest", go_escaped(module));
                match fetch(&url).await {
                    Ok(doc) => break doc,
                    Err(e) if e != NO_SUCH_PACKAGE => return Err(e),
                    Err(e) => {
                        tries += 1;
                        match module.rsplit_once('/') {
                            Some((parent, _)) if tries < 4 && parent.contains('/') => {
                                module = parent;
                            }
                            _ => return Err(e),
                        }
                    }
                }
            };
            let at = exact(spec).map_or_else(String::new, |v| format!("@{v}"));
            json!({
                "latest": text(&doc, "Version"),
                "description": null,
                "license": null,
                "deprecated": null,
                "links": [link("pkg.go.dev", format!("https://pkg.go.dev/{name}{at}"))],
            })
        }
    };
    // Only web addresses: a registry's homepage or repository field is whatever its author wrote.
    if let Some(links) = card["links"].as_array_mut() {
        links.retain(|l| {
            l["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"))
        });
    }
    card["eco"] = eco.into();
    card["name"] = name.into();
    Ok(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    // `cargo test -p nit --bin nit -- --ignored registries`
    #[tokio::test]
    #[ignore = "asks the real registries"]
    async fn the_real_registries_answer_in_the_shapes_read_here() {
        for (eco, name) in [
            ("npm", "@tanstack/react-query"),
            ("cargo", "serde"),
            ("pypi", "requests"),
            ("go", "golang.org/x/sync/errgroup"),
        ] {
            let card = lookup(eco, name, "").await.unwrap();
            assert!(card["latest"].is_string(), "{eco}: {card}");
            assert!(card["links"][0]["url"].is_string(), "{eco}: {card}");
            if eco != "go" {
                assert!(card["description"].is_string(), "{eco}: {card}");
                assert!(card["license"].is_string(), "{eco}: {card}");
            }
        }
        assert!(lookup("npm", "nit-no-such-package-xyz", "").await.is_err());
    }

    #[test]
    fn names_are_checked_before_anything_is_asked() {
        assert!(valid("npm", "@tanstack/react-query"));
        assert!(valid("npm", "react"));
        assert!(!valid("npm", "react/../../etc"));
        assert!(!valid("npm", "a/b"));
        assert!(valid("cargo", "serde_json"));
        assert!(!valid("cargo", "serde/x"));
        assert!(valid("go", "github.com/spf13/cobra"));
        assert!(!valid("go", "/etc/passwd"));
        assert!(valid("pypi", "ruamel.yaml"));
        assert!(!valid("gems", "rails"));
        assert!(!valid("npm", "a?b=c"));
    }

    #[test]
    fn an_exact_version_links_to_its_page_and_a_range_to_the_latest() {
        let doc = json!({
            "version": "18.3.1", "description": " A library ", "license": "MIT",
            "repository": {"url": "git+https://github.com/facebook/react.git"},
            "homepage": "https://react.dev/",
        });
        let card = npm("react", "^18.2.0", &doc);
        assert_eq!(card["latest"], "18.3.1");
        assert_eq!(card["description"], "A library");
        assert_eq!(
            card["links"][0]["url"],
            "https://npmx.dev/package/react/v/18.3.1"
        );
        assert_eq!(card["links"][1]["url"], "https://github.com/facebook/react");
        assert_eq!(card["links"][2]["label"], "Homepage");
        let card = npm("react", "18.2.0", &doc);
        assert_eq!(
            card["links"][0]["url"],
            "https://npmx.dev/package/react/v/18.2.0"
        );
        assert_eq!(exact("v1.8.0"), Some("v1.8.0"));
        assert_eq!(exact("==2.31.0"), Some("2.31.0"));
        assert_eq!(exact("1"), None);
        assert_eq!(exact(">=2.31,<3"), None);
    }

    #[test]
    fn crates_and_pypi_read_their_own_shapes() {
        let doc = json!({
            "crate": {"max_stable_version": "1.0.219", "description": "A framework", "repository": "https://github.com/serde-rs/serde"},
            "versions": [{"num": "1.0.219", "license": "MIT OR Apache-2.0", "yanked": false}],
        });
        let card = cargo("serde", "1", &doc);
        assert_eq!(card["license"], "MIT OR Apache-2.0");
        assert_eq!(card["links"][1]["url"], "https://docs.rs/serde/1.0.219");
        assert_eq!(card["deprecated"], Value::Null);
        let doc = json!({"info": {
            "version": "2.32.3", "summary": "HTTP for Humans", "license": "Apache-2.0",
            "project_urls": {"Source": "https://github.com/psf/requests", "Documentation": "https://requests.readthedocs.io"},
        }});
        let card = pypi("requests", "==2.31.0", &doc);
        assert_eq!(
            card["links"][0]["url"],
            "https://pypi.org/project/requests/2.31.0/"
        );
        assert_eq!(card["links"][1]["label"], "Repository");
        assert_eq!(card["links"][2]["label"], "Docs");
    }

    #[test]
    fn repository_fields_become_web_addresses_and_go_paths_are_escaped() {
        assert_eq!(web("github:a/b").as_deref(), Some("https://github.com/a/b"));
        assert_eq!(
            web("git@github.com:a/b.git").as_deref(),
            Some("https://github.com/a/b")
        );
        assert_eq!(web("not a url"), None);
        assert_eq!(
            go_escaped("github.com/BurntSushi/toml"),
            "github.com/!burnt!sushi/toml"
        );
    }
}
