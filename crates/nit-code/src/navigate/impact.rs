//! What a change can break: for each declaration the diff changes or removes, the uses of its
//! name on lines the diff doesn't touch. By name and syntax: a use is left out when the way it
//! is written shows it names something else (a local, a field, another file's own declaration).
//! What syntax can't tell apart stays in: two types' methods with one name share their uses,
//! and the answer says so.

use std::collections::{HashMap, HashSet};
use std::future::Future;

use futures_util::StreamExt;

use nit_core::{is_member, Lang, Reference, Symbol, Written};
use nit_lsp::code_intel::{Answer, Place};
use serde_json::{json, Value};

use super::{blocking, DiffInfo, Navigator};
use crate::patch::{FileDiff, Kind, Part};
use nit_app::sync::lock;
use nit_app::types::Side;

/// The most changed files read for the declarations they touch: a change past it is answered
/// for these and says it was cut.
const MOST_CHANGED_READ: usize = 2000;
/// The most declarations asked about, and the most places listed for each.
const MOST_SYMBOLS: usize = 60;
const MOST_PLACES: usize = 12;
/// The most of a base's changed files read for what a merge breaks.
const MOST_FILES: usize = 300;

/// Where a file's changes sit on its new side, as first and last line: an added line, or for
/// lines only removed, the lines the removal is between.
fn changed_spans(file: &FileDiff) -> Vec<(u32, u32)> {
    let mut spans = Vec::new();
    for hunk in &file.hunks {
        let mut new = hunk.addition_start;
        for part in &hunk.parts {
            match *part {
                Part::Context(lines) => new += lines,
                Part::Change(c) if c.additions == 0 => {
                    spans.push((new.saturating_sub(1), new));
                }
                Part::Change(c) => {
                    spans.extend((new..new + c.additions).map(|line| (line, line)));
                    new += c.additions;
                }
            }
        }
    }
    spans
}

/// The declarations a file's changes sit in: for each change the smallest that holds it, less
/// the ones the change added whole.
fn changed_symbols<'a>(file: &FileDiff, symbols: &'a [Symbol]) -> Vec<&'a Symbol> {
    let spans = changed_spans(file);
    let added: HashSet<u32> = spans
        .iter()
        .filter(|(a, b)| a == b)
        .map(|(a, _)| *a)
        .collect();
    let mut found: Vec<&Symbol> = Vec::new();
    for (first, last) in spans {
        let holds = |s: &&Symbol| s.line <= first && last <= s.end_line;
        let Some(inner) = symbols
            .iter()
            .filter(holds)
            .min_by_key(|s| s.end_line - s.line)
        else {
            continue;
        };
        let new = (inner.line..=inner.end_line).all(|line| added.contains(&line));
        if !new && !found.iter().any(|s| std::ptr::eq(*s, inner)) {
            found.push(inner);
        }
    }
    found
}

/// The declarations a file's changes add whole.
fn added_whole<'a>(file: &FileDiff, symbols: &'a [Symbol]) -> Vec<&'a Symbol> {
    let added: HashSet<u32> = changed_spans(file)
        .into_iter()
        .filter(|(a, b)| a == b)
        .map(|(a, _)| a)
        .collect();
    symbols
        .iter()
        .filter(|s| (s.line..=s.end_line).all(|line| added.contains(&line)))
        .collect()
}

/// A line that declares, drops, alters or grants on the SQL object `name`, rather than using it.
fn sql_declares(name: &str) -> Option<regex::Regex> {
    let name = regex::escape(name);
    regex::Regex::new(&format!(
        r#"(?i)\b(create(\s+or\s+replace)?|drop|alter|comment\s+on|(grant|revoke)\s.*\son)\s+(materialized\s+)?(function|procedure|view|table|type|trigger|policy)\s+(if\s+(not\s+)?exists\s+)?([\w"]+\.)?"?{name}\b"#
    ))
    .ok()
}

/// A declaration the change touches.
#[derive(Clone)]
struct Touched {
    path: String,
    symbol: Symbol,
    /// It was there before the change and isn't now.
    removed: bool,
    /// It sits inside another declaration: its uses there can be a local's.
    nested: bool,
}

impl Touched {
    /// Whether `r`, a match by name for a declaration another one shares its name with
    /// (`contested`), can't be a use of this one. A key (`run: x`, `run: {…}` in a type)
    /// declares another object's property, and a property read off a value that isn't called
    /// names a field, never a function or method that changed. A declarations file (`.d.ts`) only names
    /// types, so it uses only a changed type. Without another declaration of the name, a method
    /// passed around uncalled stays a use.
    fn names_another(&self, r: &Reference, contested: bool) -> bool {
        let runs = matches!(self.symbol.kind, "function" | "method");
        let typed = matches!(
            self.symbol.kind,
            "class" | "interface" | "type" | "enum" | "struct" | "trait"
        );
        if r.path.ends_with(".d.ts") && !typed {
            return true;
        }
        contested
            && runs
            && match r.written {
                Some(Written::Key) => true,
                // Off a value (`line.run`), not a module (`invoicing.postPurchaseInvoice`, the
                // function passed on): uncalled, it reads a field.
                Some(Written::Field) => !r.called,
                _ => false,
            }
    }

