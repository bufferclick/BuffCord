//! Embedded UI assets for BuffCord's `buffcord://` custom protocol and Discord runtime injector.

#[cfg(not(target_os = "android"))]
use wry::http::{header::CONTENT_TYPE, Request, Response};

pub const WELCOME_HTML: &str = include_str!("welcome.html");
pub const INJECT_JS: &str = include_str!("inject.js");

/// Serves local BuffCord pages (`buffcord://localhost/...`) without running an HTTP server.
#[cfg(not(target_os = "android"))]
pub fn handle_custom_protocol(request: Request<Vec<u8>>) -> Response<std::borrow::Cow<'static, [u8]>> {
    let path = request.uri().path();
    let (mime, body): (&str, &'static [u8]) = match path {
        "/" | "/login" | "/index.html" => ("text/html; charset=utf-8", WELCOME_HTML.as_bytes()),
        _ => ("text/html; charset=utf-8", WELCOME_HTML.as_bytes()),
    };

    Response::builder()
        .status(200)
        .header(CONTENT_TYPE, mime)
        .body(std::borrow::Cow::Borrowed(body))
        .unwrap_or_else(|_| {
            Response::builder()
                .status(500)
                .body(std::borrow::Cow::Borrowed(b"Internal BuffCord UI error".as_slice()))
                .expect("fallback response")
        })
}
