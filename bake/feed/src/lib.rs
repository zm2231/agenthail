pub mod action;
pub mod activity;
pub mod attach;
pub mod background;
pub mod basis;
pub mod blocks;
pub mod brief;
pub mod question;
pub mod reply;
pub mod request;
pub mod review;
pub mod role;
pub mod search;
pub mod signin;
pub mod adopt;
pub mod agents;
pub mod snooze;
pub mod settings;
pub mod shared;
pub mod shortcuts;
pub mod catalog;
pub mod complete;
pub mod connect;
pub mod create;
pub mod decisions;
pub mod delivery;
pub mod composer;
pub mod draft_import;
pub mod derive;
pub mod devices;
pub mod edits;
pub mod extension_changes;
pub mod extensions;
pub mod focus;
pub mod gone;
pub mod handoffs;
pub mod health;
pub mod history;
pub mod holders;
pub mod hotkey;
pub mod inspect;
pub mod item;
pub mod ledger;
pub mod limit;
pub mod link;
pub mod listing;
pub mod look;
pub mod menu;
pub mod models;
pub mod notice;
pub mod moves;
pub mod views;
pub mod native_queue;
pub mod nav;
pub mod notify;
#[cfg(test)]
mod mock;
pub mod queue;
pub mod pool_signin;
pub mod prefer;
pub mod paste;
pub mod prefs;
pub mod project_message;
pub mod projects;
pub mod shelf;
pub mod source;
pub mod store;
pub mod subagents;
pub mod summary;
pub mod tabs;
pub mod tool_line;
pub mod trace;
pub mod version;
pub mod voice;
pub mod wake;
pub mod watch;
pub mod windows;
pub mod wire;
pub mod worksearch;

pub use blocks::{Block, Kind};
pub use item::Item;
pub use store::Transcript;

pub fn daemon_base() -> String {
    std::env::var("AGENTHAIL_API_URL").unwrap_or_else(|_| "http://127.0.0.1:7412".into()).trim_end_matches('/').to_string()
}

pub fn daemon() -> anyhow::Result<(String, String)> {
    let base = daemon_base();
    let token = match std::env::var("AGENTHAIL_API_TOKEN") {
        Ok(token) => token,
        Err(_) => {
            let home = std::env::var("HOME")?;
            std::fs::read_to_string(format!("{home}/.agenthail/dashboard.token"))?.trim().to_string()
        }
    };
    Ok((base, token))
}

pub fn dashboard_token() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let token = std::fs::read_to_string(format!("{home}/.agenthail/dashboard.token")).ok()?;
    Some(token.trim().to_string()).filter(|t| !t.is_empty())
}
