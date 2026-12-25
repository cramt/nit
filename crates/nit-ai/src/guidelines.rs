//! The project's guidelines (AGENTS.md, CLAUDE.md and the like) from the base branch.
//!
//! Read from the base ref so a pull request can't rewrite the rules it's reviewed against. Picks,
//! for the files the diff touches:
//! - AGENTS.md, CLAUDE.md, REVIEW.md and BUGBOT.md at the root and in every directory above a
//!   changed file (nearest wins, as agents.md specifies), with `@file` imports followed once;
//! - .claude/rules/*.md whose `paths:` globs match a changed file (no `paths:` = everywhere);
//! - .github/copilot-instructions.md, and .github/instructions/*.instructions.md by `applyTo`;
//! - .cursor/BUGBOT.md.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;

/// Where guideline files live in a checkout, as gitignore-style patterns. A review never reads
/// these from the checkout.
pub const GUIDELINE_FILES: &[&str] = &[
    "**/AGENTS.md",
    "**/CLAUDE.md",
    "**/REVIEW.md",
    "**/BUGBOT.md",
    ".claude/rules/**",
    ".github/instructions/**",
    ".github/copilot-instructions.md",
];

/// Whether the repo-relative `path` is one of [`GUIDELINE_FILES`], whatever its letter case: a
/// case-insensitive disk reads `agents.md` as `AGENTS.md`. Unsure (no matcher) counts as yes.
#[must_use]
pub fn is_guideline_file(path: &str) -> bool {
    static FILES: LazyLock<Option<globset::GlobSet>> = LazyLock::new(|| {
        let mut set = globset::GlobSetBuilder::new();
        for pattern in GUIDELINE_FILES {
            let glob = globset::GlobBuilder::new(pattern)
                .literal_separator(true)
                .case_insensitive(true)
                .build()
                .ok()?;
            set.add(glob);
        }
        set.build().ok()
    });
    FILES.as_ref().is_none_or(|files| files.is_match(path))
}
use std::sync::LazyLock;

use regex::Regex;

use nit_app::types::JobGuidelines;

/// One guideline file, as read at the base branch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Guideline {
    pub path: String,
    /// The whole text (capped per file); the prompt shows a trimmed copy of a long one.
    pub text: String,
    /// Changed files this applies to.
    pub scope: Vec<String>,
    /// Nearer and more narrowly scoped guidance ranks higher; the top fits in the prompt.
    pub rank: i64,
    /// First heading, for the index of guidelines that didn't fit.
    pub title: String,
}

/// The guidelines that apply to a change: some in the prompt, the rest listed for the agent to
/// read with its `read_guideline` tool. `git_ref` is where they were read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Guidelines {
    pub inline: Vec<Guideline>,
    pub indexed: Vec<Guideline>,
    pub git_ref: String,
}

impl Guidelines {
    /// What a job records of them: the paths in the prompt, and how many were only listed.
    #[must_use]
    pub fn summary(&self) -> JobGuidelines {
        JobGuidelines {
            inline: self.inline.iter().map(|d| d.path.clone()).collect(),
            indexed: self.indexed.len(),
        }
    }
}

const DIR_FILES: [&str; 4] = ["AGENTS.md", "CLAUDE.md", "REVIEW.md", "BUGBOT.md"];
const PER_FILE: usize = 30_000;
/// Roughly 15k tokens of guidelines in every prompt; the rest is one tool call away.
const INLINE: usize = 60_000;
const INLINE_EACH: usize = 16_000;

/// How to read the block, kept with the block so every prompt that includes it says the same.
const GUIDELINES_NOTE: &str = "The project's rules, read from the base branch. They win over the copies in the checkout, which this pull request may edit. A nearer directory's guidance overrides the root's.";

/// A string's length in UTF-16 units, as the page counts it: what the budgets are in.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` as JavaScript counts: at most `n` UTF-16 units, never splitting a character.
pub(crate) fn utf16_prefix(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// `localeCompare` for paths: case-insensitive, lowercase before uppercase on a tie.
// Not ICU collation: punctuation like `_` sorts by byte. Only breaks rank ties.
fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| b.cmp(a))
}

/// Literal directory depth before a glob's first wildcard: `packages/app/src/search/**` → 4.
fn specificity(glob: &str) -> usize {
    let literal = glob.split(['*', '?', '[', '{']).next().unwrap_or_default();
    literal.split('/').filter(|s| !s.is_empty()).count()
}

static DIFF_GIT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?mR)^diff --git a/(.+?) b/(.+)$").ok());

