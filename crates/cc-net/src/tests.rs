//! Against a server on this PC. Nothing here needs the internet, except the one ignored test.

use std::io::Write;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::server::{Asked, Server, answer, head};
use crate::{Client, Error, Response, Result};

const SECRET: &str = "s3cr3t-t0k3n";

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Waits 1 second instead of 10.
fn hasty() -> Client {
    Client::with_patience(ms(1000), ms(2000)).unwrap()
}

/// Every position has its own content, so a byte that comes twice or goes missing shows.
fn file(length: usize) -> Arc<Vec<u8>> {
    let words = 0..length.div_ceil(4) as u32;
    Arc::new(words.flat_map(|n| n.wrapping_mul(2654435761).to_le_bytes()).take(length).collect())
}

fn fetch(client: &Client, url: &str) -> (Result<()>, Vec<u8>) {
    let mut got = Vec::new();
    let result = client.download(url, &AtomicBool::new(false), &mut |piece| {
        assert!(!piece.is_empty() && piece.len() <= 64 * 1024);
        got.extend_from_slice(piece);
        Ok(())
    });
    (result, got)
}

/// The headers of the rest of `file`.
fn part(out: &mut TcpStream, file: &[u8], from: usize, tag: &str) {
    let range = format!("bytes {from}-{}/{}", file.len() - 1, file.len());
    head(out, 206, &format!("Content-Length: {}\r\nContent-Range: {range}\r\n{tag}", file.len() - from));
}

/// Cuts the connection after every `each` bytes.
fn cutting(file: Arc<Vec<u8>>, each: usize, tag: &'static str) -> Server {
    Server::start(move |asked, out| {
        let from = asked.from().unwrap_or(0);
        match asked.from() {
            Some(from) => part(out, &file, from, tag),
            None => _ = head(out, 200, &format!("Content-Length: {}\r\n{tag}", file.len())),
        }
        let _ = out.write_all(&file[from..(from + each).min(file.len())]);
        false
    })
}

fn offline<T>(result: &Result<T>) -> bool {
    matches!(result, Err(Error::Offline(_)))
}

#[test]
fn get() {
    let server = Server::start(|_, out| answer(out, 200, "Content-Encoding: gzip\r\n", b"as it came"));
    let client = Client::new().unwrap();
    let url = server.url("/a%20b/c d?e=f%26g#h");
    let response = client.get(&url, &[("Authorization", "Bearer abc"), ("x-realm", "one")], 100).unwrap();
    assert_eq!((response.status, response.body.as_slice()), (200, &b"as it came"[..]));
    let asked = &server.asked()[0];
    assert_eq!((asked.method.as_str(), asked.path.as_str()), ("GET", "/a%20b/c%20d?e=f%26g"));
    assert_eq!(asked.header("authorization"), Some("Bearer abc"));
    assert_eq!(asked.header("x-realm"), Some("one"));
    assert_eq!(asked.header("user-agent"), Some("command-center"));
    assert_eq!(asked.header("accept-encoding"), None);
}

#[test]
fn post() {
    let server = Server::start(|asked, out| answer(out, 200, "", &asked.body));
    let client = Client::new().unwrap();
    for body in [&b""[..], b"{\"a\": 1}", &file(300_000)] {
        let response = client.post(&server.url("/"), &[("Content-Type", "application/json")], body, 1 << 20).unwrap();
        assert!(response.body == body);
    }
    let asked = server.asked();
    assert!(asked.iter().all(|a| a.method == "POST" && a.header("content-type") == Some("application/json")));
    assert_eq!(asked[0].header("content-length"), Some("0"));
}

