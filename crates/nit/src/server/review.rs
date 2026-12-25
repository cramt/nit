//! The review itself: its patch with what the reader hides left out, the files' contents and
//! pictures, and which files were viewed.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use super::api::{fail, internal, ok, q, ApiError, ApiResult, Q};
use super::marks;
use super::state::{AppState, Shared};
use nit_ai::coreview::{place_guide, FileDiffs};
use nit_ai::guidelines::changed_paths;
use nit_app::conf::{ConfigFile, Files};
use nit_app::sync::lock;
use nit_app::types::{FileCategory, FileContents, GuideChapter, LiveEvent, PatchFile, ReviewData};
use nit_code::pixeldiff::{self, Unreadable};
use nit_code::tokendiff::{without_hunks, NOISE};
use nit_repo::{categories, git};

/// The fingerprint of one file's whole part of the patch, its `index` line too: what a viewed
/// file was remembered by before [`seen_hash`], still read so those marks hold.
fn diff_hash(file_diff: &str) -> String {
    nit_app::id::hex(&Sha1::digest(file_diff.as_bytes()))
}

/// What a viewed file is remembered by: its path and the lines its change adds and removes, what
/// the reader saw. A rebase or a moved base changes the `index` line and the hunks' line numbers,
/// not this, so a file whose own change is the same stays viewed. A part with no hunk (a binary
/// file, a mode change) has only its header to tell one version from the next.
pub(super) fn seen_hash(path: &str, part: &str) -> String {
    let Some(hunks) = part.find("\n@@").map(|at| &part[at + 1..]) else {
        return diff_hash(part);
    };
    let mut sha = Sha1::new();
    sha.update(path.as_bytes());
    for line in hunks.lines().filter(|l| l.starts_with(['+', '-', '\\'])) {
        sha.update(b"\n");
        sha.update(line.as_bytes());
    }
    nit_app::id::hex(&sha.finalize())
}

pub(super) async fn review(State(s): State<Shared>, Query(query): Q) -> Result<Response, ApiError> {
    // Loaded again after a pull or an edit undone, a file may be the pull request's version now.
    marks::sync(&s, false);
    // What the reader asked to leave out: whitespace (git's -w), and kinds of noise.
    let hide: BTreeSet<String> = q(&query, "hide")
        .split(',')
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect();
    if !query.contains_key("progress") {
        return ok(build_review(&s, &hide, q(&query, "have"), &|_| ()).await?);
    }
    // The first load: each step as it starts and ends, then the review, one JSON line each, so
    // the page can say what is being done.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        let say = |event: Value| {
            // The page went away: nobody to tell.
            let _ = tx.send(format!("{event}\n"));
        };
        match build_review(&s, &hide, "", &say).await {
            // Written out as it is, not first copied into a JSON value.
            Ok(data) => match serde_json::to_string(&data) {
                Ok(data) => {
                    let _ = tx.send(format!("{{\"review\":{data}}}\n"));
                }
                Err(e) => say(json!({"error": internal(e).1})),
            },
            Err(ApiError(_, message)) => say(json!({"error": message})),
        }
    });
    let lines = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|line| (Ok::<_, std::convert::Infallible>(line), rx))
    });
    Ok((
        [(header::CONTENT_TYPE, "application/x-ndjson")],
        Body::from_stream(lines),
    )
        .into_response())
}

/// What was sorted for the patch the page was told of (`rev`), while it is the one kept: the page
/// asks for its patch after the file list, and a patch read again since is a review to reload.
fn sorted_for(s: &AppState, rev: &str) -> Result<Arc<Sorted>, ApiError> {
    lock(&s.sorted)
        .clone()
        .filter(|k| k.rev == rev)
        .ok_or_else(|| fail(409, "The review changed since the page read it."))
}

