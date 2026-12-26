use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::connect::Problem;

#[cfg(not(target_os = "ios"))]
pub mod desktop;

pub trait Platform: Send + Sync {
    fn read_picked(&self, path: &Path, most: u64) -> Result<Vec<u8>, Picked>;
    fn convert_image(&self, input: &Path, to: Convert) -> Result<Vec<u8>, String>;
    fn device_class(&self) -> &'static str;
    fn device_name(&self) -> String;
    fn local_socket(&self) -> Option<PathBuf>;
    fn restart_daemon(&self) -> Result<(), Problem>;
    fn starts_daemon(&self) -> bool {
        true
    }
    fn sign_in_return(&self) -> Result<Box<dyn SignInReturn>, String>;
    fn keep(&self) -> Option<&dyn crate::computers::Keep> {
        None
    }
    fn handset(&self) -> Option<&dyn crate::push::Handset> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    Folder,
    TooLarge,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Convert {
    Jpeg { quality: u8, max_edge: u32 },
    Png,
}

pub trait SignInReturn: Send {
    fn wait(&self, state: &str, wait: Duration, cancel: &AtomicBool) -> Result<String, String>;
}

pub fn read_file(path: &Path, most: u64) -> Result<Vec<u8>, Picked> {
    let meta = std::fs::metadata(path).map_err(|_| Picked::Unreadable)?;
    if meta.is_dir() {
        return Err(Picked::Folder);
    }
    if meta.len() > most {
        return Err(Picked::TooLarge);
    }
    std::fs::read(path).map_err(|_| Picked::Unreadable)
}

static INSTALLED: OnceLock<Box<dyn Platform>> = OnceLock::new();

pub fn install(platform: Box<dyn Platform>) -> Result<(), Box<dyn Platform>> {
    INSTALLED.set(platform)
}

pub fn current() -> &'static dyn Platform {
    #[cfg(not(target_os = "ios"))]
    let installed = INSTALLED.get_or_init(|| Box::new(desktop::Desktop));
    #[cfg(target_os = "ios")]
    let installed = INSTALLED.get().expect("the phone installs its platform before using feed");
    installed.as_ref()
}
