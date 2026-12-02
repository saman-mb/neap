use serde_json::{Map, Number, Value};

use crate::catalog::{Compiled, FieldType};
use crate::fuzzy;

#[derive(Debug, Clone, PartialEq)]
pub struct Salvaged {
    pub value: Value,
    pub notes: Vec<&'static str>,
}

pub fn salvage(compiled: &Compiled, raw: &str) -> Result<Salvaged, String> {
    let trimmed = raw.trim();
    let (text, fenced) = strip_fence(trimmed);
    let mut saw_brace = false;
    let parsed = match serde_json::from_str::<Value>(&text) {
        Ok(value) => value,
        Err(original) => match slice_braces(&text) {
            Some(slice) => match serde_json::from_str::<Value>(slice) {
                Ok(value) => {
                    saw_brace = true;
                    value
                }
                Err(err) => return Err(err.to_string()),
            },
            None => return Err(original.to_string()),
        },
    };
    let Value::Object(mut map) = parsed else {
        return Err("expected a JSON object".to_string());
    };

    let action_key = compiled.action_key();
    let alternate_key = if action_key == "action" {
        "intent"
    } else {
        "action"
    };
    let mut saw_alias = false;
    if !map.contains_key(action_key) {
        let alternate_is_action = match map.get(alternate_key) {
            Some(Value::String(value)) => {
                alternate_key == "intent" || compiled.action(value).is_some()
            }
            _ => false,
        };
        if alternate_is_action {
            if let Some(value) = map.remove(alternate_key) {
                map.insert(action_key.to_string(), value);
                saw_alias = true;
            }
        }
    }
    for (from, to) in &compiled.aliases {
        if map.contains_key(to) || !map.contains_key(from) {
            continue;
        }
        if let Some(value) = map.remove(from) {
            map.insert(to.clone(), value);
            saw_alias = true;
        }
    }

    let mut saw_coerce = false;
    for entry in &compiled.maps {
        let Some(current) = map.get(&entry.field).and_then(Value::as_str) else {
            continue;
        };
        let current = current.to_string();
        if entry
            .from
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(&current))
            && current != entry.to
        {
            map.insert(entry.field.clone(), Value::String(entry.to.clone()));
            saw_coerce = true;
        }
    }

    let mut saw_fuzzy = false;
    if let Some(current) = map
        .get(action_key)
        .and_then(Value::as_str)
        .map(str::to_string)
    {
        if compiled.action(&current).is_none() {
            let lowered = current.to_lowercase();
            if lowered != current && compiled.action(&lowered).is_some() {
                map.insert(action_key.to_string(), Value::String(lowered));
                saw_fuzzy = true;
            } else if let Some(best) = fuzzy::closest(&current, compiled.action_names()) {
                map.insert(action_key.to_string(), Value::String(best.to_string()));
                saw_fuzzy = true;
            }
        }
    }

    let mut saw_drop = false;
    if let Some(name) = map
        .get(action_key)
        .and_then(Value::as_str)
        .map(str::to_string)
    {
        if let Some(action) = compiled.action(&name) {
            let fields = action.fields.clone();
            for field in &fields {
                let Some(current) = map.get(&field.name).cloned() else {
                    continue;
                };
                if !field.required && current.is_null() {
                    map.remove(&field.name);
                    saw_coerce = true;
                    continue;
                }
                match (field.ty, current) {
                    (FieldType::String, Value::Object(obj)) => {
                        map.insert(field.name.clone(), Value::String(object_to_string(&obj)));
                        saw_coerce = true;
                    }
                    (FieldType::String, Value::Number(number)) => {
                        map.insert(field.name.clone(), Value::String(number.to_string()));
                        saw_coerce = true;
                    }
                    (FieldType::String, Value::Bool(flag)) => {
                        let text = if flag { "true" } else { "false" };
                        map.insert(field.name.clone(), Value::String(text.to_string()));
                        saw_coerce = true;
                    }
                    (FieldType::Number | FieldType::Integer, Value::String(text)) => {
                        match parse_leading_number(&text) {
                            Some(number)
                                if field.ty == FieldType::Number
                                    || number.is_i64()
                                    || number.is_u64() =>
                            {
                                map.insert(field.name.clone(), Value::Number(number));
                                saw_coerce = true;
                            }
                            _ => {
                                map.remove(&field.name);
                                saw_coerce = true;
                            }
                        }
                    }
                    (FieldType::Bool, Value::String(text)) => {
                        if text.eq_ignore_ascii_case("true") {
                            map.insert(field.name.clone(), Value::Bool(true));
                            saw_coerce = true;
                        } else if text.eq_ignore_ascii_case("false") {
                            map.insert(field.name.clone(), Value::Bool(false));
                            saw_coerce = true;
                        }
                    }
                    _ => {}
                }
            }
            let before = map.len();
            map.retain(|key, _| {
                key == action_key || fields.iter().any(|field| field.name == *key)
            });
            if map.len() != before {
                saw_drop = true;
            }
        }
    }

    let mut notes = Vec::new();
    if fenced {
        notes.push("fence");
    }
    if saw_brace {
        notes.push("brace");
    }
    if saw_alias {
        notes.push("alias");
    }
    if saw_fuzzy {
        notes.push("fuzzy");
    }
    if saw_coerce {
        notes.push("coerce");
    }
    if saw_drop {
        notes.push("drop");
    }
    Ok(Salvaged {
        value: Value::Object(map),
        notes,
    })
}