    /// Whether the way `r` is written shows it names something other than this declaration.
    fn is_not_named_by(&self, r: &Reference) -> bool {
        // Text in a file nit has no grammar for: it may sit in a comment or a string.
        let Some(written) = r.written else {
            return true;
        };
        let (Some(here), Some(there)) = (Lang::from_path(&r.path), Lang::from_path(&self.path))
        else {
            return false;
        };
        if !here.shares_names_with(there) {
            return true;
        }
        let member = is_member(self.symbol.kind);
        match written {
            Written::Local if r.called && !here.locals_hide_calls() => false,
            // A declaration inside another can itself be the local.
            Written::Local => !(self.nested && r.path == self.path),
            Written::Path => false,
            Written::Bare if member => !here.bare_methods(),
            // The file's own declaration of the name is the one meant there.
            Written::Bare => r.declared_here && r.path != self.path,
            Written::Key | Written::Field | Written::Member if member => {
                self.symbol.kind == "method" && !r.called && here.methods_are_called()
            }
            Written::Key | Written::Field => true,
            Written::Member => !here.dots_into_modules(),
        }
    }
}

/// A line that uses a touched declaration.
#[derive(Clone)]
struct Use {
    path: String,
    line: u32,
    col: u32,
    /// The line's text, for the uses that are listed.
    text: String,
    /// The name stands on its own there (not after a `.` or `::`): in a language where
    /// another file's name must be imported, the file has to bring it in for this to be a use.
    bare: bool,
    /// The line imports the name: listed only for a file with no other use.
    import: bool,
}

impl Use {
    fn of(r: &Reference) -> Self {
        Self {
            path: r.path.clone(),
            line: r.line,
            col: r.col,
            text: r.text.clone(),
            bare: r.written == Some(Written::Bare),
            import: false,
        }
    }
}

/// What still uses one declaration the change touches.
#[derive(Clone)]
struct Radius {
    touched: Touched,
    uses: Vec<Use>,
    ambiguous: bool,
    exact: bool,
    /// Its uses are text: a word in SQL, or a string literal that is exactly the name.
    by_string: bool,
    /// What kind of change it had (`change.rs`): empty where nit didn't read it (removed, SQL).
    change: Vec<&'static str>,
    /// For a changed thrown value or string, what reads it: each value, and the lines.
    readers: Vec<(String, Vec<Use>)>,
}

impl Radius {
    /// Whether its uses are what it can break: a removed declaration's, a changed signature's or
    /// return's. A changed thrown value or string breaks what reads it; a body change, nothing
    /// its callers can see by that change alone.
    fn uses_matter(&self) -> bool {
        self.change.is_empty()
            || self
                .change
                .iter()
                .any(|k| matches!(*k, "signature" | "returns"))
    }
}

/// A patch's blast radius by name and syntax, in the patch's order.
/// How many places still in the old form, per one the change replaced, a refactor can have
/// left before it reads as something else than an unfinished one.
const MOST_LEFT_PER_REPLACED: usize = 2;

/// The most time impact spends asking language servers for exact uses in one answer: past it,
/// it answers with nit's own reading for the rest rather than make the agent wait.
const EXACT_BUDGET: std::time::Duration = std::time::Duration::from_millis(800);

/// How many changed files, or changed declarations, are read at once: each is a few searches
/// of the repository that wait on the disk as much as on a core.
const AT_ONCE: usize = 8;

/// One changed declaration's answer.
enum Outcome {
    Found(Radius),
    Quiet(Value),
    /// The index couldn't be asked.
    Unread,
}

pub(super) struct Impact {
    found: Vec<Radius>,
    /// Calls the change replaced in several places that code it didn't touch still makes.
    old_forms: Vec<Value>,
    /// The declarations it changes or removes that nothing outside the change uses, as the
    /// answer's `quiet` lists them: changed all the same.
    quiet: Vec<Value>,
    truncated: bool,
}

impl Navigator {
    /// The declarations the diff changes or removes, in the patch's order.
    /// The declarations the change touches, and whether it changes more files nit can read
    /// than it reads ([`MOST_CHANGED_READ`]).
    async fn touched(&self, info: &DiffInfo) -> (Vec<Touched>, bool) {
        // Each changed file is read and parsed on its own, several at once, in their order.
        // Past the cap the rest go unread in patch order; read the files with the
        // most changed lines first if a huge change needs a better pick.
        let readable: Vec<&String> = info
            .names
            .iter()
            .filter(|n| Lang::from_path(n).is_some())
            .collect();
        let cut = readable.len() > MOST_CHANGED_READ;
        // A file's last diff in the patch, by its name: found once, not by a scan per file.
        let by_name: HashMap<&str, &FileDiff> =
            info.files.iter().map(|f| (f.name.as_str(), f)).collect();
        let each: Vec<_> = readable
            .into_iter()
            .take(MOST_CHANGED_READ)
            .filter_map(|name| Some(self.touched_in(name, by_name.get(name.as_str())?)))
            .collect();
        let touched = futures_util::stream::iter(each)
            .buffered(AT_ONCE)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .flatten()
            .collect();
        (touched, cut)
    }

