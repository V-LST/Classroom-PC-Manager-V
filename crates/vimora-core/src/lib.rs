//! Vimora core: protocol, framing, authentication, screen capture and input injection.

pub mod auth;
pub mod capture;
pub mod diagnostics;
pub mod fsutil;
pub mod input;
pub mod net;
pub mod password;
pub mod pin;
pub mod protocol;
pub mod secure;

pub use password::PasswordVerifier;
pub use protocol::*;
