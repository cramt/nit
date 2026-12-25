#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]
//! Token-level diff: what changed inside changed lines.

use nit_core::{token_diff, Change, DiffLang, DiffSyntax, Noise, TokenDiff};

const TS: DiffLang = DiffLang::TypeScript;

/// The text each range covers, reading columns as UTF-16 units.
fn texts(source: &str, spans: &[u32]) -> Vec<String> {
    let lines: Vec<Vec<u16>> = source
        .split('\n')
        .map(|l| l.encode_utf16().collect())
        .collect();
    spans
        .as_chunks::<3>()
        .0
        .iter()
        .map(|s| {
            let (line, col, len) = (s[0] as usize, s[1] as usize, s[2] as usize);
            String::from_utf16(&lines[line - 1][col..col + len]).unwrap()
        })
        .collect()
}

fn one_change(
    before: &str,
    after: &str,
    deletions: u32,
    additions: u32,
) -> (TokenDiff, Vec<String>, Vec<String>) {
    let change = Change {
        old_line: 1,
        deletions,
        new_line: 1,
        additions,
    };
    let d = token_diff((before, TS), (after, TS), &[change]).unwrap();
    let (removed, added) = (texts(before, &d.deletions), texts(after, &d.additions));
    (d, removed, added)
}

#[test]
fn a_reflowed_call_highlights_only_the_argument_that_was_added() {
    let before = "const job = (a.id ?? \"\").localeCompare(b.id ?? \"\");\n";
    let after = "const job = (a.id ?? \"\").localeCompare(\n  b.id ?? \"\",\n  undefined,\n  { numeric: true }\n);\n";
    let (d, removed, added) = one_change(before, after, 1, 5);
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(added, [",", "undefined,", "{ numeric: true }"]);
    assert_eq!(d.noise, [Noise::None]);
}

#[test]
fn a_change_that_only_moves_line_breaks_highlights_nothing_and_is_layout_only() {
    let (d, removed, added) = one_change("foo(a, b);\n", "foo(\n  a,\n  b\n);\n", 1, 4);
    assert!(removed.is_empty() && added.is_empty());
    assert_eq!(d.noise, [Noise::Layout]);
}

#[test]
fn columns_count_utf16_units_not_bytes() {
    let (_, removed, added) = one_change(
        "const s = \"é😀\"; const n = 1;\n",
        "const s = \"é😀\"; const n = 2;\n",
        1,
        1,
    );
    assert_eq!(
        (removed, added),
        (vec!["1".to_owned()], vec!["2".to_owned()])
    );
}

#[test]
fn a_space_inside_a_string_is_a_real_change() {
    let keep = "keep();\n".repeat(7);
    let before = format!("foo(a, b);\n{keep}const s = \"a b\";\n");
    let after = format!("foo(\n  a,\n  b\n);\n{keep}const s = \"ab\";\n");
    let changes = [
        Change {
            old_line: 1,
            deletions: 1,
            new_line: 1,
            additions: 4,
        },
        Change {
            old_line: 9,
            deletions: 1,
            new_line: 12,
            additions: 1,
        },
    ];
    let d = token_diff((&before, TS), (&after, TS), &changes).unwrap();
    assert_eq!(d.noise, [Noise::Layout, Noise::None]);
    assert_eq!(texts(&after, &d.additions), ["ab"]);
}

#[test]
fn lines_only_added_or_only_removed_get_no_highlights() {
    let change = Change {
        old_line: 1,
        deletions: 0,
        new_line: 1,
        additions: 1,
    };
    let d = token_diff(("b();\n", TS), ("a();\nb();\n", TS), &[change]).unwrap();
    assert_eq!(
        (d.additions.len(), d.deletions.len(), d.noise),
        (0, 0, vec![Noise::None])
    );
}