/// The whole patch the page was told of, as text: fetched once the file list is on screen, when
/// it was too big to send with it.
pub(super) async fn patch(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    let sorted = sorted_for(&s, q(&query, "rev"))?;
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        sorted.patch.as_str().to_owned(),
    )
        .into_response())
}

/// The parts of the patch the page was told of for the files at these places in its list (`at`,
/// comma-separated): the file to show while the whole patch is on its way. Null for a place the
/// list doesn't have.
pub(super) async fn patch_parts(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    let sorted = sorted_for(&s, q(&query, "rev"))?;
    let parts: Vec<Option<&str>> = q(&query, "at")
        .split(',')
        .map(|at| {
            let part = sorted.parts.get(at.parse::<usize>().ok()?)?;
            Some(&sorted.patch[part.at.clone()])
        })
        .collect();
    ok(parts)
}

/// One step of building the review, for the page's loader: `start` with what is being done,
/// then `done` with what came of it and how long it took.
struct Step<'a> {
    say: &'a (dyn Fn(Value) + Sync),
    label: String,
    started: Instant,
}

impl<'a> Step<'a> {
    fn start(say: &'a (dyn Fn(Value) + Sync), label: String) -> Self {
        say(json!({"start": label}));
        Self {
            say,
            label,
            started: Instant::now(),
        }
    }

