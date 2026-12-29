// SPDX-License-Identifier: AGPL-3.0-or-later

//! As much of a web server as a printer of Prusa's wants: the head of a request, and the
//! WebSocket (RFC 6455) that comes after it.

use alloc::string::String;
use alloc::vec::Vec;

use base64ct::{Base64, Encoding as _};
use sha1::{Digest, Sha1};

/// It makes no sense, or is too long.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Nonsense;

/// The longest head of a request. A printer's has a few hundred bytes.
const HEAD: usize = 2048;
/// The longest thing that a printer says and anybody here wants to hear. What is longer has a
/// picture in it.
const LONGEST: usize = 32 * 1024;

/// Somebody asks for something.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Request {
    /// `GET /p/ws`
    pub(crate) what: String,
    pub(crate) token: String,
    /// What a WebSocket begins with.
    pub(crate) key: String,
}

impl Request {
    /// The next one, once all of its head is there. It takes that out.
    pub(crate) fn next(bytes: &mut Vec<u8>) -> Result<Option<Self>, Nonsense> {
        let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
            return match bytes.len() > HEAD {
                true => Err(Nonsense),
                false => Ok(None),
            };
        };
        if end > HEAD {
            return Err(Nonsense);
        }
        let head = core::str::from_utf8(&bytes[..end]).map_err(|_| Nonsense)?;
        let mut lines = head.split("\r\n");
        let what = lines.next().and_then(|line| line.strip_suffix(" HTTP/1.1"));
        let mut request = Self {
            what: what.ok_or(Nonsense)?.into(),
            ..Self::default()
        };
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(Nonsense)?;
            let value = value.trim();
            if name.eq_ignore_ascii_case("token") {
                request.token = value.into();
            } else if name.eq_ignore_ascii_case("sec-websocket-key") {
                request.key = value.into();
            }
        }
        bytes.drain(..end + 4);
        Ok(Some(request))
    }

    /// What says that from now on it is a WebSocket.
    pub(crate) fn accepted(&self) -> String {
        let mut hash = Sha1::new();
        hash.update(self.key.as_bytes());
        hash.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
        let proof = Base64::encode_string(&hash.finalize());
        alloc::format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\
             Sec-WebSocket-Protocol: prusa-connect\r\nSec-WebSocket-Accept: {proof}\r\n\r\n"
        )
    }
}

/// Something that came whole.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Message {
    Said(Vec<u8>),
    /// It wants this back.
    Ping(Vec<u8>),
    /// It is still there.
    Pong,
    Close,
}

/// Puts together what comes in pieces.
#[derive(Debug, Default)]
pub(crate) struct Reader {
    whole: Vec<u8>,
    /// More of it than anybody wants.
    too_long: bool,
    /// What is left of the piece that is coming, how it is masked, and whether it is the last.
    piece: Option<(usize, [u8; 4], bool)>,
    at: usize,
}

impl Reader {
    /// The next message in what came. It takes out what it has seen.
    pub(crate) fn next(&mut self, bytes: &mut Vec<u8>) -> Result<Option<Message>, Nonsense> {
        loop {
            if let Some((left, mask, last)) = &mut self.piece {
                let len = bytes.len().min(*left);
                if self.whole.len() + len > LONGEST {
                    self.too_long = true;
                    self.whole = Vec::new();
                }
                for byte in bytes.drain(..len) {
                    if !self.too_long {
                        self.whole.push(byte ^ mask[self.at % 4]);
                    }
                    self.at += 1;
                }
                *left -= len;
                if *left > 0 {
                    return Ok(None);
                }
                let last = *last;
                self.piece = None;
                if last {
                    let whole = core::mem::take(&mut self.whole);
                    if !core::mem::take(&mut self.too_long) {
                        return Ok(Some(Message::Said(whole)));
                    }
                }
            }
            let [first, second, ..] = bytes[..] else {
                return Ok(None);
            };
            // Whoever connects masks what it says, and nothing else has been agreed on.
            if first & 0x70 != 0 || second & 0x80 == 0 {
                return Err(Nonsense);
            }
            let (last, kind) = (first & 0x80 != 0, first & 0x0f);
            let (len, start) = match second & 0x7f {
                126 => match bytes.get(2..4) {
                    Some(len) => (usize::from(u16::from_be_bytes([len[0], len[1]])), 4),
                    None => return Ok(None),
                },
                // None of a printer's is that long.
                127 => return Err(Nonsense),
                len => (usize::from(len), 2),
            };
            let Some(mask) = bytes.get(start..start + 4) else {
                return Ok(None);
            };
            let mask = [mask[0], mask[1], mask[2], mask[3]];
            match kind {
                0..=2 => {
                    bytes.drain(..start + 4);
                    (self.piece, self.at) = (Some((len, mask, last)), 0);
                }
                // These may come between two pieces of something else.
                8..=10 => {
                    if !last || len > 125 {
                        return Err(Nonsense);
                    }
                    let Some(body) = bytes.get(start + 4..start + 4 + len) else {
                        return Ok(None);
                    };
                    let body = body.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]);
                    let body = body.collect();
                    bytes.drain(..start + 4 + len);
                    return Ok(Some(match kind {
                        8 => Message::Close,
                        9 => Message::Ping(body),
                        _ => Message::Pong,
                    }));
                }
                _ => return Err(Nonsense),
            }
        }
    }
}

