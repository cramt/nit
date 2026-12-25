//! The review's patch read the way the page reads it (`parsePatchFiles` in `@pierre/diffs`), so
//! hunk and change indexes here are the page's: the page asks for noise by those indexes.

use std::sync::LazyLock;

use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Change,
    New,
    Deleted,
    RenamePure,
    RenameChanged,
}

#[derive(Debug, Clone)]
pub struct FileDiff {
    pub name: String,
    /// Set for renames only.
    pub prev_name: Option<String>,
    pub kind: Kind,
    pub hunks: Vec<Hunk>,
    /// The lines the hunks show of each side, in order, without line ends.
    pub addition_lines: Vec<String>,
    pub deletion_lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Hunk {
    pub deletion_start: u32,
    pub addition_start: u32,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Context(u32),
    Change(Change),
}

/// Removed lines replaced by added lines; the indexes are into the file's line lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub deletions: u32,
    pub additions: u32,
    pub deletion_index: usize,
    pub addition_index: usize,
}

/// `text` split before every line that starts with `prefix` (never an empty first part).
#[must_use]
pub fn split_before<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices(&format!("\n{prefix}")) {
        parts.push(&text[start..=i]);
        start = i + 1;
    }
    parts.push(&text[start..]);
    parts
}

/// The files of a git patch. Plain unified diffs (no `diff --git`) read as none: nit's patch is
/// always git's.
pub fn parse(patch: &str) -> Vec<FileDiff> {
    if !(patch.starts_with("diff --git") || patch.contains("\ndiff --git")) {
        return Vec::new();
    }
    split_before(patch, "diff --git")
        .into_iter()
        .filter(|part| part.starts_with("diff --git"))
        .filter_map(file)
        .collect()
}

/// Line numbers changed on each side: added lines (new side) and removed lines (old side).
#[must_use]
pub fn changed_lines(file: &FileDiff) -> (Vec<u32>, Vec<u32>) {
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for hunk in &file.hunks {
        let (mut old, mut new) = (hunk.deletion_start, hunk.addition_start);
        for part in &hunk.parts {
            match *part {
                Part::Context(lines) => {
                    old += lines;
                    new += lines;
                }
                Part::Change(c) => {
                    removed.extend(old..old + c.deletions);
                    added.extend(new..new + c.additions);
                    old += c.deletions;
                    new += c.additions;
                }
            }
        }
    }
    (added, removed)
}

static GIT_HEADER: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"^diff --git ("a/(?:[^"\\]|\\.)*"|a/.+?) ("b/(?:[^"\\]|\\.)*"|b/.+?)$"#).ok()
});
static FILENAME_HEADER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(---|\+\+\+)\s+([^\t\r\n]+)").ok());

