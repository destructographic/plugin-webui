// MIME table derived from chimera-vocal-synth (MIT, (c) 2026 Jameson Hodge),
// crates/chimera-plugin/build.rs @ 30f0e93.

//! The page's files, embedded in the plugin.

/// One file of the page, served at `path` (starting with `/`).
#[derive(Clone, Copy, Debug)]
pub struct Asset {
    pub path: &'static str,
    pub bytes: &'static [u8],
}

/// Paths under this prefix belong to the library; a page's own files there are never served.
pub const RESERVED: &str = "/__webui/";

/// The browser client every page loads with `<script src="/__webui/client.js"></script>`.
pub const CLIENT_JS: &[u8] = include_bytes!("client.js");

/// Embeds files as `&'static [Asset]`, each path relative to the file using the macro:
///
/// ```ignore
/// static UI: &[plugin_webui::Asset] = plugin_webui::assets![
///     "/index.html" => "../ui/index.html",
///     "/app.js" => "../ui/app.js",
/// ];
/// ```
#[macro_export]
macro_rules! assets {
    ($($path:literal => $file:literal),* $(,)?) => {
        &[$($crate::Asset { path: $path, bytes: include_bytes!($file) }),*]
    };
}

pub fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The file at a request's path: `/` is `/index.html`.
pub fn find(assets: &[Asset], path: &str) -> Option<(&'static str, &'static [u8])> {
    let path = if path == "/" { "/index.html" } else { path };
    if path == "/__webui/client.js" {
        return Some((mime(path), CLIENT_JS));
    }
    if path.starts_with(RESERVED) {
        return None;
    }
    assets.iter().find(|a| a.path == path).map(|a| (mime(a.path), a.bytes))
}
