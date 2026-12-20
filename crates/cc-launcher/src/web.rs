//! Telling a web address from a search, and building the URL for either.

/// Endings that mean a file name much more often than a web site.
const FILES: [&str; 40] = [
    "txt", "exe", "dll", "msi", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "png", "jpg", "jpeg", "gif", "bmp",
    "svg", "webp", "mp3", "mp4", "mkv", "wav", "zip", "rar", "json", "toml", "yaml", "yml", "xml", "ini", "log", "md",
    "lnk", "bat", "ps1", "rs", "py", "js", "cs", "cpp",
];

/// The URL to open when `query` looks like an address.
pub fn address(query: &str) -> Option<String> {
    let text = query.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    let lower = text.to_lowercase();
    if let Some(rest) = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")) {
        return (!rest.is_empty() && !rest.starts_with('/')).then(|| encode(text, URL));
    }
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    let (host, path) = text.split_at(end);
    let host = match host.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        Some(_) => return None,
        None => host,
    };
    let labels: Vec<&str> = host.split('.').collect();
    // Local servers seldom have certificates.
    if host.eq_ignore_ascii_case("localhost") || (labels.len() == 4 && labels.iter().all(|l| l.parse::<u8>().is_ok())) {
        return Some(encode(&format!("http://{text}"), URL));
    }
    let good = |l: &&str| {
        !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_alphanumeric() || c == '-')
    };
    let ending = labels.last()?.to_lowercase();
    let is_domain = labels.len() >= 2 && labels.iter().all(good) && ending.chars().count() >= 2;
    if !is_domain || !ending.chars().all(char::is_alphabetic) {
        return None;
    }
    let meant_as_site = !path.is_empty() || lower.starts_with("www.");
    (meant_as_site || !FILES.contains(&ending.as_str())).then(|| encode(&format!("https://{text}"), URL))
}

pub fn google(query: &str) -> String {
    format!("https://www.google.com/search?q={}", encode(query.trim(), COMPONENT))
}

/// Left alone besides letters and digits.
const COMPONENT: &str = "-._~";
const URL: &str = "-._~:/?#[]@!$&'()*+,;=%";

fn encode(text: &str, keep: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || keep.as_bytes().contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (query, url) in [
            ("github.com", "https://github.com"),
            ("  Docs.RS/tokio ", "https://Docs.RS/tokio"),
            ("www.example.zip", "https://www.example.zip"),
            ("http://a.b/c?d=1&e=%20#f", "http://a.b/c?d=1&e=%20#f"),
            ("https://x.com/a\"<b>", "https://x.com/a%22%3Cb%3E"),
            ("localhost:3000", "http://localhost:3000"),
            ("192.168.0.1/admin", "http://192.168.0.1/admin"),
            ("münchen.de", "https://m%C3%BCnchen.de"),
        ] {
            assert_eq!(address(query).as_deref(), Some(url), "{query}");
        }
    }

    #[test]
    fn not_addresses() {
        for query in [
            "",
            "discord",
            "notes.txt",
            "main.rs",
            "1.5",
            "3.14.15",
            "a b.com",
            "me@mail.com",
            ".com",
            "a..com",
            "c:\\windows",
            "file:///c:/x",
            "javascript:alert(1)",
            "https://",
            "foo:bar.com",
        ] {
            assert_eq!(address(query), None, "{query}");
        }
    }

    #[test]
    fn searches_are_encoded() {
        assert_eq!(google(" a b&c=d#e+f%g "), "https://www.google.com/search?q=a%20b%26c%3Dd%23e%2Bf%25g");
        assert_eq!(google("ü 猫"), "https://www.google.com/search?q=%C3%BC%20%E7%8C%AB");
    }
}