#[test]
fn every_status_comes_back() {
    let server = Server::start(|asked, out| {
        let status = asked.path[1..].parse().unwrap();
        // None of these may be acted on.
        let headers = "Location: /200\r\nWWW-Authenticate: Negotiate\r\nWWW-Authenticate: Basic realm=\"x\"\r\n\
                       Set-Cookie: a=b\r\nRetry-After: 1\r\n";
        // A body here would be taken for the beginning of the next answer.
        let bare = status == 204 || status == 304 || asked.method == "HEAD";
        if bare { head(out, status, headers) } else { answer(out, status, headers, b"why") }
    });
    let client = Client::new().unwrap();
    let all = [200, 201, 204, 206, 301, 302, 303, 304, 307, 308, 400, 401, 403, 404, 407, 410, 418, 429, 500, 502, 503];
    for status in all {
        let url = server.url(&format!("/{status}"));
        let body: &[u8] = if status == 204 || status == 304 { b"" } else { b"why" };
        for response in [client.get(&url, &[], 10), client.post(&url, &[], b"x", 10)] {
            let Response { status: got, body: text } = response.unwrap_or_else(|e| panic!("{status}: {e}"));
            assert_eq!((got, text.as_slice()), (status, body));
        }
        let (result, got) = fetch(&client, &url);
        if status == 200 {
            assert_eq!((result, got.as_slice()), (Ok(()), body));
        } else {
            assert_eq!((result, got.as_slice()), (Err(Error::Status(status)), &b""[..]));
            assert_eq!(client.size(&url), Err(Error::Status(status)));
        }
        let moved = match status {
            200 => Ok(None),
            301 | 302 | 303 | 307 | 308 => Ok(Some("/200".to_string())),
            _ => Err(Error::Status(status)),
        };
        assert_eq!(client.moved_to(&url), moved);
    }
    assert!(server.asked().iter().all(|a| a.header("cookie").is_none()));
    assert!(server.asked().iter().all(|a| a.header("authorization").is_none()));
}

#[test]
fn too_long() {
    let server = Server::start(|asked, out| match asked.path.as_str() {
        "/said" => answer(out, 200, "", &[7; 1000]),
        _ => {
            head(out, 200, "Transfer-Encoding: chunked\r\n");
            while out.write_all(b"3E8\r\n").and(out.write_all(&[7; 1000])).and(out.write_all(b"\r\n")).is_ok() {}
            false
        }
    });
    let client = Client::new().unwrap();
    assert_eq!(client.get(&server.url("/said"), &[], 1000).unwrap().body, [7; 1000]);
    assert!(client.get(&server.url("/said"), &[], 999) == Err(Error::TooLong));
    assert!(client.get(&server.url("/endless"), &[], 100_000) == Err(Error::TooLong));
    assert!(client.post(&server.url("/endless"), &[], b"", 0) == Err(Error::TooLong));
}

#[test]
fn size() {
    let server = Server::start(|asked, out| {
        head(out, 200, if asked.path == "/file" { "Content-Length: 5000000000\r\n" } else { "" })
    });
    let client = Client::new().unwrap();
    assert_eq!(client.size(&server.url("/file")), Ok(5_000_000_000));
    assert!(offline(&client.size(&server.url("/unknown"))));
    assert!(server.asked().iter().all(|a| a.method == "HEAD"));
}

#[test]
fn download_in_pieces() {
    let whole = file(1_000_001);
    let shared = whole.clone();
    let server = Server::start(move |asked, out| match asked.path.as_str() {
        "/empty" => answer(out, 200, "", b""),
        "/chunked" => {
            head(out, 200, "Transfer-Encoding: chunked\r\n");
            for piece in shared.chunks(77_777) {
                let _ = out.write_all(format!("{:x}\r\n", piece.len()).as_bytes());
                let _ = out.write_all(piece).and(out.write_all(b"\r\n"));
            }
            out.write_all(b"0\r\n\r\n").is_ok()
        }
        "/unsaid" => {
            head(out, 200, "Connection: close\r\n");
            let _ = out.write_all(&shared);
            false
        }
        _ => answer(out, 200, "", &shared),
    });
    let client = Client::new().unwrap();
    for path in ["/said", "/chunked", "/unsaid"] {
        let (result, got) = fetch(&client, &server.url(path));
        assert_eq!(result, Ok(()), "{path}");
        assert!(got == *whole, "{path}");
    }
    assert_eq!(fetch(&client, &server.url("/empty")), (Ok(()), vec![]));
    assert_eq!(server.asked().len(), 4);
}

