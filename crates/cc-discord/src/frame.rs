//! What goes over the pipe: a kind and a length, four bytes each with the lowest first, then JSON.

use crate::{Error, Result};
use serde_json::Value;

pub const HANDSHAKE: u32 = 0;
pub const FRAME: u32 = 1;
pub const CLOSE: u32 = 2;
pub const PING: u32 = 3;
pub const PONG: u32 = 4;

const HEAD: usize = 8;
/// The list of members of a large voice channel stays far below this.
const MOST: usize = 4 * 1024 * 1024;

pub fn encode(kind: u32, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    let mut bytes = Vec::with_capacity(HEAD + body.len());
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

/// Takes the first frame off `bytes`, or leaves them alone while it is incomplete.
pub fn take(bytes: &mut Vec<u8>) -> Result<Option<(u32, Value)>> {
    let Some((head, rest)) = bytes.split_first_chunk::<HEAD>() else { return Ok(None) };
    let [k0, k1, k2, k3, l0, l1, l2, l3] = *head;
    let length = u32::from_le_bytes([l0, l1, l2, l3]) as usize;
    if length > MOST {
        return Err(Error::Garbled("a message that is too long"));
    }
    let Some(body) = rest.get(..length) else { return Ok(None) };
    let body = serde_json::from_slice(body).map_err(|_| Error::Garbled("a message that is not JSON"))?;
    bytes.drain(..HEAD + length);
    Ok(Some((u32::from_le_bytes([k0, k1, k2, k3]), body)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn frames_come_apart_as_they_were_put_together() {
        let mut bytes = encode(FRAME, &json!({ "a": "é" }));
        bytes.extend(encode(PING, &json!({})));
        assert_eq!(take(&mut bytes).unwrap(), Some((FRAME, json!({ "a": "é" }))));
        assert_eq!(take(&mut bytes).unwrap(), Some((PING, json!({}))));
        assert!(bytes.is_empty());
    }

    #[test]
    fn an_incomplete_frame_waits_for_the_rest() {
        let whole = encode(FRAME, &json!({ "a": 1 }));
        for cut in 0..whole.len() {
            let mut bytes = whole[..cut].to_vec();
            assert_eq!(take(&mut bytes).unwrap(), None);
            assert_eq!(bytes.len(), cut);
        }
    }

    #[test]
    fn nonsense_is_refused() {
        assert!(take(&mut vec![1, 0, 0, 0, 255, 255, 255, 255]).is_err());
        assert!(take(&mut vec![1, 0, 0, 0, 1, 0, 0, 0, b'{']).is_err());
    }
}