    fn done(self, detail: &str) {
        let ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        (self.say)(json!({"done": self.label, "detail": detail, "ms": ms}));
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What kind of file each path is, with your patterns from config.toml (`files.*`).
pub(super) async fn categorized(
    root: &Path,
    paths: &[String],
) -> std::collections::BTreeMap<String, FileCategory> {
    categories::categorize(root, paths, &ConfigFile::shared().get().config.files).await
}

/// What the loader says of the files set aside from the code: "3 tests · 1 docs", or "all code".
fn set_aside(cats: &std::collections::BTreeMap<String, FileCategory>) -> String {
    let kinds = [
        (FileCategory::Generated, "generated"),
        (FileCategory::Test, "tests"),
        (FileCategory::Docs, "docs"),
        (FileCategory::Formatting, "formatting only"),
    ]
    .iter()
    .filter_map(|(kind, name)| {
        let n = cats.values().filter(|c| *c == kind).count();
        (n > 0).then(|| format!("{n} {name}"))
    })
    .collect::<Vec<_>>();
    if kinds.is_empty() {
        "all code".to_owned()
    } else {
        kinds.join(" · ")
    }
}

/// What reading and sorting the files came to for one patch and one set of hidden kinds. It is
/// kept while git's patch is the one kept ([`AppState::patch`]) and your file patterns are the
/// same: a big review's later loads skip both steps.
pub struct Sorted {
    text: Arc<String>,
    spaced: Arc<String>,
    hide: BTreeSet<String>,
    files: Files,
    read: String,
    sort: String,
    all: Vec<String>,
    cats: BTreeMap<String, FileCategory>,
    /// The patch the page is sent: `text` with what is hidden left out.
    patch: Arc<String>,
    /// `patch`'s fingerprint, for the page to tell one patch from the next without reading it.
    rev: String,
    /// `text`'s fingerprint, what the watcher compares the working tree's patch against.
    text_rev: String,
    /// Each file's part of `patch`.
    parts: Vec<Part>,
}

impl Sorted {
    /// `patch` as the page shows it, when this is the page's patch.
    pub(super) fn shown_of(&self, text: &Arc<String>) -> Option<Arc<String>> {
        Arc::ptr_eq(&self.text, text).then(|| Arc::clone(&self.patch))
    }
}

/// One file's part of a patch: where it is, where its header ends, and its added and removed lines.
struct Part {
    at: std::ops::Range<usize>,
    head: usize,
    add: u32,
    del: u32,
}

/// A patch this size or smaller is sent with the file list. A bigger one is fetched apart, once
/// the list is on screen: a 100,000-file patch is 88 MB, and the browser took 0.6 s to take it in.
const INLINE: usize = 4 << 20;

/// Each file's part of a git patch, as the page splits it: from one `diff --git` line to the
/// next, the header up to the first hunk, and the hunks' lines that start with `+` and `-`.
fn parts_of(patch: &str) -> Vec<Part> {
    let b = patch.as_bytes();
    let starts: Vec<usize> = b
        .starts_with(b"diff --git")
        .then_some(0)
        .into_iter()
        .chain(memchr::memmem::find_iter(b, b"\ndiff --git").map(|p| p + 1))
        .collect();
    let mut parts = Vec::with_capacity(starts.len());
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(b.len());
        let head = memchr::memmem::find(&b[start..end], b"\n@@ ").map_or(end, |p| start + p + 1);
        let (mut add, mut del) = (0, 0);
        // The newline before each of the hunks' lines, the first hunk's own included.
        if head < end {
            for p in memchr::memchr_iter(b'\n', &b[head - 1..end - 1]) {
                match b[head + p] {
                    b'+' => add += 1,
                    b'-' => del += 1,
                    _ => {}
                }
            }
        }
        parts.push(Part {
            at: start..end,
            head,
            add,
            del,
        });
    }
    parts
}

async fn sorted(
    s: &AppState,
    hide: &BTreeSet<String>,
    say: &(dyn Fn(Value) + Sync),
) -> Arc<Sorted> {
    let step = Step::start(say, format!("Reading the diff against {}", s.base));
    let (text, spaced) = tokio::join!(s.patch(false), s.patch(true));
    let files = ConfigFile::shared().get().config.files.clone();
    let kept = lock(&s.sorted).clone().filter(|k| {
        Arc::ptr_eq(&k.text, &text)
            && Arc::ptr_eq(&k.spaced, &spaced)
            && k.hide == *hide
            && k.files == files
    });
    if let Some(kept) = kept {
        step.done(&kept.read);
        Step::start(say, "Sorting the files".into()).done(&kept.sort);
        return kept;
    }
    let all = changed_paths(&text);
    let text_parts = parts_of(&text);
    let read = format!(
        "{} · +{} −{}",
        plural(all.len(), "file", "files"),
        text_parts.iter().map(|p| u64::from(p.add)).sum::<u64>(),
        text_parts.iter().map(|p| u64::from(p.del)).sum::<u64>()
    );
    step.done(&read);

    let step = Step::start(say, "Sorting the files".into());
    let shown_from = if hide.contains("space") {
        &spaced
    } else {
        &text
    };
    let kinds: Vec<&str> = NOISE
        .iter()
        .copied()
        .filter(|k| hide.contains(*k))
        .collect();
    // Borrowed until something is cut out of it: with nothing hidden it is never copied.
    let shown = if kinds.is_empty() {
        Cow::Borrowed(shown_from.as_str())
    } else {
        Cow::Owned(without_hunks(
            shown_from,
            &s.nav.noise_hunks(shown_from, &kinds).await,
        ))
    };
    // Files that drop out changed nothing but what is hidden.
    let kept: HashSet<String> = changed_paths(if hide.is_empty() { &spaced } else { &shown })
        .into_iter()
        .collect();
    let formatting: Vec<&String> = all.iter().filter(|p| !kept.contains(*p)).collect();
    let mut cats = categories::categorize(&s.root, &all, &files).await;
    for p in &formatting {
        cats.insert((*p).clone(), FileCategory::Formatting);
    }
    let sort = set_aside(&cats);
    step.done(&sort);
    let patch = if hide.is_empty() {
        Arc::clone(&text)
    } else {
        let mut patch = shown.into_owned();
        let parts = FileDiffs::new(&text);
        for p in &formatting {
            patch.push_str(parts.of(p));
        }
        Arc::new(patch)
    };
    let rev = crate::watch::patch_hash(&patch);
    let (text_rev, parts) = if Arc::ptr_eq(&patch, &text) {
        (rev.clone(), text_parts)
    } else {
        (crate::watch::patch_hash(&text), parts_of(&patch))
    };
    let sorted = Arc::new(Sorted {
        text,
        spaced,
        hide: hide.clone(),
        files,
        read,
        sort,
        all,
        cats,
        patch,
        rev,
        text_rev,
        parts,
    });
    *lock(&s.sorted) = Some(Arc::clone(&sorted));
    sorted
}

/// The comments the page can show: all but a finding still waiting on a file the review doesn't
/// show. Its file was renamed or deleted, often in fixing it, or is set aside: there is nothing to
/// take you to, or to answer it on. It is kept, and comes back with its file.
fn on_shown_files(drafts: Vec<nit_app::types::Draft>, patch: &str) -> Vec<nit_app::types::Draft> {
    let shown: HashSet<String> = changed_paths(patch).into_iter().collect();
    drafts
        .into_iter()
        .filter(|d| {
            let waiting = d.proposal.as_ref().is_some_and(|p| !p.dismissed);
            !waiting || shown.contains(&d.path)
        })
        .collect()
}

/// The review as it stands. A page that has the patch already says so (`have`, its fingerprint)
/// and isn't sent the file list and the patch again: megabytes, each time you come back to a tab.
async fn build_review(
    s: &AppState,
    hide: &BTreeSet<String>,
    have: &str,
    say: &(dyn Fn(Value) + Sync),
) -> Result<ReviewData, ApiError> {
    let seen = s.follow_branch().await;
    let sorted = sorted(s, hide, say).await;
    let (text, all) = (&sorted.text, &sorted.all);

    let step = Step::start(say, "Placing your comments".into());
    let (viewed, changed_since_viewed) = viewed_now(s, text, &sorted.patch);
    let guide = serde_json::from_value::<Vec<GuideChapter>>(s.store.setting(&guide_key(s)))
        .ok()
        .map(|saved| place_guide(&saved, all));
    let drafts = on_shown_files(s.placed_drafts().await.map_err(internal)?, &sorted.patch);
    let asks = s.place_asks().await;
    let placed = [
        (drafts.len(), "comment", "comments"),
        (asks.len(), "question", "questions"),
        (viewed.len(), "file viewed", "files viewed"),
    ]
    .iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| plural(*n, one, many))
    .collect::<Vec<_>>();
    step.done(&if placed.is_empty() {
        "none yet".to_owned()
    } else {
        placed.join(" · ")
    });

