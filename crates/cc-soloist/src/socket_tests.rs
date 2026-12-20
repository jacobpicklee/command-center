use super::*;
use crate::tests::Peer;
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

/// Both ends of a connection.
fn pair() -> (Reader, Writer, Peer) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = thread::spawn(move || Peer::accept(&listener));
    let (reader, writer) = handshake(TcpStream::connect(address).unwrap(), address).unwrap();
    (reader, writer, peer.join().unwrap())
}

/// What a client makes of these bytes, sent after the handshake.
fn after(bytes: &[u8]) -> Result<Incoming> {
    let (mut reader, _writer, mut peer) = pair();
    peer.raw(bytes);
    drop(peer);
    reader.next()
}

fn broken(bytes: &[u8]) -> bool {
    matches!(after(bytes), Err(Error::Broken(_)))
}

#[test]
fn the_example_of_the_standard() {
    assert_eq!(accept_for("dGhlIHNhbXBsZSBub25jZQ==").unwrap(), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    assert_eq!(["", "f", "fo", "foo"].map(|s| base64(s.as_bytes())), ["", "Zg==", "Zm8=", "Zm9v"]);
}

#[test]
fn checks_the_answer_to_the_handshake() {
    let good = "HTTP/1.1 101 Switching Protocols\r\nupgrade: WebSocket\r\nConnection: keep-alive, Upgrade\r\n\
                Sec-WebSocket-Accept: yes\r\n\r\n";
    assert!(check_answer(good, "yes").is_ok());
    for (from, to) in [
        ("101", "200"),
        ("WebSocket", "h2c"),
        ("keep-alive, Upgrade", "close"),
        ("Accept: yes", "Accept: no"),
        ("\r\n\r\n", "\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n"),
    ] {
        assert!(check_answer(&good.replace(from, to), "yes").is_err(), "{to}");
    }
    assert!(read_head(&mut vec![b'a'; 100_000].as_slice()).is_err(), "too long");
    assert!(read_head(&mut b"HTTP/1.1 101\r\n".as_slice()).is_err(), "cut off");
}

#[test]
fn every_length_arrives_masked_and_whole() {
    let (_reader, mut writer, mut peer) = pair();
    for length in [0, 1, 125, 126, 127, 65_535, 65_536, 200_000] {
        let text = "ab".repeat(length / 2) + &"c".repeat(length % 2);
        writer.text(&text).unwrap();
        assert_eq!(peer.frame(), Some((TEXT, text.into_bytes())), "{length}");
    }
    writer.pong(b"hi").unwrap();
    drop(writer);
    assert_eq!(peer.frame(), Some((PONG, b"hi".to_vec())));
    assert_eq!(peer.frame(), Some((CLOSE, vec![3, 232])));
}

#[test]
fn reads_every_length() {
    let (mut reader, _writer, mut peer) = pair();
    let sender = thread::spawn(move || {
        for length in [0, 125, 126, 65_535, 65_536, MOST] {
            peer.text(&"x".repeat(length));
        }
        peer
    });
    for length in [0, 125, 126, 65_535, 65_536, MOST] {
        let Incoming::Text(text) = reader.next().unwrap() else { panic!("not text") };
        assert_eq!(text.len(), length);
    }
    drop(sender.join().unwrap());
    assert!(matches!(reader.next(), Err(Error::Io(_))), "the other side is gone");
}

#[test]
fn puts_pieces_together_around_a_ping() {
    let (mut reader, _writer, mut peer) = pair();
    // "Grü" cut inside the ü, a ping and a pong in between, then something binary that nobody needs.
    peer.raw(&[0x01, 3, b'G', b'r', 0xC3, 0x89, 1, b'?', 0x8A, 0, 0x00, 1, 0xBC, 0x80, 1, b'n']);
    peer.raw(&[0x82, 1, 7, 0x81, 1, b'!', 0x88, 2, 3, 232]);
    assert_eq!(reader.next().unwrap(), Incoming::Ping(b"?".to_vec()));
    assert_eq!(reader.next().unwrap(), Incoming::Text("Grün".into()));
    assert_eq!(reader.next().unwrap(), Incoming::Text("!".into()));
    assert_eq!(reader.next().unwrap(), Incoming::Closed);
}

#[test]
fn refuses_broken_frames() {
    assert!(broken(&[0xC1, 0]), "a flag nobody agreed on");
    assert!(broken(&[0x83, 0]), "an unknown kind");
    assert!(broken(&[0x81, 0x81, 1, 2, 3, 4, 5]), "masked");
    assert!(broken(&[0x89, 126, 0, 126]), "a long ping");
    assert!(broken(&[0x09, 0]), "a ping in pieces");
    assert!(broken(&[0x80, 0]), "an end without a start");
    assert!(broken(&[0x01, 1, b'a', 0x81, 1, b'b']), "a start in the middle");
    assert!(broken(&[0x81, 1, 0xFF]), "not UTF-8");
}

#[test]
fn refuses_long_messages_before_reading_them() {
    let claim = |first: u8, length: u64| [&[first, 127][..], &length.to_be_bytes()].concat();
    assert!(broken(&claim(0x81, MOST as u64 + 1)));
    assert!(broken(&claim(0x81, u64::MAX)));
    let mut pieces = vec![0x01, 2, b'a', b'b'];
    pieces.extend(claim(0x80, MOST as u64 - 1));
    assert!(broken(&pieces), "together too long");
    let mut pieces = vec![0x01, 1, b'a'];
    pieces.extend(claim(0x80, u64::MAX));
    assert!(broken(&pieces));
}

#[test]
fn a_frame_that_stops_in_the_middle_is_an_end() {
    for bytes in [&[][..], &[0x81], &[0x81, 126, 1], &[0x81, 5, b'a']] {
        assert!(matches!(after(bytes), Err(Error::Io(_))), "{bytes:?}");
    }
}

#[test]
fn hanging_up_ends_a_blocked_read() {
    // The other side never closes. Short waits also meet a read that is only about to begin.
    for wait in [0, 0, 0, 0, 1, 1, 2, 5, 50] {
        let (mut reader, writer, _peer) = pair();
        let waiting = thread::spawn(move || (reader.next().is_err(), Instant::now()));
        thread::sleep(Duration::from_millis(wait));
        let start = Instant::now();
        hang_up(&writer.0.try_clone().unwrap());
        let (failed, end) = waiting.join().unwrap();
        assert!(failed && end.saturating_duration_since(start) < Duration::from_millis(500));
    }
}

#[test]
fn patience_is_for_this_side_only() {
    let (mut reader, mut writer, _peer) = pair();
    reader.set_patience(Some(Duration::from_millis(100))).unwrap();
    writer.set_patience(Some(Duration::from_millis(200))).unwrap();
    let start = Instant::now();
    assert!(reader.next().is_err());
    // Nobody reads on the other side, so at some point no more fits.
    let text = "x".repeat(MOST);
    assert!((0..100).any(|_| writer.text(&text).is_err()));
    assert!(start.elapsed() < Duration::from_secs(2));
}
