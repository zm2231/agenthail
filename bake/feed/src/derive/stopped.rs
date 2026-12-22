const API_ERROR: &str = "Claude API error: ";
const API_ERROR_INNER: &str = "API Error:";

pub const TOO_OLD: &str = "Claude Code is too old for this model";
pub const SERVER: &str = "Claude had a server problem";
pub const SIGN_IN: &str = "Claude needs you to sign in again";
pub const OTHER: &str = "Claude stopped with an error";

const SIGN_IN_WORDS: [&str; 5] = ["authentication_error", "permission_error", "/login", "oauth token", "invalid api key"];
const SERVER_WORDS: [&str; 4] = ["overloaded", "server error", "api_error", "internal server"];

pub fn title(reason: &str) -> Option<String> {
    let said = reason.trim().strip_prefix(API_ERROR)?.trim();
    let said = said.strip_prefix(API_ERROR_INNER).map_or(said, str::trim_start);
    let (code, rest) = status(said);
    let lower = said.to_lowercase();
    let short = if lower.contains("does not support this model") && lower.contains("or newer is required") {
        TOO_OLD.to_string()
    } else if matches!(code, Some(401 | 403)) || SIGN_IN_WORDS.iter().any(|w| lower.contains(w)) {
        SIGN_IN.to_string()
    } else if code.is_some_and(|c| (500..600).contains(&c)) || SERVER_WORDS.iter().any(|w| lower.contains(w)) {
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

fn message(rest: &str) -> String {
    let body = rest.starts_with('{').then(|| serde_json::Deserializer::from_str(rest).into_iter::<serde_json::Value>().next()).flatten().and_then(Result::ok);
    body.and_then(|b| b["error"]["message"].as_str().or_else(|| b["message"].as_str()).map(str::to_string)).unwrap_or_else(|| rest.to_string())
}

fn first_sentence(text: &str) -> &str {
    let line = text.lines().next().unwrap_or_default();
    let end = line.find(". ").unwrap_or(line.len());
    line[..end].trim().trim_end_matches('.')
}