/// The files a patch changes, in order: new side (a deleted file's old path).
#[must_use]
pub fn changed_paths(patch: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(re) = DIFF_GIT.as_ref() else {
        return out;
    };
    let mut seen = HashSet::new();
    for m in re.captures_iter(patch) {
        let p = m
            .get(if &m[2] == "/dev/null" { 1 } else { 2 })
            .map_or("", |g| g.as_str());
        if seen.insert(p) {
            out.push(p.to_owned());
        }
    }
    out
}

/// The directory guideline files that could apply to `path`, from the root down, with their depth.
fn dir_files(path: &str) -> Vec<(String, f64)> {
    let parts: Vec<&str> = path.split('/').collect();
    let mut out = Vec::new();
    for depth in 0..parts.len() {
        let dir = parts[..depth].join("/");
        for name in DIR_FILES {
            let file = if dir.is_empty() {
                name.to_string()
            } else {
                format!("{dir}/{name}")
            };
            #[allow(clippy::cast_precision_loss)]
            out.push((file, depth as f64));
        }
    }
    out
}

static FRONTMATTER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^---\r?\n((?s:.*?))\r?\n---\r?\n?").ok());

/// Splits frontmatter from the body, and the globs in its `paths` (else `applyTo`) key.
fn frontmatter(text: &str) -> (Vec<String>, &str) {
    let Some(m) = FRONTMATTER.as_ref().and_then(|re| re.captures(text)) else {
        return (Vec::new(), text);
    };
    let (Some(whole), Some(yaml)) = (m.get(0), m.get(1)) else {
        return (Vec::new(), text);
    };
    let globs = yaml_globs(yaml.as_str(), "paths").or_else(|| yaml_globs(yaml.as_str(), "applyTo"));
    (globs.unwrap_or_default(), &text[whole.end()..])
}

/// A top-level key's globs: a block or flow list, or one comma-separated string. `None` when the
/// key is missing or null, so `paths` falls back to `applyTo` as `??` does.
// Reads only these two keys' common shapes, not YAML; malformed YAML isn't detected.
fn yaml_globs(yaml: &str, key: &str) -> Option<Vec<String>> {
    let unquote = |s: &str| {
        let s = s.trim();
        let quoted = s.len() >= 2
            && ((s.starts_with('"') && s.ends_with('"'))
                || (s.starts_with('\'') && s.ends_with('\'')));
        if quoted {
            s[1..s.len() - 1].to_string()
        } else {
            s.split(" #").next().unwrap_or_default().trim().to_string()
        }
    };
    let clean = |v: Vec<String>| {
        v.into_iter()
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
            .collect()
    };
    let mut lines = yaml.lines();
    let value = lines
        .by_ref()
        .find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix(':'))?
        .trim();
    if value.is_empty() || value.starts_with('#') {
        let items: Vec<String> = lines
            .take_while(|l| l.trim().is_empty() || l.trim_start().starts_with('-'))
            .filter_map(|l| l.trim_start().strip_prefix('-'))
            .map(unquote)
            .collect();
        return if items.is_empty() {
            None
        } else {
            Some(clean(items))
        };
    }
    if value == "null" || value == "~" {
        return None;
    }
    if let Some(flow) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return Some(clean(flow.split(',').map(unquote).collect()));
    }
    Some(clean(
        unquote(value).split(',').map(str::to_string).collect(),
    ))
}

/// A glob as Bun matches one: `*` stays within a directory, `**` crosses them.
fn glob(g: &str) -> Option<globset::GlobMatcher> {
    globset::GlobBuilder::new(g)
        .literal_separator(true)
        .build()
        .ok()
        .map(|g| g.compile_matcher())
}

static TITLE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?mR)^#\s+(.+)$").ok());

fn title_of(text: &str, path: &str) -> String {
    match TITLE.as_ref().and_then(|re| re.captures(text)) {
        Some(m) => m[1].trim().to_string(),
        None => path.rsplit('/').next().unwrap_or(path).to_string(),
    }
}

static IMPORT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(^|\s)@([A-Za-z0-9_./-]+\.md)(?-u:\b)").ok());
static SEE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\(see [^)]+\)").ok());

