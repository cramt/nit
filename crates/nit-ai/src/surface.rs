//! The tools an agent sees: one job each, a typed input, and a description that starts with the
//! words an agent searches for. Each maps onto nit's own operations (`tools::call`), so a tool
//! answers exactly as the operation it rests on.
//!
//! Every answer names places as `path:line`, and every tool that takes a place takes it as
//! `at`: `path`, `path:line` or `path:start-end`, so one answer's places are the next call's
//! input. The options (`detail`, `limit`, `offset`, `scope`, `tests`) mean the same everywhere.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::comments::CommentIn;
use crate::desk::{CommentsIn, ReplyIn};

/// How much an answer says: `concise` (the default: what you act on next) or `detailed` (every
/// place and every row).
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Detail {
    Concise,
    Detailed,
}

/// Files to keep: one or several path prefixes or `*.ext`, `!` to leave one out.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(
    untagged,
    expecting = "scope to be a path or a glob (\"src/\", \"*.ts\", \"!test/\"), or a list of them"
)]
pub enum Scope {
    One(String),
    Many(Vec<String>),
}

/// The options every tool takes.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct Options {
    /// `concise` (default) or `detailed`.
    pub detail: Option<Detail>,
    /// Places listed under each heading (40 by default).
    pub limit: Option<u32>,
    /// Continue a cut answer from here: the offset it gave.
    pub offset: Option<u32>,
    /// Keep only these files: "src/", "*.ts", or a list; "!test/" leaves one out.
    pub scope: Option<Scope>,
    /// false leaves test files out.
    pub tests: Option<bool>,
}

impl Options {
    /// As the operations read them.
    fn args(&self) -> Value {
        let mut out = json!({});
        if let Some(d) = self.detail {
            out["detail"] = json!(if d == Detail::Detailed {
                "full"
            } else {
                "normal"
            });
        }
        if let Some(n) = self.limit {
            out["limit"] = json!(n);
        }
        if let Some(n) = self.offset {
            out["offset"] = json!(n);
        }
        match &self.scope {
            Some(Scope::One(s)) => out["scope"] = json!(s),
            Some(Scope::Many(s)) => out["scope"] = json!(s),
            None => {}
        }
        if self.tests == Some(false) {
            out["tests"] = json!(false);
        }
        out
    }
}

/// `review`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewIn {
    /// What to review: a pull request number or URL, a branch, a repository folder ("~/code/app"),
    /// "open" for the review shown in nit, or "here" for this folder's branch. Left out: the
    /// review the tools answer for now, this folder's branch at first.
    pub target: Option<String>,
    #[serde(flatten)]
    pub options: Options,
}

/// `impact`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImpactIn {
    /// Kinds of change to list: signature, returns, throws, literal, body. All by default.
    pub kinds: Option<Vec<String>>,
    #[serde(flatten)]
    pub options: Options,
}

/// `diff`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiffIn {
    /// The changed file's path, or a list of them. Left out: the whole change, migrations and
    /// the files impact lists first, tests and docs last (page on with offset).
    pub at: Option<Scope>,
    #[serde(flatten)]
    pub options: Options,
}

/// `read`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadIn {
    /// "path:start-end" for those lines, "path:line" for the lines around one, "path" for the
    /// file's declarations with their lines.
    pub at: String,
    #[serde(flatten)]
    pub options: Options,
}

/// `symbol`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SymbolIn {
    /// The identifier: a function, type, variable or SQL function name.
    pub name: String,
    /// Where it is written, "path:line": its declaration, callers and type are found from
    /// there. Without it, only its uses.
    pub at: Option<String>,
    /// What to tell: definition, uses, callers, type. Default: definition and uses.
    pub show: Option<Vec<String>>,
    /// true when `at`'s line is in the file as it was before the change.
    pub old: Option<bool>,
    #[serde(flatten)]
    pub options: Options,
}

