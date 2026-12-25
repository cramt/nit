//! Rules that resolve a conflict without asking anyone: each applies only where the answer
//! does not depend on what the two sides meant. A rule names itself, so the reader sees why.

use crate::merge::{merge_parts, Chunk};
use crate::Lang;

/// A conflict's result, and the rule that gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// same, reformat or apart.
    pub rule: &'static str,
    pub text: String,
}

/// A text cut into tokens, each with the space before it: a word, a quoted string on one line,
/// or one other character. Space at the very end is a token of its own.
fn tokens(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        let start = i;
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let Some(&first) = bytes.get(i) else {
            out.push(&text[start..]);
            break;
        };
        if word(first) {
            while bytes.get(i).is_some_and(|b| word(*b)) {
                i += 1;
            }
        } else if matches!(first, b'"' | b'\'' | b'`') {
            // To the closing quote on this line; a quote with none is a token alone.
            let mut end = i + 1;
            while bytes.get(end).is_some_and(|b| *b != first && *b != b'\n') {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            i = if bytes.get(end) == Some(&first) {
                end + 1
            } else {
                i + 1
            };
        } else {
            i += 1;
        }
        out.push(&text[start..i]);
    }
    out
}

/// The tokens that carry meaning: no space, no comma before a closing bracket. Where a line's
/// indentation is syntax (Python), the first token of a line keeps it.
fn meaning(text: &str, lang: Lang) -> Vec<&str> {
    let all = tokens(text);
    let mut out = Vec::with_capacity(all.len());
    for (i, token) in all.iter().enumerate() {
        let bare = token.trim_start();
        let closes = |next: &&str| matches!(next.trim_start(), ")" | "]" | "}");
        if bare.is_empty() || (bare == "," && all.get(i + 1).is_some_and(closes)) {
            continue;
        }
        let space = &token[..token.len() - bare.len()];
        let starts_line = i == 0 || space.contains('\n');
        out.push(if lang == Lang::Python && starts_line {
            &token[space.rfind('\n').map_or(0, |at| at + 1)..]
        } else {
            bare
        });
    }
    out
}

/// The two sides' changes both applied, when they are to different tokens with a token neither
/// touched between them, and neither side added or removed a line: whole lines put in at
/// two places have an order to choose, and a name declared by each side would be there twice.
fn apart(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let lines = |text: &str| text.lines().count();
    if lines(ours) != lines(base) || lines(theirs) != lines(base) {
        return None;
    }
    merge_parts(&tokens(base), &tokens(ours), &tokens(theirs))
        .into_iter()
        .map(|chunk| match chunk {
            Chunk::Same(text) => Some(text),
            Chunk::Conflict { .. } => None,
        })
        .collect()
}

/// The first rule that resolves this conflict, if one does.
#[must_use]
pub fn propose(base: &str, ours: &str, theirs: &str, lang: Lang) -> Option<Proposal> {
    let means = |text| meaning(text, lang);
    let (b, o, t) = (means(base), means(ours), means(theirs));
    let by = |rule, text: &str| {
        Some(Proposal {
            rule,
            text: text.to_owned(),
        })
    };
    if o == t {
        return by("same", ours);
    }
    // One side only moved space or a trailing comma: the other side's change is the change.
    if o == b {
        return by("reformat", theirs);
    }
    if t == b {
        return by("reformat", ours);
    }
    apart(base, ours, theirs).and_then(|text| by("apart", &text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(base: &str, ours: &str, theirs: &str, lang: Lang) -> Option<(&'static str, String)> {
        propose(base, ours, theirs, lang).map(|p| (p.rule, p.text))
    }

    #[test]
    fn each_rule_applies_only_where_the_answer_is_not_a_choice() {
        let ts = Lang::TypeScript;
        // The same code laid out two ways.
        assert_eq!(
            rule("f(a)\n", "f(a, b)\n", "f(\n  a,\n  b,\n)\n", ts),
            Some(("same", "f(a, b)\n".into()))
        );
        // One side reformatted, the other changed the code.
        assert_eq!(
            rule("f(a,b)\n", "f(a, b)\n", "f(a,c)\n", ts),
            Some(("reformat", "f(a,c)\n".into()))
        );
        // Space inside a string is not layout.
        assert_eq!(
            rule("s = \"a b\"\n", "s = \"a  b\"\n", "s = \"a b\" \n", ts).map(|r| r.0),
            Some("reformat")
        );
        assert_eq!(
            rule("s = \"ab\"\n", "s = \"a b\"\n", "s = \"a  b\"\n", ts),
            None
        );
        // In Python a line's indentation is not layout.
        assert_eq!(
            rule("x\n", "if a:\n    y\n", "if a:\n  y\n", ts).map(|r| r.0),
            Some("same")
        );
        assert_eq!(
            rule(
                "y\nz\n",
                "if a:\n  y\n  z\n",
                "if a:\n  y\nz\n",
                Lang::Python
            ),
            None
        );

        // One line changed two ways, in different tokens of it.
        assert_eq!(
            rule(
                "import { Item } from \"./types\";\n",
                "import { Coupon, Item } from \"./types\";\n",
                "import { Item, Region } from \"./types\";\n",
                ts
            ),
            Some((
                "apart",
                "import { Coupon, Item, Region } from \"./types\";\n".into()
            ))
        );
        // Changes to one token, or to tokens that touch, stay a conflict.
        assert_eq!(
            rule(
                "n > 3 ? 0 : 5;\n",
                "n > 5 ? 0 : 5;\n",
                "n > 3 ? 0 : 7;\n",
                ts
            )
            .map(|r| r.0),
            Some("apart")
        );
        assert_eq!(rule("f(a)\n", "f(b)\n", "f(c)\n", ts), None);
        assert_eq!(rule("f(a)\n", "f(a, b)\n", "f(a, c)\n", ts), None);
    }
}