#[test]
fn connections_are_used_again() {
    let server = Server::start(|_, out| answer(out, 200, "", &[1; 100_000]));
    let client = Client::new().unwrap();
    for _ in 0..5 {
        assert_eq!(fetch(&client, &server.url("/")).1.len(), 100_000);
        assert_eq!(client.get(&server.url("/"), &[], 1 << 20).unwrap().body.len(), 100_000);
    }
    assert_eq!(server.connections(), 1);
}

#[test]
fn a_slow_server_delivers_as_it_goes() {
    let server = Server::start(|_, out| {
        head(out, 200, "Content-Length: 5\r\n");
        for byte in b"hello" {
            let _ = out.write_all(&[*byte]);
            sleep(ms(100));
        }
        true
    });
    let mut pieces = 0;
    let count = &mut |_: &[u8]| {
        pieces += 1;
        Ok(())
    };
    assert_eq!(Client::new().unwrap().download(&server.url("/"), &AtomicBool::new(false), count), Ok(()));
    assert!(pieces >= 3, "{pieces}: the buffer must not have to fill up first");
}

#[test]
fn goes_on_after_a_cut() {
    let whole = file(500_000);
    let date = "Sat, 01 Aug 2026 10:00:00 GMT";
    for (tag, mark) in [
        ("ETag: \"v1\"\r\nLast-Modified: Sat, 01 Aug 2026 10:00:00 GMT\r\n", Some("\"v1\"")),
        ("ETag: W/\"v1\"\r\nLast-Modified: Sat, 01 Aug 2026 10:00:00 GMT\r\n", Some(date)),
        ("ETag: W/\"v1\"\r\n", None),
    ] {
        // Five cuts: more than the tries, but there is progress in between.
        let server = cutting(whole.clone(), 90_000, tag);
        let (result, got) = fetch(&Client::new().unwrap(), &server.url("/"));
        assert_eq!(result, Ok(()));
        assert!(got == *whole);
        let asked = server.asked();
        let from: Vec<_> = asked.iter().map(Asked::from).collect();
        assert_eq!(from, [None, Some(90_000), Some(180_000), Some(270_000), Some(360_000), Some(450_000)]);
        assert!(asked[1..].iter().all(|a| a.header("if-range") == mark));
        assert_eq!(asked[0].header("if-range"), None);
    }
}

#[test]
fn a_chunked_body_that_is_cut_is_not_a_success() {
    let whole = file(100_000);
    let shared = whole.clone();
    let server = Server::start(move |asked, out| {
        if let Some(from) = asked.from() {
            part(out, &shared, from, "ETag: \"v1\"\r\n");
            return out.write_all(&shared[from..]).is_ok();
        }
        head(out, 200, "Transfer-Encoding: chunked\r\nETag: \"v1\"\r\n");
        let _ = out.write_all(b"C350\r\n").and(out.write_all(&shared[..50_000])).and(out.write_all(b"\r\n"));
        false
    });
    let client = Client::new().unwrap();
    let (result, got) = fetch(&client, &server.url("/"));
    assert_eq!((result, got.len()), (Ok(()), whole.len()));
    assert!(got == *whole);
    assert!(offline(&client.get(&server.url("/"), &[], 1 << 20)));
}

#[test]
fn gives_up_after_three_tries_without_progress() {
    let whole = file(100_000);
    let shared = whole.clone();
    let server = Server::start(move |asked, out| {
        match asked.from() {
            Some(from) => part(out, &shared, from, "ETag: \"v1\"\r\n"),
            None => {
                head(out, 200, "Content-Length: 100000\r\nETag: \"v1\"\r\n");
                let _ = out.write_all(&shared[..40_000]);
            }
        }
        false
    });
    let (result, got) = fetch(&Client::new().unwrap(), &server.url("/"));
    assert!(offline(&result));
    assert!(got == whole[..40_000]);
    assert_eq!(server.asked().len(), 4);
}

#[test]
fn a_cut_before_the_first_byte_starts_again() {
    let tries = AtomicUsize::new(0);
    let server = Server::start(move |_, out| {
        if tries.fetch_add(1, Ordering::SeqCst) == 0 {
            head(out, 200, "Content-Length: 5\r\n");
            return false;
        }
        answer(out, 200, "", b"hello")
    });
    assert_eq!(fetch(&Client::new().unwrap(), &server.url("/")), (Ok(()), b"hello".to_vec()));
    assert!(server.asked().iter().all(|a| a.from().is_none()));
}