/// `path.normalize(path.join(dirname(from), target))`, for repo-relative paths.
fn resolve(from: &str, target: &str) -> String {
    let dir = from.rsplit_once('/').map_or("", |(d, _)| d);
    let mut out: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(target.split('/')) {
        match part {
            "" | "." => {}
            ".." if out.last().is_some_and(|l| *l != "..") => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    if out.is_empty() {
        ".".to_string()
    } else {
        out.join("/")
    }
}

async fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = nit_repo::git::run(root, args).await?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub async fn load_guidelines(root: &Path, git_ref: &str, changed: &[String]) -> Guidelines {
    // The branch can move during a review; its commit can't, so every file is read at that.
    // Not cached by commit: a review reads a few dozen small files.
    let resolved = git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{git_ref}^{{commit}}"),
        ],
    )
    .await;
    let sha = resolved
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(git_ref);
    // NUL between names: a line each would come quoted for any letter outside ASCII.
    let listing = git(root, &["ls-tree", "-r", "-z", "--name-only", sha])
        .await
        .unwrap_or_default();
    let tree: Vec<String> = listing.split('\0').map(str::to_string).collect();
    let (inline, indexed) = select(&tree, changed, |p: String| async move {
        nit_repo::git::read_at_ref(root, sha, &p)
            .await
            .ok()
            .flatten()
    })
    .await;
    Guidelines {
        inline,
        indexed,
        git_ref: git_ref.to_string(),
    }
}

/// The most guideline files [`every_guideline`] reads.
const MOST_GUIDELINE_FILES: usize = 300;

/// Every guideline file `git_ref` has, whichever files it applies to: a rule scoped away from
/// the changed files may still name what the change does.
pub async fn every_guideline(root: &Path, git_ref: &str) -> Vec<Guideline> {
    let listing = git(root, &["ls-tree", "-r", "-z", "--name-only", git_ref])
        .await
        .unwrap_or_default();
    let paths: Vec<String> = listing
        .split('\0')
        .filter(|p| {
            is_guideline_file(p)
                && Path::new(p)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        })
        .take(MOST_GUIDELINE_FILES)
        .map(str::to_owned)
        .collect();
    let read = |p: String| async move {
        nit_repo::git::read_at_ref(root, git_ref, &p)
            .await
            .ok()
            .flatten()
    };
    let texts = read_all(&read, &paths).await;
    paths
        .into_iter()
        .filter_map(|path| {
            let text: String = texts.get(&path)?.chars().take(PER_FILE).collect();
            Some(Guideline {
                title: title_of(&text, &path),
                path,
                text,
                ..Guideline::default()
            })
        })
        .collect()
}

/// Reads every path in `paths`, together; missing files are left out.
async fn read_all<F, Fut>(read: &F, paths: &[String]) -> HashMap<String, String>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<String>>,
{
    let texts = futures_util::future::join_all(paths.iter().map(|p| read(p.clone()))).await;
    paths
        .iter()
        .cloned()
        .zip(texts)
        .filter_map(|(p, t)| Some((p, t?)))
        .collect()
}

/// A guideline nit wants, before it's read: the changed files it covers, and how narrowly.
struct Want {
    path: String,
    scope: Vec<String>,
    depth: f64,
}

impl Want {
    /// Nearer and narrower ranks higher; the root's and the repo-wide files always come first.
    fn rank(&self) -> i64 {
        if !self.path.contains('/')
            || self.path == ".cursor/BUGBOT.md"
            || self.path == ".github/copilot-instructions.md"
        {
            return 10_000;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let rank = (self.depth * (self.scope.len() as f64).sqrt() * 10.0).round() as i64;
        rank
    }
}

/// Adds `scope` to the guideline at `path`, if it exists, keeping the narrowest depth seen.
fn want(wanted: &mut Vec<Want>, exists: &HashSet<&str>, path: &str, scope: &[String], depth: f64) {
    if !exists.contains(path) || scope.is_empty() {
        return;
    }
    let i = wanted
        .iter()
        .position(|w| w.path == path)
        .unwrap_or_else(|| {
            wanted.push(Want {
                path: path.to_string(),
                scope: Vec::new(),
                depth,
            });
            wanted.len() - 1
        });
    let w = &mut wanted[i];
    for s in scope {
        if !w.scope.contains(s) {
            w.scope.push(s.clone());
        }
    }
    w.depth = w.depth.max(depth);
}

/// Which changed files a rule file covers by its frontmatter globs, how narrowly, and its body.
fn rule_scope<'t>(text: &'t str, changed: &[String]) -> Option<(Vec<String>, f64, &'t str)> {
    let (globs, body) = frontmatter(text);
    // A glob that doesn't compile matches nothing.
    let patterns: Vec<(&str, Option<globset::GlobMatcher>)> =
        globs.iter().map(|g| (g.as_str(), glob(g))).collect();
    let hits =
        |p: &Option<globset::GlobMatcher>, f: &str| p.as_ref().is_some_and(|m| m.is_match(f));
    if patterns.is_empty() {
        return (!changed.is_empty()).then(|| (changed.to_vec(), 0.5, body));
    }
    let scope: Vec<String> = changed
        .iter()
        .filter(|f| patterns.iter().any(|(_, p)| hits(p, f)))
        .cloned()
        .collect();
    // A rule aimed at exactly these paths beats one that covers half the repo.
    let depth = patterns
        .iter()
        .filter(|(_, p)| scope.iter().any(|f| hits(p, f)))
        .map(|(g, _)| specificity(g))
        .max()
        .unwrap_or(0);
    #[allow(clippy::cast_precision_loss)]
    let depth = depth as f64;
    (!scope.is_empty()).then_some((scope, depth, body))
}

