pub fn fold(existing: &str, user_texts: &[String], max_chars: usize) -> String {
    let mut fragments: Vec<String> = Vec::new();
    let trimmed = existing.trim();
    if !trimmed.is_empty() {
        for part in trimmed.split(" · ") {
            let piece = part.trim();
            if !piece.is_empty() {
                fragments.push(piece.to_string());
            }
        }
    }
    for text in user_texts {
        let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.chars().count() < 8 {
            continue;
        }
        let lower = cleaned.to_lowercase();
        if matches!(
            lower.as_str(),
            "hi" | "hey" | "hello" | "thanks" | "ok" | "okay"
        ) {
            continue;
        }
        let clipped = if cleaned.chars().count() > 64 {
            let mut short: String = cleaned.chars().take(63).collect();
            short.push('…');
            short
        } else {
            cleaned
        };
        if fragments
            .iter()
            .any(|frag| frag.eq_ignore_ascii_case(&clipped))
        {
            continue;
        }
        fragments.push(clipped);
    }

    let mut kept: Vec<String> = Vec::new();
    let mut total = 0usize;
    for mut frag in fragments.into_iter().rev() {
        if kept.is_empty() && frag.chars().count() > max_chars {
            frag = frag.chars().take(max_chars).collect();
        }
        let sep = if kept.is_empty() { 0 } else { 3 };
        let chars = frag.chars().count();
        if total + chars + sep > max_chars && !kept.is_empty() {
            break;
        }
        total += chars + sep;
        kept.push(frag);
    }
    kept.reverse();
    kept.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_skips_short_pings_and_keeps_newest_within_budget() {
        let users = vec![
            "hi".to_string(),
            "hey".to_string(),
            "hello".to_string(),
            "thanks".to_string(),
            "ok".to_string(),
            "okay".to_string(),
            "short".to_string(),
            "  buy   milk\ttoday  ".to_string(),
            "walk the dog please".to_string(),
        ];
        let got = fold("Buy Milk Today", &users, 80);
        assert_eq!(got, "Buy Milk Today · walk the dog please");

        let long = "n".repeat(70);
        let mut clipped = "n".repeat(63);
        clipped.push('…');
        assert_eq!(fold("", std::slice::from_ref(&long), 100), clipped);
        assert_eq!(fold("older-fragment-text", &[long], 10), "n".repeat(10));
    }
}
