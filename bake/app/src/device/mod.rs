#[cfg(not(target_os = "ios"))]
mod desktop;
#[cfg(target_os = "ios")]
mod alerts;
#[cfg(target_os = "ios")]
mod blank;
#[cfg(target_os = "ios")]
#[expect(dead_code, reason = "the call screen starts it")]
mod call;
#[cfg(target_os = "ios")]
mod camera;
#[cfg(target_os = "ios")]
pub mod coast;
#[cfg(target_os = "ios")]
mod convert;
#[cfg(target_os = "ios")]
mod edge;
#[cfg(target_os = "ios")]
mod fold;
#[cfg(target_os = "ios")]
mod keychain;
#[cfg(target_os = "ios")]
mod over;
#[cfg(target_os = "ios")]
mod phone;
#[cfg(target_os = "ios")]
mod scene;
#[cfg(target_os = "ios")]
mod shutter;
#[cfg(target_os = "ios")]
mod veil;
#[cfg(any(test, target_os = "ios"))]
mod cover;
#[cfg(any(test, target_os = "ios"))]
mod settle;
#[cfg(any(test, target_os = "ios"))]
mod veiled;

#[cfg(not(target_os = "ios"))]
pub use desktop::*;
#[cfg(target_os = "ios")]
pub use phone::*;

pub type Photo = Box<dyn FnOnce() -> Option<Vec<u8>> + Send>;
pub type Taken = Box<dyn FnOnce(&mut crate::App, Result<Photo, String>) + Send>;
pub type Seen = std::sync::Arc<dyn Fn(Result<String, String>) + Send + Sync>;
