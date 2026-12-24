pub mod commands;
mod options;
mod output;
mod registry;
#[cfg(unix)]
mod shell_integration;

#[cfg(test)]
pub use registry::PtyEvent;
pub use registry::{PtyRegistry, RemoteSubscription};
#[cfg(all(test, unix))]
pub use shell_integration::apply as apply_shell_integration;
