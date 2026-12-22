pub fn plain(text: &str) -> String {
    text.replace(" — ", ", ").replace(" – ", ", ").replace('—', "--").replace('–', "-")
}

pub fn preview(text: &str) -> String {
    let mut prose = Vec::new();
    let mut code = Vec::new();
    let mut table = Vec::new();
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        let fence = fence(line);
        match (open, fence) {
            (None, Some((c, n, _))) => open = Some((c, n)),
            (Some((c, n)), Some((d, m, true))) if c == d && m >= n => open = None,
            (Some(_), _) => code.push(line),
            (None, None) if line.trim_start().starts_with('|') => table.push(line),
            (None, None) => prose.push(line),
        }
    }
    let line = plain(&fold(&prose));
    let all = fold(&text.lines().collect::<Vec<_>>());
    [line, fold(&code), plain(&fold(&table))].into_iter().find(|t| t.chars().any(char::is_alphanumeric)).unwrap_or(all)
}

fn fence(line: &str) -> Option<(char, usize, bool)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    let rest = &t[n..];
    (n >= 3 && !(c == '`' && rest.contains('`'))).then(|| (c, n, rest.trim().is_empty()))
}

fn fold(lines: &[&str]) -> String {
    lines.iter().flat_map(|l| l.split_whitespace()).collect::<Vec<_>>().join(" ")
}

pub fn first_sentence(text: &str, max: usize) -> String {
    let t = text.trim();
    let cut = t.find(". ").map(|i| t[..i].trim_end_matches('.')).filter(|c| c.chars().any(char::is_alphanumeric)).unwrap_or(t);
    let cut = Some(cut.trim_end_matches('.')).filter(|c| !c.is_empty()).unwrap_or(cut);
    if cut.chars().count() > max {
        let s: String = cut.chars().take(max).collect();
        format!("{}…", s.trim_end())
    } else {
        cut.to_string()
    }
}

pub fn clip_words(t: &str, max: usize) -> String {
    let t = clauses(t).find(|c| c.chars().any(char::is_alphanumeric)).unwrap_or_default();
    if t.chars().count() <= max {
        return t.to_string();
    }
    let mut out = String::new();
    for w in t.split_whitespace() {
        if out.chars().count() + w.chars().count() + 1 > max {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    if out.is_empty() {
        out = t.chars().take(max).collect();
    }
    format!("{}…", out.trim_end_matches([',', ' ']))
}

fn clauses(t: &str) -> impl Iterator<Item = &str> {
    let mut rest = t;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut chars = rest.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if matches!(c, ':' | ';' | '.') && chars.peek().is_none_or(|(_, n)| n.is_whitespace()) {
                let clause = &rest[..i];
                rest = &rest[i + c.len_utf8()..];
                return Some(clause.trim());
            }
        }
        let clause = rest;
        rest = "";
        Some(clause.trim())
    })
}

pub fn short_title(t: &str, max: usize) -> String {
    if t.chars().count() > max { format!("{}…", t.chars().take(max).collect::<String>().trim_end()) } else { t.to_string() }
}

pub fn capital(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

pub fn short_id(id: &str) -> String {
    id.rsplit('-').next().unwrap_or(id).to_string()
}


pub fn needs_you(n: usize) -> String {
    format!("{n} need{} you", if n == 1 { "s" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_words_stops_at_a_word_and_the_first_clause() {
        assert_eq!(clip_words("Ship the board: lanes and caps", 40), "Ship the board");
        assert_eq!(clip_words("alpha beta gamma delta", 12), "alpha beta…");
        assert_eq!(clip_words(": Fix the importer now", 40), "Fix the importer now");
        assert_eq!(clip_words("abcdefghijklmnop qrs", 8), "abcdefgh…");
    }

    #[test]
    fn clip_words_keeps_versions_times_and_links_whole() {
        assert_eq!(clip_words("Real call on v0.2.204: 'Orchestrator · Working'", 150), "Real call on v0.2.204");
        assert_eq!(clip_words("Ran at 14:05 on forge. Then it passed", 150), "Ran at 14:05 on forge");
        assert_eq!(clip_words("Opened https://example.com/a.b; all green", 150), "Opened https://example.com/a.b");
        assert_eq!(clip_words("Shipped 1.2.", 150), "Shipped 1.2");
        assert_eq!(clip_words("... Then it ran", 150), "Then it ran");
    }

    #[test]
    fn preview_is_one_line_without_code_fences() {
        assert_eq!(preview("Here is how a paste reaches the box:\n\n```mermaid\ngraph LR\n  A-->B\n```\n\nThen it lands."), "Here is how a paste reaches the box: Then it lands.");
        assert_eq!(preview("\n\n  Done —  shipped\n"), "Done, shipped");
        assert_eq!(preview("```sh\ncargo test\n```"), "cargo test");
        assert_eq!(preview("Starts:\n```\nnever closed"), "Starts:");
        assert_eq!(preview("Run:\r\n\r\n~~~sh\r\nmake\r\n~~~\r\nDone."), "Run: Done.");
        assert_eq!(preview("Nested:\n````md\n```\ninner\n```\n````\nAfter."), "Nested: After.");
        assert_eq!(preview("Mixed:\n```\n~~~\nstill code\n```\nOut."), "Mixed: Out.");
        assert_eq!(preview("  ```\n  indented\n  ```\nText"), "Text");
        assert_eq!(preview("```inline``` stays\nas text"), "```inline``` stays as text");
        assert_eq!(preview("The changes:\n\n| Area | Owner |\n|---|---|\n| Sync | app |\n\nAll in."), "The changes: All in.");
        assert_eq!(preview("| Area | Owner |\n|---|---|"), "| Area | Owner | |---|---|");
        assert_eq!(preview(" \n\n "), "");
        assert_eq!(preview("```sh"), "```sh");
        assert_eq!(preview("```sh\n```"), "```sh ```");
        assert_eq!(preview(".\n```\ncargo test\n```"), "cargo test");
        assert_eq!(preview("—\n| sync | done |"), "| sync | done |");
    }

    #[test]
    fn first_sentence_keeps_words_after_a_leading_stop() {
        assert_eq!(first_sentence(". Then it ran. Done", 140), ". Then it ran. Done");
        assert_eq!(first_sentence("It ran. Done", 140), "It ran");
        assert_eq!(first_sentence(".", 140), ".");
        assert_eq!(first_sentence("- . Then it ran", 140), "- . Then it ran");
    }

    #[test]
    fn short_id_keeps_the_ledger_number() {
        assert_eq!(short_id("agenthail-W595"), "W595");
    }
}