/// `text` with each `@file.md` import that exists replaced by `(see file.md)`, and the imports.
fn expand_imports(text: &str, from: &str, exists: &HashSet<&str>) -> (String, Vec<String>) {
    let mut imports = Vec::new();
    let Some(re) = IMPORT.as_ref() else {
        return (text.to_string(), imports);
    };
    let out = re.replace_all(text, |c: &regex::Captures<'_>| {
        let target = resolve(from, &c[2]);
        if !exists.contains(target.as_str()) {
            return c[0].to_string();
        }
        let see = format!("{}(see {target})", &c[1]);
        imports.push(target);
        see
    });
    (out.into_owned(), imports)
}

/// The guidelines in `tree` for `changed`, read with `read`: the ones for the prompt (general
/// first), and the ones that only get listed.
async fn select<F, Fut>(
    tree: &[String],
    changed: &[String],
    read: F,
) -> (Vec<Guideline>, Vec<Guideline>)
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<String>>,
{
    let exists: HashSet<&str> = tree.iter().map(String::as_str).collect();
    // depth = how narrowly a guideline targets these files (directory depth, or a glob's literal
    // depth); its rank weighs that by how much of the change it covers.
    let mut wanted: Vec<Want> = Vec::new();
    for file in changed {
        for (path, depth) in dir_files(file) {
            want(
                &mut wanted,
                &exists,
                &path,
                std::slice::from_ref(file),
                depth,
            );
        }
    }
    want(&mut wanted, &exists, ".cursor/BUGBOT.md", changed, 0.0);
    want(
        &mut wanted,
        &exists,
        ".github/copilot-instructions.md",
        changed,
        0.0,
    );

    // Path-scoped rule files: read them all to see their globs. Case-sensitive, as git is.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    let rule_files: Vec<String> = tree
        .iter()
        .filter(|p| {
            (p.starts_with(".claude/rules/") && p.ends_with(".md"))
                || (p.starts_with(".github/instructions/") && p.ends_with(".instructions.md"))
        })
        .cloned()
        .collect();
    let rules = read_all(&read, &rule_files).await;
    let mut rule_text: HashMap<String, String> = HashMap::new();
    for path in &rule_files {
        let Some((scope, depth, body)) = rules.get(path).and_then(|t| rule_scope(t, changed))
        else {
            continue;
        };
        rule_text.insert(path.clone(), body.to_string());
        want(&mut wanted, &exists, path, &scope, depth);
    }

    let unread: Vec<String> = wanted
        .iter()
        .map(|w| w.path.clone())
        .filter(|p| !rule_text.contains_key(p))
        .collect();
    let mut texts = read_all(&read, &unread).await;
    texts.extend(rule_text);

    // `@file` imports (CLAUDE.md is often just "@AGENTS.md"), one level, relative to the file.
    let mut docs: Vec<Guideline> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut imports: Vec<(String, &Want)> = Vec::new();
    for w in &wanted {
        let Some(text) = texts.get(&w.path) else {
            continue;
        };
        let (text, found) = expand_imports(text, &w.path, &exists);
        imports.extend(found.into_iter().map(|p| (p, w)));
        seen.insert(w.path.clone());
        let bare = SEE.as_ref().map_or_else(
            || text.trim().to_string(),
            |re| re.replace_all(text.trim(), "").into_owned(),
        );
        if bare.trim().is_empty() {
            continue; // nothing but imports
        }
        let title = title_of(&text, &w.path);
        docs.push(Guideline {
            path: w.path.clone(),
            text,
            scope: w.scope.clone(),
            rank: w.rank(),
            title,
        });
    }
    imports.retain(|(p, _)| !seen.contains(p) && !wanted.iter().any(|w| &w.path == p));
    let mut to_read: Vec<String> = Vec::new();
    for (p, _) in &imports {
        if !to_read.contains(p) {
            to_read.push(p.clone());
        }
    }
    let imported = read_all(&read, &to_read).await;
    for (path, by) in imports {
        if seen.contains(&path) {
            continue;
        }
        if let Some(text) = imported.get(&path).filter(|t| !t.trim().is_empty()) {
            let title = title_of(text, &path);
            docs.push(Guideline {
                path: path.clone(),
                text: text.clone(),
                scope: by.scope.clone(),
                rank: by.rank(),
                title,
            });
        }
        seen.insert(path);
    }
    budget(docs)
}

