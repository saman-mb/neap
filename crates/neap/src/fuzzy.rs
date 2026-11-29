//! Bounded edit distance shared by the catalog lint and salvage.

/// Names shorter than this stay exact. Short words are cheap to spell and
/// fuzzy matching them invites false hits.
pub(crate) const MIN_FUZZY_LEN: usize = 4;

/// One edit for short names, two for longer ones.
pub(crate) fn budget(len: usize) -> usize {
    if len <= 6 {
        1
    } else {
        2
    }
}

/// Levenshtein distance, or `None` once it is known to exceed `max`.
pub(crate) fn edit_distance_at_most(a: &str, b: &str, max: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (row, a_char) in a.iter().enumerate() {
        current[0] = row + 1;
        for (column, b_char) in b.iter().enumerate() {
            let cost = usize::from(a_char != b_char);
            current[column + 1] = (previous[column + 1] + 1)
                .min(current[column] + 1)
                .min(previous[column] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    let distance = previous[b.len()];
    (distance <= max).then_some(distance)
}

/// The single closest candidate within budget. Two candidates at the best
/// distance mean no answer: a guess is worse than one repair.
pub(crate) fn closest<'a>(
    needle: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let needle = needle.to_lowercase();
    if needle.chars().count() < MIN_FUZZY_LEN {
        return None;
    }
    let mut best: Option<(&'a str, usize)> = None;
    let mut tied = false;
    for candidate in candidates {
        let lowered = candidate.to_lowercase();
        if lowered.chars().count() < MIN_FUZZY_LEN {
            continue;
        }
        let max = budget(needle.chars().count().min(lowered.chars().count()));
        let Some(distance) = edit_distance_at_most(&needle, &lowered, max) else {
            continue;
        };
        match best {
            None => {
                best = Some((candidate, distance));
                tied = false;
            }
            Some((_, best_distance)) if distance < best_distance => {
                best = Some((candidate, distance));
                tied = false;
            }
            Some((_, best_distance)) if distance == best_distance => tied = true,
            _ => {}
        }
    }
    if tied {
        None
    } else {
        best.map(|(name, _)| name)
    }
}

/// Whether two names are close enough that a typo could reach either. The
/// catalog warns on these pairs so salvage never has to guess.
pub(crate) fn close(a: &str, b: &str) -> bool {
    let a = a.to_lowercase();
    let b = b.to_lowercase();
    let (a_len, b_len) = (a.chars().count(), b.chars().count());
    if a_len < MIN_FUZZY_LEN || b_len < MIN_FUZZY_LEN {
        return false;
    }
    edit_distance_at_most(&a, &b, budget(a_len.min(b_len))).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_stops_past_the_budget() {
        assert_eq!(edit_distance_at_most("increment", "incrment", 2), Some(1));
        assert_eq!(edit_distance_at_most("increment", "answer", 2), None);
        assert_eq!(edit_distance_at_most("ack", "ack", 0), Some(0));
    }

    #[test]
    fn closest_rejects_a_tie_and_a_short_needle() {
        assert_eq!(closest("addx", ["adds", "addy"]), None);
        assert_eq!(closest("adds", ["adds", "addy"]), Some("adds"));
        assert_eq!(closest("ack", ["ack"]), None);
    }
}