/// `search`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchIn {
    /// One or several texts to find (literal unless `regex`); several at once answer per text.
    #[serde(default)]
    pub find: Vec<String>,
    /// Code to find by its shape instead of its text, metavariables standing for any node:
    /// "throw new Response($$$)", "try { $$$ } catch ($E) { $$$ }", "$X.status === 429", "postReceipt($A, $B)",
    /// "process.env.$KEY". Comments and strings don't match.
    pub pattern: Option<String>,
    /// The pattern's language when it alone doesn't say ("tsx", "python", "rust").
    pub lang: Option<String>,
    /// true when `find` holds one regular expression.
    pub regex: Option<bool>,
    /// true to find files by name instead of text.
    pub files: Option<bool>,
    #[serde(flatten)]
    pub options: Options,
}

/// `checks`'s input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ChecksIn {
    #[serde(flatten)]
    pub options: Options,
}

/// `source`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SourceIn {
    /// The dependency: its name, with an ecosystem when not the checkout's own (npm:, cargo:,
    /// go:, pypi:) and a version when you mean one: "inngest@3.21.0".
    pub package: String,
    /// Text to find in it.
    pub find: Option<String>,
    /// A file in it to read: "path" or "path:start-end".
    pub at: Option<String>,
    #[serde(flatten)]
    pub options: Options,
}

/// `guideline`'s input (a co-review's own tools only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GuidelineIn {
    /// A guideline's path from the <guidelines> list.
    pub at: String,
}

/// One tool: its name, title, description, input type, and whether it reaches the network.
pub struct Def {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Value,
    /// It reads GitHub or a package registry, not only the checkout.
    pub open_world: bool,
    /// It changes nothing: every one but `comment` and `reply`.
    pub read_only: bool,
}

fn schema<T: JsonSchema>() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12()
        .with(|s| s.inline_subschemas = true)
        .into_generator();
    let mut schema = generator.into_root_schema_for::<T>().to_value();
    if let Some(map) = schema.as_object_mut() {
        for key in ["$schema", "title", "description"] {
            map.remove(key);
        }
    }
    tidy(&mut schema);
    schema
}

/// A schema without what costs a client tokens and tells an agent nothing: number formats and
/// bounds, the line breaks of the doc comments the descriptions come from, and the `null` an
/// optional field may be (leaving it out says the same).
fn tidy(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.remove("format");
            map.remove("minimum");
            if let Some(Value::Array(types)) = map.get("type") {
                let kept: Vec<Value> = types.iter().filter(|t| *t != "null").cloned().collect();
                if let [one] = kept.as_slice() {
                    map.insert("type".into(), one.clone());
                }
            }
            if let Some(Value::Array(values)) = map.get_mut("enum") {
                values.retain(|v| !v.is_null());
            }
            // `anyOf: [the field, null]`: the field, under the outer description.
            if let Some(Value::Array(any)) = map.get("anyOf") {
                if let [field, null] = any.as_slice() {
                    if null.get("type") == Some(&json!("null")) {
                        let mut field = field.clone();
                        if let Some(inner) = field.as_object_mut() {
                            inner.remove("description");
                            map.remove("anyOf");
                            for (k, v) in std::mem::take(inner) {
                                map.entry(k).or_insert(v);
                            }
                        }
                    }
                }
            }
            if let Some(Value::String(d)) = map.get_mut("description") {
                *d = d.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            map.values_mut().for_each(tidy);
        }
        Value::Array(items) => items.iter_mut().for_each(tidy),
        _ => {}
    }
}