    /// The declarations the change touches in the changed file `name`.
    async fn touched_in(&self, name: &String, file: &FileDiff) -> Vec<Touched> {
        let mut out = Vec::new();
        if file.kind == Kind::RenamePure {
            return out;
        }
        let now = match file.kind {
            Kind::Deleted => None,
            _ => self.parsed(name, Side::Additions).await,
        };
        let now_symbols = now.as_ref().map_or(&[][..], |p| p.symbols.as_slice());
        let touched = |symbol: &Symbol, all: &[Symbol], removed| Touched {
            path: name.clone(),
            symbol: symbol.clone(),
            removed,
            nested: symbol.is_nested(all),
        };
        out.extend(
            changed_symbols(file, now_symbols)
                .into_iter()
                .map(|s| touched(s, now_symbols, false)),
        );
        // A migration restates a SQL function or view another file declared: for the
        // database it is that one, changed. `CREATE … FUNCTION name` is a SQL declaration by
        // its text, so no other migration needs parsing to tell.
        if Lang::from_path(name) == Some(Lang::Sql) {
            let restated = added_whole(file, now_symbols)
                .into_iter()
                .filter(|s| matches!(s.kind, "function" | "view"));
            for symbol in restated {
                let (finder, wanted) = (self.finder.clone(), symbol.name.clone());
                let declared = blocking(move || finder.declared_by_text(&wanted)).await;
                if declared.is_ok_and(|d| d.iter().any(|path| path != name)) {
                    out.push(touched(symbol, now_symbols, false));
                }
            }
        }
        if file.kind == Kind::New {
            return out;
        }
        let old_path = file.prev_name.as_deref().unwrap_or(name);
        if let Some(old) = self.parsed(old_path, Side::Deletions).await {
            let gone = old
                .symbols
                .iter()
                .filter(|o| !now_symbols.iter().any(|s| s.name == o.name));
            out.extend(gone.map(|s| touched(s, &old.symbols, true)));
        }
        out
    }

    /// Calls the change replaced with another in several places, that code it left alone still
    /// makes: `{old, new, replaced, left, places}` each, the places at most [`MOST_PLACES`].
    async fn old_forms(&self, info: &DiffInfo) -> Vec<Value> {
        let mut out = Vec::new();
        for r in super::old_form::replacements(&info.files) {
            let (finder, name, in_diff) = (self.finder.clone(), r.old.clone(), info.names.clone());
            let Ok(found) = blocking(move || finder.references(&name, &in_diff)).await else {
                continue;
            };
            let left: Vec<&Reference> = found
                .items
                .iter()
                .filter(|u| u.written.is_some() && !u.definition)
                .filter(|u| !info.added.get(&u.path).is_some_and(|a| a.contains(&u.line)))
                .filter(|u| super::old_form::calls_name(&u.text, &r.old))
                .collect();
            // An unfinished refactor did most of it and missed a few; one that left many more
            // than it changed is a local change, or a call that only looks alike.
            if left.is_empty() || left.len() > r.replaced * MOST_LEFT_PER_REPLACED {
                continue;
            }
            let places: Vec<_> = left
                .iter()
                .take(MOST_PLACES)
                .map(|u| info.location(&u.path, u.line, u.col, &u.text))
                .collect();
            out.push(json!({
                "old": r.old,
                "new": r.new,
                "replaced": r.replaced,
                "left": left.len(),
                "places": places,
            }));
        }
        out
    }

    /// The blast radius of `patch`: `{symbols, uses, files, truncated}`, the declarations with
    /// the most uses first. Only declarations something outside the change still uses are listed.
    pub async fn impact(&self, patch: &str) -> Value {
        let info = self.diff_info(patch);
        let by_name = info.impact.get_or_init(|| self.impact_of(&info)).await;
        let mut value = render(&info, &by_name.found, by_name.truncated);
        value["quiet"] = json!(by_name.quiet);
        value["oldForms"] = json!(by_name.old_forms);
        value
    }

