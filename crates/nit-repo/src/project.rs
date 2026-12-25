//! What a repository tells nit about itself: `.nit/config.toml` at its root, kept in git so a
//! team shares one answer. It says what the repository's files are (generated, tests, docs),
//! in the same words as your own config.toml, and holds nothing nit runs.

use std::path::Path;

use serde::Deserialize;

use nit_app::conf::Files;

/// The file, from the repository's root.
pub const FILE: &str = ".nit/config.toml";

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Project {
    /// Patterns for what a file is. Your own patterns win over these; these win over
    /// .gitattributes and nit's conventions.
    pub files: Files,
}

/// The repository's own settings; none when it has no file, or one that isn't TOML.
#[must_use]
pub fn read(root: &Path) -> Project {
    std::fs::read_to_string(root.join(FILE))
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

/// Adds `path` to the repository's generated files, keeping whatever else the file says.
///
/// # Errors
/// With what to tell the reader, when the file can't be read as TOML or written.
pub fn add_generated(root: &Path, path: &str) -> Result<(), String> {
    let file = root.join(FILE);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("{FILE} isn't TOML: {e}"))?;
    let not = |what: &str| format!("{FILE}: {what} isn't what nit expects there");
    let files = doc.entry("files").or_insert(toml_edit::table());
    let files = files.as_table_mut().ok_or_else(|| not("files"))?;
    let list = files
        .entry("generated")
        .or_insert(toml_edit::value(toml_edit::Array::new()));
    let list = list.as_array_mut().ok_or_else(|| not("files.generated"))?;
    // The path itself, not a pattern: `[` or `*` in a file's name must not match others.
    let pattern = globset::escape(path);
    if !list.iter().any(|v| v.as_str() == Some(&pattern)) {
        list.push(pattern);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, doc.to_string()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::categories::categorize;
    use nit_app::types::FileCategory;

    #[tokio::test]
    async fn a_repository_says_which_of_its_files_are_generated() {
        let dir = crate::git::tests::repo();
        let root = dir.path();
        let paths = [
            "api+/[id]/schema.json".to_owned(),
            "api+/x/schema.json".to_owned(),
        ];
        assert!(categorize(root, &paths, &Files::default()).await.is_empty());

        // Added twice is there once, beside what the file already said.
        std::fs::create_dir(root.join(".nit")).unwrap();
        std::fs::write(root.join(FILE), "# ours\n[files]\ntests = [\"e2e/**\"]\n").unwrap();
        add_generated(root, &paths[0]).unwrap();
        add_generated(root, &paths[0]).unwrap();
        let text = std::fs::read_to_string(root.join(FILE)).unwrap();
        assert!(text.starts_with("# ours\n"), "{text}");
        assert_eq!(read(root).files.tests, ["e2e/**"]);
        assert_eq!(read(root).files.generated.len(), 1);

        // Only that file, though its name has what a pattern would read as a set.
        let kinds = categorize(root, &paths, &Files::default()).await;
        assert_eq!(kinds.get(&paths[0]), Some(&FileCategory::Generated));
        assert_eq!(kinds.get(&paths[1]), None);
    }
}
