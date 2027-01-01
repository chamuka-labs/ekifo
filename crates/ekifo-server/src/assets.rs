//! The web UI, compiled in. These files hold no world data, so they need no token.

use crate::http::Response;

const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const SCRIPT: &str = "text/javascript; charset=utf-8";
const SVG: &str = "image/svg+xml";

macro_rules! asset {
    ($path:literal, $content_type:expr) => {
        (
            concat!("/", $path),
            $content_type,
            include_bytes!(concat!("../assets/", $path)),
        )
    };
}

const ASSETS: &[(&str, &str, &[u8])] = &[
    asset!("index.html", HTML),
    asset!("style.css", CSS),
    asset!("icon.svg", SVG),
    asset!("js/main.js", SCRIPT),
    asset!("js/api.js", SCRIPT),
    asset!("js/chronicle.js", SCRIPT),
    asset!("js/dom.js", SCRIPT),
    asset!("js/format.js", SCRIPT),
    asset!("js/graph.js", SCRIPT),
    asset!("js/inspector.js", SCRIPT),
    asset!("js/panel.js", SCRIPT),
    asset!("js/parts.js", SCRIPT),
    asset!("js/provenance.js", SCRIPT),
    asset!("js/radar.js", SCRIPT),
    asset!("js/trail.js", SCRIPT),
    asset!("js/world.js", SCRIPT),
];

pub fn find(path: &str) -> Option<Response> {
    let path = if path == "/" { "/index.html" } else { path };
    let (_, content_type, body) = ASSETS.iter().find(|(name, ..)| *name == path)?;
    Some(Response::ok(content_type, body.to_vec()))
}
