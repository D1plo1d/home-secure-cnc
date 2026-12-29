// SPDX-License-Identifier: AGPL-3.0-or-later

//! As much of MQTT 3.1.1 as Bambu Lab's printers need: one subscription, and messages that
//! nobody confirms.

use alloc::vec::Vec;

/// The longest message that is read. A printer's whole state has a few dozen kB.
const LONGEST: usize = 256 * 1024;
/// Seconds without a word after which the printer may hang up.
pub(crate) const ALIVE: u16 = 60;

/// What the printer says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Packet {
    /// Whether it lets this device in: 0, or why not.
    Welcome(u8),
    /// A message to what was subscribed to.
    Message(Vec<u8>),
    /// Something else.
    Other,
}

/// It makes no sense, or is too long.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Nonsense;

fn packet(first: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut len: usize = parts.iter().map(|part| part.len()).sum();
    let mut out = Vec::with_capacity(len + 5);
    out.push(first);
    loop {
        let more = len > 0x7f;
        out.push((len & 0x7f) as u8 | u8::from(more) << 7);
        len >>= 7;
        if !more {
            break;
        }
    }
    parts.iter().for_each(|part| out.extend_from_slice(part));
    out
}

fn text(text: &str) -> Vec<u8> {
    let len = text.len() as u16;
    [&len.to_be_bytes(), text.as_bytes()].concat()
}

pub(crate) fn connect(client: &str, user: &str, password: &str) -> Vec<u8> {
    // A user, a password, and nothing kept from before.
    let how = [4, 0b1100_0010, 0, ALIVE as u8];
    let [client, user, password] = [client, user, password].map(text);
    packet(0x10, &[&text("MQTT"), &how, &client, &user, &password])
}

pub(crate) fn subscribe(topic: &str) -> Vec<u8> {
    packet(0x82, &[&[0, 1], &text(topic), &[0]])
}

pub(crate) fn publish(topic: &str, message: &[u8]) -> Vec<u8> {
    packet(0x30, &[&text(topic), message])
}

/// Says that this is still here.
pub(crate) const PING: [u8; 2] = [0xc0, 0];

/// Takes the next whole packet out of what came.
pub(crate) fn next(from: &mut Vec<u8>) -> Result<Option<Packet>, Nonsense> {
    let (mut len, mut at) = (0usize, 1);
    loop {
        let Some(byte) = from.get(at) else {
            return Ok(None);
        };
        len |= usize::from(byte & 0x7f) << (7 * (at - 1));
        at += 1;
        if byte & 0x80 == 0 {
            break;
        }
        if at == 5 {
            return Err(Nonsense);
        }
    }
    if len > LONGEST {
        return Err(Nonsense);
    }
    let Some(body) = from.get(at..at + len) else {
        return Ok(None);
    };
    let packet = match from[0] >> 4 {
        2 => Packet::Welcome(*body.get(1).ok_or(Nonsense)?),
        3 => {
            let topic = body.first_chunk::<2>().ok_or(Nonsense)?;
            let number = if from[0] & 0b110 == 0 { 0 } else { 2 };
            let start = 2 + usize::from(u16::from_be_bytes(*topic)) + number;
            Packet::Message(body.get(start..).ok_or(Nonsense)?.to_vec())
        }
        _ => Packet::Other,
    };
    from.drain(..at + len);
    Ok(Some(packet))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn packets_are_as_the_standard_has_them() {
        let hello = connect("me", "bblp", "12345678");
        assert_eq!(
            hello,
            b"\x10\x1e\0\x04MQTT\x04\xc2\0\x3c\0\x02me\0\x04bblp\0\x0812345678"
        );
        assert_eq!(subscribe("a/b"), b"\x82\x08\0\x01\0\x03a/b\0");
        let long = publish("t", &[b'x'; 200]);
        assert_eq!(long[..6], [0x30, 0xcb, 0x01, 0, 1, b't']);
        assert_eq!(long.len(), 206);
    }

    #[test]
    fn what_comes_is_read_in_any_pieces() {
        let mut all = b"\x20\x02\0\x05\x90\x03\0\x01\0".to_vec();
        all.extend(publish("t", &[b'y'; 300]));
        all.extend(b"\x32\x07\0\x01t\0\x09hi");
        let (mut buffer, mut got) = (Vec::new(), Vec::new());
        for byte in all {
            buffer.push(byte);
            while let Some(packet) = next(&mut buffer).unwrap() {
                got.push(packet);
            }
        }
        assert_eq!(
            got,
            [
                Packet::Welcome(5),
                Packet::Other,
                Packet::Message(vec![b'y'; 300]),
                Packet::Message(b"hi".to_vec())
            ]
        );
        assert_eq!(next(&mut vec![0x30, 0xff, 0xff, 0xff, 0xff]), Err(Nonsense));
        assert_eq!(next(&mut vec![0x30, 0xff, 0xff, 0xff, 0x7f]), Err(Nonsense));
        assert_eq!(next(&mut vec![0x30, 2, 0, 9]), Err(Nonsense));
    }
}