    /// The blast radius with a language server's word on it: `ask` is put the place of each
    /// declaration the change keeps, and where it answers, its references are the uses, exact
    /// and no longer by name. A removed declaration has no place to ask about, and one the
    /// server says nothing on keeps nit's own reading.
    pub async fn impact_exact<F, Fut>(&self, patch: &str, ask: F) -> Value
    where
        F: Fn(String, u32, u32) -> Fut,
        Fut: Future<Output = Answer<Vec<Place>>>,
    {
        let info = self.diff_info(patch);
        if let Some(settled) = info.impact_exact.get() {
            return settled.clone();
        }
        let by_name = info.impact.get_or_init(|| self.impact_of(&info)).await;
        let (mut found, mut settled) = (Vec::new(), true);
        let started = std::time::Instant::now();
        for radius in &by_name.found {
            let t = &radius.touched;
            let key = (t.path.clone(), t.symbol.name_line, t.symbol.name_col);
            let known = lock(&info.exact_places).get(&key).cloned();
            // One at a time: a server answers in turn, and questions sent together wait on
            // each other past their deadline. Past the budget nothing more is asked: the rest
            // keep nit's reading, the answer says it isn't settled, and the next question goes
            // on from here.
            let answer = if t.removed {
                Answer::Unavailable(String::new())
            } else if let Some(places) = known {
                Answer::Found(places)
            } else if started.elapsed() > EXACT_BUDGET {
                Answer::NotReady
            } else {
                let answer = ask(t.path.clone(), t.symbol.name_line, t.symbol.name_col).await;
                if let Answer::Found(places) = &answer {
                    lock(&info.exact_places).insert(key, places.clone());
                }
                answer
            };
            // A server that sees only the declaring file (TypeScript without the workspace's
            // packages installed) finds no use in the others: nit's reading, which does, stays.
            let blind = |places: &[Place]| {
                places.iter().all(|p| p.path == t.path)
                    && radius.uses.iter().any(|u| u.path != t.path)
            };
            match answer {
                Answer::Found(places) if !places.is_empty() && !blind(&places) => {
                    let uses = self.uses_at(&info, &radius.touched, places).await;
                    // The server found no use outside the change: nothing to list, unless
                    // what reads a changed thrown or returned value is.
                    if !uses.is_empty() || !radius.readers.is_empty() {
                        found.push(Radius {
                            touched: radius.touched.clone(),
                            uses,
                            ambiguous: false,
                            exact: true,
                            by_string: false,
                            change: radius.change.clone(),
                            readers: radius.readers.clone(),
                        });
                    }
                }
                // Still loading the project: the next question may be answered.
                Answer::NotReady => {
                    settled = false;
                    found.push(radius.clone());
                }
                Answer::Found(_) | Answer::Unavailable(_) => found.push(radius.clone()),
            }
        }
        let mut value = render(&info, &found, by_name.truncated);
        value["quiet"] = json!(by_name.quiet);
        value["oldForms"] = json!(by_name.old_forms);
        // Not settled: a server is still reading the project, and asking again is worth it.
        value["settled"] = json!(settled);
        if settled {
            let _ = info.impact_exact.set(value.clone());
        }
        value
    }

    /// What merging `theirs` in can break without a conflict: the declarations it removed, or
    /// changed the first line of, since the merge base, that lines this change adds still
    /// name. `their_patch` is the merge base's diff to `theirs`. Same shape as [`Self::impact`].
    pub async fn merge_breaks(&self, patch: &str, their_patch: &str, theirs: &str) -> Value {
        let info = self.diff_info(patch);
        self.ready.clone().await;
        let (mut touched, mut arrived) = (Vec::new(), HashSet::new());
        let files = crate::patch::parse(their_patch);
        let cut = files.len() > MOST_FILES;
        for file in files.into_iter().take(MOST_FILES) {
            if file.kind == Kind::RenamePure {
                continue;
            }
            let now = match file.kind {
                Kind::Deleted => None,
                _ => match self.source_at(&file.name, theirs).await {
                    Some(source) => self.parse(&file.name, source).await,
                    None => None,
                },
            };
            let now_symbols = now.as_ref().map_or(&[][..], |p| p.symbols.as_slice());
            let touch = |symbol: &Symbol, all: &[Symbol], removed| Touched {
                path: file.name.clone(),
                symbol: symbol.clone(),
                removed,
                nested: symbol.is_nested(all),
            };
            let spans = changed_spans(&file);
            let added: HashSet<u32> = spans
                .iter()
                .filter(|(a, b)| a == b)
                .map(|(a, _)| *a)
                .collect();
            for symbol in now_symbols {
                if (symbol.line..=symbol.end_line).all(|line| added.contains(&line)) {
                    arrived.insert(symbol.name.clone());
                    continue;
                }
                // The first line only; a parameter list that runs on past the name's
                // line is not seen as the declaration changing.
                let head = (symbol.line, symbol.name_line);
                if spans.iter().any(|(a, b)| *a <= head.1 && head.0 <= *b) {
                    touched.push(touch(symbol, now_symbols, false));
                }
            }
            if file.kind == Kind::New {
                continue;
            }
            let old_path = file.prev_name.as_deref().unwrap_or(&file.name);
            if let Some(old) = self.parsed(old_path, Side::Deletions).await {
                let gone = old
                    .symbols
                    .iter()
                    .filter(|o| !now_symbols.iter().any(|s| s.name == o.name));
                touched.extend(gone.map(|s| touch(s, &old.symbols, true)));
            }
        }
        // A name that left one place and arrived whole in another moved: its uses still find it.
        let mut asked = HashSet::new();
        touched.retain(|t| {
            let moved = t.removed && arrived.contains(&t.symbol.name);
            !moved && t.symbol.name.chars().count() >= 3 && asked.insert(t.symbol.name.clone())
        });
        let truncated = cut || touched.len() > MOST_SYMBOLS;
        touched.truncate(MOST_SYMBOLS);
        let mut found = Vec::new();
        for t in touched {
            let (finder, name, in_diff) = (
                self.finder.clone(),
                t.symbol.name.clone(),
                info.names.clone(),
            );
            let Ok(references) = blocking(move || finder.references(&name, &in_diff)).await else {
                continue;
            };
            let declared = references.items.iter().filter(|r| r.definition).count();
            let contested = declared > 1;
            let ours = |r: &Reference| info.added.get(&r.path).is_some_and(|a| a.contains(&r.line));
            let mut uses: Vec<Use> = references
                .items
                .iter()
                .filter(|r| !r.definition && ours(r) && !t.is_not_named_by(r))
                .filter(|r| !t.names_another(r, contested))
                .map(Use::of)
                .collect();
            uses.dedup_by(|b, a| a.path == b.path && a.line == b.line);
            if uses.is_empty() {
                continue;
            }
            self.mark_imports(&mut uses).await;
            found.push(Radius {
                ambiguous: declared > 1 || references.truncated,
                touched: t,
                uses,
                exact: false,
                by_string: false,
                change: Vec::new(),
                readers: Vec::new(),
            });
        }
        render(&info, &found, truncated)
    }

