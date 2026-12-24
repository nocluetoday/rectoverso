//! The reading engine, and the interface for each platform.
pub mod book; mod css; pub mod engine; mod entities; mod epub; mod html; pub mod layout; mod mobi; mod other; mod pdf; mod text; mod zip;

#[cfg(target_os = "macos")] pub mod app;
#[cfg(target_os = "macos")] pub mod mac;
#[cfg(target_os = "macos")] pub mod selftest;
#[cfg(target_os = "macos")] mod state;
#[cfg(target_os = "ios")] mod ios;
#[cfg(target_os = "ios")] use ios as native;
#[cfg(target_os = "macos")] use mac as native;
