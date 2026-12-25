//! Search by code shape: an ast-grep pattern (`console.log($A)`, `fn $NAME($$$ARGS)`) matched
//! against the syntax tree of every indexed file of one language: any of ast-grep's 25.

use ast_grep_core::matcher::Pattern;
use ast_grep_core::tree_sitter::LanguageExt;

use crate::cols::{to_u32, utf16_at};
use crate::finder::{parallel, read};
use crate::tokens::diff_language;
use crate::{DiffLang, EngineError, Finder};

/// Where a pattern matched. Lines are 1-based; columns are UTF-16 units.
#[derive(Debug)]
pub struct StructuralMatch {
    pub path: String,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    /// The match's first line.
    pub text: String,
}

#[derive(Debug, Default)]
pub struct StructuralMatches {
    pub matches: Vec<StructuralMatch>,
    /// More matched than `limit`.
    pub truncated: bool,
}

fn matches_in(
    finder: &Finder,
    path: &str,
    lang: DiffLang,
    pattern: &Pattern,
) -> Vec<StructuralMatch> {
    let Some(source) = read(finder.root(), path) else {
        return Vec::new();
    };
    let lines: Vec<&str> = source.split('\n').collect();
    let grep = lang.ast_grep(source.as_str());
    grep.root()
        .find_all(pattern)
        .map(|m| {
            let (start, end) = (m.start_pos(), m.end_pos());
            let ((row, col), (end_row, end_col)) = (start.byte_point(), end.byte_point());
            let line = |row: usize| lines.get(row).copied().unwrap_or_default();
            StructuralMatch {
                path: path.to_owned(),
                line: to_u32(row + 1),
                col: utf16_at(line(row), col),
                end_line: to_u32(end_row + 1),
                end_col: utf16_at(line(end_row), end_col),
                text: line(row).trim().to_owned(),
            }
        })
        .collect()
}

impl Finder {
    /// Every place `pattern` matches in the indexed files of `lang`, in index order.
    ///
    /// # Errors
    /// When the pattern doesn't parse as `lang`, or the index is closed.
    pub fn structural(
        &self,
        pattern: &str,
        lang: DiffLang,
        limit: usize,
    ) -> Result<StructuralMatches, EngineError> {
        let pattern =
            Pattern::try_new(pattern, lang).map_err(|e| EngineError::Pattern(e.to_string()))?;
        let paths = self.paths(|path| diff_language(path) == Some(lang))?;
        // Every file of the language is parsed even after `limit` is reached; stop
        // early with a shared counter if a repo makes this slow.
        let mut matches: Vec<StructuralMatch> =
            parallel(&paths, |path| matches_in(self, path, lang, &pattern))
                .into_iter()
                .flatten()
                .collect();
        let truncated = matches.len() > limit;
        matches.truncate(limit);
        Ok(StructuralMatches { matches, truncated })
    }
}

/// Where a pattern matched, the languages it was read as, and how many files were parsed.
#[derive(Debug, Default)]
pub struct Shaped {
    pub matches: Vec<StructuralMatch>,
    /// More matched than the limit.
    pub truncated: bool,
    /// The languages the pattern parses as, among the files that could hold it.
    pub langs: Vec<String>,
    /// The files parsed: only those that hold the pattern's rarest-looking word.
    pub parsed: usize,
}

/// The words and numbers a pattern spells out, outside its metavariables (`$A`, `$$$ARGS`):
/// a file without any one of them can't match.
fn literal_words(pattern: &str) -> Vec<String> {
    let mut words: Vec<String> = pattern
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.starts_with('$') && w.len() >= 3)
        .map(str::to_owned)
        .collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.len()));
    words.dedup();
    words.truncate(MOST_WORDS);
    words
}

/// The most of a pattern's words searched for to narrow the files to parse.
const MOST_WORDS: usize = 4;

impl Finder {
    /// Every place `pattern` matches, in `lang` or in every language it parses as among the
    /// files that could hold it. A file is parsed only when it holds the pattern's longest
    /// literal word, found first by the index's word search.
    ///
    /// # Errors
    /// When the pattern parses as none of the languages tried (the message is the first
    /// language's), or the index is closed.
    pub fn shaped(
        &self,
        pattern: &str,
        lang: Option<DiffLang>,
        within: &dyn Fn(&str) -> bool,
        limit: usize,
    ) -> Result<Shaped, EngineError> {
        // The fewest files any one word is in, counting only a word searched to the end: a
        // word too common for that narrows nothing reliably.
        let mut narrowest: Option<Vec<String>> = None;
        for word in literal_words(pattern) {
            let (files, all) = self.files_with_word(&word)?;
            if all && narrowest.as_ref().is_none_or(|n| files.len() < n.len()) {
                narrowest = Some(files);
            }
        }
        let candidates: Vec<String> = match narrowest {
            Some(files) => files
                .into_iter()
                .filter(|p| diff_language(p).is_some() && within(p))
                .collect(),
            None => self.paths(|p| diff_language(p).is_some() && within(p))?,
        };
        let mut langs: Vec<DiffLang> = match lang {
            Some(lang) => vec![lang],
            None => candidates.iter().filter_map(|p| diff_language(p)).collect(),
        };
        langs.sort_by_key(|l| format!("{l:?}"));
        langs.dedup();
        let mut first_error = None;
        let mut patterns = Vec::new();
        for l in langs {
            // tree-sitter reads past a syntax error, so a pattern that doesn't parse would
            // still match something: one with an error in its own tree is refused.
            let broken = l
                .ast_grep(ast_grep_core::Language::pre_process_pattern(&l, pattern))
                .root()
                .dfs()
                .any(|n| n.is_error() || n.is_missing());
            match Pattern::try_new(pattern, l) {
                Ok(_) if broken => {
                    first_error.get_or_insert_with(|| format!("{l}: it doesn't parse as {l} code"));
                }
                Ok(p) => patterns.push((l, p)),
                Err(e) => {
                    first_error.get_or_insert_with(|| format!("{l}: {e}"));
                }
            }
        }
        if patterns.is_empty() {
            return match first_error {
                Some(e) => Err(EngineError::Pattern(e)),
                None => Ok(Shaped::default()),
            };
        }
        let files: Vec<(&str, usize)> = candidates
            .iter()
            .filter_map(|path| {
                let lang = diff_language(path)?;
                let at = patterns.iter().position(|(l, _)| *l == lang)?;
                Some((path.as_str(), at))
            })
            .collect();
        let mut matches: Vec<StructuralMatch> = parallel(&files, |(path, at)| {
            let (lang, pattern) = &patterns[*at];
            matches_in(self, path, *lang, pattern)
        })
        .into_iter()
        .flatten()
        .collect();
        matches.sort_by(|a, b| (&a.path, a.line, a.col).cmp(&(&b.path, b.line, b.col)));
        let truncated = matches.len() > limit;
        matches.truncate(limit);
        Ok(Shaped {
            matches,
            truncated,
            langs: patterns.iter().map(|(l, _)| l.to_string()).collect(),
            parsed: files.len(),
        })
    }
}
