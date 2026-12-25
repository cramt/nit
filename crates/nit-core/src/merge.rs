//! A three-way merge by lines: what both sides agree on, and the regions where they don't.
//! The same shape as git's own merge: a change on one side is taken, the same change on both
//! is taken once, and changes that overlap or touch are a conflict.

use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

use crate::{lang, EngineError, Lang};

/// A run of the merged file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk {
    /// Lines the merge settles.
    Same(String),
    /// Lines each side changed its own way.
    Conflict {
        base: String,
        ours: String,
        theirs: String,
        /// The first line (1-based) of the region in the base, in ours and in theirs.
        lines: [usize; 3],
    },
}

/// A change: the base's lines, and the side's lines that replace them.
type Hunk = (Range<usize>, Range<usize>);

fn hunks(base: &[&str], side: &[&str]) -> Vec<Hunk> {
    let mut input = InternedInput::default();
    input.update_before(base.iter().copied());
    input.update_after(side.iter().copied());
    Diff::compute(Algorithm::Histogram, &input)
        .hunks()
        .map(|h| {
            (
                h.before.start as usize..h.before.end as usize,
                h.after.start as usize..h.after.end as usize,
            )
        })
        .collect()
}

/// The side's lines for the base's `start..end`, when its `changes` are all inside that range;
/// `None` when it changed nothing there.
fn part(changes: &[Hunk], start: usize, end: usize) -> Option<Range<usize>> {
    let (first, last) = (changes.first()?, changes.last()?);
    let from = first.1.start - (first.0.start - start);
    let to = last.1.end + (end - last.0.end);
    Some(from..to)
}

/// Lines of one version, and where in it they start.
type Lines<'a, 's> = (usize, &'a [&'s str]);

#[derive(Default)]
struct Merged(Vec<Chunk>);

impl Merged {
    fn same(&mut self, lines: &[&str]) {
        if lines.is_empty() {
            return;
        }
        if let Some(Chunk::Same(text)) = self.0.last_mut() {
            text.extend(lines.iter().copied());
        } else {
            self.0.push(Chunk::Same(lines.concat()));
        }
    }

