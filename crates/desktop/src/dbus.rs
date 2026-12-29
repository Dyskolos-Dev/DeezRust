//! What the D-Bus services of a Linux desktop share.

use std::time::Duration;
use zbus::blocking::{connection::Builder, Connection};

/// Nobody on the session bus needs longer; past it the call fails rather than hang its thread.
const TIMEOUT: Duration = Duration::from_secs(5);

/// A connection of its own to the session bus.
pub fn session() -> zbus::Result<Connection> {
    builder()?.build()
}

pub fn builder() -> zbus::Result<Builder<'static>> {
    Ok(Builder::session()?.method_timeout(TIMEOUT))
}

/// `text` where the desktop reads a little HTML (notification bodies, tooltips).
pub fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_escaped() {
        assert_eq!(
            escape_markup("Simon & Garfunkel <3"),
            "Simon &amp; Garfunkel &lt;3"
        );
    }
}
