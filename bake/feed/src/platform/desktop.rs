use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Convert, Picked, Platform, SignInReturn};
use crate::connect::Problem;
use crate::pool_signin::{CALLBACK_PORT, Callback};

const PACKAGE: &str = "/Library/Application Support/Agenthail";

pub struct Desktop;

impl Platform for Desktop {
    fn read_picked(&self, path: &Path, most: u64) -> Result<Vec<u8>, Picked> {
        let meta = std::fs::metadata(path).map_err(|_| Picked::Unreadable)?;
        if meta.is_dir() {
            return Err(Picked::Folder);
        }
        if meta.len() > most {
            return Err(Picked::TooLarge);
        }
        std::fs::read(path).map_err(|_| Picked::Unreadable)
    }

    fn convert_image(&self, input: &Path, to: Convert) -> Result<Vec<u8>, String> {
        convert_image(input, to)
    }

    fn device_class(&self) -> &'static str {
        if cfg!(target_os = "macos") { "mac" } else { "web" }
    }

    fn device_name(&self) -> String {
        let named = if cfg!(target_os = "macos") {
            Command::new("scutil").args(["--get", "ComputerName"]).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        } else {
            std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string())
        };
        named.filter(|n| !n.is_empty()).unwrap_or_default()
    }

    fn local_socket(&self) -> Option<PathBuf> {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".agenthail/local.sock"))
    }

    fn restart_daemon(&self) -> Result<(), Problem> {
        let path = cli(std::env::var("AGENTHAIL_CLI").ok(), std::env::current_exe().ok(), std::env::var("HOME").ok(), executable)
            .ok_or_else(|| Problem::StartFailed("No agenthail command was found on this Mac. Install Agenthail, then try again.".into()))?;
        let mut command = Command::new(path);
        command.args(["daemon", "restart"]);
        if Path::new(PACKAGE).join("Agenthail Daemon.app/Contents/MacOS/agenthail").exists() {
            let join = |base: String, old: Option<String>| old.filter(|o| !o.is_empty()).map_or(base.clone(), |o| format!("{base}:{o}"));
            command
                .env("AGENTHAIL_SIDECAR", format!("{PACKAGE}/sidecar.py"))
                .env("AGENTHAIL_COOKIE_BRIDGE", format!("{PACKAGE}/cookie.mjs"))
                .env("AGENTHAIL_PYTHON", format!("{PACKAGE}/runtime/python/bin/python3"))
                .env("PYTHONPATH", join(format!("{PACKAGE}/pydeps"), std::env::var("PYTHONPATH").ok()))
                .env("PATH", join("/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin".into(), std::env::var("PATH").ok()))
                .env("PYTHONDONTWRITEBYTECODE", "1");
        }
        let out = command.output().map_err(|e| Problem::StartFailed(e.to_string()))?;
        if out.status.success() {
            return Ok(());
        }
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string();
        Err(Problem::StartFailed(if said.is_empty() { "Agenthail could not restart.".into() } else { said }))
    }

    fn sign_in_return(&self) -> Result<Box<dyn SignInReturn>, String> {
        Ok(Box::new(Callback::bind(CALLBACK_PORT)?))
    }
}

#[cfg(target_os = "macos")]
fn convert_image(input: &Path, to: Convert) -> Result<Vec<u8>, String> {
    let dir = std::env::temp_dir().join(format!("agenthail-image-{}", crate::catalog::request_key()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut sips = Command::new("/usr/bin/sips");
    let output = match to {
        Convert::Jpeg { quality, max_edge } => {
            sips.args(["-s", "format", "jpeg", "-s", "formatOptions", &quality.to_string(), "-Z", &max_edge.to_string()]);
            dir.join("image.jpg")
        }
        Convert::Png => {
            sips.args(["-s", "format", "png"]);
            dir.join("image.png")
        }
    };
    let converted = sips
        .arg(input)
        .arg("--out")
        .arg(&output)
        .output()
        .map_err(|e| e.to_string())
        .and_then(|o| if o.status.success() { std::fs::read(&output).map_err(|e| e.to_string()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) });
    let _ = std::fs::remove_dir_all(&dir);
    converted
}

#[cfg(not(target_os = "macos"))]
fn convert_image(_: &Path, _: Convert) -> Result<Vec<u8>, String> {
    Err("HEIC pictures can be shown only on a Mac".into())
}

fn cli(named: Option<String>, exe: Option<PathBuf>, home: Option<String>, runs: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let bundled = exe.and_then(|e| Some(e.parent()?.parent()?.join("Resources/agenthail")));
    let candidates = [
        named.filter(|n| !n.is_empty()).map(PathBuf::from),
        bundled,
        Some(PathBuf::from("/opt/homebrew/bin/agenthail")),
        Some(PathBuf::from("/usr/local/bin/agenthail")),
        home.map(|h| PathBuf::from(h).join(".local/bin/agenthail")),
    ];
    candidates.into_iter().flatten().find(|p| runs(p))
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
