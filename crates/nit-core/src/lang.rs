//! The languages nit reads, each with its grammar and compiled queries, built once per process.

use std::cell::RefCell;
use std::str::FromStr;
use std::sync::OnceLock;

use tree_sitter::{Language, Parser, Query, Tree};

use crate::EngineError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Go,
    Rust,
    Java,
    CSharp,
    Ruby,
    Php,
    Cpp,
    Sql,
    Shell,
    Css,
    Zig,
}

impl Lang {
    pub const ALL: [Self; 15] = [
        Self::TypeScript,
        Self::Tsx,
        Self::JavaScript,
        Self::Python,
        Self::Go,
        Self::Rust,
        Self::Java,
        Self::CSharp,
        Self::Ruby,
        Self::Php,
        Self::Cpp,
        Self::Sql,
        Self::Shell,
        Self::Css,
        Self::Zig,
    ];

    /// nit's name for the grammar (`Grammar` in web/core/types.ts).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Go => "go",
            Self::Rust => "rust",
            Self::Java => "java",
            Self::CSharp => "csharp",
            Self::Ruby => "ruby",
            Self::Php => "php",
            Self::Cpp => "cpp",
            Self::Sql => "sql",
            Self::Shell => "shell",
            Self::Css => "css",
            Self::Zig => "zig",
        }
    }

    /// The language of a file, by its extension.
    #[must_use]
    pub fn from_path(path: &str) -> Option<Self> {
        let (_, ext) = path.rsplit_once('.')?;
        Some(match ext.to_ascii_lowercase().as_str() {
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "py" => Self::Python,
            "go" => Self::Go,
            "rs" => Self::Rust,
            "java" => Self::Java,
            "cs" => Self::CSharp,
            "rb" => Self::Ruby,
            "php" => Self::Php,
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "h" => Self::Cpp,
            "sql" | "psql" | "pgsql" => Self::Sql,
            "sh" | "bash" | "zsh" => Self::Shell,
            "css" => Self::Css,
            "zig" => Self::Zig,
            _ => return None,
        })
    }

    pub(crate) fn language(self) -> Language {
        match self {
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Java => tree_sitter_java::LANGUAGE.into(),
            Self::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Self::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Self::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Self::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Self::Sql => tree_sitter_sequel::LANGUAGE.into(),
            Self::Shell => tree_sitter_bash::LANGUAGE.into(),
            Self::Css => tree_sitter_css::LANGUAGE.into(),
            Self::Zig => tree_sitter_zig::LANGUAGE.into(),
        }
    }

    pub(crate) const fn is_js_like(self) -> bool {
        matches!(self, Self::TypeScript | Self::Tsx | Self::JavaScript)
    }

    /// Whether a name declared outside any type can be written after a `.`, with a module,
    /// package or namespace before it. Not where those are reached with `::` or a backslash.
    #[must_use]
    pub const fn dots_into_modules(self) -> bool {
        !matches!(self, Self::Rust | Self::Cpp | Self::Php)
    }

    /// Whether a method's name can stand on its own: the receiver left out, or in JavaScript
    /// and TypeScript the method taken out of its object (`const { start } = api`).
    #[must_use]
    pub const fn bare_methods(self) -> bool {
        !matches!(self, Self::Rust | Self::Python | Self::Go | Self::Php)
    }

    /// Whether a method named after a `.` or `->` is always called there: without the call the
    /// name is a field's.
    #[must_use]
    pub const fn methods_are_called(self) -> bool {
        matches!(self, Self::Rust | Self::Java | Self::Php | Self::Cpp)
    }

    /// Whether a local hides a method of its name where the name is called. Not where a
    /// called name is always the method.
    #[must_use]
    pub const fn locals_hide_calls(self) -> bool {
        !matches!(self, Self::Java | Self::Ruby)
    }

    /// Whether a name another file declares can be written on its own only once it is
    /// imported (`import`, `from … import`, `use`): a bare use in a file that neither declares
    /// nor imports it is something else. Not where a package or namespace shares names across
    /// files without one (Go, Java, C#), nor where everything loaded is global (Ruby, PHP, C).
    #[must_use]
    pub const fn imports_every_name(self) -> bool {
        self.is_js_like() || matches!(self, Self::Python | Self::Rust)
    }

    /// Whether code in this language can name what a file in `other` declares.
    #[must_use]
    pub const fn shares_names_with(self, other: Self) -> bool {
        self as u8 == other as u8 || (self.is_js_like() && other.is_js_like())
    }
}

impl FromStr for Lang {
    type Err = EngineError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|lang| lang.name() == name)
            .ok_or_else(|| EngineError::UnsupportedLanguage(name.to_owned()))
    }
}

// The tree-sitter queries, in crates/nit-core/queries.
macro_rules! scm {
    ($($file:literal),+) => {
        concat!($(include_str!(concat!("../queries/", $file, ".scm"))),+)
    };
}

const JS: &str = scm!("javascript", "javascript-extra");
const TS: &str = scm!(
    "javascript",
    "javascript-extra",
    "typescript",
    "typescript-extra"
);
const OUTLINE_TS: &str = scm!("outline-js", "outline-ts");
const OUTLINE_JS: &str = scm!("outline-js", "outline-js-only");

