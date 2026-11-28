//! The UI's files, embedded at build time (no web build step: plain HTML,
//! CSS and JavaScript modules in `ui/`).

use crate::server::http::Response;

const CSP: &str = "default-src 'self'; img-src 'self' data: blob:; style-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

struct Asset {
    path: &'static str,
    content_type: &'static str,
    body: &'static [u8],
}

const ASSETS: &[Asset] = &[
    Asset { path: "/", content_type: "text/html; charset=utf-8", body: include_bytes!("../../../ui/index.html") },
    Asset { path: "/index.html", content_type: "text/html; charset=utf-8", body: include_bytes!("../../../ui/index.html") },
    Asset { path: "/app.css", content_type: "text/css; charset=utf-8", body: include_bytes!("../../../ui/app.css") },
    Asset { path: "/app.js", content_type: "text/javascript; charset=utf-8", body: include_bytes!("../../../ui/app.js") },
    Asset { path: "/i18n.js", content_type: "text/javascript; charset=utf-8", body: include_bytes!("../../../ui/i18n.js") },
    Asset { path: "/icon.svg", content_type: "image/svg+xml", body: include_bytes!("../../../ui/icon.svg") },
    // Inter and Plus Jakarta Sans, SIL Open Font License 1.1 (ui/fonts/*-OFL.txt)
    Asset { path: "/fonts/inter.woff2", content_type: "font/woff2", body: include_bytes!("../../../ui/fonts/inter.woff2") },
    Asset { path: "/fonts/jakarta.woff2", content_type: "font/woff2", body: include_bytes!("../../../ui/fonts/jakarta.woff2") },
];

pub fn asset(path: &str) -> Response {
    match ASSETS.iter().find(|a| a.path == path) {
        Some(a) => {
            let mut r = Response::new(200, a.content_type, a.body.to_vec());
            if a.content_type.starts_with("text/html") {
                r.headers.push(("Content-Security-Policy", CSP.to_string()));
            }
            r
        }
        None => Response::text(404, "not found"),
    }
}
