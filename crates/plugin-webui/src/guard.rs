// Derived from chimera-vocal-synth (MIT, (c) 2026 Jameson Hodge),
// crates/chimera-plugin/src/browser.rs @ 30f0e93: `allowed`, `new_token` and their tests.

//! Who may reach the plugin. The page's own files are public. Anything about the plugin needs the
//! token the page was opened with, which it keeps and sends as a header: a cookie would go to every
//! service on 127.0.0.1, whatever its port. Every request has to name this address as its `Host`:
//! a page elsewhere that points a name of its own at 127.0.0.1 still says its own name. A command
//! from a browser must also come from this origin.

use std::fs::File;
use std::io::{self, Read};

/// The header the page sends its token in.
pub const TOKEN_HEADER: &str = "X-Plugin-WebUI-Token";

/// 128 bits from the system.
pub fn new_token() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// What a request needs to be let in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    /// the page's files: the right `Host`
    Host,
    /// reading the plugin: and the token
    Token,
    /// changing the plugin: and, if the browser says where it comes from, this origin
    Command,
}

/// Whether a request may in. `host`, `origin` and `sent` are its `Host`, `Origin` and token headers.
pub fn allowed(need: Need, host: Option<&str>, origin: Option<&str>, sent: Option<&str>, token: &str, port: u16) -> bool {
    let here = format!("127.0.0.1:{port}");
    if host != Some(here.as_str()) {
        return false;
    }
    let token_ok = || sent.is_some_and(|s| same(s, token));
    match need {
        Need::Host => true,
        Need::Token => token_ok(),
        Need::Command => token_ok() && origin.is_none_or(|o| o == format!("http://{here}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{Need, allowed, new_token};

    const T: &str = "abc123";
    const HOST: Option<&str> = Some("127.0.0.1:4000");

    #[test]
    fn the_token_lets_a_request_about_the_plugin_in() {
        assert!(allowed(Need::Token, HOST, None, Some(T), T, 4000));
        assert!(allowed(Need::Command, HOST, None, Some(T), T, 4000));
        assert!(allowed(Need::Command, HOST, Some("http://127.0.0.1:4000"), Some(T), T, 4000));
    }

    #[test]
    fn the_page_itself_needs_no_token() {
        assert!(allowed(Need::Host, HOST, None, None, T, 4000));
    }

    #[test]
    fn anything_else_is_refused() {
        // no token, or the wrong one
        assert!(!allowed(Need::Token, HOST, None, None, T, 4000));
        assert!(!allowed(Need::Token, HOST, None, Some("abc12"), T, 4000));
        assert!(!allowed(Need::Token, HOST, None, Some("abc124"), T, 4000));
        // a page elsewhere whose name resolves to 127.0.0.1, even with the token
        assert!(!allowed(Need::Token, Some("evil.example:4000"), None, Some(T), T, 4000));
        assert!(!allowed(Need::Host, Some("evil.example:4000"), None, None, T, 4000));
        assert!(!allowed(Need::Token, None, None, Some(T), T, 4000));
        // another port's name: another instance's page
        assert!(!allowed(Need::Host, Some("127.0.0.1:4001"), None, None, T, 4000));
        // a command from another origin, even one that somehow has the token
        assert!(!allowed(Need::Command, HOST, Some("http://evil.example"), Some(T), T, 4000));
        assert!(!allowed(Need::Command, HOST, Some("http://127.0.0.1:4001"), Some(T), T, 4000));
        assert!(!allowed(Need::Command, HOST, Some("null"), Some(T), T, 4000));
    }

    #[test]
    fn tokens_are_128_bits_and_differ() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