/// What a capture means to the symbol collector, resolved once so matching compares no strings.
#[derive(Clone, Copy)]
pub(crate) enum Role {
    Other,
    Name,
    /// The callee of a test block (`describe`, `it`…).
    Fn,
    /// The symbol's node; the kind is the capture name's suffix.
    Symbol(&'static str),
}

/// A query whose matches are symbols: `@definition.<kind>` or `@item.<kind>`, with a `@name`.
pub(crate) struct Tags {
    pub(crate) query: Query,
    /// By capture index.
    pub(crate) roles: Vec<Role>,
    /// The kind a later, more telling match may replace ("constant", "variable").
    pub(crate) weak: &'static str,
    /// Names may be written in quotes that are not part of them (SQL's `"invoice"`).
    pub(crate) quoted_names: bool,
}

/// The query that marks what a file exports (nit's exported-*.scm): `@exported` on a
/// declaration or its name, `@exported.name` on a name exported from elsewhere in the file.
pub(crate) struct Exports {
    pub(crate) query: Query,
    pub(crate) node: Option<u32>,
    pub(crate) name: Option<u32>,
}

pub(crate) struct Grammar {
    pub(crate) lang: Lang,
    pub(crate) exports: Option<Exports>,
    language: Language,
    pub(crate) definitions: Tags,
    pub(crate) outline: Option<Tags>,
}

fn tags(
    lang: Lang,
    language: &Language,
    source: &str,
    prefix: &str,
    weak: &'static str,
) -> Result<Tags, EngineError> {
    let query =
        Query::new(language, source).map_err(|source| EngineError::Query { lang, source })?;
    let roles = query
        .capture_names()
        .iter()
        .map(|name| match *name {
            "name" => Role::Name,
            "fn" => Role::Fn,
            // Kinds live as long as the process: a few dozen short strings, leaked once.
            _ => name.strip_prefix(prefix).map_or(Role::Other, |kind| {
                Role::Symbol(String::leak(kind.to_owned()))
            }),
        })
        .collect();
    Ok(Tags {
        query,
        roles,
        weak,
        quoted_names: lang == Lang::Sql,
    })
}

fn build(lang: Lang) -> Result<Grammar, EngineError> {
    let language = lang.language();
    let (definitions, outline): (&str, Option<&str>) = match lang {
        Lang::TypeScript | Lang::Tsx => (TS, Some(OUTLINE_TS)),
        Lang::JavaScript => (JS, Some(OUTLINE_JS)),
        Lang::Python => (scm!("python"), None),
        Lang::Go => (scm!("go"), None),
        Lang::Rust => (scm!("rust"), None),
        Lang::Java => (scm!("java"), None),
        Lang::CSharp => (scm!("c-sharp"), None),
        Lang::Ruby => (scm!("ruby"), None),
        Lang::Php => (scm!("php"), None),
        Lang::Cpp => (scm!("cpp"), None),
        Lang::Sql => (scm!("sql"), None),
        Lang::Shell => (scm!("shell"), None),
        Lang::Css => (scm!("css"), None),
        Lang::Zig => (scm!("zig"), None),
    };
    let exports = match lang {
        Lang::TypeScript | Lang::Tsx | Lang::JavaScript => Some(scm!("exported-js")),
        Lang::Go => Some(scm!("exported-go")),
        Lang::Rust => Some(scm!("exported-rust")),
        Lang::Java => Some(scm!("exported-java")),
        Lang::CSharp => Some(scm!("exported-c-sharp")),
        Lang::Python => Some(scm!("exported-python")),
        Lang::Ruby => Some(scm!("exported-ruby")),
        Lang::Php => Some(scm!("exported-php")),
        Lang::Cpp => Some(scm!("exported-cpp")),
        Lang::Zig => Some(scm!("exported-zig")),
        // Nothing in these is kept from other files: a table, a function, a rule is there for all.
        Lang::Sql | Lang::Shell | Lang::Css => None,
    }
    .map(|source| {
        let query =
            Query::new(&language, source).map_err(|source| EngineError::Query { lang, source })?;
        Ok::<_, EngineError>(Exports {
            node: query.capture_index_for_name("exported"),
            name: query.capture_index_for_name("exported.name"),
            query,
        })
    })
    .transpose()?;
    Ok(Grammar {
        definitions: tags(lang, &language, definitions, "definition.", "constant")?,
        outline: outline
            .map(|source| tags(lang, &language, source, "item.", "variable"))
            .transpose()?,
        lang,
        exports,
        language,
    })
}

pub(crate) fn grammar(lang: Lang) -> Result<&'static Grammar, EngineError> {
    static GRAMMARS: [OnceLock<Grammar>; Lang::ALL.len()] =
        [const { OnceLock::new() }; Lang::ALL.len()];
    let cell = &GRAMMARS[lang as usize];
    if let Some(grammar) = cell.get() {
        return Ok(grammar);
    }
    // A failure isn't stored, so it is reported every time rather than once.
    let built = build(lang)?;
    Ok(cell.get_or_init(|| built))
}

/// Parses with this thread's parser: one allocation per thread, reused across files.
pub(crate) fn parse(grammar: &Grammar, source: &str) -> Result<Tree, EngineError> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new());
    }
    PARSER.with_borrow_mut(|parser| {
        parser
            .set_language(&grammar.language)
            .map_err(|source| EngineError::Language {
                lang: grammar.lang,
                source,
            })?;
        parser.parse(source, None).ok_or(EngineError::Parse)
    })
}