    // The patch the page is sent, not one read again after: the watcher compares against it.
    s.loaded(sorted.text_rev.clone());
    let patch = &sorted.patch;
    let same = sorted.rev == have;
    Ok(ReviewData {
        web: git::host_web(&s.root, &s.base, s.github.forced_pr()).await,
        repo: s.root.display().to_string(),
        branch: s.branch.clone(),
        base: s.base.clone(),
        base_assumed: s.base_assumed.load(std::sync::atomic::Ordering::SeqCst),
        merge_base: s.merge_base().to_string(),
        files: sorted
            .parts
            .iter()
            .filter(|_| !same)
            .map(|p| PatchFile {
                head: patch[p.at.start..p.head].to_owned(),
                add: p.add,
                del: p.del,
            })
            .collect(),
        patch: (!same && patch.len() <= INLINE).then(|| patch.as_str().to_owned()),
        rev: sorted.rev.clone(),
        same,
        seen,
        categories: sorted.cats.clone(),
        drafts,
        viewed,
        changed_since_viewed,
        asks,
        guide,
        coreview: serde_json::from_value(s.store.setting(&coreview_key(s))).ok(),
    })
}

/// Where a review keeps its reading guide.
#[must_use]
pub fn guide_key(s: &AppState) -> String {
    format!("guide:{}", s.review)
}

