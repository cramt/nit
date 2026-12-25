//! What each release brings: `CHANGES.md`, one `## <version>` section each, newest first. This
//! nit carries its own, to say what changed once it has updated; a newer release's comes with
//! its downloads, to say what it would bring before it is installed.

use std::time::Duration;

use nit_app::store::{data_dir, Store, StoreError};
use serde_json::json;

use super::selfcmd;
use super::VERSION;

/// The notes of this nit and every release before it.
pub const CHANGES: &str = include_str!("../../../../CHANGES.md");

/// The version whose notes were last shown, kept with nit's settings.
const SEEN: &str = "changes-seen";

/// The versions `text` has notes for, newest first.
fn versions(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
}

/// The version notes go back to when this nit shows what changed, if it hasn't yet: the one
/// last shown, or for someone who used nit before it kept that, the release before this one.
#[must_use]
pub fn notes_from(seen: Option<&str>) -> Option<String> {
    match seen {
        Some(seen) => selfcmd::newer(VERSION, seen).then(|| seen.to_owned()),
        None => versions(CHANGES)
            .find(|v| selfcmd::newer(VERSION, v))
            .map(str::to_owned),
    }
}

/// What `settings` says of the notes: the version they go back to, if they are unseen.
#[must_use]
pub fn unseen(settings: &Store) -> Option<String> {
    notes_from(settings.setting(SEEN).as_str())
}

/// The notes up to this version are seen.
///
/// # Errors
/// The settings couldn't be saved.
pub fn seen(settings: &Store) -> Result<(), StoreError> {
    settings.set_setting(SEEN, &json!(VERSION))
}

/// A nit that starts with nothing reviewed yet is a new one: it has nothing to say changed.
pub fn settle(settings: &Store, reviewed_before: bool) {
    if !reviewed_before && settings.setting(SEEN).is_null() {
        let _ = seen(settings);
    }
}

/// "1.15.1": three numbers and nothing else, as a release's version is.
#[must_use]
pub fn is_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The notes of `version`: this nit's own, or a release's from its downloads, kept once read.
///
/// # Errors
/// Why they couldn't be read, in a line.
pub async fn of_release(version: &str) -> Result<String, String> {
    if !is_version(version) {
        return Err(format!("{version} isn't a version of nit."));
    }
    if version == VERSION || selfcmd::newer(VERSION, version) {
        return Ok(CHANGES.to_owned());
    }
    let kept = data_dir().join("changes").join(format!("{version}.md"));
    if let Ok(text) = std::fs::read_to_string(&kept) {
        return Ok(text);
    }
    let url = selfcmd::asset_url(version, "CHANGES.md");
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default();
    let missing = || format!("nit {version}'s notes couldn't be read.");
    let res = client.get(&url).send().await.map_err(|_| missing())?;
    if !res.status().is_success() {
        return Err(missing());
    }
    let text = res.text().await.map_err(|_| missing())?;
    if !versions(&text).any(|v| v == version) {
        return Err(missing());
    }
    // Not kept only means reading it again next time.
    if let Some(dir) = kept.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&kept, &text);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_nit_carries_its_own_notes_newest_first() {
        let all: Vec<&str> = versions(CHANGES).collect();
        assert_eq!(
            all.first(),
            Some(&VERSION),
            "CHANGES.md has no section for {VERSION}: a release adds its notes with its version"
        );
        for pair in all.windows(2) {
            assert!(
                selfcmd::newer(pair[0], pair[1]),
                "{} after {}",
                pair[1],
                pair[0]
            );
        }
        let this = CHANGES.split("\n## ").nth(1).unwrap_or_default();
        assert!(
            this.lines().any(|l| l.starts_with("- ")),
            "{VERSION}'s notes say nothing"
        );
    }

    #[test]
    fn notes_go_back_to_the_version_last_shown_or_the_release_before_this_one() {
        assert_eq!(notes_from(Some(VERSION)), None);
        assert_eq!(notes_from(Some("1.3.0")).as_deref(), Some("1.3.0"));
        let before = versions(CHANGES).nth(1).map(str::to_owned);
        assert!(before.is_some());
        assert_eq!(notes_from(None), before);
    }

    #[test]
    fn only_a_release_version_is_asked_for() {
        assert!(is_version("1.15.1"));
        for v in [
            "1.15", "1.15.1.2", "v1.15.1", "1..1", "../1.2.3", "1.2.x", "",
        ] {
            assert!(!is_version(v), "{v}");
        }
    }
}