    /// A language server's references as uses: the ones in the checkout, outside the
    /// declaration itself and on lines the diff doesn't touch, a line once.
    async fn uses_at(&self, info: &DiffInfo, t: &Touched, places: Vec<Place>) -> Vec<Use> {
        let own =
            |p: &Place| p.path == t.path && (t.symbol.line..=t.symbol.end_line).contains(&p.line);
        let touched = |p: &Place| info.added.get(&p.path).is_some_and(|a| a.contains(&p.line));
        let mut places: Vec<Place> = places
            .into_iter()
            .filter(|p| p.outside.is_none() && !own(p) && !touched(p))
            .collect();
        places.sort_by(|a, b| (&a.path, a.line, a.col).cmp(&(&b.path, b.line, b.col)));
        places.dedup_by(|b, a| a.path == b.path && a.line == b.line);
        let mut uses = Vec::with_capacity(places.len());
        // Only the places listed need their line's text; a file is read once.
        let mut sources: HashMap<String, Option<String>> = HashMap::new();
        for (at, place) in places.into_iter().enumerate() {
            let mut text = String::new();
            if at < MOST_PLACES {
                if !sources.contains_key(&place.path) {
                    let source = self.source(&place.path, Side::Additions).await;
                    sources.insert(place.path.clone(), source);
                }
                let line = sources[&place.path].as_deref().and_then(|source| {
                    source
                        .split('\n')
                        .nth(place.line.saturating_sub(1) as usize)
                });
                text = line.unwrap_or_default().trim().to_owned();
            }
            uses.push(Use {
                path: place.path,
                line: place.line,
                col: place.col,
                text,
                bare: false,
                import: false,
            });
        }
        self.mark_imports(&mut uses).await;
        uses
    }

    /// Marks the uses that are import lines.
    async fn mark_imports(&self, uses: &mut [Use]) {
        // Each use's file is read on its own, several at once.
        let each: Vec<_> = uses
            .iter()
            .map(|u| async move {
                let file = self.parsed(&u.path, Side::Additions).await?;
                Some(file.imports_on(u.line))
            })
            .collect();
        let imports: Vec<Option<bool>> = futures_util::stream::iter(each)
            .buffered(AT_ONCE * 2)
            .collect()
            .await;
        for (u, import) in uses.iter_mut().zip(imports) {
            if let Some(import) = import {
                u.import = import;
            }
        }
    }

