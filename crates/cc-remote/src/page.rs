//! The files in `page/`, which are part of the exe.

use crate::http::Response;

pub fn file(path: &str) -> Option<Response> {
    let (kind, body): (_, &[u8]) = match path {
        "/" => ("text/html; charset=utf-8", include_bytes!("../page/index.html")),
        "/style.css" => ("text/css; charset=utf-8", include_bytes!("../page/style.css")),
        "/app.js" => ("text/javascript; charset=utf-8", include_bytes!("../page/app.js")),
        "/icon.png" => ("image/png", include_bytes!("../page/icon.png")),
        _ => return None,
    };
    Some(Response::ok(kind, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_all_it_asks_for() {
        let html = String::from_utf8(file("/").unwrap().body).unwrap();
        let named =
            ["href=\"/", "src=\"/"].iter().flat_map(|a| html.split(a).skip(1)).filter_map(|p| p.split('"').next());
        let mut count = 0;
        for path in named {
            assert!(file(&format!("/{path}")).is_some_and(|f| !f.body.is_empty()), "{path}");
            count += 1;
        }
        assert_eq!(count, 3);
        assert_eq!(file("/../Cargo.toml"), None);
    }
}
