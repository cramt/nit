//! Your comments for your own coding agent to work through (`nit mcp`'s `comments` and `reply`):
//! what it is told of them, and what it is told back. The comments, their threads and the
//! snapshots of what it changed are the server's (`desk.rs` there).

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use nit_app::types::{Draft, Side};

/// `comments`' input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentsIn {
    /// false to answer at once when none is open, instead of waiting for the reviewer.
    pub wait: Option<bool>,
}

/// `reply`'s input.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReplyIn {
    /// The comment's id, as `comments` gives it.
    pub id: String,
    /// What you did about it, or what you need to know, in Markdown: short, for the reviewer.
    pub body: String,
}

/// What `comments` answers on a review of a pull request: its comments go to GitHub.
pub const NOT_HERE: &str = "This review is of a pull request: its comments are posted to GitHub, \
     not worked through by you. Open nit on your own branch (nit in the repository's folder) for \
     comments to work through.";

/// What `comments` answers: the open ones, each with its id, place and thread, and what to do.
#[must_use]
pub fn brief(open: &[Draft]) -> String {
    if open.is_empty() {
        return "No comments open. Call comments again to wait for the next one.".into();
    }
    let head = match open.len() {
        1 => "1 comment to work through.".to_owned(),
        n => format!("{n} comments to work through, in order."),
    };
    let mut out = vec![format!(
        "{head} For each: change the code, run what checks it, then reply with its id and what \
         you did (a question back is a reply too). The reviewer resolves it or answers you. When \
         all are answered, call comments again to wait for the next."
    )];
    for d in open {
        out.push(one(d));
    }
    out.join("\n\n")
}

fn one(d: &Draft) -> String {
    let lines = if d.start == d.end {
        d.start.to_string()
    } else {
        format!("{}-{}", d.start, d.end)
    };
    let old = if d.side == Side::Deletions {
        " (removed lines, as before the change)"
    } else {
        ""
    };
    let mut text = format!("[{}] {}:{lines}{old}\n{}", d.id, d.path, d.body.trim());
    if let Some(s) = &d.suggestion {
        let _ = write!(text, "\nSuggested in place of those lines:\n```\n{s}\n```");
    }
    for r in &d.replies {
        let who = if r.from == "agent" {
            "You answered"
        } else {
            "The reviewer answered"
        };
        let _ = write!(text, "\n{who}: {}", r.body.trim());
    }
    text
}

/// What `reply` answers: it's in, and how many are left.
#[must_use]
pub fn replied(left: usize) -> String {
    match left {
        0 => "Replied. None left: call comments again to wait for the next one, or for the \
              reviewer's answer."
            .into(),
        1 => "Replied. 1 comment left.".into(),
        n => format!("Replied. {n} comments left."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nit_app::types::Reply;

    fn draft(id: &str, body: &str) -> Draft {
        Draft {
            replies: Vec::new(),
            id: id.into(),
            path: "src/pay.ts".into(),
            side: Side::Additions,
            start: 12,
            end: 14,
            body: body.into(),
            suggestion: None,
            anchor: Vec::new(),
            reply_to: None,
            proposal: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn each_comment_comes_with_its_id_place_and_thread() {
        let mut d = draft("c_one", "read it once?");
        d.replies = vec![
            Reply {
                from: "agent".into(),
                body: "Read once now.".into(),
                at: 2,
                files: Vec::new(),
                before: None,
                after: None,
            },
            Reply {
                from: "you".into(),
                body: "And the test?".into(),
                at: 3,
                files: Vec::new(),
                before: None,
                after: None,
            },
        ];
        let said = brief(&[d]);
        assert!(said.starts_with("1 comment to work through."), "{said}");
        assert!(
            said.contains("[c_one] src/pay.ts:12-14\nread it once?"),
            "{said}"
        );
        assert!(said.contains("You answered: Read once now."), "{said}");
        assert!(
            said.contains("The reviewer answered: And the test?"),
            "{said}"
        );
    }

    #[test]
    fn none_open_says_to_call_again() {
        assert!(brief(&[]).contains("Call comments again"));
        assert!(replied(0).contains("None left"));
        assert_eq!(replied(2), "Replied. 2 comments left.");
    }

    #[test]
    fn a_comment_is_the_agents_until_it_answers_and_again_when_you_do() {
        let mut d = draft("c_one", "read it once?");
        assert!(d.for_agent());
        d.replies.push(Reply {
            from: "agent".into(),
            body: "Done.".into(),
            at: 2,
            files: Vec::new(),
            before: None,
            after: None,
        });
        assert!(!d.for_agent());
        d.replies.push(Reply {
            from: "you".into(),
            body: "Not quite.".into(),
            at: 3,
            files: Vec::new(),
            before: None,
            after: None,
        });
        assert!(d.for_agent());
        let mut reply = draft("c_two", "ok");
        reply.reply_to = Some("PRRT_1".into());
        assert!(!reply.for_agent(), "a reply to GitHub is conversation");
        let empty = draft("c_three", "  ");
        assert!(!empty.for_agent(), "an empty draft asks nothing");
    }
}
