//! What the app is made of. Each file or folder here is one feature and lists what it adds in its `FEATURE`; the build
//! finds it for being here, and taking it away takes what it added.
use crate::commands::Command;
use crate::kinds::Kind;

include!(concat!(env!("OUT_DIR"), "/features.rs"));

pub struct Feature {
    pub pages: &'static [&'static dyn Kind],
    pub commands: &'static [Command],
}

impl Feature {
    pub const NONE: Feature = Feature { pages: &[], commands: &[] };
}

pub fn all() -> &'static [Feature] {
    FEATURES
}