/// Caps each file; the highest-ranked fill the prompt, the rest go in the index.
fn budget(mut docs: Vec<Guideline>) -> (Vec<Guideline>, Vec<Guideline>) {
    for d in &mut docs {
        if utf16_len(&d.text) > PER_FILE {
            d.text = format!("{}\n…(truncated)", utf16_prefix(&d.text, PER_FILE));
        }
    }
    docs.sort_by(|a, b| {
        b.rank
            .cmp(&a.rank)
            .then_with(|| locale_cmp(&a.path, &b.path))
    });
    let mut inline: Vec<Guideline> = Vec::new();
    let mut indexed: Vec<Guideline> = Vec::new();
    let mut total = 0;
    for d in docs {
        let shown = utf16_len(&shown(&d));
        if total + shown <= INLINE {
            inline.push(d);
            total += shown;
        } else {
            indexed.push(d);
        }
    }
    // Prompt order: general first, nearest and most specific last, so the specific reads as the override.
    inline.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| locale_cmp(&a.path, &b.path))
    });
    (inline, indexed)
}

/// A guideline as the prompt shows it: a long one is trimmed; `read_guideline` returns all of it.
fn shown(d: &Guideline) -> String {
    if utf16_len(&d.text) > INLINE_EACH {
        format!(
            "{}\n…(trimmed here: read_guideline(\"{}\") for the rest)",
            utf16_prefix(&d.text, INLINE_EACH),
            d.path
        )
    } else {
        d.text.clone()
    }
}

/// The `<guidelines>` block for a prompt: the top guidelines in full, then an index of the rest.
#[must_use]
pub fn guidelines_block(g: &Guidelines) -> String {
    if g.inline.is_empty() && g.indexed.is_empty() {
        return String::new();
    }
    let applies = |d: &Guideline| {
        let first = d
            .scope
            .iter()
            .take(6)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if d.scope.len() > 6 {
            format!("{first}, +{} more", d.scope.len() - 6)
        } else {
            first
        }
    };
    let full: Vec<String> = g
        .inline
        .iter()
        .map(|d| {
            format!(
                "<guideline file=\"{}\" applies-to=\"{}\">\n{}\n</guideline>",
                d.path,
                applies(d),
                shown(d).trim()
            )
        })
        .collect();
    let index = if g.indexed.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = g
            .indexed
            .iter()
            .map(|d| format!("- {}: {} (applies to {})", d.path, d.title, applies(d)))
            .collect();
        format!(
            "\n\n<more-guidelines note=\"Not included above. Read any that bear on the change with read_guideline.\">\n{}\n</more-guidelines>",
            list.join("\n")
        )
    };
    format!(
        "<guidelines ref=\"{}\" note=\"{GUIDELINES_NOTE}\">\n{}{index}\n</guidelines>",
        g.git_ref,
        full.join("\n\n")
    )
}

/// One guideline's whole text, for the `read_guideline` tool: one that applies here, by path.
#[must_use]
pub fn guideline_text<'a>(g: &'a Guidelines, path: &str) -> Option<&'a Guideline> {
    g.inline.iter().chain(&g.indexed).find(|d| d.path == path)
}

/// Text with every run of whitespace as one space: how nit compares what a model quotes with
/// what's in a file.
#[must_use]
pub fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// True when `quote` is really in a guideline `file` that applies to `path` (whitespace-insensitive).
#[must_use]
pub fn quote_holds(g: &Guidelines, file: &str, quote: &str, path: &str) -> bool {
    let quote = squash(quote);
    guideline_text(g, file).is_some_and(|d| {
        d.scope.iter().any(|s| s == path)
            && utf16_len(&quote) >= 8
            && squash(&d.text).contains(&quote)
    })
}

/// The most guideline files the first turn names for the changed files.
const MOST_NAMED: usize = 8;
/// The most rule lines the first turn quotes for what the change adds.
const MOST_QUOTED: usize = 5;
/// A name more guideline files mention than this is too common to point at one rule.
const MOST_FILES_NAMING: usize = 3;

/// The guideline files that apply to the changed files, a line each: path and first heading.
#[must_use]
pub fn rules_for_files(guidelines: &Guidelines) -> Vec<String> {
    guidelines
        .inline
        .iter()
        .chain(&guidelines.indexed)
        .take(MOST_NAMED)
        .map(|g| format!("{}  {}", g.path, g.title).trim_end().to_owned())
        .collect()
}