fn strip_fence(trimmed: &str) -> (String, bool) {
    let Some(rest) = trimmed.strip_prefix("```") else {
        return (trimmed.to_string(), false);
    };
    let without_lang = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
    let stripped = without_lang
        .trim()
        .trim_end_matches("```")
        .trim()
        .to_string();
    (stripped, true)
}

fn slice_braces(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if start < end {
        Some(&text[start..=end])
    } else {
        None
    }
}

fn object_to_string(obj: &Map<String, Value>) -> String {
    for key in ["text", "content", "reply", "message", "value"] {
        if let Some(text) = obj.get(key).and_then(Value::as_str) {
            if !text.is_empty() {
                return text.to_string();
            }
        }
    }
    for value in obj.values() {
        if let Some(text) = value.as_str() {
            if !text.is_empty() {
                return text.to_string();
            }
        }
    }
    String::new()
}

fn parse_leading_number(raw: &str) -> Option<Number> {
    let text = raw.trim();
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut index = 0usize;
    if bytes[0] == b'+' || bytes[0] == b'-' {
        index = 1;
    }
    let digit_start = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == digit_start {
        return None;
    }
    let mut end = index;
    let mut frac_digits = 0usize;
    if index < bytes.len() && bytes[index] == b'.' {
        let mut frac = index + 1;
        while frac < bytes.len() && bytes[frac].is_ascii_digit() {
            frac += 1;
        }
        if frac > index + 1 {
            end = frac;
            frac_digits = frac - (index + 1);
        }
    }
    let prefix = &text[..end];
    let whole = frac_digits == 0
        || prefix.as_bytes()[end - frac_digits..end]
            .iter()
            .all(|byte| *byte == b'0');
    if whole {
        let int_part = if frac_digits == 0 {
            prefix
        } else {
            &prefix[..prefix.len() - frac_digits - 1]
        };
        if let Ok(number) = int_part.parse::<i64>() {
            return Some(Number::from(number));
        }
        if !int_part.starts_with('-') {
            if let Ok(number) = int_part.parse::<u64>() {
                return Some(Number::from(number));
            }
        }
        return None;
    }
    prefix.parse::<f64>().ok().and_then(Number::from_f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::compile;

    fn counter() -> Compiled {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalogs/counter.toml");
        compile(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn strips_json_fence() {
        let compiled = counter();
        let raw = "```json\n{\"action\":\"answer\",\"reply\":\"hi\"}\n```";
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, vec!["fence"]);
        assert_eq!(salvaged.value["action"], "answer");
        assert_eq!(salvaged.value["reply"], "hi");
    }

    #[test]
    fn slices_braces_out_of_prose() {
        let compiled = counter();
        let raw = "Sure thing {\"action\":\"answer\",\"reply\":\"hi\"} thanks";
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, vec!["brace"]);
        assert_eq!(salvaged.value["reply"], "hi");
    }

    #[test]
    fn renames_intent_to_action() {
        let compiled = counter();
        let salvaged = salvage(&compiled, r#"{"intent":"answer","reply":"hi"}"#).unwrap();
        assert_eq!(salvaged.notes, vec!["alias"]);
        assert_eq!(salvaged.value["action"], "answer");
        assert!(salvaged.value.get("intent").is_none());
        assert_eq!(salvaged.value["reply"], "hi");
    }

    #[test]
    fn alias_renames_response_to_reply() {
        let compiled = counter();
        let salvaged = salvage(&compiled, r#"{"action":"answer","response":"hi"}"#).unwrap();
        assert_eq!(salvaged.notes, vec!["alias"]);
        assert_eq!(salvaged.value["reply"], "hi");
        assert!(salvaged.value.get("response").is_none());
    }

    #[test]
    fn value_map_coerces_step_word_to_integer() {
        let compiled = counter();
        let salvaged = salvage(&compiled, r#"{"action":"increment","step":"one"}"#).unwrap();
        assert_eq!(salvaged.notes, vec!["coerce"]);
        assert_eq!(salvaged.value["step"], 1);
        assert!(salvaged.value["step"].is_i64());
    }

    #[test]
    fn object_reply_becomes_string() {
        let compiled = counter();
        let raw = r#"{"action":"answer","reply":{"text":"hello"}}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, vec!["coerce"]);
        assert_eq!(salvaged.value["reply"], "hello");
    }

    #[test]
    fn unknown_keys_dropped() {
        let compiled = counter();
        let raw = r#"{"action":"increment","step":1,"noise":true}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, vec!["drop"]);
        assert!(salvaged.value.get("noise").is_none());
        assert_eq!(salvaged.value["action"], "increment");
        assert_eq!(salvaged.value["step"], 1);
    }

    #[test]
    fn fuzzy_action_name_is_recovered() {
        let compiled = counter();
        let raw = r#"{"action":"incrment","step":1}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, vec!["fuzzy"]);
        assert_eq!(salvaged.value["action"], "increment");
    }

    #[test]
    fn action_name_case_is_canonicalized() {
        let compiled = counter();
        let raw = r#"{"action":"Increment","step":1}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, vec!["fuzzy"]);
        assert_eq!(salvaged.value["action"], "increment");
    }

    #[test]
    fn ambiguous_action_name_is_not_guessed() {
        let text = r#"
[persona]
text = "P"
[fallback]
text = "fb"
[[action]]
name = "adds"
description = "Add one"
fallback = true
[[action]]
name = "addy"
description = "Add another"
"#;
        let compiled = compile(text).unwrap();
        let raw = r#"{"action":"addx"}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, Vec::<&'static str>::new());
        assert_eq!(salvaged.value["action"], "addx");
    }

    const INTENT_CATALOG: &str = r#"
[persona]
text = "P"
[pipeline]
action_key = "intent"
[fallback]
text = "fb"
[[action]]
name = "update_item"
description = "Edit an item"
fields = [
  { name = "action", type = "string" },
  { name = "label", type = "string" },
]
[[action]]
name = "answer"
description = "Speak"
fallback = true
fields = [{ name = "reply", type = "string" }]
"#;

    #[test]
    fn intent_key_keeps_the_inner_action_field() {
        let compiled = compile(INTENT_CATALOG).unwrap();
        let raw = r#"{"intent":"update_item","action":"delete","label":"old"}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.value["intent"], "update_item");
        assert_eq!(salvaged.value["action"], "delete");
        assert_eq!(salvaged.value["label"], "old");
        assert!(salvaged.notes.is_empty());
    }

    #[test]
    fn intent_key_recovers_a_misspelled_intent() {
        let compiled = compile(INTENT_CATALOG).unwrap();
        let raw = r#"{"intent":"update_iten","action":"delete"}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.notes, vec!["fuzzy"]);
        assert_eq!(salvaged.value["intent"], "update_item");
        assert_eq!(salvaged.value["action"], "delete");
    }

    #[test]
    fn alternate_action_key_is_not_stolen_when_it_is_a_field_value() {
        let compiled = compile(INTENT_CATALOG).unwrap();
        let raw = r#"{"action":"delete","label":"old"}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert!(salvaged.value.get("intent").is_none());
        assert_eq!(salvage(&compiled, raw).unwrap().value["action"], "delete");
    }

    #[test]
    fn strips_null_from_optional_fields() {
        let compiled = compile(INTENT_CATALOG).unwrap();
        let raw = r#"{"intent":"update_item","action":"delete","label":null}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert!(salvaged.value.get("label").is_none());
        assert_eq!(salvaged.value["action"], "delete");
    }

    #[test]
    fn value_map_remaps_action_key() {
        let catalog = r#"
[pipeline]
action_key = "intent"

[fallback]
text = "ok"

[[salvage.map]]
field = "intent"
from = ["set_profile"]
to = "update_profile"

[[action]]
name = "update_profile"
description = "Update profile"
risk = "write"
reply = "handler"
fields = [{ name = "age", type = "integer" }]

[[action]]
name = "answer"
description = "Answer"
risk = "read"
reply = "model"
fallback = true
"#;
        let compiled = compile(catalog).unwrap();
        let raw = r#"{"intent":"set_profile","age":30}"#;
        let salvaged = salvage(&compiled, raw).unwrap();
        assert_eq!(salvaged.value["intent"], "update_profile");
        assert_eq!(salvaged.value["age"], 30);
    }
}