/// Where a review keeps what its last co-review covered.
#[must_use]
pub fn coreview_key(s: &AppState) -> String {
    format!("coreview:{}", s.review)
}

/// The files viewed as they are now in `text`, and those viewed before and changed since. `shown`
/// is `text` as the page shows it, without what you hide (trailing commas, whitespace): a file is
/// still viewed when what it shows is what you saw.
pub(super) fn viewed_now(s: &AppState, text: &str, shown: &str) -> (Vec<String>, Vec<String>) {
    let mut viewed = Vec::new();
    let mut changed = Vec::new();
    let (parts, shown) = (FileDiffs::new(text), FileDiffs::new(shown));
    for v in s.store.viewed().unwrap_or_default() {
        let part = parts.of(&v.path);
        // A file marked before hashes were kept stays viewed until marked again.
        if v.hash.as_deref().is_none_or(|h| {
            h == seen_hash(&v.path, part)
                || h == seen_hash(&v.path, shown.of(&v.path))
                || h == diff_hash(part)
        }) {
            viewed.push(v.path);
        } else if !part.is_empty() {
            changed.push(v.path);
        }
    }
    (viewed, changed)
}

pub(super) async fn viewed_text(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    let path = q(&query, "path");
    if !s.valid_path(path) {
        return Err(fail(400, "invalid path"));
    }
    ok(json!({"text": s.store.viewed_text(path)}))
}

pub(super) async fn file(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    let path = q(&query, "path");
    let prev = Some(q(&query, "prev"))
        .filter(|p| !p.is_empty())
        .unwrap_or(path);
    // Worded as JavaScript's String(error) worded it.
    let old = git::read_at_ref(&s.root, &s.merge_base(), prev)
        .await
        .map_err(|e| fail(400, format!("Error: {e}")))?;
    if !s.valid_path(path) {
        return Err(fail(400, "invalid path"));
    }
    ok(FileContents {
        old,
        new: git::read_working(&s.root, path).await,
    })
}

/// The images the diff shows as pictures (`web/review/ImageDiff.tsx` keeps the same list).
fn image_type(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// A picture's own headers: its type, and no script for an SVG opened on its own in nit's origin.
fn picture_headers(kind: &'static str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(kind));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-cache"),
    );
    headers
}

/// One side of a picture: the old side at the merge base, the new one in the working tree.
async fn picture_bytes(s: &AppState, old: bool, path: &str) -> Result<Option<Vec<u8>>, ApiError> {
    if old {
        return Ok(git::bytes_at_ref(&s.root, &s.merge_base(), path).await);
    }
    let file = git::safe_path(&s.root, path).map_err(|e| fail(400, e.to_string()))?;
    Ok(tokio::fs::read(file).await.ok())
}

pub(super) async fn image(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    let path = q(&query, "path");
    let Some(kind) = image_type(path).filter(|_| s.valid_path(path)) else {
        return Err(fail(400, "not an image in this repo"));
    };
    let Some(bytes) = picture_bytes(&s, q(&query, "side") == "old", path).await? else {
        return Err(fail(404, "not on that side"));
    };
    Ok((picture_headers(kind), bytes).into_response())
}

