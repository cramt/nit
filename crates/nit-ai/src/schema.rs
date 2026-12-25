//! The shapes of the agents' structured answers, as Rust types: their JSON Schemas are derived
//! from them (in the strict form both Claude and Codex accept: every field required, no extra
//! fields, nothing referenced), and what an agent returns is checked against the same schema.

// These types describe the answers' shapes; nit reads the answers as JSON once they are checked.
#![allow(dead_code)]

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

/// A co-review's answer: its findings, and its account of the review, given with or without
/// findings.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Findings {
    pub findings: Vec<Finding>,
    pub summary: String,
    pub covered: Vec<nit_app::types::Covered>,
    pub traced: Vec<nit_app::types::Traced>,
    pub cleared: Vec<nit_app::types::Cleared>,
    pub unchecked: Vec<nit_app::types::Unchecked>,
    /// Of the earlier findings it was shown, the ids the new commits resolved.
    pub resolved: Vec<String>,
    pub structure: nit_app::types::Structure,
}

/// What a finding is about: what the change does, or how it is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Behaviour,
    Structure,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Finding {
    pub path: String,
    pub side: ReviewSide,
    pub start_line: i64,
    pub line: i64,
    pub anchor_text: String,
    pub label: Label,
    pub blocking: bool,
    pub severity: nit_app::types::Severity,
    pub verdict: nit_app::types::Verdict,
    pub body: String,
    pub trigger: Option<String>,
    pub evidence: Vec<String>,
    pub guideline: Option<nit_app::types::GuidelineQuote>,
    pub suggestion: Option<String>,
    pub kind: Kind,
}

/// GitHub's names for the sides of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum ReviewSide {
    Right,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Label {
    Issue,
    Suggestion,
    Question,
    Nitpick,
}

/// The reading guide's answer.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Guide {
    pub chapters: Vec<nit_app::types::GuideChapter>,
}

/// What a read of past reviews found: rules for later reviews (`history`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Rules {
    pub rules: Vec<Rule>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Rule {
    pub rule: String,
    pub why: String,
    pub area: String,
    pub prs: Vec<i64>,
}

/// An apply pass's answer: what it did with each comment.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Outcomes {
    pub outcomes: Vec<Outcome>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Outcome {
    pub id: String,
    pub status: OutcomeStatus,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeStatus {
    Done,
    Skipped,
    Question,
}

/// `T`'s schema in the strict form structured output takes.
#[must_use]
pub fn strict<T: JsonSchema>() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12()
        .with(|s| s.inline_subschemas = true)
        .into_generator();
    let mut schema = generator.into_root_schema_for::<T>().to_value();
    tighten(&mut schema);
    schema
}

/// Whether `answer` is in `schema`'s shape; if not, the first place it is not, for the job's error.
///
/// # Errors
/// With where and how the answer is wrong.
pub fn check(schema: &Value, answer: &Value) -> Result<(), String> {
    let validator = jsonschema::validator_for(schema)
        .map_err(|e| format!("nit's own schema is invalid: {e}"))?;
    let first = validator.iter_errors(answer).next().map(|e| {
        let at = e.instance_path().to_string();
        let at = if at.is_empty() {
            "the answer".to_owned()
        } else {
            at
        };
        format!("{at}: {e}")
    });
    first.map_or(Ok(()), Err)
}