/// The tools, in the order a review uses them. `review` is the standing tools' only (nit mcp
/// answers it), `guideline` a co-review's only, `comment`, `comments` and `reply` the standing
/// tools' only.
pub const DEFS: [Def; 12] = [
    Def {
        name: "review",
        title: "Review a pull request or branch",
        description: "Start a code review here, before git diff. For the checked-out branch (\"here\"), a pull request (number or URL) or a branch, one call returns the changed files, the description, and what a plain diff hides: migrations dated before the base's newest, restated SQL functions diffed against the definition they replace, specs and code that read a changed status or message, the repository's rules for the changed files, and failing CI. The other nit tools then answer for that change.",
        schema: schema::<ReviewIn>,
        open_world: true,
        read_only: true,
    },
    Def {
        name: "impact",
        title: "What a change can break",
        description: "What a code change can break, by the kind of change: a changed signature or return lists its callers; a changed thrown value, status, message or string lists what reads it (status checks, catches, message matches, and the OpenAPI or JSON specs that declare it), not its callers; a change inside a body is counted, not listed. Each row says how its uses were found: exact (a language server), by-name (the name matches and no import settled which declaration), by-string (a SQL function: lines of SQL and string literals naming it). Also flags a new migration dated before the base's newest.",
        schema: schema::<ImpactIn>,
        open_world: false,
        read_only: true,
    },
    Def {
        name: "diff",
        title: "What really changed",
        description: "Use instead of git diff. With no at, the whole change: migrations and the files impact lists first, tests and docs last, paged with offset. With at (a path or a list), those files. By syntax: hunks that only reformat and blocks that only moved are set aside, the changed tokens marked «so»; a migration's restated SQL function is its difference from the definition it replaces, not the copy.",
        schema: schema::<DiffIn>,
        open_world: false,
        read_only: true,
    },
    Def {
        name: "read",
        title: "Read a file's lines or declarations",
        description: "Read a file of the checkout: lines with their numbers (\"path:start-end\", or \"path:line\" for the lines around one), or with just \"path\" its declarations and where each is. Use instead of cat, sed or an editor's open.",
        schema: schema::<ReadIn>,
        open_world: false,
        read_only: true,
    },
    Def {
        name: "symbol",
        title: "Find a name's definition, uses and callers",
        description: "Everything about one name: where it is declared (through imports, renames and re-exports), every use in code (not comments or strings, the change's lines first), its callers, and its type and docs. Exact from a language server where one runs, else nit's own reading of imports and syntax; the answer says which.",
        schema: schema::<SymbolIn>,
        open_world: false,
        read_only: true,
    },
    Def {
        name: "search",
        title: "Search the repository's text or file names",
        description: "Search the whole repository for text: one or several literal texts at once (each line tagged with the texts it holds, and a count for each, none included), or a regular expression; or file names; or code by its shape (pattern, ast-grep's: who throws `new Response($$$)`, who catches `try { $$$ } catch ($E) { $$$ }`, who compares `$X.status === 429`, calls `f($A, $B)` with two arguments, reads `process.env.$KEY`), which skips comments and strings. Narrow with scope (\"src/\", \"*.ts\", \"!test/\"). For a name's uses, symbol.",
        schema: schema::<SearchIn>,
        open_world: false,
        read_only: true,
    },
    Def {
        name: "checks",
        title: "The pull request's CI results",
        description: "The pull request's CI checks, failures first, each with the lines it flags and the failing job's log lines. On a branch with no pull request it says so.",
        schema: schema::<ChecksIn>,
        open_world: true,
        read_only: true,
    },
    Def {
        name: "source",
        title: "A dependency's own source code",
        description: "A dependency's own source at the version the project uses: the installed copy (node_modules, the cargo registry, Go's module cache, a virtualenv), else its repository at that version's tag when allowed. Find text in it, read a file of it, or with neither see where it is and its top level. Check what a library returns, throws or defaults to.",
        schema: schema::<SourceIn>,
        open_world: true,
        read_only: true,
    },
    Def {
        name: "guideline",
        title: "Read a project guideline",
        description: "Read one of the project's guidelines in full, as the base branch has it (a path from the <guidelines> list).",
        schema: schema::<GuidelineIn>,
        open_world: false,
        read_only: true,
    },
    Def {
        name: "comment",
        title: "Add draft review comments in nit",
        description: "Write review comments into nit as drafts, on the lines of the diff they are about: the reviewer sees each in nit and accepts, edits or dismisses it. Nothing is posted to GitHub. Use when asked to add, draft, leave or save comments or findings in nit, or in the review. Give them all in one call; the answer says which were added, and why one was not (its line isn't in the diff).",
        schema: schema::<CommentIn>,
        open_world: false,
        read_only: false,
    },
    Def {
        name: "comments",
        title: "The reviewer's comments for you to work through",
        description: "The reviewer's comments in nit on this branch, for you to work through: each with its id, its lines, what it asks, and the thread so far. For each, change the code, then reply. Waits up to 5 minutes for one when none is open: call it again after replying to keep listening. Use when asked to work through, fix or address the comments or the review in nit.",
        schema: schema::<CommentsIn>,
        open_world: false,
        read_only: true,
    },
    Def {
        name: "reply",
        title: "Answer one of the reviewer's comments",
        description: "Answer a comment from comments, by its id, once you've changed the code for it: say what you did, briefly, or ask what you need to know. nit shows it under the comment with the files you changed since your last answer; the reviewer resolves it or answers you.",
        schema: schema::<ReplyIn>,
        open_world: false,
        read_only: false,
    },
];