/// How a changed picture's pixels differ: `prev` at the merge base against `path` now, at the
/// `threshold` asked for (0 to 1, 0.1 when not given), leaving out anti-aliased edges
/// with `aa=1`. The counts as JSON, or with `mask=1` the changed pixels as a PNG to lay over the
/// picture. Remembered by both files' contents, so asking again is instant.
pub(super) async fn image_diff(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    let path = q(&query, "path");
    let prev = Some(q(&query, "prev"))
        .filter(|p| !p.is_empty())
        .unwrap_or(path);
    if [path, prev]
        .iter()
        .any(|p| image_type(p).is_none() || !s.valid_path(p))
    {
        return Err(fail(400, "not an image in this repo"));
    }
    let (Some(old), Some(new)) = (
        picture_bytes(&s, true, prev).await?,
        picture_bytes(&s, false, path).await?,
    ) else {
        return Err(fail(404, "not on both sides"));
    };
    let threshold = q(&query, "threshold")
        .parse::<f64>()
        .ok()
        .filter(|t| t.is_finite())
        .unwrap_or(0.1);
    let answer = pixeldiff::compare_pictures(old, new, threshold, q(&query, "aa") == "1").await;
    match (answer.as_ref(), q(&query, "mask") == "1") {
        (Ok(c), true) => Ok((picture_headers("image/png"), c.mask.clone()).into_response()),
        (Ok(c), false) => ok(json!({
            "old": {"width": c.old_size.0, "height": c.old_size.1},
            "new": {"width": c.new_size.0, "height": c.new_size.1},
            "identical": c.identical,
            "count": c.count,
            "percentage": c.percentage,
        })),
        (Err(_), true) => Err(fail(404, "no pixel diff for this picture")),
        (Err(why), false) => ok(json!({"unreadable": match why {
            Unreadable::Format => "format",
            Unreadable::TooLarge => "size",
            Unreadable::Broken => "broken",
        }})),
    }
}