/// The strict form: every property required and no others allowed, a nullable object as `anyOf`
/// with a null branch, and nothing a model does not need (titles, descriptions, number formats,
/// the dialect).
fn tighten(schema: &mut Value) {
    let Value::Object(map) = schema else { return };
    for key in ["$schema", "title", "description", "format", "minimum"] {
        map.remove(key);
    }
    // A unit enum's variants, as schemars writes some: `oneOf` of `const`s.
    if let Some(Value::Array(variants)) = map.get("oneOf") {
        let consts: Option<Vec<Value>> = variants.iter().map(|v| v.get("const").cloned()).collect();
        if let Some(consts) = consts {
            map.remove("oneOf");
            map.insert("type".into(), "string".into());
            map.insert("enum".into(), Value::Array(consts));
        }
    }
    let nullable_object = map
        .get("type")
        .and_then(Value::as_array)
        .is_some_and(|t| t.iter().any(|x| x == "object") && t.iter().any(|x| x == "null"));
    if nullable_object {
        let mut object = Value::Object(std::mem::take(map));
        object["type"] = "object".into();
        tighten(&mut object);
        map.insert(
            "anyOf".into(),
            Value::Array(vec![object, serde_json::json!({"type": "null"})]),
        );
        return;
    }
    if let Some(Value::Object(props)) = map.get_mut("properties") {
        // The property names are data here, not schema keywords: only their schemas are walked.
        props.values_mut().for_each(tighten);
        let required = props.keys().cloned().map(Value::String).collect();
        map.insert("required".into(), Value::Array(required));
        map.insert("additionalProperties".into(), Value::Bool(false));
    }
    if let Some(items) = map.get_mut("items") {
        tighten(items);
    }
    for key in ["anyOf", "oneOf", "allOf"] {
        if let Some(Value::Array(branches)) = map.get_mut(key) {
            branches.iter_mut().for_each(tighten);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_in_the_wrong_shape_is_refused_with_where() {
        let guide = strict::<Guide>();
        let good = json!({"chapters": [{"title": "Money", "why": "cents", "files": ["a.ts"]}]});
        assert_eq!(check(&guide, &good), Ok(()));
        let missing = json!({"chapters": [{"title": "Money", "files": ["a.ts"]}]});
        assert!(
            check(&guide, &missing).unwrap_err().contains("why"),
            "names the field"
        );
        let extra = json!({"chapters": [], "notes": "x"});
        assert!(check(&guide, &extra).is_err());
        let findings = strict::<Findings>();
        assert!(check(
            &findings,
            &json!({"findings": [], "summary": 3, "covered": [], "traced": [], "cleared": [], "unchecked": [], "resolved": [], "structure": {"said": "", "notes": []}})
        )
            .unwrap_err()
            .contains("/summary"));
    }

    #[test]
    fn a_property_named_like_a_keyword_is_kept() {
        #[derive(JsonSchema)]
        #[allow(dead_code, reason = "only its schema is read")]
        struct Named {
            title: String,
            description: Option<String>,
            format: i64,
        }
        let schema = strict::<Named>();
        assert_eq!(
            schema["required"],
            json!(["title", "description", "format"])
        );
        assert_eq!(
            schema["properties"]["description"],
            json!({"type": ["string", "null"]})
        );
    }

    /// `schema` without the properties `keys`.
    fn without(schema: &mut Value, keys: &[&str]) {
        for key in keys {
            schema["properties"].as_object_mut().unwrap().remove(*key);
        }
        let required = schema["required"].as_array_mut().unwrap();
        required.retain(|k| !keys.iter().any(|key| k == key));
    }

    const ACCOUNT: [&str; 6] = [
        "covered",
        "traced",
        "cleared",
        "unchecked",
        "resolved",
        "structure",
    ];

    #[test]
    fn a_co_review_answers_with_its_account() {
        let findings = strict::<Findings>();
        assert_eq!(
            findings["required"],
            json!([
                "findings",
                "summary",
                "covered",
                "traced",
                "cleared",
                "unchecked",
                "resolved",
                "structure"
            ])
        );
        let account: serde_json::Map<String, Value> = ACCOUNT[..5]
            .iter()
            .map(|k| ((*k).to_owned(), findings["properties"][*k].clone()))
            .collect();
        assert_eq!(
            Value::Object(account),
            json!({
                    "covered": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": { "path": { "type": "string" }, "note": { "type": "string" } },
                            "required": ["path", "note"],
                            "additionalProperties": false
                        }
                    },
                    "traced": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "what": { "type": "string" },
                                "evidence": { "type": "array", "items": { "type": "string" } }
                            },
                            "required": ["what", "evidence"],
                            "additionalProperties": false
                        }
                    },
                    "cleared": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "line": { "type": ["integer", "null"] },
                                "concern": { "type": "string" },
                                "why": { "type": "string" },
                                "evidence": { "type": "array", "items": { "type": "string" } }
                            },
                            "required": ["path", "line", "concern", "why", "evidence"],
                            "additionalProperties": false
                        }
                    },
                    "unchecked": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": { "path": { "type": ["string", "null"] }, "what": { "type": "string" } },
                            "required": ["path", "what"],
                            "additionalProperties": false
                        }
                    },
                    "resolved": { "type": "array", "items": { "type": "string" } }
            })
        );
    }

    #[test]
    fn a_co_review_says_what_it_thought_of_the_structure() {
        let findings = strict::<Findings>();
        assert_eq!(
            findings["properties"]["structure"],
            json!({
                "type": "object",
                "properties": {
                    "said": { "type": "string" },
                    "notes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": ["string", "null"] },
                                "line": { "type": ["integer", "null"] },
                                "note": { "type": "string" }
                            },
                            "required": ["path", "line", "note"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["said", "notes"],
                "additionalProperties": false
            })
        );
        let item = &findings["properties"]["findings"]["items"]["properties"];
        assert_eq!(
            item["kind"],
            json!({"type": "string", "enum": ["behaviour", "structure"]})
        );
    }

    #[test]
    fn the_derived_schemas_are_the_ones_the_agents_were_given() {
        // The hand-written schemas the recorded transcripts were made with.
        let mut findings = strict::<Findings>();
        // The account, and a finding's kind, are new since: their own tests hold them.
        without(&mut findings, &ACCOUNT);
        without(&mut findings["properties"]["findings"]["items"], &["kind"]);
        assert_eq!(
            findings,
            json!({
                "type": "object",
                "properties": {
                    "findings": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "side": { "type": "string", "enum": ["RIGHT", "LEFT"] },
                                "start_line": { "type": "integer" },
                                "line": { "type": "integer" },
                                "anchor_text": { "type": "string" },
                                "label": { "type": "string", "enum": ["issue", "suggestion", "question", "nitpick"] },
                                "blocking": { "type": "boolean" },
                                "severity": { "type": "string", "enum": ["important", "nit"] },
                                "verdict": { "type": "string", "enum": ["CONFIRMED", "PLAUSIBLE"] },
                                "body": { "type": "string" },
                                "trigger": { "type": ["string", "null"] },
                                "evidence": { "type": "array", "items": { "type": "string" } },
                                "guideline": {
                                    "anyOf": [
                                        {
                                            "type": "object",
                                            "properties": { "file": { "type": "string" }, "quote": { "type": "string" } },
                                            "required": ["file", "quote"],
                                            "additionalProperties": false
                                        },
                                        { "type": "null" }
                                    ]
                                },
                                "suggestion": { "type": ["string", "null"] }
                            },
                            "required": [
                                "path", "side", "start_line", "line", "anchor_text", "label", "blocking", "severity",
                                "verdict", "body", "trigger", "evidence", "guideline", "suggestion"
                            ],
                            "additionalProperties": false
                        }
                    },
                    "summary": { "type": "string" }
                },
                "required": ["findings", "summary"],
                "additionalProperties": false
            })
        );
        assert_eq!(
            strict::<Guide>(),
            json!({
                "type": "object",
                "properties": {
                    "chapters": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "why": { "type": "string" },
                                "files": { "type": "array", "items": { "type": "string" } }
                            },
                            "required": ["title", "why", "files"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["chapters"],
                "additionalProperties": false
            })
        );
        assert_eq!(
            strict::<Outcomes>(),
            json!({
                "type": "object",
                "properties": {
                    "outcomes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": {"type": "string"},
                                "status": {"type": "string", "enum": ["done", "skipped", "question"]},
                                "note": {"type": "string"},
                            },
                            "required": ["id", "status", "note"],
                            "additionalProperties": false,
                        },
                    },
                },
                "required": ["outcomes"],
                "additionalProperties": false,
            })
        );
    }
}
