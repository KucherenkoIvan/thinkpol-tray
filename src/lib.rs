//! The thinkpol app: the service's state in the menu bar, its settings in one
//! window.

pub mod app;
#[cfg(not(target_os = "macos"))]
pub mod eye;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod menu;
pub mod model;
pub mod report;
pub mod service;
#[cfg(windows)]
pub mod win;
