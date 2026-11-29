use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

use crate::check::{Level, Lint};
use crate::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Risk {
    Read,
    Write,
    Ui,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplyKind {
    Handler,
    Model,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldType {
    String,
    Number,
    Integer,
    Bool,
    Array,
    Object,
}

#[derive(Debug, Clone)]
pub(crate) struct Field {
    pub name: String,
    pub ty: FieldType,
    pub required: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Action {
    pub name: String,
    pub risk: Risk,
    pub reply: ReplyKind,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone)]
pub(crate) struct ValueMap {
    pub field: String,
    pub from: Vec<String>,
    pub to: String,
}

#[derive(Debug)]
pub struct Compiled {
    pub warnings: Vec<Lint>,
    pub contract: String,
    pub persona: String,
    pub fallback_text: String,
    pub guard: bool,
    pub max_dynamic_chars: usize,
    pub max_recent_turns: usize,
    pub max_turn_chars: usize,
    pub max_user_chars: usize,
    pub max_output_tokens: u32,
    pub compaction_chars: usize,
    pub compaction_after_turns: usize,
    pub(crate) actions: Vec<Action>,
    pub(crate) aliases: Vec<(String, String)>,
    pub(crate) maps: Vec<ValueMap>,
}

impl Compiled {
    pub fn contract_line(&self) -> &str {
        &self.contract
    }

    pub fn action_names(&self) -> Vec<&str> {
        self.actions
            .iter()
            .map(|action| action.name.as_str())
            .collect()
    }

    pub fn cache_prefix(&self) -> String {
        let mut out = String::with_capacity(self.persona.len() + self.contract.len() + 1);
        out.push_str(&self.persona);
        out.push_str(&self.contract);
        out.push('\n');
        out
    }

    pub(crate) fn action(&self, name: &str) -> Option<&Action> {
        self.actions.iter().find(|action| action.name == name)
    }
}

pub fn compile(text: &str) -> Result<Compiled, Error> {
    let trimmed = text.trim();
    let raw: RawCatalog = if trimmed.starts_with('{') {
        serde_json::from_str(trimmed).map_err(|err| Error::Catalog(err.to_string()))?
    } else {
        toml::from_str(trimmed).map_err(|err| Error::Catalog(err.to_string()))?
    };
    build(raw)
}

fn build(raw: RawCatalog) -> Result<Compiled, Error> {
    let (errors, warnings) = lint(&raw);
    if !errors.is_empty() {
        return Err(Error::Catalog(errors.join("; ")));
    }
    let mut actions = Vec::with_capacity(raw.action.len());
    for action in &raw.action {
        let mut fields = Vec::with_capacity(action.fields.len());
        for field in &action.fields {
            fields.push(Field {
                name: field.name.clone(),
                ty: parse_field_type(&field.ty).expect("field type was linted"),
                required: field.required,
            });
        }
        actions.push(Action {
            name: action.name.clone(),
            risk: parse_risk(action.risk.as_deref().unwrap_or("read")),
            reply: parse_reply(action.reply.as_deref().unwrap_or("handler")),
            fields,
        });
    }
    let contract = render_contract(&actions);
    let mut persona = raw
        .persona
        .and_then(|persona| persona.text)
        .unwrap_or_default();
    if !persona.ends_with('\n') {
        persona.push('\n');
    }
    let budget = raw.budget.unwrap_or_default();
    let pipeline = raw.pipeline.unwrap_or_default();
    let fallback_text = raw
        .fallback
        .and_then(|fallback| fallback.text)
        .unwrap_or_default();
    let (aliases, maps) = salvage_parts(&raw.salvage);
    Ok(Compiled {
        warnings,
        contract,
        persona,
        fallback_text,
        guard: pipeline.guard.unwrap_or(false),
        max_dynamic_chars: budget.max_dynamic_chars.unwrap_or(1400),
        max_recent_turns: budget.max_recent_turns.unwrap_or(4),
        max_turn_chars: budget.max_turn_chars.unwrap_or(180),
        max_user_chars: budget.max_user_chars.unwrap_or(400),
        max_output_tokens: budget.max_output_tokens.unwrap_or(320),
        compaction_chars: budget.compaction_chars.unwrap_or(320),
        compaction_after_turns: budget.compaction_after_turns.unwrap_or(12),
        actions,
        aliases,
        maps,
    })
}

fn salvage_parts(salvage: &Option<RawSalvage>) -> (Vec<(String, String)>, Vec<ValueMap>) {
    let Some(salvage) = salvage else {
        return (Vec::new(), Vec::new());
    };
    let aliases = salvage
        .aliases
        .iter()
        .map(|(from, to)| (from.clone(), to.clone()))
        .collect();
    let maps = salvage
        .map
        .iter()
        .map(|entry| ValueMap {
            field: entry.field.clone(),
            from: entry.from.clone(),
            to: entry.to.clone(),
        })
        .collect();
    (aliases, maps)
}

fn render_contract(actions: &[Action]) -> String {
    let body = actions
        .iter()
        .map(|action| {
            if action.fields.is_empty() {
                action.name.clone()
            } else {
                let fields = action
                    .fields
                    .iter()
                    .map(|field| {
                        let suffix = if field.required { '*' } else { '?' };
                        format!("{}{suffix}", field.name)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}{{{fields}}}", action.name)
            }
        })
        .collect::<Vec<_>>()
        .join(" | ");
    format!("Actions: {body}. Return ONLY {{\"action\":\"<name>\", ...}}.")
}

fn lint(raw: &RawCatalog) -> (Vec<String>, Vec<Lint>) {
    let mut errors = Vec::new();
    if raw.action.is_empty() {
        errors.push("at least one action is required".to_string());
    }
    let fallbacks = raw.action.iter().filter(|action| action.fallback).count();
    if fallbacks != 1 {
        errors.push("catalog needs one fallback action".to_string());
    }
    let mut seen_actions = HashSet::new();
    for action in &raw.action {
        if !action.name.is_empty() && !seen_actions.insert(action.name.as_str()) {
            errors.push(format!("duplicate action {}", action.name));
        }
    }
    let mut known_fields = HashSet::new();
    for action in &raw.action {
        if !valid_ident(&action.name) {
            errors.push(format!("invalid action name {}", action.name));
        }
        if action.description.chars().count() > 80 {
            errors.push(format!(
                "description longer than 80 characters for {}",
                action.name
            ));
        }
        if action.description.is_empty() {
            errors.push(format!("empty description for {}", action.name));
        }
        let mut seen_fields = HashSet::new();
        for field in &action.fields {
            if !valid_ident(&field.name) {
                errors.push(format!("invalid field name {}", field.name));
            }
            if !field.name.is_empty() && !seen_fields.insert(field.name.as_str()) {
                errors.push(format!("duplicate field {}", field.name));
            }
            if parse_field_type(&field.ty).is_none() {
                errors.push(format!("unknown field type {}", field.ty));
            }
            if !field.name.is_empty() {
                known_fields.insert(field.name.clone());
            }
        }
        let risk = action.risk.as_deref().unwrap_or("read");
        let reply = action.reply.as_deref().unwrap_or("handler");
        if risk == "write" && reply == "model" {
            errors.push(format!(
                "write actions cannot use a model reply ({})",
                action.name
            ));
        }
        if !matches!(risk, "read" | "write" | "ui") {
            errors.push(format!("unknown risk {risk}"));
        }
        if !matches!(reply, "handler" | "model") {
            errors.push(format!("unknown reply {reply}"));
        }
    }
    let mut warnings = Vec::new();
    if raw.action.len() > 24 {
        errors.push("more than 24 actions".to_string());
    } else if raw.action.len() > 12 {
        warnings.push(Lint {
            level: Level::Warning,
            message: "more than 12 actions".to_string(),
        });
    }
    if let Some(salvage) = &raw.salvage {
        for to in salvage.aliases.values() {
            if !known_fields.contains(to) {
                errors.push(format!("alias target {to} is not a known field"));
            }
        }
        for entry in &salvage.map {
            if !known_fields.contains(&entry.field) {
                errors.push(format!(
                    "salvage map field {} is not a known field",
                    entry.field
                ));
            }
        }
    }
    if let Some(preset) = raw
        .pipeline
        .as_ref()
        .and_then(|pipeline| pipeline.preset.as_deref())
    {
        if preset != "mobile" {
            errors.push(format!("preset must be mobile, found {preset}"));
        }
    }
    let fallback_text = raw
        .fallback
        .as_ref()
        .and_then(|fallback| fallback.text.as_deref())
        .unwrap_or("");
    if fallback_text.is_empty() {
        errors.push("fallback text is missing or empty".to_string());
    }
    (errors, warnings)
}

fn valid_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_')
}

fn parse_field_type(ty: &str) -> Option<FieldType> {
    Some(match ty {
        "string" => FieldType::String,
        "number" => FieldType::Number,
        "integer" => FieldType::Integer,
        "bool" => FieldType::Bool,
        "array" => FieldType::Array,
        "object" => FieldType::Object,
        _ => return None,
    })
}

fn parse_risk(risk: &str) -> Risk {
    match risk {
        "write" => Risk::Write,
        "ui" => Risk::Ui,
        _ => Risk::Read,
    }
}

fn parse_reply(reply: &str) -> ReplyKind {
    if reply == "model" {
        ReplyKind::Model
    } else {
        ReplyKind::Handler
    }
}

#[derive(Debug, Deserialize)]
struct RawCatalog {
    #[serde(default)]
    persona: Option<RawPersona>,
    #[serde(default)]
    budget: Option<RawBudget>,
    #[serde(default)]
    pipeline: Option<RawPipeline>,
    #[serde(default)]
    fallback: Option<RawFallback>,
    #[serde(default)]
    salvage: Option<RawSalvage>,
    #[serde(default)]
    action: Vec<RawAction>,
}

#[derive(Debug, Deserialize)]
struct RawPersona {
    text: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawBudget {
    max_dynamic_chars: Option<usize>,
    max_recent_turns: Option<usize>,
    max_turn_chars: Option<usize>,
    max_user_chars: Option<usize>,
    max_output_tokens: Option<u32>,
    compaction_chars: Option<usize>,
    compaction_after_turns: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct RawPipeline {
    preset: Option<String>,
    guard: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RawFallback {
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawSalvage {
    #[serde(default)]
    aliases: BTreeMap<String, String>,
    #[serde(default)]
    map: Vec<RawValueMap>,
}

#[derive(Debug, Deserialize)]
struct RawValueMap {
    #[serde(default)]
    field: String,
    #[serde(default)]
    from: Vec<String>,
    #[serde(default)]
    to: String,
}

#[derive(Debug, Deserialize)]
struct RawAction {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    risk: Option<String>,
    reply: Option<String>,
    #[serde(default)]
    fallback: bool,
    #[serde(default)]
    fields: Vec<RawField>,
}

#[derive(Debug, Deserialize)]
struct RawField {
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default)]
    ty: String,
    #[serde(default)]
    required: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRACT: &str =
        "Actions: increment{step?} | answer{reply*}. Return ONLY {\"action\":\"<name>\", ...}.";

    fn fixture_text() -> String {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalogs/counter.toml");
        std::fs::read_to_string(path).unwrap()
    }

    fn catalog_with_actions(count: usize) -> String {
        let mut text = String::from("[persona]\ntext = \"P\"\n[fallback]\ntext = \"fb\"\n");
        for index in 0..count {
            let fallback = if index == 0 { "fallback = true\n" } else { "" };
            text.push_str(&format!(
                "[[action]]\nname = \"a{index}\"\ndescription = \"Action {index}\"\n{fallback}"
            ));
        }
        text
    }

    #[test]
    fn compiles_counter_fixture_and_contract_line() {
        let compiled = compile(&fixture_text()).unwrap();
        assert!(compiled.warnings.is_empty());
        assert_eq!(compiled.contract_line(), CONTRACT);
        assert_eq!(compiled.action_names(), vec!["increment", "answer"]);
        assert_eq!(compiled.fallback_text, "I didn't catch that.");
        assert!(!compiled.guard);
        assert!(compiled
            .cache_prefix()
            .starts_with("Reply with one JSON object.\n"));
        assert!(compiled.cache_prefix().ends_with(&format!("{CONTRACT}\n")));
    }

    #[test]
    fn json_catalog_matches_toml_contract() {
        let toml_compiled = compile(&fixture_text()).unwrap();
        let json = r#"
{
  "persona": { "text": "Reply with one JSON object." },
  "pipeline": { "preset": "mobile", "guard": false },
  "fallback": { "text": "I didn't catch that." },
  "salvage": {
    "aliases": { "response": "reply" },
    "map": [{ "field": "step", "from": ["one", "a"], "to": "1" }]
  },
  "action": [
    {
      "name": "increment",
      "description": "Add to the counter",
      "risk": "write",
      "reply": "handler",
      "fields": [{ "name": "step", "type": "integer" }]
    },
    {
      "name": "answer",
      "description": "Speak when no other action fits",
      "reply": "model",
      "fallback": true,
      "fields": [{ "name": "reply", "type": "string", "required": true }]
    }
  ]
}
"#;
        let json_compiled = compile(json).unwrap();
        assert_eq!(json_compiled.contract_line(), toml_compiled.contract_line());
        assert_eq!(json_compiled.action_names(), toml_compiled.action_names());
    }

    #[test]
    fn rejects_two_fallbacks() {
        let text = r#"
[persona]
text = "P"
[fallback]
text = "fb"
[[action]]
name = "one"
description = "First action"
fallback = true
[[action]]
name = "two"
description = "Second action"
fallback = true
"#;
        let err = compile(text).unwrap_err();
        assert!(err.to_string().contains("one fallback"));
    }

    #[test]
    fn rejects_write_with_model_reply() {
        let text = r#"
[persona]
text = "P"
[fallback]
text = "fb"
[[action]]
name = "mutate"
description = "Change state"
risk = "write"
reply = "model"
[[action]]
name = "answer"
description = "Speak"
fallback = true
reply = "model"
fields = [{ name = "reply", type = "string", required = true }]
"#;
        let err = compile(text).unwrap_err();
        assert!(err.to_string().contains("write actions"));
    }

    #[test]
    fn warns_above_12_actions_and_rejects_above_24() {
        let twelve = compile(&catalog_with_actions(12)).unwrap();
        assert!(twelve.warnings.is_empty());

        let thirteen = compile(&catalog_with_actions(13)).unwrap();
        assert!(thirteen
            .warnings
            .iter()
            .any(|lint| { lint.level == Level::Warning && lint.message.contains("12") }));
        assert!(thirteen
            .warnings
            .iter()
            .all(|lint| lint.level == Level::Warning));

        let twenty_four = compile(&catalog_with_actions(24)).unwrap();
        assert!(twenty_four
            .warnings
            .iter()
            .any(|lint| lint.level == Level::Warning && lint.message.contains("12")));

        let err = compile(&catalog_with_actions(25)).unwrap_err();
        assert!(err.to_string().contains("24"));
    }

    #[test]
    fn rejects_unknown_preset() {
        let text = r#"
[persona]
text = "P"
[pipeline]
preset = "desktop"
[fallback]
text = "fb"
[[action]]
name = "answer"
description = "Speak"
fallback = true
"#;
        let err = compile(text).unwrap_err();
        assert!(err.to_string().contains("preset"));
    }
}
