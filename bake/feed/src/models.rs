pub trait Listed {
    fn id(&self) -> &str;
    fn name(&mut self) -> &mut String;
    fn is_default(&self) -> bool;
}

pub fn title(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let joins = c == '-' && i > 0 && chars[i - 1].is_ascii_digit() && chars.get(i + 1).is_some_and(|n| n.is_alphabetic());
            if joins { ' ' } else { c }
        })
        .collect()
}

fn web(id: &str, name: &str) -> bool {
    id.starts_with("chatgpt-web/") || name.ends_with("(Web)")
}

fn version(name: &str) -> Option<Vec<u32>> {
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let run: String = name[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let parts: Vec<u32> = run.split('.').filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect();
    (!parts.is_empty()).then_some(parts)
}

pub fn arrange<T: Listed>(surface: &str, list: &mut Vec<T>) {
    for m in list.iter_mut() {
        let tidy = title(m.name());
        *m.name() = tidy;
    }
    if surface != "codex" {
        return;
    }
    let rank = |m: &mut T| {
        let name = m.name().clone();
        let shown = if name.is_empty() { m.id().to_string() } else { name };
        (!m.is_default(), web(m.id(), &shown), std::cmp::Reverse(version(&shown)))
    };
    let mut ranked: Vec<_> = list.drain(..).map(|mut m| (rank(&mut m), m)).collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0));
    list.extend(ranked.into_iter().map(|(_, m)| m));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct M(String, String, bool);

    impl Listed for M {
        fn id(&self) -> &str {
            &self.0
        }
        fn name(&mut self) -> &mut String {
            &mut self.1
        }
        fn is_default(&self) -> bool {
            self.2
        }
    }

    fn codex() -> Vec<M> {
        [
            ("gpt-6.2-sol", "GPT-6.2-Sol", true),
            ("chatgpt-web/gpt-6-sol", "GPT-6 Sol (Web)", false),
            ("chatgpt-web/gpt-5.6-sol", "GPT-5.6 Sol (Web)", false),
            ("chatgpt-web/gpt-5.6-pro", "GPT-5.6 Pro (Web)", false),
            ("chatgpt-web/gpt-6-pro", "GPT-6 Pro (Web)", false),
            ("gpt-6.2-astra", "GPT-6.2-Astra", false),
            ("gpt-6.1-terra", "GPT-6.1 Terra", false),
            ("gpt-6.1-sol", "GPT-6.1-Sol", false),
            ("gpt-6-astra", "GPT-6-Astra", false),
            ("gpt-5.6-luna", "GPT-5.6-Luna", false),
            ("gpt-daybreak-blue-latest", "Daybreak Blue", false),
            ("gpt-6-luna", "GPT-6-Luna", false),
        ]
        .into_iter()
        .map(|(id, name, d)| M(id.into(), name.into(), d))
        .collect()
    }

    #[test]
    fn codex_models_read_alike_newest_first_with_web_ones_after() {
        let mut list = codex();
        arrange("codex", &mut list);
        let names: Vec<&str> = list.iter().map(|m| m.1.as_str()).collect();
        assert_eq!(names, vec![
            "GPT-6.2 Sol",
            "GPT-6.2 Astra",
            "GPT-6.1 Terra",
            "GPT-6.1 Sol",
            "GPT-6 Astra",
            "GPT-6 Luna",
            "GPT-5.6 Luna",
            "Daybreak Blue",
            "GPT-6 Sol (Web)",
            "GPT-6 Pro (Web)",
            "GPT-5.6 Sol (Web)",
            "GPT-5.6 Pro (Web)",
        ]);
    }

    #[test]
    fn other_lists_keep_their_order_and_names_keep_their_hyphens_elsewhere() {
        let mut list = vec![M("default".into(), "Default (recommended)".into(), true), M("opus".into(), "Opus".into(), false), M("fable".into(), "Fable 5.1".into(), false)];
        arrange("claude", &mut list);
        assert_eq!(list.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), vec!["default", "opus", "fable"]);
        assert_eq!(title("GPT-6"), "GPT-6");
        assert_eq!(title("o4-mini"), "o4 mini");
        assert_eq!(title("Claude-Sonnet"), "Claude-Sonnet");
    }
}