/// A place as tools take it: `path`, `path:line` or `path:start-end`.
#[must_use]
pub fn place(at: &str) -> (String, Option<(u64, Option<u64>)>) {
    let at = at.trim();
    if let Some((path, lines)) = at.rsplit_once(':') {
        let (start, end) = lines
            .split_once('-')
            .map_or((lines, None), |(a, b)| (a, Some(b)));
        if let Ok(start) = start.trim().parse::<u64>() {
            let end = end.and_then(|e| e.trim().parse::<u64>().ok());
            return (path.to_owned(), Some((start, end)));
        }
    }
    (at.to_owned(), None)
}

/// A typed input from the call's arguments, or an instruction naming the field and the form.
fn input<T: for<'de> Deserialize<'de>>(
    tool: &str,
    args: &Value,
    example: &str,
) -> Result<T, String> {
    serde_json::from_value(args.clone()).map_err(|e| {
        format!("{tool}: {e}. The form: {example}. Full usage: the tool's input schema.")
    })
}

/// Merges `extra` into `args`.
fn with(mut args: Value, extra: Value) -> Value {
    if let (Some(a), Value::Object(e)) = (args.as_object_mut(), extra) {
        a.extend(e);
    }
    args
}

/// What a tool's call maps onto: the operations it runs, in order, with their arguments, and
/// the heading each answer goes under when there are several.
///
/// # Errors
/// An input that isn't the tool's, said with the form it takes.
pub fn plan(tool: &str, args: &Value) -> Result<Vec<(&'static str, Value)>, String> {
    Ok(match tool {
        "impact" => {
            let i: ImpactIn = input(tool, args, r#"{"kinds": ["throws"], "scope": "src/"}"#)?;
            let mut a = i.options.args();
            if let Some(k) = i.kinds {
                a["kinds"] = json!(k);
            }
            vec![("blast_radius", a)]
        }
        "diff" => {
            let i: DiffIn = input(tool, args, r#"{"at": "src/pay.ts"}"#)?;
            let paths = match &i.at {
                None => return Ok(vec![("whole_diff", i.options.args())]),
                Some(Scope::One(at)) => vec![at.clone()],
                Some(Scope::Many(at)) => at.clone(),
            };
            let several = paths.len() > 1;
            paths
                .iter()
                .map(|at| {
                    let (path, _) = place(at);
                    let mut a = with(i.options.args(), json!({"path": path}));
                    if several {
                        a["heading"] = json!(path);
                    }
                    ("semantic_diff", a)
                })
                .collect()
        }
        "read" => plan_read(args)?,
        "symbol" => plan_symbol(args)?,
        "search" => plan_search(args)?,
        "checks" => {
            let i: ChecksIn = input(tool, args, "{}")?;
            vec![("checks", i.options.args())]
        }
        "source" => plan_source(args)?,
        "guideline" => {
            let i: GuidelineIn = input(tool, args, r#"{"at": "AGENTS.md"}"#)?;
            vec![("read_guideline", json!({"path": i.at}))]
        }
        other => return Err(format!("no tool {other:?}")),
    })
}

/// What `read` runs.
fn plan_read(args: &Value) -> Result<Vec<(&'static str, Value)>, String> {
    let tool = "read";
    Ok({
        let i: ReadIn = input(tool, args, r#"{"at": "src/pay.ts:40-90"}"#)?;
        let (path, lines) = place(&i.at);
        match lines {
            None => vec![("outline", with(i.options.args(), json!({"path": path})))],
            Some((start, Some(end))) => vec![(
                "read_file",
                with(
                    i.options.args(),
                    json!({"path": path, "start": start, "end": end}),
                ),
            )],
            Some((line, None)) => vec![(
                "read_file",
                with(
                    i.options.args(),
                    json!({"path": path, "start": line.saturating_sub(15).max(1), "end": line + 30}),
                ),
            )],
        }
    })
}

/// What `symbol` runs.
fn plan_symbol(args: &Value) -> Result<Vec<(&'static str, Value)>, String> {
    let tool = "symbol";
    Ok({
        let i: SymbolIn = input(
            tool,
            args,
            r#"{"name": "postReceipt", "at": "src/receipts.ts:120"}"#,
        )?;
        let show = i
            .show
            .unwrap_or_else(|| vec!["definition".into(), "uses".into()]);
        let base = i.options.args();
        let at = i.at.as_deref().map(place);
        let mut ops = Vec::new();
        for s in &show {
            let positioned = |op: &'static str| -> Result<(&'static str, Value), String> {
                let Some((path, Some((line, _)))) = &at else {
                    return Err(format!(
                            "symbol: show {s} needs `at`, the \"path:line\" where {} is written. Example: {{\"name\": \"{}\", \"at\": \"src/pay.ts:12\", \"show\": [\"{s}\"]}}",
                            i.name, i.name
                        ));
                };
                Ok((
                    op,
                    with(
                        base.clone(),
                        json!({"path": path, "line": line, "name": i.name, "old": i.old.unwrap_or(false)}),
                    ),
                ))
            };
            match s.as_str() {
                    "definition" if at.as_ref().is_some_and(|(_, l)| l.is_some()) => {
                        ops.push(positioned("definition")?);
                    }
                    "definition" => {}
                    "uses" => ops.push(("references", with(base.clone(), json!({"name": i.name})))),
                    "callers" => ops.push(positioned("callers")?),
                    "type" => ops.push(positioned("hover")?),
                    other => {
                        return Err(format!(
                            "symbol: show has {other:?}; it takes definition, uses, callers, type. Example: {{\"name\": \"{}\", \"show\": [\"uses\"]}}",
                            i.name
                        ))
                    }
                }
        }
        ops
    })
}

/// What `search` runs.
fn plan_search(args: &Value) -> Result<Vec<(&'static str, Value)>, String> {
    let tool = "search";
    Ok({
        let i: SearchIn = input(
            tool,
            args,
            r#"{"find": ["Rate limit exceeded", "status === 429"], "scope": "src/"}"#,
        )?;
        if let Some(pattern) = i.pattern.filter(|p| !p.trim().is_empty()) {
            let mut a = with(i.options.args(), json!({"pattern": pattern}));
            if let Some(lang) = i.lang {
                a["lang"] = json!(lang);
            }
            // The files to parse: the scope, with test folders left out when asked.
            let mut within = match &i.options.scope {
                Some(Scope::One(s)) => vec![s.clone()],
                Some(Scope::Many(s)) => s.clone(),
                None => Vec::new(),
            };
            if i.options.tests == Some(false) {
                within.extend(["!test/", "!tests/", "!__tests__/"].map(String::from));
            }
            if !within.is_empty() {
                a["within"] = json!(within.join(" "));
            }
            return Ok(vec![("structural", a)]);
        }
        if i.find.is_empty() {
            return Err(r#"search: give find, one or several texts ({"find": ["Rate limit exceeded"]}), or pattern, code by its shape ({"pattern": "throw new Response($$$)"})"#.into());
        }
        let base = i.options.args();
        // The text search reads its own constraints before the text, and holds a file to all
        // of them: the files to leave out go with each search, and each place to look in is a
        // search of its own, answered under its own heading.
        let scope: Vec<String> = match &i.options.scope {
            Some(Scope::One(s)) => vec![s.clone()],
            Some(Scope::Many(s)) => s.clone(),
            None => Vec::new(),
        };
        let (mut out, within): (Vec<String>, Vec<String>) =
            scope.into_iter().partition(|s| s.starts_with('!'));
        if i.options.tests == Some(false) {
            out.extend(["!test/", "!tests/", "!__tests__/"].map(String::from));
        }
        if within.len() > 1 {
            let mut ops = Vec::new();
            for place in &within {
                let mut one = args.clone();
                let mut kept = vec![json!(place)];
                kept.extend(out.iter().map(|o| json!(o)));
                one["scope"] = json!(kept);
                one.as_object_mut().map(|o| o.remove("tests"));
                for (op, mut a) in plan_search(&one)? {
                    a["heading"] = json!(format!("in {place}"));
                    ops.push((op, a));
                }
            }
            return Ok(ops);
        }
        let constraints = within.into_iter().chain(out).collect::<Vec<_>>().join(" ");
        if i.files == Some(true) {
            vec![("find_files", with(base, json!({"query": i.find.join(" ")})))]
        } else if i.find.len() == 1 || i.regex == Some(true) {
            let query = format!("{constraints} {}", i.find[0]).trim().to_owned();
            vec![(
                "grep",
                with(
                    base,
                    json!({"query": query, "regex": i.regex.unwrap_or(false)}),
                ),
            )]
        } else {
            let mut a = with(base, json!({"patterns": i.find}));
            if !constraints.is_empty() {
                a["constraints"] = json!(constraints);
            }
            vec![("multi_grep", a)]
        }
    })
}

/// What `source` runs.
fn plan_source(args: &Value) -> Result<Vec<(&'static str, Value)>, String> {
    let tool = "source";
    Ok({
        let i: SourceIn = input(
            tool,
            args,
            r#"{"package": "inngest", "find": "NonRetriableError"}"#,
        )?;
        let mut a = with(i.options.args(), json!({"package": i.package}));
        if let Some(q) = i.find {
            a["query"] = json!(q);
        }
        if let Some(at) = i.at {
            let (path, lines) = place(&at);
            a["path"] = json!(path);
            if let Some((start, end)) = lines {
                a["start"] = json!(start);
                a["end"] = json!(end.unwrap_or(start + 60));
            }
        }
        vec![("source", a)]
    })
}

/// The heading of one of several answers in a tool's reply.
fn heading(op: &str) -> &'static str {
    match op {
        "definition" => "Definition",
        "references" => "Uses",
        "callers" => "Callers",
        "hover" => "Type and docs",
        _ => "",
    }
}

/// A tool's answer: its operations' answers, under headings when there are several. An
/// operation that fails says why under its heading; the tool fails only when all of them did.
///
/// # Errors
/// The input's, or every operation's, why.
pub async fn answer(
    tools: &crate::tools::Toolset,
    engine: &Arc<dyn crate::tools::Engine>,
    tool: &str,
    args: &Value,
) -> Result<String, String> {
    if tool == "comment" {
        let i: CommentIn = input(
            tool,
            args,
            r#"{"comments": [{"at": "src/pay.ts:12", "body": "question: what if it is empty?"}]}"#,
        )?;
        return engine.comment(&i.comments).await;
    }
    if tool == "comments" {
        let i: CommentsIn = input(tool, args, "{}")?;
        return engine.open_comments(i.wait != Some(false)).await;
    }
    if tool == "reply" {
        let i: ReplyIn = input(
            tool,
            args,
            r#"{"id": "c_1a2b3c", "body": "Read once into a OnceLock; the tests pass."}"#,
        )?;
        return engine.reply(&i.id, &i.body).await;
    }
    let ops = plan(tool, args)?;
    let several = ops.len() > 1;
    let mut parts = Vec::new();
    let mut failed = 0;
    for (op, a) in &ops {
        let said = crate::tools::call(tools, engine, op, a).await;
        let said = match (tool, op, said) {
            // Nothing to compare by syntax: the plain diff is the answer.
            ("diff", _, Ok(text)) if text.starts_with("nit can't compare") => {
                crate::tools::call(tools, engine, "file_diff", a).await
            }
            (_, _, said) => said,
        };
        let text = match said {
            Ok(text) => text,
            Err(why) => {
                failed += 1;
                why
            }
        };
        if several {
            let title = a["heading"].as_str().unwrap_or_else(|| heading(op));
            parts.push(format!("== {title}\n{}", text.trim_end()));
        } else {
            parts.push(text);
        }
    }
    let joined = crate::tools::capped(
        &parts.join("\n\n"),
        crate::tools::MOST_ANSWER,
        "ask for one part at a time (show one thing, or a narrower scope)",
    );
    if failed == ops.len() {
        Err(joined)
    } else {
        Ok(joined)
    }
}

/// The tool definition a client lists, with its annotations; `review`, `diff` and `read` load
/// upfront in clients that defer the rest (`anthropic/alwaysLoad`): they are what an agent
/// would otherwise reach `git diff` and `cat` for.
#[must_use]
pub fn tool(def: &Def) -> rmcp::model::Tool {
    let schema = (def.schema)();
    let mut hints = rmcp::model::ToolAnnotations::new()
        .read_only(def.read_only)
        .open_world(def.open_world);
    if !def.read_only {
        // Asked twice it adds nothing new, and it takes nothing away.
        hints = hints.destructive(false).idempotent(true);
    }
    let mut tool = rmcp::model::Tool::new(
        def.name,
        def.description,
        Arc::new(schema.as_object().cloned().unwrap_or_default()),
    )
    .with_title(def.title)
    .annotate(hints);
    if ["review", "diff", "read"].contains(&def.name) {
        let mut meta = rmcp::model::MetaObject::new();
        meta.insert("anthropic/alwaysLoad".into(), json!(true));
        tool = tool.with_meta(meta);
    }
    tool
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_a_path_a_line_or_a_range() {
        assert_eq!(place("src/a.ts"), ("src/a.ts".into(), None));
        assert_eq!(place("src/a.ts:12"), ("src/a.ts".into(), Some((12, None))));
        assert_eq!(
            place("src/a.ts:12-40"),
            ("src/a.ts".into(), Some((12, Some(40))))
        );
        assert_eq!(place("C:/x.ts"), ("C:/x.ts".into(), None));
        assert_eq!(
            place("routes/$id.tsx:9"),
            ("routes/$id.tsx".into(), Some((9, None)))
        );
    }

    #[test]
    fn each_tool_maps_onto_its_operations() {
        let ops =
            |tool: &str, args: Value| -> Vec<(&'static str, Value)> { plan(tool, &args).unwrap() };
        assert_eq!(
            ops("read", json!({"at": "a.ts:10-20"}))[0],
            ("read_file", json!({"path": "a.ts", "start": 10, "end": 20}))
        );
        assert_eq!(
            ops("read", json!({"at": "a.ts"}))[0],
            ("outline", json!({"path": "a.ts"}))
        );
        assert_eq!(
            ops("read", json!({"at": "a.ts:40"}))[0].1["start"],
            json!(25)
        );
        let s = ops("symbol", json!({"name": "pay", "at": "a.ts:4"}));
        assert_eq!(
            s.iter().map(|(op, _)| *op).collect::<Vec<_>>(),
            ["definition", "references"]
        );
        assert_eq!(ops("symbol", json!({"name": "pay"})).len(), 1);
        assert_eq!(
            ops(
                "search",
                json!({"find": ["a", "b"], "scope": "src/", "tests": false})
            )[0],
            (
                "multi_grep",
                json!({"patterns": ["a", "b"], "constraints": "src/ !test/ !tests/ !__tests__/", "scope": "src/", "tests": false})
            )
        );
        assert_eq!(
            ops("search", json!({"find": ["a"]}))[0],
            ("grep", json!({"query": "a", "regex": false}))
        );
        // Two places to look in are two searches: the text search holds a file to every
        // constraint, so together they'd find nothing.
        let two = ops(
            "search",
            json!({"find": ["a"], "scope": ["src/", "lib/", "!vendor/"]}),
        );
        let queries: Vec<(&str, &str)> = two
            .iter()
            .map(|(_, a)| (a["query"].as_str().unwrap(), a["heading"].as_str().unwrap()))
            .collect();
        assert_eq!(
            queries,
            [
                ("src/ !vendor/ a", "in src/"),
                ("lib/ !vendor/ a", "in lib/")
            ]
        );
        assert_eq!(
            ops("impact", json!({"kinds": ["throws"], "detail": "detailed"}))[0],
            (
                "blast_radius",
                json!({"kinds": ["throws"], "detail": "full"})
            )
        );
    }

    /// Errors are instructions: what was wrong, and the right form.
    #[test]
    fn a_wrong_call_says_what_to_send() {
        let e = plan("read", &json!({"path": "a.ts"})).unwrap_err();
        assert!(
            e.starts_with("read: missing field `at`")
                && e.contains(r#"{"at": "src/pay.ts:40-90"}"#),
            "{e}"
        );
        let e = plan("symbol", &json!({"name": "pay", "show": ["callers"]})).unwrap_err();
        assert!(
            e.contains("needs `at`") && e.contains(r#""at": "src/pay.ts:12""#),
            "{e}"
        );
        let e = plan("search", &json!({"find": []})).unwrap_err();
        assert!(e.contains(r#"{"find": ["Rate limit exceeded"]}"#), "{e}");
        let e = plan("search", &json!({"find": ["x"], "scope": 7})).unwrap_err();
        assert!(e.contains("scope to be a path or a glob"), "{e}");
        let e = plan("impact", &json!({"detail": "brief"})).unwrap_err();
        assert!(e.contains("`concise`") && e.contains("`detailed`"), "{e}");
        assert!(plan("symbol", &json!({"name": "x", "show": ["nope"]}))
            .unwrap_err()
            .contains("definition, uses, callers, type"));
    }

    #[test]
    fn every_tool_has_a_schema_a_title_and_says_whether_it_only_reads() {
        for def in &DEFS {
            let t = tool(def);
            let v = serde_json::to_value(&t).unwrap();
            assert_eq!(v["inputSchema"]["type"], "object", "{}", def.name);
            let schema = v["inputSchema"].to_string();
            assert!(!schema.contains("null"), "{}: {schema}", def.name);
            let reads = !["comment", "reply"].contains(&def.name);
            assert_eq!(v["annotations"]["readOnlyHint"], reads, "{}", def.name);
            if !reads {
                assert_eq!(v["annotations"]["destructiveHint"], false, "{}", def.name);
            }
            assert!(v["title"].is_string(), "{}", def.name);
            assert!(
                def.description.len() <= 1024,
                "{} is {} long",
                def.name,
                def.description.len()
            );
        }
        let review = serde_json::to_value(tool(&DEFS[0])).unwrap();
        assert_eq!(review["_meta"]["anthropic/alwaysLoad"], true);
    }
}