/// The lines a patch adds: `(path, line, text)`.
fn additions(patch: &str) -> Vec<(String, u64, String)> {
    let mut out = Vec::new();
    let (mut file, mut n) = (String::new(), 0u64);
    for line in patch.lines() {
        if let Some(p) = line.strip_prefix("+++ ") {
            p.strip_prefix("b/").unwrap_or(p).clone_into(&mut file);
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            n = hunk
                .split_whitespace()
                .find_map(|h| h.strip_prefix('+'))
                .and_then(|h| h.split(',').next()?.parse().ok())
                .unwrap_or(0);
        } else if let Some(text) = line.strip_prefix('+') {
            out.push((file.clone(), n, text.to_owned()));
            n += 1;
        } else if line.starts_with(' ') {
            n += 1;
        }
    }
    out
}

/// What added code calls that a rule may be about: `Math.round`, and a method with a name
/// long enough to mean one thing (`.toFixed`, not `.set` or `.error`).
fn named(line: &str) -> Vec<String> {
    static MEMBER: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"([A-Za-z_$][\w$]*)\.([A-Za-z_$][\w$]*)\s*\(").ok());
    let mut out = Vec::new();
    for c in MEMBER.iter().flat_map(|re| re.captures_iter(line)) {
        out.push(format!("{}.{}", &c[1], &c[2]));
        if c[2].len() >= 6 {
            out.push(format!(".{}", &c[2]));
        }
    }
    out
}

/// Whether `line` forbids `name`, written in backticks: right after a forbidding word ("never
/// X", "avoid X"), or with one later in its clause ("X on amounts fails review"). A line that
/// recommends a call ("use X instead") is complied with by adding it, and a forbidding word
/// about something else on the line ("never string") doesn't count.
fn forbids(line: &str, name: &str) -> bool {
    static BEFORE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(never|don't|do not|must not|avoid|no raw|not)( use| call)?\s*$").ok()
    });
    static AFTER: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:[^.;:—]|\.\S)*?\b(fails?|banned|forbidden|is an error|are errors)\b")
            .ok()
    });
    let spans: Vec<&str> = line.split('`').collect();
    (1..spans.len()).step_by(2).any(|i| {
        let named = spans[i].match_indices(name).any(|(at, _)| {
            let after = spans[i][at + name.len()..].chars().next();
            // `.service` is not in `{module}.service.ts`.
            after.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '.'))
        });
        // The words before the span, and after it to the clause's end (other spans' text in).
        let before = spans[i - 1];
        let after = spans[i + 1..].join("`");
        named
            && (BEFORE.as_ref().is_some_and(|re| re.is_match(before))
                || AFTER.as_ref().is_some_and(|re| re.is_match(&after)))
    })
}