    async fn impact_of(&self, info: &DiffInfo) -> Impact {
        self.ready.clone().await;
        let (mut touched, cut) = self.touched(info).await;
        // One question per declaration: two files' declarations of one name are each asked
        // about, and the uses that import one are its own (`whose`).
        let mut asked = HashSet::new();
        touched.retain(|t| {
            t.symbol.name.chars().count() >= 3
                && asked.insert((t.path.clone(), t.symbol.name.clone()))
        });
        let truncated = cut || touched.len() > MOST_SYMBOLS;
        touched.truncate(MOST_SYMBOLS);
        let (mut found, mut quiet) = (Vec::new(), Vec::new());
        // Each declaration's searches are its own: several at once, kept in their order.
        let each: Vec<_> = touched
            .into_iter()
            .map(|t| self.radius_of(info, t))
            .collect();
        let outcomes: Vec<Outcome> = futures_util::stream::iter(each)
            .buffered(AT_ONCE)
            .collect()
            .await;
        for outcome in outcomes {
            match outcome {
                Outcome::Found(radius) => found.push(radius),
                Outcome::Quiet(one) => quiet.push(one),
                Outcome::Unread => {}
            }
        }
        Impact {
            found,
            quiet,
            truncated,
            old_forms: self.old_forms(info).await,
        }
    }

    /// What the change to `t` can break: its uses, or what reads the value it changed.
    async fn radius_of(&self, info: &DiffInfo, t: Touched) -> Outcome {
        if Lang::from_path(&t.path) == Some(Lang::Sql) {
            let uses = self.sql_uses(&t, info).await;
            return if uses.is_empty() {
                Outcome::Quiet(quiet_one(&t))
            } else {
                Outcome::Found(Radius {
                    ambiguous: false,
                    touched: t,
                    uses,
                    exact: false,
                    by_string: true,
                    change: Vec::new(),
                    readers: Vec::new(),
                })
            };
        }
        let (finder, name, in_diff) = (
            self.finder.clone(),
            t.symbol.name.clone(),
            info.names.clone(),
        );
        let Ok(references) = blocking(move || finder.references(&name, &in_diff)).await else {
            return Outcome::Unread;
        };
        let declared = references.items.iter().filter(|r| r.definition).count();
        let contested = declared > usize::from(!t.removed);
        let own = |path: &str, line: u32| {
            !t.removed && path == t.path && (t.symbol.line..=t.symbol.end_line).contains(&line)
        };
        let mut uses: Vec<Use> = references
            .items
            .iter()
            .filter(|r| !r.definition && !own(&r.path, r.line))
            .filter(|r| !t.is_not_named_by(r))
            .filter(|r| !t.names_another(r, contested))
            .filter(|r| !info.added.get(&r.path).is_some_and(|a| a.contains(&r.line)))
            .map(Use::of)
            .collect();
        // A line that uses the name twice is one place.
        uses.dedup_by(|b, a| a.path == b.path && a.line == b.line);
        let (mut uses, unsettled) = self.settle(&t, uses, contested, references.truncated).await;
        let ambiguous = unsettled || references.truncated;
        self.mark_imports(&mut uses).await;
        let (change, readers) = if t.removed {
            (Vec::new(), Vec::new())
        } else {
            self.change_of(info, &t).await
        };
        if uses.is_empty() && readers.is_empty() {
            return Outcome::Quiet(quiet_one(&t));
        }
        Outcome::Found(Radius {
            ambiguous,
            touched: t,
            uses,
            exact: false,
            by_string: false,
            change,
            readers,
        })
    }

    /// Which of `uses` are `t`'s. Another declaration has its name (`contested`): an import
    /// says whose a use is, and only what no import settles stays in doubt (the second value).
    /// Where another file's name must be imported (JavaScript, TypeScript), a name standing on
    /// its own in a file that neither declares nor imports it is something else's (a
    /// framework's `loader`, a re-export under that name), and a method is never one.
    async fn settle(
        &self,
        t: &Touched,
        uses: Vec<Use>,
        contested: bool,
        truncated: bool,
    ) -> (Vec<Use>, bool) {
        let imported = Lang::from_path(&t.path).is_some_and(Lang::imports_every_name);
        let mut unsettled = false;
        if !(contested || truncated || imported) {
            return (uses, false);
        }
        let member = is_member(t.symbol.kind);
        // Each use is settled on its own (its file read, its imports followed), several at
        // once, in their order: whether to keep it, and whether it stays in doubt.
        let decide = |u: Use| async move {
            // A method is never a bare name a file imports: `run(…)` there is the
            // imported `run`.
            if imported && member && u.bare {
                let file = self.parsed(&u.path, Side::Additions).await;
                if file.is_some_and(|f| f.brings_in(&t.symbol.name)) {
                    return (None, false);
                }
            }
            let whose = if t.removed {
                None
            } else {
                self.whose(&t.symbol.name, &u).await
            };
            match whose {
                Some(path) if path != t.path => (None, false),
                Some(_) => (Some(u), false),
                None if imported && u.bare && u.path != t.path => {
                    let file = self.parsed(&u.path, Side::Additions).await;
                    if file.is_none_or(|f| f.brings_in(&t.symbol.name)) {
                        (Some(u), contested)
                    } else {
                        (None, false)
                    }
                }
                None => (Some(u), contested),
            }
        };
        let each: Vec<_> = uses.into_iter().map(decide).collect();
        let decided: Vec<(Option<Use>, bool)> = futures_util::stream::iter(each)
            .buffered(AT_ONCE * 2)
            .collect()
            .await;
        let mut kept = Vec::with_capacity(decided.len());
        for (u, doubt) in decided {
            unsettled |= doubt;
            kept.extend(u);
        }
        (kept, unsettled)
    }

