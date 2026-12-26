//! Runs the core beside the app where one is installed: `~/.agenthail/core/start`, kept going for as long as the app is.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(2);
const LATEST: Duration = Duration::from_secs(120);
/// Up for this long, it was well.
const WELL: Duration = Duration::from_secs(60);

pub fn keep() {
    let Some(start) = installed() else { return };
    std::thread::spawn(move || {
        let mut wait = SOON;
        loop {
            let began = Instant::now();
            if let Ok(mut core) = spawn(&start) {
                // Waiting closes what input it still has, which would tell the core to stop.
                let _open = core.stdin.take();
                let _ = core.wait();
            }
            wait = if began.elapsed() > WELL { SOON } else { (wait * 2).min(LATEST) };
            std::thread::sleep(wait);
        }
    });
}

fn installed() -> Option<PathBuf> {
    Some(crate::instance::path("core/start")?).filter(|p| p.is_file())
}

/// The core stops once its input closes, which it does however the app ends.
fn spawn(start: &Path) -> std::io::Result<Child> {
    let log = std::fs::File::create(start.with_file_name("core.log"))?;
    Command::new(start).env("AGENTHAIL_CORE_FOLLOW", "1").stdin(Stdio::piped()).stdout(log.try_clone()?).stderr(log).spawn()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_core_hears_the_app_go() {
        let dir = std::env::temp_dir().join(format!("agenthail-core-start-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = dir.join("start");
        std::fs::write(&start, "#!/bin/sh\necho up $AGENTHAIL_CORE_FOLLOW\ncat\necho down\n").unwrap();
        std::fs::set_permissions(&start, PermissionsExt::from_mode(0o755)).unwrap();
        let mut core = super::spawn(&start).unwrap();
        drop(core.stdin.take());
        assert!(core.wait().unwrap().success());
        assert_eq!(std::fs::read_to_string(dir.join("core.log")).unwrap(), "up 1\ndown\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
