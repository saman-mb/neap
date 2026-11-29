use crate::block::Block;
use crate::catalog::Compiled;
use crate::session::Role;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    pub prompt: String,
    pub cache_prefix_bytes: usize,
    pub prompt_chars: usize,
}

pub fn pack(
    compiled: &Compiled,
    context: &[Block],
    memory: &str,
    recent: &[(Role, String)],
    user_text: &str,
    buf: &mut String,
) -> Packed {
    buf.clear();
    // Stable prefix is persona and contract only. `cache_prefix_bytes` is that UTF-8 length.
    buf.push_str(&compiled.persona);
    buf.push_str(&compiled.contract);
    buf.push('\n');
    let cache_prefix_bytes = buf.len();

    let mut user = clip_chars(user_text, compiled.max_user_chars);
    let mut recent: Vec<(Role, String)> = recent
        .iter()
        .map(|(role, text)| (*role, clip_chars(text, compiled.max_turn_chars)))
        .collect();
    let mut contexts: Vec<String> = context
        .iter()
        .filter_map(|block| {
            let text = block.text.trim();
            if text.is_empty() {
                None
            } else {
                Some(format!("{text}\n"))
            }
        })
        .collect();
    let mut include_memory = !memory.is_empty();
    let budget = compiled.max_dynamic_chars;

    let mut dynamic = render(memory, include_memory, &contexts, &recent, &user);
    if char_len(&dynamic) > budget && include_memory {
        include_memory = false;
        dynamic = render(memory, include_memory, &contexts, &recent, &user);
    }
    while char_len(&dynamic) > budget && !recent.is_empty() {
        recent.remove(0);
        dynamic = render(memory, include_memory, &contexts, &recent, &user);
    }
    while char_len(&dynamic) > budget && !contexts.is_empty() {
        contexts.pop();
        dynamic = render(memory, include_memory, &contexts, &recent, &user);
    }
    if char_len(&dynamic) > budget {
        user = shorten_user(&user, budget);
        dynamic = render(memory, false, &[], &[], &user);
    }

    buf.push_str(&dynamic);
    let prompt_chars = char_len(buf);
    let prompt = buf.clone();
    Packed {
        prompt,
        cache_prefix_bytes,
        prompt_chars,
    }
}