#[test]
fn never_mixes_two_files() {
    let whole = file(100_000);
    let cases =
        ["ignores range", "other tag", "other length", "other date", "other start", "no range", "416", "no tag"];
    for case in cases {
        let shared = whole.clone();
        let server = Server::start(move |asked, out| {
            let tags = "ETag: \"v1\"\r\nLast-Modified: Monday\r\n";
            let Some(from) = asked.from() else {
                head(out, 200, &format!("Content-Length: 100000\r\n{}", if case == "no tag" { "" } else { tags }));
                let _ = out.write_all(&shared[..40_000]);
                return false;
            };
            match case {
                "ignores range" => return answer(out, 200, tags, &shared),
                "other tag" => part(out, &shared, from, "ETag: \"v2\"\r\n"),
                "other length" => part(out, &shared[..99_999], from, tags),
                "other date" => part(out, &shared, from, "Last-Modified: Tuesday\r\n"),
                "other start" => part(out, &shared, from - 1, tags),
                "no range" => _ = head(out, 206, "Content-Length: 60000\r\n"),
                "416" => return answer(out, 416, "Content-Range: bytes */30000\r\n", b""),
                _ => part(out, &shared, from, ""),
            }
            out.write_all(&shared[from..]).is_ok()
        });
        let (result, got) = fetch(&Client::new().unwrap(), &server.url("/"));
        assert!(offline(&result), "{case}: {result:?}");
        assert!(got == whole[..40_000], "{case}");
        assert_eq!(server.asked().len(), if case == "no tag" { 1 } else { 2 }, "{case}");
    }
}

#[test]
fn an_error_instead_of_the_rest() {
    let server = Server::start(|asked, out| {
        if asked.from().is_some() {
            return answer(out, 503, "", b"");
        }
        head(out, 200, "Content-Length: 9\r\nETag: \"v1\"\r\n");
        let _ = out.write_all(b"half");
        false
    });
    assert_eq!(fetch(&Client::new().unwrap(), &server.url("/")), (Err(Error::Status(503)), b"half".to_vec()));
}

#[test]
fn a_short_answer_is_an_error() {
    let server = Server::start(|_, out| {
        head(out, 200, "Content-Length: 9\r\n");
        let _ = out.write_all(b"half");
        false
    });
    assert!(offline(&Client::new().unwrap().get(&server.url("/"), &[], 100)));
}

#[test]
fn stop() {
    let server = Server::start(|_, out| {
        head(out, 200, "Content-Length: 5000000000\r\n");
        while out.write_all(&[1; 10_000]).is_ok() {
            sleep(ms(5));
        }
        false
    });
    let client = Client::new().unwrap();
    let stop = AtomicBool::new(false);
    let mut after = 0;
    std::thread::scope(|scope| {
        scope.spawn(|| {
            sleep(ms(200));
            stop.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let result = client.download(&server.url("/"), &stop, &mut |_| {
            after += usize::from(stop.load(Ordering::SeqCst));
            Ok(())
        });
        assert_eq!(result, Err(Error::Stopped));
        assert!(started.elapsed() < ms(1000), "{:?}", started.elapsed());
    });
    assert!(after <= 1, "{after}: at most the piece that was on its way");
    // Already set: nobody is even asked.
    assert_eq!(client.download(&server.url("/"), &stop, &mut |_| unreachable!()), Err(Error::Stopped));
    assert_eq!(server.asked().len(), 1);
}

#[test]
fn stop_ends_the_pause() {
    let server = Server::start(|_, _| false);
    let client = Client::new().unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // The third pause starts after 1.5 s and lasts 2 s.
            sleep(ms(1700));
            stop.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        assert_eq!(client.download(&server.url("/"), &stop, &mut |_| unreachable!()), Err(Error::Stopped));
        assert!(started.elapsed() < ms(2500), "{:?}", started.elapsed());
    });
}

