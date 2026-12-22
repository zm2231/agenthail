use super::stopped::{OTHER, SERVER, SIGN_IN, TOO_OLD, title};

fn api(message: &str) -> String {
    format!("Claude API error: {message}")
}

#[test]
fn a_claude_code_too_old_for_the_model_says_so() {
    let said = api("API Error: 400 Claude Code 2.1.280 does not support this model; version 2.1.290 or newer is required. Run 'claude update', or update the Claude desktop app, then try again.");
    assert_eq!(title(&said).as_deref(), Some(TOO_OLD));
}

#[test]
fn server_trouble_reads_as_a_server_problem() {
    for message in [
        "API Error: Server error mid-response.",
        "API Error: Server error mid-response. The response above may be incomplete.",
        "API Error: overloaded",
        "overloaded",
        r#"API Error: 529 {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        r#"API Error: 500 {"type":"error","error":{"type":"api_error","message":"Internal server error"}}"#,
    ] {
        assert_eq!(title(&api(message)).as_deref(), Some(SERVER), "{message}");
    }
}

#[test]
fn a_refused_sign_in_asks_for_one() {
    for message in [
        r#"API Error: 401 {"type":"error","error":{"type":"authentication_error","message":"OAuth token has expired. Please obtain a new token or refresh your existing token."}} · Please run /login"#,
        r#"API Error: 403 {"type":"error","error":{"type":"permission_error","message":"OAuth authentication is currently not supported."}}"#,
        "Invalid API key · Please run /login",
        r#"API Error: 401 {"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
    ] {
        assert_eq!(title(&api(message)).as_deref(), Some(SIGN_IN), "{message}");
    }
}

#[test]
fn any_other_error_keeps_its_first_sentence_without_the_prefix() {
    let cases = [
        ("API Error: 400 unknown provider for model claude-opus-5-6", "unknown provider for model claude-opus-5-6"),
        ("API Error: Opus 5.5's safeguards flagged this session (https://www.anthropic.com/legal/aup). You may be seeing this for the first time: Opus 5.5 is more capable", "Opus 5.5's safeguards flagged this session (https://www.anthropic.com/legal/aup)"),
        ("API Error: Opus 5.5's safeguards flagged this session.", "Opus 5.5's safeguards flagged this session"),
        ("flagged", "flagged"),
        (r#"API Error: 400 {"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 210000 tokens > 200000 maximum"}}"#, "prompt is too long: 210000 tokens > 200000 maximum"),
    ];
    for (message, first) in cases {
        assert_eq!(title(&api(message)), Some(format!("{OTHER}: {first}")), "{message}");
    }
    assert_eq!(title(&api("API Error:")).as_deref(), Some(OTHER), "an empty message still says it stopped");
}

#[test]
fn text_the_daemon_did_not_write_as_an_api_error_is_left_alone() {
    for reason in ["Claude is out of usage (You've hit your session limit · resets 3pm)", "Usage limit until 3pm", "Which branch should I use?", ""] {
        assert_eq!(title(reason), None, "{reason}");
    }
}

#[test]
fn a_status_code_outweighs_words_in_its_message() {
    let cases = [
        (r#"API Error: 400 {"type":"error","error":{"type":"invalid_request_error","message":"tool_use ids were found without tool_result blocks immediately after: server_tool_use. Each tool_use block must have a corresponding tool_result block in the next message."}}"#, "tool_use ids were found without tool_result blocks immediately after: server_tool_use"),
        ("API Error: 400 The /login flow is not available for this organization.", "The /login flow is not available for this organization"),
        ("API Error: Request rejected (429) · All credentials for model claude-opus-5-5 are cooling down (last error: rate_limit_error: This request would exceed your account's rate limit. Please try again later.)", "Request rejected (429) · All credentials for model claude-opus-5-5 are cooling down (last error: rate_limit_error: This request would exceed your account's rate limit"),
        ("API Error: 429 overloaded with requests from this account; slow down", "overloaded with requests from this account; slow down"),
    ];
    for (message, first) in cases {
        assert_eq!(title(&api(message)), Some(format!("{OTHER}: {first}")), "{message}");
    }
}

#[test]
fn an_api_key_the_provider_rejects_is_not_a_sign_in() {
    let said = api("Invalid API key: this is not an OpenRouter API key. OpenRouter keys start with \"sk-or-\".");
    assert_eq!(title(&said), Some(format!("{OTHER}: Invalid API key: this is not an OpenRouter API key")));
}