fn render(
    memory: &str,
    include_memory: bool,
    contexts: &[String],
    recent: &[(Role, String)],
    user: &str,
) -> String {
    let mut out = String::new();
    for block in contexts {
        out.push_str(block);
    }
    if include_memory {
        out.push_str("PriorMemory: ");
        out.push_str(memory);
        out.push('\n');
    }
    if !recent.is_empty() {
        out.push_str("Recent:\n");
        for (role, text) in recent {
            let label = match role {
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            out.push_str(label);
            out.push_str(": ");
            out.push_str(text);
            out.push('\n');
        }
    }
    out.push_str("User: ");
    out.push_str(user);
    out.push('\n');
    out.push_str("Return ONLY valid JSON.\n");
    out
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    if char_len(text) <= max_chars {
        return text.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn shorten_user(user: &str, budget: usize) -> String {
    let mut chars: Vec<char> = user.chars().collect();
    while footer_chars(&chars) > budget && !chars.is_empty() {
        chars.pop();
    }
    chars.into_iter().collect()
}

fn footer_chars(user: &[char]) -> usize {
    const RETURN_LINE: &str = "Return ONLY valid JSON.\n";
    "User: ".chars().count() + user.len() + 1 + RETURN_LINE.chars().count()
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{compile, Compiled};
    use crate::session::Role;
    use crate::Block;

    fn compile_catalog(text: &str) -> Compiled {
        compile(text).unwrap()
    }

    fn pack_of(
        compiled: &Compiled,
        context: &[Block],
        memory: &str,
        recent: &[(Role, String)],
        user: &str,
    ) -> Packed {
        let mut buf = String::new();
        pack(compiled, context, memory, recent, user, &mut buf)
    }

    #[test]
    fn prefix_bytes_are_persona_and_contract_only() {
        let compiled = compile_catalog(
            r#"
[persona]
text = "Persona"

[fallback]
text = "fb"

[[action]]
name = "answer"
description = "Speak a reply"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#,
        );
        let packed = pack_of(
            &compiled,
            &[Block::pinned("LIVE-CONTEXT")],
            "mem-body",
            &[(Role::User, "earlier turn".to_string())],
            "hello",
        );
        let expected = compiled.cache_prefix();
        assert_eq!(packed.cache_prefix_bytes, expected.len());
        assert_eq!(
            &packed.prompt.as_bytes()[..packed.cache_prefix_bytes],
            expected.as_bytes()
        );
        let prefix = packed.prompt.split_at(packed.cache_prefix_bytes).0;
        assert!(!prefix.contains("LIVE-CONTEXT"));
        assert!(!prefix.contains("PriorMemory"));
        assert!(!prefix.contains("Recent:"));
        assert!(!prefix.contains("User:"));
        assert!(packed.prompt.contains("LIVE-CONTEXT\n"));
        assert!(packed.prompt.contains("PriorMemory: mem-body\n"));
        assert_eq!(packed.prompt_chars, packed.prompt.chars().count());
    }

    #[test]
    fn huge_history_keeps_user_line_and_drops_oldest() {
        let compiled = compile_catalog(
            r#"
[persona]
text = "P"

[budget]
max_dynamic_chars = 70
max_turn_chars = 40
max_user_chars = 40

[fallback]
text = "fb"

[[action]]
name = "answer"
description = "Speak a reply"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#,
        );
        let recent = vec![
            (Role::User, "old-marker".to_string()),
            (Role::Assistant, "new-marker".to_string()),
        ];
        let packed = pack_of(&compiled, &[], "", &recent, "keep-user");
        assert!(packed.prompt.contains("User: keep-user\n"));
        assert!(packed.prompt.contains("Return ONLY valid JSON.\n"));
        assert!(packed.prompt.contains("new-marker"));
        assert!(!packed.prompt.contains("old-marker"));
    }

    #[test]
    fn memory_dropped_before_user_line() {
        let compiled = compile_catalog(
            r#"
[persona]
text = "P"

[budget]
max_dynamic_chars = 100
max_turn_chars = 40
max_user_chars = 40

[fallback]
text = "fb"

[[action]]
name = "answer"
description = "Speak a reply"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#,
        );
        let memory = format!("MEM-MARKER-{}", "x".repeat(400));
        let recent = vec![(Role::User, "recent-marker-keep".to_string())];
        let packed = pack_of(
            &compiled,
            &[Block::pinned("ctx-marker")],
            &memory,
            &recent,
            "user-marker-keep",
        );
        assert!(packed.prompt.contains("ctx-marker\n"));
        assert!(packed.prompt.contains("recent-marker-keep"));
        assert!(packed.prompt.contains("User: user-marker-keep\n"));
        assert!(!packed.prompt.contains("PriorMemory"));
        assert!(!packed.prompt.contains("MEM-MARKER"));
    }

    #[test]
    fn context_blocks_are_outside_the_prefix() {
        let compiled = compile_catalog(
            r#"
[persona]
text = "Persona"

[fallback]
text = "fb"

[[action]]
name = "answer"
description = "Speak a reply"
fallback = true
"#,
        );
        let packed = pack_of(
            &compiled,
            &[
                Block::pinned("  "),
                Block::droppable(""),
                Block::pinned("OUTSIDE-PREFIX-BLOCK"),
            ],
            "",
            &[],
            "hi",
        );
        let prefix = compiled.cache_prefix();
        assert_eq!(packed.cache_prefix_bytes, prefix.len());
        assert_eq!(&packed.prompt.as_bytes()[..prefix.len()], prefix.as_bytes());
        assert!(!prefix.contains("OUTSIDE-PREFIX-BLOCK"));
        assert!(packed.prompt.contains("OUTSIDE-PREFIX-BLOCK\n"));
        assert_eq!(packed.prompt.matches("OUTSIDE-PREFIX-BLOCK").count(), 1);
    }
}