#[test]
fn a_rewrite_gets_no_highlights() {
    let (d, removed, added) = one_change("const a = one(two);\n", "export function b() {}\n", 1, 1);
    assert!(removed.is_empty() && added.is_empty());
    assert_eq!(d.noise, [Noise::None]);
}

#[test]
fn a_trailing_comma_added_with_a_reflow_is_commas_noise() {
    let (d, _, added) = one_change("foo(a, b);\n", "foo(\n  a,\n  b,\n);\n", 1, 4);
    assert_eq!(d.noise, [Noise::Commas]);
    assert_eq!(added, [","]);
}

fn block(before: &str, after: &str) -> (TokenDiff, Vec<String>, Vec<String>) {
    let lines = |s: &str| u32::try_from(s.lines().count()).unwrap();
    one_change(before, after, lines(before), lines(after))
}

#[test]
fn a_removed_statement_is_marked_whole_not_as_the_tail_of_one_and_the_head_of_the_next() {
    let (_, removed, added) = block(
        "const count = Number(\n  line.count ?? 0\n);\nconst short = count <= 0;\n",
        "const short = bins.length === 0;\n",
    );
    assert_eq!(
        removed,
        ["const count = Number(", "line.count ?? 0", ");", "count <="]
    );
    assert_eq!(added, ["bins.length ==="]);
}

#[test]
fn punctuation_matching_by_chance_does_not_split_a_rewritten_expression() {
    let (_, removed, added) = block("run(storageUnit?.name, 1);\n", "run(liveUnits ?? [], 1);\n");
    assert_eq!(
        (removed, added),
        (
            vec!["storageUnit?.name".to_owned()],
            vec!["liveUnits ?? []".to_owned()]
        )
    );
    // Two small edits keep what is between them.
    let (_, removed, added) = block("f(a, b);\n", "f(x, y);\n");
    assert_eq!(
        (removed, added),
        (
            vec!["a".to_owned(), "b".to_owned()],
            vec!["x".to_owned(), "y".to_owned()]
        )
    );
}

#[test]
fn a_reworded_comment_highlights_the_words_that_changed() {
    let (d, removed, added) = block(
        "// Only lots that were picked count as picked.\nrun();\n",
        "// Only lots that were actually picked count as picked.\nrun();\n",
    );
    assert_eq!(
        (removed, added),
        (Vec::<String>::new(), vec!["actually".to_owned()])
    );
    assert_eq!(d.noise, [Noise::None]);
}

#[test]
fn a_comment_wrapped_over_more_lines_is_layout() {
    let (d, removed, added) = block(
        "/**\n * One long line of words here.\n */\nrun();\n",
        "/**\n * One long line\n * of words here.\n */\nrun();\n",
    );
    assert!(removed.is_empty() && added.is_empty());
    assert_eq!(d.noise, [Noise::Layout]);
    let (d, _, _) = block(
        "// one two three four\nrun();\n",
        "// one two\n// three four\nrun();\n",
    );
    assert_eq!(d.noise, [Noise::Layout]);
}

#[test]
fn a_reworded_message_highlights_its_changed_word_and_spaces_in_strings_still_count() {
    let (_, removed, added) = block(
        "fail(\"Could not find the item in stock\");\n",
        "fail(\"Could not find this item in stock\");\n",
    );
    assert_eq!(
        (removed, added),
        (vec!["the".to_owned()], vec!["this".to_owned()])
    );
    let (d, _, _) = block("const s = \"a b\";\n", "const s = \"ab\";\n");
    assert_eq!(d.noise, [Noise::None]);
}

/// One change covering every line of both files, in `lang`.
fn whole(
    lang: impl Into<DiffSyntax> + Copy,
    before: &str,
    after: &str,
) -> (TokenDiff, Vec<String>, Vec<String>) {
    let lines = |s: &str| u32::try_from(s.lines().count()).unwrap();
    let change = Change {
        old_line: 1,
        deletions: lines(before),
        new_line: 1,
        additions: lines(after),
    };
    let d = token_diff((before, lang), (after, lang), &[change]).unwrap();
    let (removed, added) = (texts(before, &d.deletions), texts(after, &d.additions));
    (d, removed, added)
}