/// Rule lines of `rules` that name, in backticks, something the change adds: `path:line
/// "text"  (added at …)`. A name that more than [`MOST_FILES_NAMING`] guideline files mention
/// says nothing about this change, and is left out.
#[must_use]
pub fn rules_naming(rules: &[Guideline], patch: &str) -> Vec<String> {
    // Each name the change adds, with where.
    let mut at: Vec<(String, Vec<String>)> = Vec::new();
    for (path, line, text) in additions(patch) {
        let markdown = Path::new(&path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        if is_guideline_file(&path) || markdown {
            continue;
        }
        for name in named(&text) {
            let place = format!("{path}:{line}");
            match at.iter_mut().find(|(n, _)| *n == name) {
                Some((_, places)) if !places.contains(&place) => places.push(place),
                Some(_) => {}
                None => at.push((name, vec![place])),
            }
        }
    }
    // Each rule line quoted, with the places that add what it names.
    let mut quotes: Vec<(String, String, Vec<&str>)> = Vec::new();
    for (name, places) in &at {
        let found: Vec<(&Guideline, usize, &str)> = rules
            .iter()
            .flat_map(|g| {
                g.text
                    .lines()
                    .enumerate()
                    .filter(|(_, l)| forbids(l, name))
                    .map(move |(i, l)| (g, i + 1, l))
            })
            .collect();
        let files = found
            .iter()
            .map(|(g, ..)| &g.path)
            .collect::<std::collections::BTreeSet<_>>();
        if found.is_empty() || files.len() > MOST_FILES_NAMING {
            continue;
        }
        let (g, n, text) = found[0];
        let rule = format!("{}:{n}", g.path);
        // Two names on one rule line (`Math.round` and `.toFixed`): the line once.
        let full = quotes.len() == MOST_QUOTED;
        match quotes.iter_mut().find(|(r, ..)| *r == rule) {
            Some((.., all)) => all.extend(places.iter().map(String::as_str)),
            None if !full => {
                let text: String = text.trim().chars().take(200).collect();
                quotes.push((rule, text, places.iter().map(String::as_str).collect()));
            }
            None => {}
        }
    }
    quotes
        .into_iter()
        .map(|(rule, text, mut places)| {
            let mut seen = std::collections::HashSet::new();
            places.retain(|p| seen.insert(*p));
            let more = places.len() > 3;
            places.truncate(3);
            if more {
                places.push("…");
            }
            format!("{rule}  \"{text}\"  (added at {})", places.join(", "))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files on the base branch.
    const BASE: [(&str, &str); 9] = [
        ("AGENTS.md", "# Root\nNever use JavaScript Date for arithmetic.\n"),
        ("CLAUDE.md", "@AGENTS.md\n"),
        ("apps/api/AGENTS.md", "# API\nEvery handler validates its input with zod.\n"),
        ("apps/web/AGENTS.md", "# Web\nOnly for the web app.\n"),
        (".claude/rules/billing.md", "---\npaths:\n  - \"apps/api/billing/**\"\n---\n# Billing\nAmounts are integers in cents.\n"),
        (".claude/rules/web-only.md", "---\npaths:\n  - \"apps/web/**\"\n---\n# Web only\nx\n"),
        (".claude/rules/everywhere.md", "---\ndescription: no paths\n---\n# Everywhere\nKeep functions small.\n"),
        (".github/instructions/ts.instructions.md", "---\napplyTo: \"**/*.ts\"\n---\n# TS\nNo default exports.\n"),
        ("apps/api/billing/charge.ts", "export const charge = 1;\n"),
    ];

    fn changed() -> Vec<String> {
        vec!["apps/api/billing/charge.ts".to_string()]
    }

    async fn load(files: &[(&str, &str)], changed: &[String]) -> Guidelines {
        let tree: Vec<String> = files.iter().map(|(p, _)| (*p).to_string()).collect();
        let map: HashMap<String, String> = files
            .iter()
            .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
            .collect();
        let (inline, indexed) = select(&tree, changed, |p: String| {
            let t = map.get(&p).cloned();
            async move { t }
        })
        .await;
        Guidelines {
            inline,
            indexed,
            git_ref: "main".to_string(),
        }
    }

    #[tokio::test]
    async fn picks_the_root_the_nearest_directory_file_and_matching_rules() {
        let g = load(&BASE, &changed()).await;
        let mut paths: Vec<&str> = g
            .inline
            .iter()
            .chain(&g.indexed)
            .map(|d| d.path.as_str())
            .collect();
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                ".claude/rules/billing.md",
                ".claude/rules/everywhere.md",
                ".github/instructions/ts.instructions.md",
                "AGENTS.md",
                "apps/api/AGENTS.md",
            ]
        );
        assert!(guideline_text(&g, "apps/api/AGENTS.md")
            .unwrap()
            .text
            .contains("validates its input with zod"));
        assert_eq!(g.summary().indexed, 0);
    }

    #[tokio::test]
    async fn claude_md_that_only_imports_agents_md_isnt_repeated() {
        let block = guidelines_block(&load(&BASE, &changed()).await);
        assert_eq!(block.matches("Never use JavaScript Date").count(), 1);
        assert!(!block.contains("file=\"CLAUDE.md\""));
    }

    #[tokio::test]
    async fn the_roots_guidance_comes_last_and_narrower_rules_follow_wider() {
        let g = load(&BASE, &changed()).await;
        let order: Vec<&str> = g.inline.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(order.last(), Some(&"AGENTS.md"));
        let at = |p: &str| order.iter().position(|o| *o == p).unwrap();
        assert!(at(".claude/rules/billing.md") > at(".claude/rules/everywhere.md"));
    }

    #[tokio::test]
    async fn a_quoted_rule_holds_only_in_a_guideline_that_applies_to_the_path() {
        let g = load(&BASE, &changed()).await;
        let path = "apps/api/billing/charge.ts";
        assert!(quote_holds(
            &g,
            ".claude/rules/billing.md",
            "Amounts are integers in cents.",
            path
        ));
        assert!(!quote_holds(
            &g,
            ".claude/rules/billing.md",
            "Amounts are floats.",
            path
        ));
        assert!(!quote_holds(
            &g,
            "apps/web/AGENTS.md",
            "Only for the web app.",
            path
        ));
    }

    #[tokio::test]
    async fn an_import_of_a_file_nothing_else_picks_is_followed_once() {
        let files = [
            ("CLAUDE.md", "# C\nSee @docs/style.md and @docs/style.md.\n"),
            ("docs/style.md", "# Style\nTabs.\n"),
        ];
        let g = load(&files, &["a.ts".to_string()]).await;
        let paths: Vec<&str> = g.inline.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["CLAUDE.md", "docs/style.md"]);
        assert_eq!(
            g.inline[0].text,
            "# C\nSee (see docs/style.md) and (see docs/style.md).\n"
        );
        assert_eq!(g.inline[1].rank, 10_000);
    }

    #[test]
    fn block_text() {
        let d = |path: &str, scope: usize| Guideline {
            path: path.to_string(),
            text: "  rule\n".to_string(),
            scope: (0..scope).map(|i| format!("f{i}")).collect(),
            rank: 1,
            title: "T".to_string(),
        };
        let g = Guidelines {
            inline: vec![d("A.md", 1)],
            indexed: vec![d("B.md", 8)],
            git_ref: "main".to_string(),
        };
        assert_eq!(
            guidelines_block(&g),
            format!(
                "<guidelines ref=\"main\" note=\"{GUIDELINES_NOTE}\">\n<guideline file=\"A.md\" applies-to=\"f0\">\nrule\n</guideline>\n\n<more-guidelines note=\"Not included above. Read any that bear on the change with read_guideline.\">\n- B.md: T (applies to f0, f1, f2, f3, f4, f5, +2 more)\n</more-guidelines>\n</guidelines>"
            )
        );
        assert_eq!(guidelines_block(&Guidelines::default()), "");
    }

    #[test]
    fn frontmatter_shapes() {
        assert_eq!(
            frontmatter("---\napplyTo: \"a/**, b/*.ts\"\n---\nx").0,
            ["a/**", "b/*.ts"]
        );
        assert_eq!(
            frontmatter("---\npaths: [\"a/**\", 'b']\n---\nx").0,
            ["a/**", "b"]
        );
        assert_eq!(frontmatter("---\npaths:\napplyTo: c\n---\nx").0, ["c"]);
        assert_eq!(
            frontmatter("no frontmatter"),
            (Vec::new(), "no frontmatter")
        );
    }

    #[test]
    fn small_helpers() {
        assert_eq!(
            changed_paths("diff --git a/x b/y\ndiff --git a/x b/y\ndiff --git a/z b/z\n"),
            ["y", "z"]
        );
        assert_eq!(specificity("packages/app/src/search/**"), 4);
        assert_eq!(resolve("CLAUDE.md", "AGENTS.md"), "AGENTS.md");
        assert_eq!(resolve("a/b/CLAUDE.md", "../x.md"), "a/x.md");
        assert_eq!(resolve("CLAUDE.md", "../x.md"), "../x.md");
        assert_eq!(utf16_prefix("a😀b", 2), "a");
        assert_eq!(squash("  a \n\t b "), "a b");
        assert_eq!(title_of("text\n#   Big  \n", "x/y.md"), "Big");
        assert_eq!(title_of("text", "x/y.md"), "y.md");
    }

    /// The change adds `Math.round` and `.toFixed`, which a rule names in backticks; `console.log`,
    /// named by every rule file, says nothing.
    #[test]
    fn a_rule_that_names_what_the_change_adds_is_quoted() {
        let rule = |path: &str, text: &str| Guideline {
            path: path.into(),
            text: text.into(),
            title: "T".into(),
            ..Guideline::default()
        };
        let guidelines = Guidelines {
            inline: vec![
                rule(
                    ".claude/rules/numeric-precision.md",
                    "# Money\n\n- `Math.round/ceil/floor` and `.toFixed` on amounts fail review.\n",
                ),
                rule("a/AGENTS.md", "No `console.log`."),
                rule("b/AGENTS.md", "No `console.log`."),
                rule("c/AGENTS.md", "No `console.log`."),
                rule("d/AGENTS.md", "No `console.log`."),
            ],
            ..Guidelines::default()
        };
        let patch = "diff --git a/p.ts b/p.ts\n--- a/p.ts\n+++ b/p.ts\n@@ -20,2 +20,4 @@\n x\n+const c = Math.round(v * 100);\n+console.log(c.toFixed(2));\n y\n";
        assert_eq!(
            rules_naming(&guidelines.inline, patch),
            [".claude/rules/numeric-precision.md:3  \"- `Math.round/ceil/floor` and `.toFixed` on amounts fail review.\"  (added at p.ts:21, p.ts:22)"]
        );
        assert_eq!(
            rules_for_files(&guidelines)[0],
            ".claude/rules/numeric-precision.md  T"
        );
    }
}