/// How something is said.
#[derive(Clone, Copy)]
pub(crate) enum As {
    Text = 1,
    Bytes = 2,
    Ping = 9,
    Pong = 10,
}

/// What `parts` are, one after the other, as one message. Not more than 64 kB.
pub(crate) fn message(how: As, parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|part| part.len()).sum();
    let mut out = Vec::with_capacity(len + 4);
    out.push(0x80 | how as u8);
    match u8::try_from(len) {
        Ok(len) if len < 126 => out.push(len),
        _ => {
            out.push(126);
            out.extend_from_slice(&u16::try_from(len).unwrap_or(u16::MAX).to_be_bytes());
        }
    }
    parts.iter().for_each(|part| out.extend_from_slice(part));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn masked(first: u8, body: &[u8]) -> Vec<u8> {
        let mask = [1, 2, 3, 200];
        let mut out = vec![first];
        match body.len() {
            len @ 0..126 => out.push(0x80 | len as u8),
            len => {
                out.push(0x80 | 126);
                out.extend_from_slice(&(len as u16).to_be_bytes());
            }
        }
        out.extend_from_slice(&mask);
        out.extend(body.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        out
    }

    #[test]
    fn a_request_becomes_a_websocket() {
        let head = b"GET /p/ws HTTP/1.1\r\nHost: 10.0.0.2\r\nConnection: upgrade\r\nToken: abc\r\nsec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\nrest";
        let mut bytes = Vec::new();
        for &byte in &head[..head.len() - 5] {
            bytes.push(byte);
            assert_eq!(Request::next(&mut bytes), Ok(None));
        }
        bytes.extend_from_slice(&head[head.len() - 5..]);
        let request = Request::next(&mut bytes).unwrap().unwrap();
        assert_eq!(
            (request.what.as_str(), request.token.as_str()),
            ("GET /p/ws", "abc")
        );
        assert_eq!(bytes, b"rest");
        // The example of RFC 6455.
        assert!(
            request
                .accepted()
                .contains("Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n")
        );
        assert_eq!(Request::next(&mut vec![b'a'; 3000]), Err(Nonsense));
        assert_eq!(Request::next(&mut b"HELO\r\n\r\n".to_vec()), Err(Nonsense));
    }

    #[test]
    fn messages_come_in_pieces() {
        let long = vec![7; 300];
        let mut all = masked(0x01, b"ab");
        all.extend(masked(0x89, b"hello"));
        all.extend(masked(0x00, b"cd"));
        all.extend(masked(0x80, b""));
        all.extend(masked(0x81, &long));
        // Too long for anybody, and what comes after it is heard again.
        for _ in 0..200 {
            all.extend(masked(0x01, &long));
        }
        all.extend(masked(0x80, b"!"));
        all.extend(masked(0x8a, b""));
        all.extend(masked(0x88, b""));
        for size in [1, 3, 64, all.len()] {
            let (mut reader, mut bytes, mut got) = (Reader::default(), Vec::new(), Vec::new());
            for piece in all.chunks(size) {
                bytes.extend_from_slice(piece);
                while let Some(message) = reader.next(&mut bytes).unwrap() {
                    got.push(message);
                }
            }
            assert_eq!(
                got,
                [
                    Message::Ping(b"hello".to_vec()),
                    Message::Said(b"abcd".to_vec()),
                    Message::Said(long.clone()),
                    Message::Pong,
                    Message::Close
                ]
            );
        }
        // Not masked, something that nobody agreed on, and far too long.
        for bad in [&[0x81, 1, 0][..], &[0xc1, 0x81, 0], &[0x81, 0xff, 0]] {
            assert_eq!(Reader::default().next(&mut bad.to_vec()), Err(Nonsense));
        }
    }

    #[test]
    fn what_is_said_has_its_length() {
        assert_eq!(message(As::Text, &[b"ab", b"c"]), b"\x81\x03abc");
        let long = message(As::Bytes, &[&[0; 126]]);
        assert_eq!(&long[..4], &[0x82, 126, 0, 126]);
        assert_eq!(long.len(), 130);
    }
}