#[test]
fn a_refusing_sink() {
    let server = Server::start(|_, out| {
        head(out, 200, "Content-Length: 5000000000\r\n");
        while out.write_all(&[1; 100_000]).is_ok() {}
        false
    });
    let mut calls = 0;
    let started = Instant::now();
    let result = Client::new().unwrap().download(&server.url("/"), &AtomicBool::new(false), &mut |_| {
        calls += 1;
        if calls == 3 { Err("the disk is full".into()) } else { Ok(()) }
    });
    assert_eq!((result, calls), (Err(Error::Refused("the disk is full".into())), 3));
    assert!(started.elapsed() < ms(1000));
}

#[test]
fn six_at_once() {
    let whole = file(3_000_000);
    let server = cutting(whole.clone(), 1_300_000, "ETag: \"v1\"\r\n");
    let client = Client::new().unwrap();
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                let (result, got) = fetch(&client, &server.url("/"));
                assert_eq!(result, Ok(()));
                assert!(got == *whole);
            });
        }
    });
    assert_eq!(server.asked().len(), 18);
}

#[test]
fn eight_connections_at_most() {
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (n, m) = (now.clone(), most.clone());
    let server = Server::start(move |_, out| {
        m.fetch_max(n.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        sleep(ms(150));
        n.fetch_sub(1, Ordering::SeqCst);
        answer(out, 200, "", b"x")
    });
    let client = Client::new().unwrap();
    std::thread::scope(|scope| {
        for _ in 0..24 {
            scope.spawn(|| assert_eq!(client.get(&server.url("/"), &[], 9).unwrap().status, 200));
        }
    });
    assert_eq!(most.load(Ordering::SeqCst), 8);
}

#[test]
fn a_silent_server() {
    let server = Server::start(|asked, out| {
        match asked.path.as_str() {
            "/half" => {
                head(out, 200, "Content-Length: 9\r\nETag: \"v1\"\r\n");
                let _ = out.write_all(b"half");
            }
            // One header now and then, for ever.
            "/headers" => {
                let _ = out.write_all(b"HTTP/1.1 200 OK\r\n");
                while out.write_all(b"X-A: b\r\n").is_ok() {
                    sleep(ms(200));
                }
            }
            "/drip" => {
                head(out, 200, "Content-Length: 9999\r\n");
                while out.write_all(b"a").is_ok() {
                    sleep(ms(200));
                }
            }
            _ => {}
        }
        sleep(ms(8000));
        false
    });
    let client = hasty();
    let took = |call: &dyn Fn() -> Result<()>| {
        let started = Instant::now();
        let result = call();
        assert!(offline(&result), "{result:?}");
        started.elapsed()
    };
    for path in ["/", "/half", "/headers"] {
        let url = server.url(path);
        let time = took(&|| client.get(&url, &[], 100).map(drop));
        assert!(time > ms(900) && time < ms(2500), "get {path}: {time:?}");
        let time = took(&|| client.post(&url, &[], b"x", 100).map(drop));
        assert!(time > ms(900) && time < ms(2500), "post {path}: {time:?}");
        // Half the time for the silence within the file, a pause, and then one whole try.
        let time = took(&|| fetch(&client, &url).0);
        assert!(time < ms(3500), "download {path}: {time:?}");
    }
    let time = took(&|| client.size(&server.url("/")).map(drop));
    assert!(time < ms(2500), "size: {time:?}");
    let time = took(&|| client.get(&server.url("/drip"), &[], 9999).map(drop));
    assert!(time > ms(1900) && time < ms(3500), "drip: {time:?}");
}

#[test]
fn stop_with_a_silent_server() {
    let server = Server::start(|_, out| {
        head(out, 200, "Content-Length: 9\r\nETag: \"v1\"\r\n");
        let _ = out.write_all(b"half");
        sleep(ms(5000));
        false
    });
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    let result = hasty().download(&server.url("/"), &stop, &mut |_| {
        stop.store(true, Ordering::SeqCst);
        Ok(())
    });
    assert_eq!(result, Err(Error::Stopped));
    assert!(started.elapsed() < ms(1500), "{:?}", started.elapsed());
}

#[test]
fn nobody_there() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let url = format!("http://127.0.0.1:{port}/");
    let client = hasty();
    let started = Instant::now();
    assert!(offline(&client.get(&url, &[], 9)));
    assert!(offline(&fetch(&client, &url).0));
    assert!(started.elapsed() < ms(5000), "{:?}", started.elapsed());
}