// Cases that a line or word diff gets wrong.

#[test]
fn code_wrapped_in_an_if_highlights_the_if_not_the_code() {
    let (_, removed, added) = whole(
        TS,
        "run(first);\nrun(second);\n",
        "if (ok) {\n  run(first);\n  run(second);\n}\n",
    );
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(added, ["if (ok) {", "}"]);
}

#[test]
fn added_brackets_highlight_the_brackets() {
    let (_, removed, added) = whole(TS, "const x = a + b;\n", "const x = (a + b);\n");
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(added, ["(", ")"]);
}

#[test]
fn changed_brackets_highlight_the_brackets_not_what_they_hold() {
    let (_, removed, added) = whole(
        TS,
        "const x = [alpha, beta];\n",
        "const x = { alpha, beta };\n",
    );
    assert_eq!(removed, ["[", "]"]);
    assert_eq!(added, ["{", "}"]);
}

#[test]
fn a_call_inserted_in_the_middle_leaves_both_ends_unchanged() {
    let (_, removed, added) = whole(TS, "foo(bar(123));\n", "foo(extra(bar(123)));\n");
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(added, ["extra(", ")"]);
}

#[test]
fn a_bracket_never_pairs_with_one_from_another_list() {
    // (a b) c is not (a b c): the list that closed early is the change.
    let (_, removed, added) = whole(TS, "f(a, b, c);\n", "f(a, b), c;\n");
    assert!(!removed.is_empty() || !added.is_empty());
    assert!(added.iter().any(|t| t.contains(')')) || removed.iter().any(|t| t.contains(')')));
}

#[test]
fn a_reworded_word_in_a_comment_shows_the_letters_that_changed() {
    let (_, removed, added) = whole(
        TS,
        "// pick the colour\nrun();\n",
        "// pick the colours\nrun();\n",
    );
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(added, ["s"]);
}

#[test]
fn identifiers_are_whole_even_when_they_share_letters() {
    let (_, removed, added) = whole(
        TS,
        "const total = subtotal;\n",
        "const total = subtotals;\n",
    );
    assert_eq!(
        (removed, added),
        (vec!["subtotal".to_owned()], vec!["subtotals".to_owned()])
    );
}

#[test]
fn a_trailing_comma_that_makes_a_python_tuple_is_a_real_change() {
    let (d, _, added) = whole(DiffLang::Python, "x = (1)\n", "x = (1,)\n");
    assert_eq!(d.noise, [Noise::None]);
    assert_eq!(added, [","]);
    let (d, _, _) = whole(DiffLang::Python, "f(a, b)\n", "f(\n    a,\n    b,\n)\n");
    assert_eq!(d.noise, [Noise::Commas]);
}

#[test]
fn a_file_that_does_not_parse_is_still_compared_token_by_token() {
    let (_, removed, added) = whole(
        TS,
        "const x = 1;\nfunction (\n",
        "const x = 2;\nfunction (\n",
    );
    assert_eq!(
        (removed, added),
        (vec!["1".to_owned()], vec!["2".to_owned()])
    );
}

// SQL, which ast-grep has no grammar for.

