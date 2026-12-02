use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

use crate::check::{Level, Lint};
use crate::error::Error;
use crate::fuzzy;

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
    pub action_key: String,
    pub prompt_footer: String,
    pub repair_footer: String,
    pub writes_after_repair: bool,
    pub repeat_user_in_recent: bool,
    pub max_dynamic_chars: usize,
    pub max_recent_turns: usize,
    pub max_turn_chars: usize,
    pub max_user_chars: usize,
    pub max_memory_chars: Option<usize>,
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

    pub fn action_key(&self) -> &str {
        &self.action_key
    }

    pub fn cache_prefix(&self) -> String {
        let mut out = String::with_capacity(self.persona.len() + self.contract.len() + 1);
        self.write_prefix(&mut out);
        out
    }

    /// Stable prefix: persona plus the contract. An empty persona and contract
    /// produce a zero-byte prefix, which lets a host keep the contract in a
    /// separate system message.
    pub(crate) fn write_prefix(&self, buf: &mut String) -> usize {
        let start = buf.len();
        buf.push_str(&self.persona);
        if !self.contract.is_empty() {
            buf.push_str(&self.contract);
            buf.push('\n');
        }
        buf.len() - start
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
    let (actions, lints) = analyze(&raw);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for lint in lints {
        match lint.level {
            Level::Error => errors.push(lint.message),
            Level::Warning => warnings.push(lint),
        }
    }
    if !errors.is_empty() {
        return Err(Error::Catalog(errors.join("; ")));
    }
    let mut persona = raw
        .persona
        .and_then(|persona| persona.text)
        .unwrap_or_default();
    if !persona.is_empty() && !persona.ends_with('\n') {
        persona.push('\n');
    }
    let budget = raw.budget.unwrap_or_default();
    let pipeline = raw.pipeline.unwrap_or_default();
    let action_key = pipeline
        .action_key
        .unwrap_or_else(|| "action".to_string());
    let contract = pipeline
        .contract
        .map(|text| text.trim_end().to_string())
        .unwrap_or_else(|| render_contract(&actions, &action_key));
    let prompt_footer = pipeline
        .prompt_footer
        .unwrap_or_else(|| "Return ONLY valid JSON.".to_string());
    let repair_footer = pipeline
        .repair_footer
        .unwrap_or_else(|| "Return ONLY valid JSON.".to_string());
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
        action_key,
        prompt_footer,
        repair_footer,
        writes_after_repair: pipeline.writes_after_repair.unwrap_or(false),
        repeat_user_in_recent: pipeline.repeat_user_in_recent.unwrap_or(false),
        max_dynamic_chars: budget.max_dynamic_chars.unwrap_or(1400),
        max_recent_turns: budget.max_recent_turns.unwrap_or(4),
        max_turn_chars: budget.max_turn_chars.unwrap_or(180),
        max_user_chars: budget.max_user_chars.unwrap_or(400),
        max_memory_chars: budget.max_memory_chars,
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

fn render_contract(actions: &[Action], action_key: &str) -> String {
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
    format!("Actions: {body}. Return ONLY {{\"{action_key}\":\"<name>\", ...}}.")
}

fn analyze(raw: &RawCatalog) -> (Vec<Action>, Vec<Lint>) {
    let mut lints = Vec::new();
    if raw.action.is_empty() {
        push_error(&mut lints, "at least one action is required");
    }
    let fallbacks = raw.action.iter().filter(|action| action.fallback).count();
    if fallbacks != 1 {
        push_error(&mut lints, "catalog needs one fallback action");
    }
    let mut seen_actions = HashSet::new();
    for action in &raw.action {
        if !action.name.is_empty() && !seen_actions.insert(action.name.as_str()) {
            push_error(&mut lints, format!("duplicate action {}", action.name));
        }
    }
    let mut known_fields = HashSet::new();
    let mut actions = Vec::with_capacity(raw.action.len());
    for action in &raw.action {
        if !valid_ident(&action.name) {
            push_error(&mut lints, format!("invalid action name {}", action.name));
        }
        if action.description.chars().count() > 80 {
            push_error(
                &mut lints,
                format!(
                    "description longer than 80 characters for {}",
                    action.name
                ),
            );
        }
        if action.description.is_empty() {
            push_error(&mut lints, format!("empty description for {}", action.name));
        }
        let mut fields = Vec::with_capacity(action.fields.len());
        let mut seen_fields = HashSet::new();
        let mut fields_ok = true;
        for field in &action.fields {
            if !valid_ident(&field.name) {
                push_error(&mut lints, format!("invalid field name {}", field.name));
            }
            if !field.name.is_empty() && !seen_fields.insert(field.name.as_str()) {
                push_error(&mut lints, format!("duplicate field {}", field.name));
            }
            if !field.name.is_empty() {
                known_fields.insert(field.name.clone());
            }
            match parse_field_type(&field.ty) {
                Some(ty) => fields.push(Field {
                    name: field.name.clone(),
                    ty,
                    required: field.required,
                }),
                None => {
                    push_error(&mut lints, format!("unknown field type {}", field.ty));
                    fields_ok = false;
                }
            }
        }
        let risk = parse_risk(action.risk.as_deref());
        let reply = parse_reply(action.reply.as_deref());
        if let (Ok(Risk::Write), Ok(ReplyKind::Model)) = (&risk, &reply) {
            push_error(
                &mut lints,
                format!(
                    "write actions cannot use a model reply ({})",
                    action.name
                ),
            );
        }
        if let Err(bad) = &risk {
            push_error(&mut lints, format!("unknown risk {bad}"));
        }
        if let Err(bad) = &reply {
            push_error(&mut lints, format!("unknown reply {bad}"));
        }
        if let (Ok(risk), Ok(reply)) = (risk, reply) {
            if fields_ok {
                actions.push(Action {
                    name: action.name.clone(),
                    risk,
                    reply,
                    fields,
                });
            }
        }
    }
    for (index, left) in actions.iter().enumerate() {
        for right in actions.iter().skip(index + 1) {
            if left.name != right.name && fuzzy::close(&left.name, &right.name) {
                lints.push(Lint {
                    level: Level::Warning,
                    message: format!("close action names: {} / {}", left.name, right.name),
                });
            }
        }
    }
    if raw.action.len() > 24 {
        push_error(&mut lints, "more than 24 actions");
    } else if raw.action.len() > 12 {
        lints.push(Lint {
            level: Level::Warning,
            message: "more than 12 actions".to_string(),
        });
    }
    if let Some(salvage) = &raw.salvage {
        for to in salvage.aliases.values() {
            if !known_fields.contains(to) {
                push_error(&mut lints, format!("alias target {to} is not a known field"));
            }
        }
        let action_key = raw
            .pipeline
            .as_ref()
            .and_then(|p| p.action_key.as_deref())
            .unwrap_or("action");
        for entry in &salvage.map {
            if entry.field != action_key && !known_fields.contains(&entry.field) {
                push_error(
                    &mut lints,
                    format!("salvage map field {} is not a known field", entry.field),
                );
            }
        }
    }
    if let Some(preset) = raw
        .pipeline
        .as_ref()
        .and_then(|pipeline| pipeline.preset.as_deref())
    {
        if preset != "mobile" {
            push_error(&mut lints, format!("preset must be mobile, found {preset}"));
        }
    }
    if let Some(pipeline) = &raw.pipeline {
        if let Some(key) = &pipeline.action_key {
            if !valid_ident(key) {
                push_error(&mut lints, format!("invalid action key {key}"));
            }
        }
        if pipeline
            .prompt_footer
            .as_deref()
            .is_some_and(|footer| footer.trim().is_empty())
        {
            push_error(&mut lints, "prompt footer is empty");
        }
    }
    let fallback_text = raw
        .fallback
        .as_ref()
        .and_then(|fallback| fallback.text.as_deref())
        .unwrap_or("");
    if fallback_text.is_empty() {
        push_error(&mut lints, "fallback text is missing or empty");
    }
    (actions, lints)
}

fn push_error(lints: &mut Vec<Lint>, message: impl Into<String>) {
    lints.push(Lint {
        level: Level::Error,
        message: message.into(),
    });
}

fn valid_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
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

fn parse_risk(risk: Option<&str>) -> Result<Risk, &str> {
    let risk = risk.unwrap_or("read");
    match risk {
        "read" => Ok(Risk::Read),
        "write" => Ok(Risk::Write),
        "ui" => Ok(Risk::Ui),
        other => Err(other),
    }
}

fn parse_reply(reply: Option<&str>) -> Result<ReplyKind, &str> {
    let reply = reply.unwrap_or("handler");
    match reply {
        "handler" => Ok(ReplyKind::Handler),
        "model" => Ok(ReplyKind::Model),
        other => Err(other),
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
    max_memory_chars: Option<usize>,
    max_output_tokens: Option<u32>,
    compaction_chars: Option<usize>,
    compaction_after_turns: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct RawPipeline {
    preset: Option<String>,
    guard: Option<bool>,
    action_key: Option<String>,
    contract: Option<String>,
    prompt_footer: Option<String>,
    repair_footer: Option<String>,
    writes_after_repair: Option<bool>,
    repeat_user_in_recent: Option<bool>,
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
    fn warns_on_close_action_names() {
        let text = r#"
[persona]
text = "P"
[fallback]
text = "fb"
[[action]]
name = "increment"
description = "Add to the counter"
fallback = true
[[action]]
name = "incremnt"
description = "Add to the counter again"
"#;
        let compiled = compile(text).unwrap();
        assert!(compiled
            .warnings
            .iter()
            .any(|lint| lint.message.contains("close action names")));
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

    const INTENT_CATALOG: &str = r#"
[persona]
text = "Sys"
[pipeline]
action_key = "intent"
prompt_footer = "Return ONLY valid result JSON."
writes_after_repair = true
repeat_user_in_recent = true
[fallback]
text = "fb"
[[action]]
name = "update_item"
description = "Edit an item"
fields = [{ name = "action", type = "string" }]
[[action]]
name = "answer"
description = "Speak"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#;

    #[test]
    fn action_key_and_pipeline_options_are_compiled() {
        let compiled = compile(INTENT_CATALOG).unwrap();
        assert_eq!(compiled.action_key(), "intent");
        assert_eq!(compiled.prompt_footer, "Return ONLY valid result JSON.");
        assert_eq!(compiled.repair_footer, "Return ONLY valid JSON.");
        assert!(compiled.writes_after_repair);
        assert!(compiled.repeat_user_in_recent);
        assert!(compiled.contract_line().contains("\"intent\""));
        assert!(compiled.contract_line().contains("update_item{action?}"));
    }

    #[test]
    fn empty_contract_and_persona_produce_a_zero_byte_prefix() {
        let text = r#"
[persona]
text = ""
[pipeline]
contract = ""
[fallback]
text = "fb"
[[action]]
name = "answer"
description = "Speak"
fallback = true
"#;
        let compiled = compile(text).unwrap();
        assert_eq!(compiled.contract_line(), "");
        assert_eq!(compiled.cache_prefix(), "");
    }

    #[test]
    fn long_action_and_field_names_are_accepted() {
        let text = r#"
[persona]
text = "P"
[fallback]
text = "fb"
[[action]]
name = "accept_long_action_name"
description = "Accept a long action name"
fields = [{ name = "accept_long_field_name", type = "bool" }]
[[action]]
name = "answer"
description = "Speak"
fallback = true
"#;
        let compiled = compile(text).unwrap();
        assert!(compiled.action_names().contains(&"accept_long_action_name"));
    }
}
