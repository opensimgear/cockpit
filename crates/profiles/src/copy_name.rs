use std::collections::HashSet;

pub(crate) fn available<'a>(original: &str, names: impl Iterator<Item = &'a str>) -> String {
    let names: HashSet<_> = names.collect();
    for number in 0.. {
        let suffix = if number == 0 { " copy".to_owned() } else { format!(" copy {number}") };
        let candidate = format!("{}{}", original.chars().take(80 - suffix.len()).collect::<String>(), suffix);
        if !names.contains(candidate.as_str()) { return candidate; }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{service::Service, DEFAULT_PROFILE_ID};
    use serde_json::json;

    #[test]
    fn numbered_names_use_first_available_suffix_and_preserve_name_limit() {
        assert_eq!(available("Rig", [].into_iter()), "Rig copy");
        assert_eq!(available("Rig", ["Rig copy", "Rig copy 1", "Rig copy 3"].into_iter()), "Rig copy 2");
        assert_eq!(available("Rig copy", [].into_iter()), "Rig copy copy");
        let original = "🎮".repeat(80);
        let first = available(&original, [].into_iter());
        let second = available(&original, [first.as_str()].into_iter());
        assert_eq!(first.chars().count(), 80);
        assert_eq!(second.chars().count(), 80);
        assert!(second.ends_with(" copy 1"));
    }

    #[test]
    fn mcp_duplicate_uses_numbered_names_and_retains_explicit_names() {
        let mut service = Service::new(None);
        for expected in ["Default copy", "Default copy 1", "Default copy 2", "Default copy 3"] {
            let result = service.request(&json!({"command":"profile_duplicate","id":DEFAULT_PROFILE_ID})).unwrap();
            assert_eq!(result["document"]["name"], expected);
        }
        let explicit = service.request(&json!({"command":"profile_duplicate","id":DEFAULT_PROFILE_ID,"name":"Custom name"})).unwrap();
        assert_eq!(explicit["document"]["name"], "Custom name");
    }
}
