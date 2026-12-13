//! Alias table and line-level alias expansion (port of aliases.ts).

const MAX_DEPTH: usize = 10;

pub fn set(aliases: &mut Vec<(String, String)>, name: &str, value: &str) {
    if let Some(entry) = aliases.iter_mut().find(|(n, _)| n == name) {
        entry.1 = value.to_string();
    } else {
        aliases.push((name.to_string(), value.to_string()));
    }
}

pub fn remove(aliases: &mut Vec<(String, String)>, name: &str) -> bool {
    let before = aliases.len();
    aliases.retain(|(n, _)| n != name);
    aliases.len() != before
}

pub fn get<'a>(aliases: &'a [(String, String)], name: &str) -> Option<&'a str> {
    aliases
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// Replaces the first word of the line with its alias value, repeatedly, up to
/// `MAX_DEPTH` times and never expanding the same name twice.
pub fn expand(input: &str, aliases: &[(String, String)]) -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut result = input.to_string();

    for _ in 0..MAX_DEPTH {
        let trimmed = result.trim_start();
        let first = match trimmed.split_whitespace().next() {
            Some(w) => w.to_string(),
            None => break,
        };
        if seen.contains(&first) {
            break;
        }
        let value = match get(aliases, &first) {
            Some(v) => v.to_string(),
            None => break,
        };
        let rest = trimmed[first.len()..].to_string();
        seen.push(first);
        result = value + &rest;
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_first_word_only() {
        let mut a = Vec::new();
        set(&mut a, "ll", "ls -la");
        assert_eq!(expand("ll /tmp", &a), "ls -la /tmp");
        assert_eq!(expand("echo ll", &a), "echo ll");
    }

    #[test]
    fn stops_on_self_reference() {
        let mut a = Vec::new();
        set(&mut a, "ls", "ls --color");
        assert_eq!(expand("ls x", &a), "ls --color x");
    }
}