fn file(part: &str) -> Option<FileDiff> {
    let mut file: Option<FileDiff> = None;
    // A patch has only the hunks' lines, so indexes run on across hunks.
    let (mut deletion_index, mut addition_index) = (0, 0);
    for chunk in split_before(part, "@@ ") {
        let mut lines: Vec<&str> = chunk.split_inclusive('\n').collect();
        let header = lines.first().and_then(|l| hunk_header(l));
        let Some(h) = header.filter(|_| file.is_some()) else {
            if file.is_none() {
                file = Some(header_of(&lines));
            }
            continue;
        };
        let Some(f) = file.as_mut() else { continue };
        while lines
            .last()
            .is_some_and(|l| l.trim_end_matches(['\r', '\n']).is_empty())
        {
            lines.pop();
        }
        let mut hunk = Hunk {
            deletion_start: h.deletion_start,
            addition_start: h.addition_start,
            parts: Vec::new(),
        };
        let (mut added, mut deleted) = (0, 0);
        for raw in lines.iter().skip(1) {
            let body = raw.starts_with(['+', '-', ' ']);
            if added >= h.addition_count
                && deleted >= h.deletion_count
                && !raw.starts_with('\\')
                && (!body || format_separator(raw))
            {
                break;
            }
            let line = || raw[1..].trim_end_matches('\n').to_owned();
            match raw.as_bytes().first() {
                Some(b'+') => {
                    change(&mut hunk.parts, deletion_index, addition_index, |c| {
                        c.additions += 1;
                    });
                    f.addition_lines.push(line());
                    addition_index += 1;
                    added += 1;
                }
                Some(b'-') => {
                    change(&mut hunk.parts, deletion_index, addition_index, |c| {
                        c.deletions += 1;
                    });
                    f.deletion_lines.push(line());
                    deletion_index += 1;
                    deleted += 1;
                }
                Some(b' ') => {
                    if let Some(Part::Context(n)) = hunk.parts.last_mut() {
                        *n += 1;
                    } else {
                        hunk.parts.push(Part::Context(1));
                    }
                    f.addition_lines.push(line());
                    f.deletion_lines.push(line());
                    addition_index += 1;
                    deletion_index += 1;
                    added += 1;
                    deleted += 1;
                }
                _ => {}
            }
        }
        // A hunk whose header miscounts its lines is placed by what it holds, as the page does.
        if added != h.addition_count || deleted != h.deletion_count {
            hunk.addition_start = h
                .addition_start
                .saturating_sub(u32::from(h.addition_count != 0))
                + u32::from(added != 0);
            hunk.deletion_start = h
                .deletion_start
                .saturating_sub(u32::from(h.deletion_count != 0))
                + u32::from(deleted != 0);
        }
        f.hunks.push(hunk);
    }
    let mut file = file?;
    if !matches!(file.kind, Kind::RenamePure | Kind::RenameChanged) {
        file.prev_name = None;
    }
    realign(&mut file);
    Some(file)
}

/// Counts a line into the change block it continues, or one it starts.
fn change(
    parts: &mut Vec<Part>,
    deletion_index: usize,
    addition_index: usize,
    count: impl FnOnce(&mut Change),
) {
    if !matches!(parts.last(), Some(Part::Change(_))) {
        parts.push(Part::Change(Change {
            deletions: 0,
            additions: 0,
            deletion_index,
            addition_index,
        }));
    }
    if let Some(Part::Change(c)) = parts.last_mut() {
        count(c);
    }
}

fn format_separator(line: &str) -> bool {
    line.strip_prefix("--")
        .is_some_and(|rest| rest.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')))
}

fn header_of(lines: &[&str]) -> FileDiff {
    let mut f = FileDiff {
        name: String::new(),
        prev_name: None,
        kind: Kind::Change,
        hunks: Vec::new(),
        addition_lines: Vec::new(),
        deletion_lines: Vec::new(),
    };
    for line in lines {
        if line.starts_with("diff --git") {
            if let Some(m) = GIT_HEADER.as_ref().and_then(|re| re.captures(line.trim())) {
                let (prev, name) = (decode_name(&m[1], true), decode_name(&m[2], true));
                if prev != name {
                    f.prev_name = Some(prev);
                }
                f.name = name;
            }
            continue;
        }
        let named = if line.starts_with("---") || line.starts_with("+++") {
            FILENAME_HEADER.as_ref().and_then(|re| re.captures(line))
        } else {
            None
        };
        if let Some(m) = named {
            let name = decode_name(&m[2], true);
            if name != "/dev/null" {
                if &m[1] == "---" {
                    f.prev_name = Some(name.clone());
                }
                f.name = name;
            }
        } else if line.starts_with("new file mode") {
            f.kind = Kind::New;
        } else if line.starts_with("deleted file mode") {
            f.kind = Kind::Deleted;
        } else if line.starts_with("similarity index") {
            f.kind = if line.starts_with("similarity index 100%") {
                Kind::RenamePure
            } else {
                Kind::RenameChanged
            };
        } else if let Some(rest) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("copy from "))
        {
            f.prev_name = Some(decode_name(rest, false));
        } else if let Some(rest) = line
            .strip_prefix("rename to ")
            .or_else(|| line.strip_prefix("copy to "))
        {
            f.name = decode_name(rest, false);
        }
    }
    f
}

