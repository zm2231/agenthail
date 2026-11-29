pub use feed::derive::text::{clip_words, plain, preview, short_id};
pub use feed::derive::{Ask, Happened, Line, Need, NeedKind, PHASES, Project, Target, Work, World};

pub const RECORDED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixture/data.json");

pub fn recorded() -> Option<String> {
    match std::fs::read_to_string(RECORDED) {
        Ok(json) => Some(json),
        Err(e) => {
            eprintln!("No recorded snapshot at {RECORDED} ({e}); run tools/snapshot.py or pass --fixture. Showing an empty world.");
            None
        }
    }
}