    /// What kind of change `t` had, and for a changed thrown value or string, what reads it:
    /// the lines outside the change that hold one of the values it carries (a status, a
    /// message, the class thrown, a content type), in code, tests and specs.
    async fn change_of(
        &self,
        info: &DiffInfo,
        t: &Touched,
    ) -> (Vec<&'static str>, Vec<(String, Vec<Use>)>) {
        let Some(file) = info.files.iter().rev().find(|f| f.name == t.path) else {
            return (Vec::new(), Vec::new());
        };
        let Some(new) = self.parsed(&t.path, Side::Additions).await else {
            return (Vec::new(), Vec::new());
        };
        let old_path = file.prev_name.as_deref().unwrap_or(&t.path);
        let old = self.parsed(old_path, Side::Deletions).await;
        let before = old.as_ref().and_then(|o| {
            let s = o
                .symbols
                .iter()
                .find(|s| s.name == t.symbol.name && s.kind == t.symbol.kind)?;
            Some((s, o.source.as_str()))
        });
        let mut reading =
            super::change::read(&t.symbol, &new.source, before, &super::change::lines(file));
        // Rust and Ruby return a body's last expression without `return`: a changed line in
        // the body can be the value callers get.
        if reading.kinds == ["body"] && matches!(new.lang, Lang::Rust | Lang::Ruby) {
            reading.kinds = vec!["returns"];
        }
        let read = reading
            .kinds
            .iter()
            .any(|k| matches!(*k, "throws" | "returns" | "literal"));
        let mut readers = Vec::new();
        for value in reading.observables.iter().filter(|_| read) {
            let (finder, needle) = (self.finder.clone(), value.needle().to_owned());
            let Ok(found) = blocking(move || finder.mentions(&needle)).await else {
                continue;
            };
            let own = |r: &Reference| {
                r.path == t.path && (t.symbol.line..=t.symbol.end_line).contains(&r.line)
            };
            let mut places: Vec<Use> = found
                .items
                .iter()
                .filter(|r| {
                    !own(r) && !info.added.get(&r.path).is_some_and(|a| a.contains(&r.line))
                })
                .filter(|r| value.read_on(&r.text, is_contract(&r.path)))
                .map(Use::of)
                .collect();
            places.dedup_by(|b, a| a.path == b.path && a.line == b.line);
            // Specs and status keys first: past the places listed, they'd go unseen.
            places.sort_by_key(|u| !value.declared_on(&u.text, is_contract(&u.path)));
            if !places.is_empty() {
                readers.push((value.label(), places));
            }
        }
        (reading.kinds, readers)
    }

    /// Where a SQL declaration is used, by its name's text: the grammar can't read every
    /// PL/pgSQL body, and other languages name it in a string (`.rpc("name")`, `.from("name")`).
    /// In SQL, a line that mentions it and doesn't declare, drop or grant on it, outside a
    /// definition a later migration restates; in JavaScript and TypeScript, a string literal
    /// that is exactly the name.
    async fn sql_uses(&self, t: &Touched, info: &DiffInfo) -> Vec<Use> {
        let (finder, name) = (self.finder.clone(), t.symbol.name.clone());
        let Ok(found) = blocking(move || finder.mentions(&name)).await else {
            return Vec::new();
        };
        let declares = sql_declares(&t.symbol.name);
        // Not backquotes: in a doc comment they mark a name, not a string.
        let quoted = ['"', '\''].map(|q| format!("{q}{}{q}", t.symbol.name));
        let mut newest = HashMap::new();
        let mut uses = Vec::new();
        for r in found.items {
            let own = r.path == t.path && (t.symbol.line..=t.symbol.end_line).contains(&r.line);
            if own || info.added.get(&r.path).is_some_and(|a| a.contains(&r.line)) {
                continue;
            }
            let keep = match Lang::from_path(&r.path) {
                Some(Lang::Sql) => {
                    !r.text.starts_with("--")
                        && !declares.as_ref().is_some_and(|d| d.is_match(&r.text))
                        && !self.superseded(&r.path, r.line, &mut newest).await
                }
                Some(Lang::TypeScript | Lang::Tsx | Lang::JavaScript) => {
                    quoted.iter().any(|q| r.text.contains(q.as_str()))
                }
                _ => false,
            };
            if keep {
                uses.push(Use::of(&r));
            }
        }
        uses
    }