struct HunkHeader {
    deletion_start: u32,
    deletion_count: u32,
    addition_start: u32,
    addition_count: u32,
}

/// `@@ -a,b +c,d @@`, the counts defaulting to 1.
fn hunk_header(line: &str) -> Option<HunkHeader> {
    fn number(s: &str) -> Option<(u32, &str)> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        Some((s[..end].parse().ok()?, &s[end..]))
    }
    fn side(s: &str) -> Option<(u32, u32, &str)> {
        let (start, rest) = number(s)?;
        match rest.strip_prefix(',') {
            Some(rest) => number(rest).map(|(count, rest)| (start, count, rest)),
            None => Some((start, 1, rest)),
        }
    }
    let (deletion_start, deletion_count, rest) = side(line.strip_prefix("@@ -")?)?;
    let (addition_start, addition_count, rest) = side(rest.strip_prefix(" +")?)?;
    rest.starts_with(" @@").then_some(HunkHeader {
        deletion_start,
        deletion_count,
        addition_start,
        addition_count,
    })
}

/// A name from a diff header: git quotes names with unusual characters, C style.
fn decode_name(raw: &str, strip_prefix: bool) -> String {
    let raw = raw.trim();
    let name = unquote(raw).unwrap_or_else(|| raw.to_owned());
    match name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")) {
        Some(rest) if strip_prefix => rest.to_owned(),
        _ => name,
    }
}

fn unquote(input: &str) -> Option<String> {
    let mut chars = input.strip_prefix('"')?.chars().peekable();
    let mut out = String::new();
    let mut bytes = Vec::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push_str(&String::from_utf8_lossy(&std::mem::take(&mut bytes)));
            if c == '"' {
                return Some(out);
            }
            out.push(c);
            continue;
        }
        let named = match chars.peek()? {
            '"' => Some('"'),
            '\\' => Some('\\'),
            'a' => Some('\x07'),
            'b' => Some('\x08'),
            't' => Some('\t'),
            'n' => Some('\n'),
            'v' => Some('\x0b'),
            'f' => Some('\x0c'),
            'r' => Some('\r'),
            _ => None,
        };
        if let Some(n) = named {
            chars.next();
            out.push_str(&String::from_utf8_lossy(&std::mem::take(&mut bytes)));
            out.push(n);
            continue;
        }
        // Octal bytes, decoded together as UTF-8.
        let digits: String = (0..3).filter_map(|_| chars.next()).collect();
        if digits.len() != 3 || !digits.starts_with(['0', '1', '2', '3']) {
            return None;
        }
        bytes.push(u8::from_str_radix(&digits, 8).ok()?);
    }
    None
}

/// Change blocks with more lines on one side are re-split so the paired lines are the most
/// alike, never across context: the page's `realignChangeContentBySimilarity`.
fn realign(file: &mut FileDiff) {
    for h in 0..file.hunks.len() {
        let mut i = 0;
        while i < file.hunks[h].parts.len() {
            if let Part::Change(c) = file.hunks[h].parts[i] {
                if let Some(blocks) = realign_block(file, c) {
                    let n = blocks.len();
                    file.hunks[h]
                        .parts
                        .splice(i..=i, blocks.into_iter().map(Part::Change));
                    i += n.saturating_sub(1);
                }
            }
            i += 1;
        }
    }
}