#[test]
fn a_post_is_not_sent_twice() {
    let server = Server::start(|asked, out| asked.path == "/first" && answer(out, 200, "", b""));
    let client = Client::new().unwrap();
    client.get(&server.url("/first"), &[], 9).unwrap();
    assert!(offline(&client.post(&server.url("/second"), &[], b"x", 9)));
    assert_eq!(server.asked().iter().filter(|a| a.method == "POST").count(), 1);
}

#[test]
fn a_connection_that_ended_while_idle() {
    let server = Server::start(|_, out| {
        answer(out, 200, "", b"x");
        false
    });
    let client = Client::new().unwrap();
    for _ in 0..3 {
        assert_eq!(client.post(&server.url("/"), &[], b"x", 9).unwrap().status, 200);
        sleep(ms(50));
        assert_eq!(fetch(&client, &server.url("/")).0, Ok(()));
        sleep(ms(50));
    }
    assert_eq!(server.asked().len(), 6);
}

#[test]
fn other_names_for_this_pc() {
    let client = Client::new().unwrap();
    for address in ["127.0.0.1", "[::1]"] {
        // IPv6 can be turned off.
        let Ok(server) = Server::at(address, |_, out| answer(out, 200, "", b"x")) else { continue };
        for host in [address, "localhost"] {
            let response = client.get(&format!("http://{host}:{}/", server.port()), &[], 9);
            assert_eq!(response.unwrap_or_else(|e| panic!("{host}: {e}")).status, 200);
        }
    }
}

#[test]
fn no_error_holds_a_secret() {
    let server = Server::start(|asked, out| {
        let body = format!("{} {SECRET}", String::from_utf8_lossy(&asked.body));
        match asked.path.split('?').next().unwrap() {
            "/cut" => false,
            "/short" => {
                head(out, 200, &format!("Content-Length: 199\r\nX: {SECRET}\r\n"));
                let _ = out.write_all(body.as_bytes());
                false
            }
            "/nonsense" => {
                let _ = out.write_all(format!("{SECRET}\r\n\r\n").as_bytes());
                false
            }
            "/silent" => {
                sleep(ms(3000));
                false
            }
            _ => answer(out, 403, &format!("X: {SECRET}\r\n"), body.repeat(100).as_bytes()),
        }
    });
    let client = hasty();
    let bearer = format!("Bearer {SECRET}");
    let broken = format!("{SECRET}\r\nX: {SECRET}");
    let urls = ["/cut", "/short", "/nonsense", "/silent", "/403"].map(|path| server.url(&format!("{path}?t={SECRET}")));
    let others = [format!("https://{SECRET}@example.com/"), format!("http://{SECRET}.com/"), SECRET.to_string()];
    for url in urls.iter().chain(&others) {
        let mut errors = Vec::new();
        for value in [&bearer, &broken] {
            errors.push(client.get(url, &[("Authorization", value)], 200).map(drop));
            errors.push(client.post(url, &[("Authorization", value)], SECRET.as_bytes(), 200).map(drop));
        }
        errors.push(fetch(&client, url).0);
        for error in errors {
            let text = format!("{} {error:?}", error.as_ref().unwrap_err());
            assert!(!text.contains(SECRET), "{}", text.replace(SECRET, "(the secret)"));
        }
    }
}

#[test]
#[ignore = "needs the internet"]
fn a_real_server() {
    let client = Client::new().unwrap();
    let response = client.get("https://corporateclash.net/api/v1/game_info.js", &[], 1 << 20).unwrap();
    println!("{} with {} bytes", response.status, response.body.len());
    assert_eq!(response.status, 200);
    assert!(!response.body.is_empty());
}

#[test]
#[ignore = "needs a network, and 10 seconds"]
fn an_address_nobody_has() {
    // Reserved for documentation, so packets to it vanish.
    let started = Instant::now();
    assert!(offline(&Client::new().unwrap().get("https://192.0.2.1/", &[], 9)));
    assert!(started.elapsed() < ms(10_500), "{:?}", started.elapsed());
}