#[test]
fn sql_is_read_by_syntax() {
    let sql = DiffSyntax::Sql;
    // A table laid out another way is the same table.
    let (d, removed, added) = whole(
        sql,
        "CREATE TABLE \"invoice\" (\"id\" TEXT NOT NULL, \"total\" NUMERIC);\n",
        "CREATE TABLE \"invoice\" (\n  \"id\" TEXT NOT NULL,\n  \"total\" NUMERIC\n);\n",
    );
    assert!(removed.is_empty() && added.is_empty());
    assert_eq!(d.noise, [Noise::Layout]);

    // A column's type changed: the type, not the line.
    let (d, removed, added) = whole(
        sql,
        "ALTER TABLE \"invoice\" ADD COLUMN \"total\" NUMERIC;\n",
        "ALTER TABLE \"invoice\" ADD COLUMN \"total\" NUMERIC(19, 4) NOT NULL;\n",
    );
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(added, ["(19, 4) NOT NULL"]);
    assert_eq!(d.noise, [Noise::None]);

    // A policy's condition, and a word in a string.
    let (_, removed, added) = whole(
        sql,
        "CREATE POLICY \"read\" ON \"invoice\" FOR SELECT USING (has_role('employee', \"companyId\"));\n",
        "CREATE POLICY \"read\" ON \"invoice\" FOR SELECT USING (has_role('customer', \"companyId\"));\n",
    );
    assert_eq!(
        (removed, added),
        (vec!["employee".to_owned()], vec!["customer".to_owned()])
    );
}

#[test]
fn a_plpgsql_body_the_grammar_cannot_read_is_still_compared_token_by_token() {
    let body = |limit: &str| {
        format!(
            "CREATE FUNCTION f() RETURNS INT LANGUAGE plpgsql AS $$\nDECLARE n INT;\nBEGIN\n  FOR r IN SELECT * FROM t LOOP\n    IF r.x > {limit} THEN RAISE EXCEPTION 'too many'; END IF;\n  END LOOP;\n  RETURN n;\nEND;\n$$;\n"
        )
    };
    let (before, after) = (body("10"), body("20"));
    let change = Change {
        old_line: 5,
        deletions: 1,
        new_line: 5,
        additions: 1,
    };
    let d = token_diff(
        (&before, DiffSyntax::Sql),
        (&after, DiffSyntax::Sql),
        &[change],
    )
    .unwrap();
    assert_eq!(texts(&before, &d.deletions), ["10"]);
    assert_eq!(texts(&after, &d.additions), ["20"]);
}

// The languages ast-grep brings.

#[test]
fn json_go_yaml_and_bash_are_read_by_syntax() {
    let (_, removed, added) = whole(
        DiffLang::Json,
        "{\"a\": 1, \"b\": [1, 2]}\n",
        "{\"a\": 1, \"b\": [1, 2, 3]}\n",
    );
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(added, [", 3"]);
    let (_, removed, added) = whole(
        DiffLang::Go,
        "func f() int {\n\treturn 1\n}\n",
        "func f() int {\n\treturn 2\n}\n",
    );
    assert_eq!(
        (removed, added),
        (vec!["1".to_owned()], vec!["2".to_owned()])
    );
    let (_, removed, added) = whole(
        DiffLang::Yaml,
        "name: nit\nport: 40\n",
        "name: nit\nport: 41\n",
    );
    assert_eq!(
        (removed, added),
        (vec!["40".to_owned()], vec!["41".to_owned()])
    );
    let (_, _, added) = whole(
        DiffLang::Bash,
        "echo \"hello world\"\n",
        "echo \"hello brave world\"\n",
    );
    assert_eq!(added, ["brave"]);
}

#[test]
fn a_block_moved_elsewhere_in_the_file_is_reported() {
    let body = "function moved() {\n  const total = items.length;\n  return total * 2;\n}\n";
    let before = format!("{body}\nkeep();\nkeep();\nkeep();\n");
    let after = format!("keep();\nkeep();\nkeep();\n\n{body}");
    let changes = [
        Change {
            old_line: 1,
            deletions: 5,
            new_line: 1,
            additions: 0,
        },
        Change {
            old_line: 9,
            deletions: 0,
            new_line: 4,
            additions: 5,
        },
    ];
    let d = token_diff((&before, TS), (&after, TS), &changes).unwrap();
    assert_eq!(d.moves.len(), 1);
    // The removed block (with its blank line) is the added one.
    assert_eq!((d.moves[0].old, d.moves[0].new), ((1, 5), (4, 8)));
}