    /// Whether `line` of the dated SQL file `path` sits in a definition a later file restates:
    /// the database runs the later one. `newest` keeps each name's latest stamp.
    async fn superseded(
        &self,
        path: &str,
        line: u32,
        newest: &mut HashMap<String, Option<String>>,
    ) -> bool {
        let Some(here) = nit_core::stamp(path) else {
            return false;
        };
        let Some(file) = self.parsed(path, Side::Additions).await else {
            return false;
        };
        let around = file
            .symbols
            .iter()
            .filter(|s| s.line <= line && line <= s.end_line)
            .min_by_key(|s| s.end_line - s.line);
        let Some(around) = around else {
            return false;
        };
        if !newest.contains_key(&around.name) {
            let (finder, name) = (self.finder.clone(), around.name.clone());
            let latest = blocking(move || finder.definitions(&name, false))
                .await
                .ok()
                .and_then(|found| {
                    found
                        .iter()
                        .filter(|d| Lang::from_path(&d.path) == Some(Lang::Sql))
                        .filter_map(|d| nit_core::stamp(&d.path))
                        .max()
                });
            newest.insert(around.name.clone(), latest);
        }
        newest[&around.name].as_ref().is_some_and(|n| *n > here)
    }

    /// The file that declares the `name` a use means, when the use's file imports it (or
    /// declares it itself) and the import can be followed; `None` when nit can't tell.
    async fn whose(&self, name: &str, u: &Use) -> Option<String> {
        let file = self.parsed(&u.path, Side::Additions).await?;
        if file
            .symbols
            .iter()
            .any(|s| s.name == name && !s.is_nested(&file.symbols))
        {
            return Some(u.path.clone());
        }
        if let Some(found) = self
            .through_imports(name, &u.path, Side::Additions, u.line)
            .await
        {
            return Some(found.path);
        }
        // `export { name } from "./x"`: the module it passes on.
        let passed = file.shape.reexports.iter().rev().find_map(|r| {
            let names = r.names.as_ref()?;
            let (_, imported) = names.iter().find(|(_, imported)| imported == name)?;
            Some((r.spec.clone(), imported.clone()))
        })?;
        let target = self.resolve_spec(&u.path, &passed.0)?;
        self.exported(target, passed.1, &mut HashSet::new())
            .await
            .map(|found| found.path)
    }
}

/// A file that declares an interface others are built against: an `OpenAPI` or JSON schema, a
/// `GraphQL` or protobuf definition.
fn is_contract(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(ext, "yaml" | "yml" | "json" | "graphql" | "gql" | "proto")
        || ["openapi", "swagger", "schema"]
            .iter()
            .any(|w| lower.contains(w))
}

/// A changed declaration nothing outside the change uses, as `quiet` lists it.
fn quiet_one(t: &Touched) -> Value {
    json!({
        "path": t.path,
        "name": t.symbol.name,
        "kind": t.symbol.kind,
        "line": t.symbol.name_line,
        "removed": t.removed,
    })
}

/// The page's and the agent's answer: `{symbols, uses, files, truncated}`.
fn render(info: &DiffInfo, found: &[Radius], truncated: bool) -> Value {
    let mut found: Vec<&Radius> = found.iter().collect();
    found.sort_by_key(|r| std::cmp::Reverse(r.uses.len()));
    let mut files_hit = HashSet::new();
    let symbols: Vec<Value> = found
        .iter()
        .map(|radius| {
            let t = &radius.touched;
            let files: HashSet<&str> = radius.uses.iter().map(|u| u.path.as_str()).collect();
            files_hit.extend(files.iter().copied());
            // A file's import line is listed only when the file has no other use: the call
            // sites are what a reader goes to.
            let called: HashSet<&str> = radius
                .uses
                .iter()
                .filter(|u| !u.import)
                .map(|u| u.path.as_str())
                .collect();
            let places: Vec<_> = radius
                .uses
                .iter()
                .filter(|_| radius.uses_matter())
                .filter(|u| !u.import || !called.contains(u.path.as_str()))
                .take(MOST_PLACES)
                .map(|u| info.location(&u.path, u.line, u.col, &u.text))
                .collect();
            let readers: Vec<Value> = radius
                .readers
                .iter()
                .map(|(what, uses)| {
                    let places: Vec<_> = uses
                        .iter()
                        .take(MOST_PLACES)
                        .map(|u| info.location(&u.path, u.line, u.col, &u.text))
                        .collect();
                    json!({"what": what, "uses": uses.len(), "places": places})
                })
                .collect();
            json!({
                "path": t.path,
                "name": t.symbol.name,
                "kind": t.symbol.kind,
                "line": t.symbol.name_line,
                "removed": t.removed,
                "uses": radius.uses.len(),
                "files": files.len(),
                "ambiguous": radius.ambiguous,
                // A language server's references, not nit's reading of the name.
                "exact": radius.exact,
                "byString": radius.by_string,
                "change": radius.change,
                "readers": readers,
                "places": places,
            })
        })
        .collect();
    let uses: usize = found.iter().map(|r| r.uses.len()).sum();
    json!({"symbols": symbols, "uses": uses, "files": files_hit.len(), "truncated": truncated})
}
