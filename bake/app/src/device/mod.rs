#[cfg(not(target_os = "ios"))]
mod desktop;
#[cfg(target_os = "ios")]
mod fold;
#[cfg(target_os = "ios")]
mod phone;

#[cfg(not(target_os = "ios"))]
pub use desktop::*;
#[cfg(target_os = "ios")]
pub use phone::*;