fn realign_block(file: &FileDiff, c: Change) -> Option<Vec<Change>> {
    let (dels, adds) = (c.deletions as usize, c.additions as usize);
    let pairs = dels.min(adds);
    let surplus = dels.abs_diff(adds);
    if pairs == 0 || surplus == 0 || pairs * (surplus + 1) > 4096 {
        return None;
    }
    let stripped = |lines: &[String], from: usize, n: usize| -> Vec<Vec<u16>> {
        (from..from + n)
            .map(|i| {
                lines
                    .get(i)
                    .map_or("", String::as_str)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
                    .encode_utf16()
                    .collect()
            })
            .collect()
    };
    let d = stripped(&file.deletion_lines, c.deletion_index, dels);
    let a = stripped(&file.addition_lines, c.addition_index, adds);
    let longer = adds > dels;
    let (mut best, mut best_score) = (0, -1.0);
    for offset in 0..=surplus {
        let score: f64 = (0..pairs)
            .map(|p| {
                similarity(
                    &d[p + if longer { 0 } else { offset }],
                    &a[p + if longer { offset } else { 0 }],
                )
            })
            .sum();
        if offset == 0 {
            #[allow(clippy::cast_precision_loss, reason = "at most 4096 pairs")]
            let bonus = pairs as f64 * 0.5;
            best_score = score + bonus;
        } else if score > best_score {
            best_score = score;
            best = offset;
        }
    }
    if best == 0 {
        return None;
    }
    let block =
        |deletions: usize, additions: usize, deletion_index: usize, addition_index: usize| {
            #[allow(clippy::cast_possible_truncation, reason = "counts came from u32")]
            let (deletions, additions) = (deletions as u32, additions as u32);
            (deletions > 0 || additions > 0).then_some(Change {
                deletions,
                additions,
                deletion_index,
                addition_index,
            })
        };
    let (di, ai) = (c.deletion_index, c.addition_index);
    let blocks = if longer {
        [
            block(0, best, di, ai),
            block(pairs, pairs, di, ai + best),
            block(0, adds - pairs - best, di + pairs, ai + best + pairs),
        ]
    } else {
        [
            block(best, 0, di, ai),
            block(pairs, pairs, di + best, ai),
            block(dels - pairs - best, 0, di + best + pairs, ai + pairs),
        ]
    };
    Some(blocks.into_iter().flatten().collect())
}

#[allow(clippy::cast_precision_loss, reason = "line lengths")]
fn similarity(a: &[u16], b: &[u16]) -> f64 {
    if a == b {
        return 1.0;
    }
    let (max, min) = (a.len().max(b.len()), a.len().min(b.len()));
    if min == 0 {
        return 0.0;
    }
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(min - prefix)
        .take_while(|(x, y)| x == y)
        .count();
    (prefix + suffix) as f64 / max as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_kinds_and_changes() {
        let patch = "diff --git \"a/caf\\303\\251.ts\" \"b/caf\\303\\251.ts\"\nnew file mode 100644\n--- /dev/null\n+++ \"b/caf\\303\\251.ts\"\n@@ -0,0 +1,2 @@\n+a\n+b\n\
diff --git a/old.ts b/new.ts\nsimilarity index 90%\nrename from old.ts\nrename to new.ts\n--- a/old.ts\n+++ b/new.ts\n@@ -1,3 +1,3 @@\n x\n-y\n+z\n w\n";
        let files = parse(patch);
        assert_eq!(files.len(), 2);
        assert_eq!(
            (
                files[0].name.as_str(),
                files[0].kind,
                files[0].prev_name.as_deref()
            ),
            ("café.ts", Kind::New, None)
        );
        assert_eq!(changed_lines(&files[0]), (vec![1, 2], vec![]));
        assert_eq!(
            (files[1].name.as_str(), files[1].prev_name.as_deref()),
            ("new.ts", Some("old.ts"))
        );
        assert_eq!(files[1].hunks[0].parts.len(), 3);
        assert_eq!(changed_lines(&files[1]), (vec![2], vec![2]));
    }

    #[test]
    fn uneven_changes_pair_the_most_alike_lines() {
        // One line became three: the old line pairs with the new line most like it, the last.
        let patch = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1 +1,3 @@\n-const total = sum(a, b);\n+// a\n+// b\n+const total = sum(a, b, c);\n";
        let parts = &parse(patch)[0].hunks[0].parts;
        assert_eq!(
            parts,
            &[
                Part::Change(Change {
                    deletions: 0,
                    additions: 2,
                    deletion_index: 0,
                    addition_index: 0
                }),
                Part::Change(Change {
                    deletions: 1,
                    additions: 1,
                    deletion_index: 0,
                    addition_index: 2
                }),
            ]
        );
    }
}
