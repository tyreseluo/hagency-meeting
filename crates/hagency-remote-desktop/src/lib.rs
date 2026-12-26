//! Consent and input plane for a shared screen. The caller supplies an authenticated transport.
#![deny(unsafe_code)]

pub mod freefall;
pub mod injector;
pub mod protocol;
mod session;
#[cfg(feature = "makepad-ui")]
pub mod ui;

pub use freefall::*;
pub use injector::*;
pub use protocol::*;
pub use session::*;
#[cfg(feature = "makepad-ui")]
pub use ui::*;
mod viewport;
pub use viewport::*;
