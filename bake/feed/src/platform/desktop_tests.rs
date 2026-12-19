use std::path::{Path, PathBuf};

use super::*;

#[test]
fn the_command_is_found_where_the_mac_app_looks() {
    let has = |set: &'static [&'static str]| move |p: &Path| set.iter().any(|s| Path::new(s) == p);
    let exe = Some(PathBuf::from("/Applications/Rune.app/Contents/MacOS/rune"));
    let home = Some("/Users/a".to_string());
    assert_eq!(cli(Some("/x/agenthail".into()), exe.clone(), home.clone(), has(&["/x/agenthail", "/usr/local/bin/agenthail"])), Some("/x/agenthail".into()));
    assert_eq!(cli(None, exe.clone(), home.clone(), has(&["/Applications/Rune.app/Contents/Resources/agenthail", "/opt/homebrew/bin/agenthail"])), Some("/Applications/Rune.app/Contents/Resources/agenthail".into()));
    assert_eq!(cli(Some(String::new()), exe.clone(), home.clone(), has(&["/Users/a/.local/bin/agenthail"])), Some("/Users/a/.local/bin/agenthail".into()));
    assert_eq!(cli(None, exe, home, has(&[])), None);
}
