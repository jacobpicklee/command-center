//! Which build is installed, and which is the newest. Both are tables with `|` between the columns, and a first line
//! that names them, such as `Build Key!HEX:16`.

use crate::net::Web;
use crate::{Result, failed};

const MOST: usize = 64 * 1024;

/// The region and the build of `product` in `.build.info`.
pub fn installed(text: &str, product: &str) -> Option<(String, String)> {
    let row = find(text, "Product", product)?;
    Some((row("Branch")?, row("Build Key")?)).filter(|(region, build)| is_word(region) && is_word(build))
}

pub fn newest(net: &dyn Web, product: &str, region: &str) -> Result<String> {
    let url = format!("https://us.version.battle.net/v2/products/{product}/versions");
    let response = net.get(&url, &[], MOST)?;
    if response.status != 200 {
        return Err(cc_net::Error::Status(response.status).into());
    }
    let text = String::from_utf8_lossy(&response.body);
    let build = find(&text, "Region", region).and_then(|row| row("BuildConfig")).filter(|b| is_word(b));
    build.map_or_else(|| failed("Blizzard's server said something that makes no sense"), Ok)
}

/// Reads the columns of the first row that has `value` in `column`.
fn find(text: &str, column: &str, value: &str) -> Option<impl Fn(&str) -> Option<String>> {
    let mut lines = text.lines().filter(|line| !line.starts_with("##"));
    let names: Vec<String> = lines.next()?.split('|').map(|n| n.split('!').next().unwrap_or(n).to_string()).collect();
    let place = move |name: &str| names.iter().position(|n| n == name);
    let key = place(column)?;
    let row: Vec<String> = lines
        .map(|l| l.split('|').map(String::from).collect::<Vec<_>>())
        .find(|r| r.get(key).is_some_and(|v| v == value))?;
    Some(move |name: &str| row.get(place(name)?).cloned())
}

fn is_word(text: &str) -> bool {
    (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_net::{Header, Response};

    const INFO: &str = "Branch!STRING:0|Active!DEC:1|Build Key!HEX:16|Tags!STRING:0|Version!STRING:0|Product!STRING:0\n\
                        eu|1|aa11|Windows x86_64?|12.1|wow\neu|1|bb22||1.60|wowf\n";

    struct Server(u16, &'static str);

    impl Web for Server {
        fn get(&self, url: &str, _: &[Header], _: usize) -> cc_net::Result<Response> {
            assert_eq!(url, "https://us.version.battle.net/v2/products/wowf/versions");
            Ok(Response { status: self.0, body: self.1.into() })
        }
        fn post(&self, _: &str, _: &[Header], _: &[u8], _: usize) -> cc_net::Result<Response> {
            unreachable!()
        }
    }

    #[test]
    fn what_is_installed() {
        assert_eq!(installed(INFO, "wowf"), Some(("eu".into(), "bb22".into())));
        assert_eq!(installed(INFO, "wow_classic"), None);
        for broken in ["", "\n", "a|b\nc", "Product!STRING:0\nwowf", "Branch|Build Key|Product\n||wowf"] {
            assert_eq!(installed(broken, "wowf"), None, "{broken:?}");
        }
    }

    #[test]
    fn what_the_server_has() {
        let table = "Region!STRING:0|BuildConfig!HEX:16|BuildId!DEC:4\n## seqn = 42\nus|cc33|1\neu|dd44|1\n";
        assert_eq!(newest(&Server(200, table), "wowf", "eu"), Ok("dd44".into()));
        assert!(newest(&Server(200, table), "wowf", "xx").is_err());
        assert!(newest(&Server(200, "<html>"), "wowf", "us").is_err());
        assert!(newest(&Server(404, table), "wowf", "us").is_err());
    }
}