/// Marks files viewed or not. Marked, each is remembered as the page showed it (`rev`, the patch
/// it read, without what you hide): a file whose change moved on since is refused, so nothing is
/// recorded viewed at a state nobody saw. Every page of the review hears it.
pub(super) async fn set_viewed(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    let (Some(paths), Some(viewed)) = (body["paths"].as_array(), body["viewed"].as_bool()) else {
        return Err(fail(400, "invalid body"));
    };
    let paths: Vec<String> = paths
        .iter()
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect();
    if viewed {
        let shown = sorted_for(&s, body["rev"].as_str().unwrap_or_default())?;
        let now = s.patch(false).await;
        let (was, is) = (FileDiffs::new(&shown.text), FileDiffs::new(&now));
        let seen = FileDiffs::new(&shown.patch);
        let mut marks = Vec::with_capacity(paths.len());
        for path in &paths {
            if seen_hash(path, was.of(path)) != seen_hash(path, is.of(path)) {
                return Err(fail(
                    409,
                    format!("{path} changed since the page read it. Reload to see it."),
                ));
            }
            // What was seen, to show what changed since: the file's text, when not too big.
            let content = if s.valid_path(path) {
                git::read_working(&s.root, path)
                    .await
                    .filter(|c| c.len() <= 2_000_000)
            } else {
                None
            };
            marks.push((path, seen_hash(path, seen.of(path)), content));
        }
        for (path, hash, content) in marks {
            s.store
                .set_viewed(path, true, Some(&hash), content.as_deref())
                .map_err(internal)?;
        }
    } else {
        for path in &paths {
            s.store
                .set_viewed(path, false, None, None)
                .map_err(internal)?;
        }
    }
    s.publish(&LiveEvent::Viewed { paths, viewed });
    marks::sync(&s, false);
    ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::{diff_hash, on_shown_files, parts_of, seen_hash};

    /// A co-review's finding on a migration that fixing it renamed: going through the findings
    /// went to it, and said the file wasn't in the review any more.
    #[test]
    fn a_finding_waits_only_on_a_file_the_review_shows() {
        let draft = |id: &str, path: &str, proposal: serde_json::Value| -> nit_app::types::Draft {
            serde_json::from_value(serde_json::json!({
                "id": id, "path": path, "side": "additions", "start": 1, "end": 1, "body": "b", "suggestion": null, "anchor": [],
                "proposal": proposal,
            }))
            .unwrap()
        };
        let finding = |dismissed: bool| {
            serde_json::json!({ "verdict": "CONFIRMED", "severity": "important", "trigger": null,
                "evidence": [], "guideline": null, "dismissed": dismissed })
        };
        let (waiting, dismissed) = (finding(false), finding(true));
        let patch = "\
diff --git a/b_tags.sql b/b_tags.sql
new file mode 100644
--- /dev/null
+++ b/b_tags.sql
@@ -0,0 +1 @@
+create table tags ();
diff --git a/gone.ts b/gone.ts
deleted file mode 100644
--- a/gone.ts
+++ /dev/null
@@ -1 +0,0 @@
-x
";
        let drafts = vec![
            draft("renamed-away", "a_tags.sql", waiting.clone()),
            draft("here", "b_tags.sql", waiting.clone()),
            draft("on-a-deleted-file", "gone.ts", waiting),
            draft("yours", "a_tags.sql", serde_json::Value::Null),
            draft("dismissed", "a_tags.sql", dismissed),
        ];
        let ids: Vec<String> = on_shown_files(drafts, patch)
            .into_iter()
            .map(|d| d.id)
            .collect();
        assert_eq!(ids, ["here", "on-a-deleted-file", "yours", "dismissed"]);
    }

    #[test]
    fn a_viewed_file_keeps_its_mark_across_a_rebase_and_loses_it_when_its_change_does() {
        let at = |index: &str, line: u32, added: &str| {
            format!("diff --git a/a.ts b/a.ts\nindex {index} 100644\n--- a/a.ts\n+++ b/a.ts\n@@ -{line},2 +{line},2 @@\n one\n-two\n+{added}\n")
        };
        let seen = seen_hash("a.ts", &at("1111111..2222222", 3, "deux"));
        assert_eq!(seen, seen_hash("a.ts", &at("3333333..4444444", 9, "deux")));
        assert_ne!(seen, seen_hash("a.ts", &at("1111111..2222222", 3, "zwei")));
        assert_ne!(seen, seen_hash("b.ts", &at("1111111..2222222", 3, "deux")));
        // A binary file has no hunk: its header is all there is.
        let pic = |index: &str| {
            format!("diff --git a/p.png b/p.png\nindex {index} 100644\nBinary files differ\n")
        };
        assert_ne!(
            seen_hash("p.png", &pic("1..2")),
            seen_hash("p.png", &pic("1..3"))
        );
        assert_eq!(seen_hash("p.png", &pic("1..2")), diff_hash(&pic("1..2")));
    }

    #[test]
    fn a_patch_splits_into_each_files_header_and_counts() {
        let patch = "\
diff --git a/a.ts b/a.ts
index 1111111..2222222 100644
--- a/a.ts
+++ b/a.ts
@@ -1,3 +1,4 @@
 one
-two
+deux
+--not a header
 three
diff --git a/moved.ts b/elsewhere/moved.ts
similarity index 100%
rename from moved.ts
rename to elsewhere/moved.ts
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
index 4444444..0000000
--- a/gone.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-fn main() {}
--- not a header";
        let parts = parts_of(patch);
        let read: Vec<(&str, &str, u32, u32)> = parts
            .iter()
            .map(|p| {
                (
                    &patch[p.at.start..p.head],
                    &patch[p.at.clone()],
                    p.add,
                    p.del,
                )
            })
            .collect();
        assert_eq!(read.len(), 3);
        assert_eq!(
            read[0].0,
            "diff --git a/a.ts b/a.ts\nindex 1111111..2222222 100644\n--- a/a.ts\n+++ b/a.ts\n"
        );
        assert!(read[0].1.ends_with(" three\n"));
        assert_eq!((read[0].2, read[0].3), (2, 1));
        assert_eq!(
            read[1].0, read[1].1,
            "no hunks: the header is the whole part"
        );
        assert_eq!((read[1].2, read[1].3), (0, 0));
        assert!(
            read[2].1.ends_with("--- not a header"),
            "the last part runs to the end"
        );
        assert_eq!((read[2].2, read[2].3), (0, 2));
        assert!(parts_of("").is_empty());
    }
}