    /// A conflict, without the lines both sides start and end it with.
    fn conflict(&mut self, base: Lines, ours: Lines, theirs: Lines) {
        let ((base_at, base), (ours_at, ours), (theirs_at, theirs)) = (base, ours, theirs);
        let head = ours.iter().zip(theirs).take_while(|(a, b)| a == b).count();
        let (ours_rest, theirs_rest) = (&ours[head..], &theirs[head..]);
        let tail = ours_rest
            .iter()
            .rev()
            .zip(theirs_rest.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        // The base loses the same lines only where it has them too.
        let base_head = base.iter().zip(ours).take(head).take_while(|(a, b)| a == b);
        let base_head = base_head.count();
        let base = &base[base_head..];
        let base_tail = base
            .iter()
            .rev()
            .zip(ours.iter().rev())
            .take(tail)
            .take_while(|(a, b)| a == b)
            .count();
        self.same(&ours[..head]);
        self.0.push(Chunk::Conflict {
            base: base[..base.len() - base_tail].concat(),
            ours: ours_rest[..ours_rest.len() - tail].concat(),
            theirs: theirs_rest[..theirs_rest.len() - tail].concat(),
            lines: [base_at + base_head, ours_at + head, theirs_at + head].map(|at| at + 1),
        });
        self.same(&ours[ours.len() - tail..]);
    }
}

/// `ours` and `theirs` merged over `base`, in file order.
#[must_use]
pub fn merge3(base: &str, ours: &str, theirs: &str) -> Vec<Chunk> {
    let lines = |text| str::split_inclusive(text, '\n').collect::<Vec<&str>>();
    merge_parts(&lines(base), &lines(ours), &lines(theirs))
}

/// The merge over any parts a text is cut into: lines for a file, tokens for a region.
pub(crate) fn merge_parts(base: &[&str], ours: &[&str], theirs: &[&str]) -> Vec<Chunk> {
    let (in_ours, in_theirs) = (hunks(base, ours), hunks(base, theirs));
    let (mut o, mut t, mut at) = (0, 0, 0);
    let mut out = Merged::default();
    loop {
        let start = match (in_ours.get(o), in_theirs.get(t)) {
            (None, None) => break,
            (Some(a), None) | (None, Some(a)) => a.0.start,
            (Some(a), Some(b)) => a.0.start.min(b.0.start),
        };
        out.same(&base[at..start]);
        // Every change of either side that overlaps this one or touches it.
        let (first_o, first_t, mut end) = (o, t, start);
        loop {
            if let Some(h) = in_ours.get(o).filter(|h| h.0.start <= end) {
                (end, o) = (end.max(h.0.end), o + 1);
            } else if let Some(h) = in_theirs.get(t).filter(|h| h.0.start <= end) {
                (end, t) = (end.max(h.0.end), t + 1);
            } else {
                break;
            }
        }
        let mine = part(&in_ours[first_o..o], start, end);
        let yours = part(&in_theirs[first_t..t], start, end);
        match (mine, yours) {
            (Some(a), Some(b)) if ours[a.clone()] != theirs[b.clone()] => out.conflict(
                (start, &base[start..end]),
                (a.start, &ours[a]),
                (b.start, &theirs[b]),
            ),
            (Some(a), _) => out.same(&ours[a]),
            (None, Some(b)) => out.same(&theirs[b]),
            (None, None) => {}
        }
        at = end;
    }
    out.same(&base[at..]);
    out.0
}

/// The line (1-based) of the first place `source` does not parse, if any.
///
/// # Errors
/// When the grammar fails to load or the parse is abandoned.
pub fn syntax_error(source: &str, lang: Lang) -> Result<Option<u32>, EngineError> {
    if lang == Lang::Sql {
        return Ok(sql_error(source));
    }
    let tree = lang::parse(lang::grammar(lang)?, source)?;
    let mut cursor = tree.walk();
    if !cursor.node().has_error() {
        return Ok(None);
    }
    // Down to the first node that is the error itself, not one that only holds it.
    loop {
        let node = cursor.node();
        if node.is_error() || node.is_missing() || !cursor.goto_first_child() {
            return Ok(Some(crate::cols::to_u32(node.start_position().row + 1)));
        }
        while !cursor.node().has_error() && cursor.goto_next_sibling() {}
    }
}

/// Whether PostgreSQL's own parser refuses `sql`. The grammar nit reads SQL with cannot say:
/// it loses its way in PL/pgSQL, in files PostgreSQL runs every day.
fn sql_refused(sql: &str) -> bool {
    match pg_query::parse(sql, 0) {
        Err(_) => true,
        // A function's body is one string to that parser; PL/pgSQL's own reads it. Only a
        // syntax error counts: with no tables to look in, it also refuses bodies that run.
        Ok(_) => matches!(
            pg_query::parse_plpgsql(sql),
            Err(pg_query::Error::Parse(why)) if why.contains("syntax error")
        ),
    }
}

/// The SQL of other databases, each read as its own dialect. PostgreSQL's is not here: its own
/// parser is asked first, and knows more of it.
const OTHER_SQL: &[&dyn sqlparser::dialect::Dialect] = &[
    &sqlparser::dialect::GenericDialect {},
    &sqlparser::dialect::MySqlDialect {},
    &sqlparser::dialect::SQLiteDialect {},
    &sqlparser::dialect::MsSqlDialect {},
    &sqlparser::dialect::SnowflakeDialect {},
    &sqlparser::dialect::BigQueryDialect {},
    &sqlparser::dialect::DuckDbDialect {},
    &sqlparser::dialect::ClickHouseDialect {},
    &sqlparser::dialect::RedshiftSqlDialect {},
    &sqlparser::dialect::DatabricksDialect {},
    &sqlparser::dialect::HiveDialect {},
];

/// [`syntax_error`] for SQL: the line where it stops parsing, as the database that reads it
/// furthest sees it. SQL that PostgreSQL's parser takes is PostgreSQL's to judge, function
/// bodies included; SQL it refuses may be another database's, and parses if any dialect of
/// those takes it whole.
fn sql_error(source: &str) -> Option<u32> {
    if !sql_refused(source) {
        return None;
    }
    // Each statement is a slice of `source`. The scanner gives none for text it cannot close
    // (a bracket left open), so past the last one that parses is where the trouble starts.
    let offset = |s: &str| (s.as_ptr() as usize).saturating_sub(source.as_ptr() as usize);
    let mut at = 0;
    for statement in pg_query::split_with_scanner(source).unwrap_or_default() {
        if sql_refused(statement) {
            at = offset(statement);
            break;
        }
        at = offset(statement) + statement.len() + 1;
    }
    // The text starts after the space before it.
    let rest = source.get(at..).unwrap_or_default();
    let at = at + rest.len() - rest.trim_start().len();
    let mut line = source
        .get(..at)
        .map_or(0, |text| text.matches('\n').count())
        + 1;
    if pg_query::parse(source, 0).is_err() {
        for dialect in OTHER_SQL {
            match sqlparser::parser::Parser::parse_sql(*dialect, source) {
                Ok(_) => return None,
                // "… at Line: 3, Column: 9": the dialect that got furthest is the likeliest.
                Err(why) => {
                    let why = why.to_string();
                    let found = why.rsplit_once("Line: ").and_then(|(_, rest)| {
                        rest.split(|c: char| !c.is_ascii_digit())
                            .next()?
                            .parse()
                            .ok()
                    });
                    line = line.max(found.unwrap_or(0));
                }
            }
        }
    }
    Some(crate::cols::to_u32(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(text: &str) -> Chunk {
        Chunk::Same(text.to_owned())
    }

    #[test]
    fn changes_apart_merge_and_changes_that_meet_conflict() {
        let base = "a\nb\nc\nd\ne\nf\n";
        // Each side changed its own line, far apart: both are taken.
        assert_eq!(
            merge3(base, "A\nb\nc\nd\ne\nf\n", "a\nb\nc\nd\ne\nF\n"),
            [same("A\nb\nc\nd\ne\nF\n")]
        );
        // The same change on both sides is taken once.
        assert_eq!(
            merge3(base, "a\nb\nX\nd\ne\nf\n", "a\nb\nX\nd\ne\nf\n"),
            [same("a\nb\nX\nd\ne\nf\n")]
        );
        // One line changed two ways.
        assert_eq!(
            merge3(base, "a\nb\nO\nd\ne\nf\n", "a\nb\nT\nd\ne\nf\n"),
            [
                same("a\nb\n"),
                Chunk::Conflict {
                    base: "c\n".into(),
                    ours: "O\n".into(),
                    theirs: "T\n".into(),
                    lines: [3, 3, 3],
                },
                same("d\ne\nf\n"),
            ]
        );
        // Lines added at one place by both, and changes on lines that touch.
        assert_eq!(
            merge3("a\nb\n", "a\nO\nb\n", "a\nT\nb\n"),
            [
                same("a\n"),
                Chunk::Conflict {
                    base: String::new(),
                    ours: "O\n".into(),
                    theirs: "T\n".into(),
                    lines: [2, 2, 2],
                },
                same("b\n"),
            ]
        );
        assert_eq!(
            merge3(base, "a\nB\nc\nd\ne\nf\n", "a\nb\nC\nd\ne\nf\n"),
            [
                same("a\n"),
                Chunk::Conflict {
                    base: "b\nc\n".into(),
                    ours: "B\nc\n".into(),
                    theirs: "b\nC\n".into(),
                    lines: [2, 2, 2],
                },
                same("d\ne\nf\n"),
            ]
        );
        // What both sides start a conflict with is not part of it.
        assert_eq!(
            merge3("a\nz\n", "a\nN\nO\nz\n", "a\nN\nT\nz\n"),
            [
                same("a\nN\n"),
                Chunk::Conflict {
                    base: String::new(),
                    ours: "O\n".into(),
                    theirs: "T\n".into(),
                    lines: [2, 3, 3],
                },
                same("z\n"),
            ]
        );
    }

    #[test]
    fn the_first_line_that_does_not_parse_is_named() {
        assert_eq!(syntax_error("fn a() {}\n", Lang::Rust).unwrap(), None);
        assert_eq!(
            syntax_error("fn a() {}\n<<<<<<< ours\nfn b() {}\n", Lang::Rust).unwrap(),
            Some(2)
        );
    }

    #[test]
    fn sql_is_asked_of_postgres_own_parser() {
        // A body the grammar cannot read, that PostgreSQL runs.
        let body = |end: &str| {
            format!(
                "CREATE TABLE t (id INT);\n\nCREATE FUNCTION f() RETURNS INT LANGUAGE plpgsql AS $$\nDECLARE\n  r RECORD;\nBEGIN\n  FOR r IN SELECT * FROM t LOOP\n    IF r.id > 1 THEN\n      RETURN 1;\n    {end}\n  END LOOP;\n  RETURN 0;\nEND;\n$$;\n"
            )
        };
        assert_eq!(syntax_error(&body("END IF;"), Lang::Sql).unwrap(), None);
        // The same body with its IF left open: the function, on line 3.
        assert_eq!(syntax_error(&body(""), Lang::Sql).unwrap(), Some(3));
        // A statement cut short, and a conflict marker left in.
        let cut = "CREATE TABLE a (id INT);\nCREATE TABLE b (id INT;\nSELECT 1;\n";
        assert_eq!(syntax_error(cut, Lang::Sql).unwrap(), Some(2));
        let marked = "SELECT 1;\n<<<<<<< HEAD\nSELECT 2;\n";
        assert!(syntax_error(marked, Lang::Sql).unwrap().is_some());
    }

    #[test]
    fn the_sql_of_other_databases_parses_as_theirs() {
        let mysql = "CREATE TABLE `users` (\n  `id` INT AUTO_INCREMENT PRIMARY KEY\n) ENGINE=InnoDB;\nINSERT INTO `users` (`id`) VALUES (1) ON DUPLICATE KEY UPDATE `id` = `id`;\n";
        assert_eq!(syntax_error(mysql, Lang::Sql).unwrap(), None);
        let tsql = "SELECT TOP 10 [name] FROM [dbo].[users] WITH (NOLOCK);\nDECLARE @n INT = 1;\n";
        assert_eq!(syntax_error(tsql, Lang::Sql).unwrap(), None);
        // Broken in every dialect: the line the one that read furthest stopped at.
        let cut = "CREATE TABLE `a` (`id` INT);\nCREATE TABLE `b` (\n  `id` INT;\nSELECT 1;\n";
        assert_eq!(syntax_error(cut, Lang::Sql).unwrap(), Some(3));
    }
}
