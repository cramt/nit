//! nit's link to a pull request: its address on its forge, after nit's scheme
//! (`nit://github.com/acme/shop/pull/7`) or nit's server (`/github.com/acme/shop/pull/7`). It
//! opens the review in the folder nit last reviewed that repository in.

/// The pull request a link names: its forge's host, its repository (`acme/shop`) and number.
#[derive(Debug, PartialEq, Eq)]
pub struct PullLink {
    pub host: String,
    pub repo: String,
    pub number: u64,
}

impl PullLink {
    /// From a `nit://` (or a build of your own's `nit-dev://`) link, or a path on nit's server.
    /// What follows the number, GitHub's `/files` or a query, is left out.
    #[must_use]
    pub fn parse(link: &str) -> Option<Self> {
        let rest = ["nit://", "nit-dev://", "/"]
            .iter()
            .find_map(|start| link.strip_prefix(start))?;
        let rest = rest.split(['?', '#']).next()?;
        let mut parts = rest.split('/');
        let (host, owner, repo) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next()? != "pull" {
            return None;
        }
        let number = parts.next()?;
        // A forge's host has a dot, which no page of nit's (`/r/…`, `/api/…`) starts with.
        let named = |s: &str| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        };
        let ok = named(host) && host.contains('.') && named(owner) && named(repo);
        let number = number
            .parse()
            .ok()
            .filter(|_| ok && number.bytes().all(|b| b.is_ascii_digit()))?;
        Some(Self {
            host: host.to_owned(),
            repo: format!("{owner}/{repo}"),
            number,
        })
    }

    /// Where nit's server opens it.
    #[must_use]
    pub fn path(&self) -> String {
        format!("/{}/{}/pull/{}", self.host, self.repo, self.number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_the_pull_request_on_its_forge_whatever_follows_its_number() {
        let pr = PullLink {
            host: "github.com".into(),
            repo: "acme/shop".into(),
            number: 7,
        };
        for link in [
            "nit://github.com/acme/shop/pull/7",
            "nit-dev://github.com/acme/shop/pull/7/files",
            "/github.com/acme/shop/pull/7",
            "/github.com/acme/shop/pull/7/commits?w=1#diff-1",
        ] {
            assert_eq!(PullLink::parse(link).as_ref(), Some(&pr), "{link}");
        }
        assert_eq!(pr.path(), "/github.com/acme/shop/pull/7");
        let enterprise = PullLink::parse("nit://git.acme.dev/team/app.v2/pull/12").unwrap();
        assert_eq!(enterprise.path(), "/git.acme.dev/team/app.v2/pull/12");
    }

    #[test]
    fn anything_else_is_not_a_link_to_a_pull_request() {
        for link in [
            "nit://start",
            "/r/abc/x/pull/7",
            "/github.com/acme/shop/issues/7",
            "/github.com/acme/shop/pull/7x",
            "/github.com/acme/shop/pull/",
            "/github.com/../shop/pull/7",
            "/github.com/acme/sh%2Fop/pull/7",
            "https://github.com/acme/shop/pull/7",
        ] {
            assert_eq!(PullLink::parse(link), None, "{link}");
        }
    }
}
