//! The code-intelligence seam: exact definitions, references and outlines when a language server
//! can give them, nit's own tree-sitter engine when it cannot. Every answer says where it came
//! from, and "not ready" is an answer of its own, so a server still loading a project is never
//! taken to mean "nothing found".

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// A place in the review's checkout: a path relative to its root, a 1-based line and a 0-based
/// column in UTF-16 code units, as the page counts them. A definition outside the checkout (a
/// dependency, the standard library) has an absolute path and says which package it is in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    pub path: String,
    pub line: u32,
    pub col: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<crate::outside::Outside>,
}

impl Place {
    /// A place in the checkout.
    #[must_use]
    pub fn new(path: impl Into<String>, line: u32, col: u32) -> Self {
        Self {
            path: path.into(),
            line,
            col,
            outside: None,
        }
    }
}

/// One entry of a file's outline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineSymbol {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub end_line: u32,
    pub name_line: u32,
    pub name_col: u32,
}

/// Which provider answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Lsp,
    TreeSitter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer<T> {
    Found(T),
    /// The provider is starting, loading the project or too busy to answer in time: ask another
    /// one, and say so.
    NotReady,
    /// The provider cannot answer this (not installed, crashed, a file it does not serve), with
    /// why, for one line in the log.
    Unavailable(String),
}

/// Whether a provider can run here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntelProbe {
    pub installed: bool,
    pub version: Option<String>,
    pub note: Option<String>,
}

#[async_trait]
pub trait CodeIntel: Send + Sync {
    fn source(&self) -> Source;
    /// Never fails: a failure is a probe state.
    async fn probe(&self) -> IntelProbe;
    /// Where the identifier at `line`:`col` of `path` (new side) is defined.
    async fn definition(&self, path: &str, line: u32, col: u32) -> Answer<Vec<Place>>;
    /// Where it is used, its declaration included.
    async fn references(&self, path: &str, line: u32, col: u32) -> Answer<Vec<Place>>;
    async fn document_symbols(&self, path: &str) -> Answer<Vec<OutlineSymbol>>;
    /// What is known about the identifier there (its type, its docs) as Markdown, or `None` when
    /// there is nothing to say. Only a language server knows; a provider without one says so.
    async fn hover(&self, _path: &str, _line: u32, _col: u32) -> Answer<Option<String>> {
        Answer::Unavailable("no hover from this provider".into())
    }
    /// Where the type of the identifier there is defined.
    async fn type_definition(&self, _path: &str, _line: u32, _col: u32) -> Answer<Vec<Place>> {
        Answer::Unavailable("no type definitions from this provider".into())
    }
    /// What implements the interface, trait or method there.
    async fn implementations(&self, _path: &str, _line: u32, _col: u32) -> Answer<Vec<Place>> {
        Answer::Unavailable("no implementations from this provider".into())
    }
    /// Where the function there is called from: each call.
    async fn incoming_calls(&self, _path: &str, _line: u32, _col: u32) -> Answer<Vec<Place>> {
        Answer::Unavailable("no callers from this provider".into())
    }
}
