const API_ERROR: &str = "Claude API error: ";
const API_ERROR_INNER: &str = "API Error:";

pub const TOO_OLD: &str = "Claude Code is too old for this model";
pub const SERVER: &str = "Claude had a server problem";
pub const SIGN_IN: &str = "Claude needs you to sign in again";
pub const OTHER: &str = "Claude stopped with an error";

const SIGN_IN_WORDS: [&str; 4] = ["authentication_error", "permission_error", "/login", "oauth token has expired"];
const SERVER_WORDS: [&str; 4] = ["overloaded", "server error", "api_error", "internal server"];

pub fn title(reason: &str) -> Option<String> {
    let said = reason.trim().strip_prefix(API_ERROR)?.trim();
    let said = said.strip_prefix(API_ERROR_INNER).map_or(said, str::trim_start);
    let (leading, rest) = status(said);
    let code = leading.or_else(|| bracketed(said));
    let lower = said.to_lowercase();
    let words = |list: &[&str]| code.is_none() && list.iter().any(|w| lower.contains(w));
    let short = if lower.contains("does not support this model") && lower.contains("or newer is required") {
        TOO_OLD.to_string()
    } else if matches!(code, Some(401 | 403)) || words(&SIGN_IN_WORDS) {
        SIGN_IN.to_string()
    } else if code.is_some_and(|c| (500..600).contains(&c)) || words(&SERVER_WORDS) {
        SERVER.to_string()
    } else {
        match first_sentence(&message(rest)) {
            "" => OTHER.to_string(),
            first => format!("{OTHER}: {first}"),
        }
    };
    Some(short)
}

fn status(said: &str) -> (Option<u16>, &str) {
    let digits = said.bytes().take_while(u8::is_ascii_digit).count();
    let ends = said.as_bytes().get(digits).is_none_or(|b| b.is_ascii_whitespace());
    match said[..digits].parse() {
        Ok(code) if digits == 3 && ends => (Some(code), said[digits..].trim_start()),
        _ => (None, said),
    }
}

fn bracketed(said: &str) -> Option<u16> {
    said.match_indices('(').find_map(|(at, _)| {
        let inside = said.get(at + 1..at + 5)?;
        let digits = inside.get(..3)?;
        (inside.ends_with(')') && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
    })
}

fn message(rest: &str) -> String {
    let body = rest.starts_with('{').then(|| serde_json::Deserializer::from_str(rest).into_iter::<serde_json::Value>().next()).flatten().and_then(Result::ok);
    body.and_then(|b| b["error"]["message"].as_str().or_else(|| b["message"].as_str()).map(str::to_string)).unwrap_or_else(|| rest.to_string())
}

fn first_sentence(text: &str) -> &str {
    let line = text.lines().next().unwrap_or_default();
    let end = line.find(". ").unwrap_or(line.len());
    line[..end].trim().trim_end_matches('.')
}
