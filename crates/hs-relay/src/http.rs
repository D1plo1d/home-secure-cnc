// SPDX-License-Identifier: AGPL-3.0-or-later

//! As much of HTTP/1.1 as it takes to ask a printer something: answers with a length, or in
//! chunks.

use alloc::vec::Vec;

/// The longest answer. Moonraker's to what is asked here have a few kB.
const LONGEST: usize = 256 * 1024;

/// An answer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

/// It makes no sense, or is too long.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Nonsense;

/// Gathers answers from what comes.
#[derive(Debug, Default)]
pub(crate) struct Reader(Vec<u8>);

impl Reader {
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// The next answer, once all of it is there.
    pub(crate) fn next(&mut self) -> Result<Option<Response>, Nonsense> {
        let Some(end) = self.0.windows(4).position(|w| w == b"\r\n\r\n") else {
            return match self.0.len() > 16 * 1024 {
                true => Err(Nonsense),
                false => Ok(None),
            };
        };
        let head = core::str::from_utf8(&self.0[..end]).map_err(|_| Nonsense)?;
        let mut lines = head.split("\r\n");
        let first = lines.next().unwrap_or("");
        let status = first
            .strip_prefix("HTTP/1.")
            .and_then(|rest| rest.split(' ').nth(1)?.parse().ok())
            .ok_or(Nonsense)?;
        let (mut len, mut chunked) = (0, false);
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(Nonsense)?;
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                len = value.parse().map_err(|_| Nonsense)?;
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                chunked = value.eq_ignore_ascii_case("chunked");
            }
        }
        let start = end + 4;
        // What only says that there will be an answer.
        if status / 100 == 1 {
            self.0.drain(..start);
            return self.next();
        }
        let (body, used) = if chunked {
            match unchunk(&self.0[start..])? {
                Some((body, used)) => (body, start + used),
                None => return Ok(None),
            }
        } else {
            if len > LONGEST {
                return Err(Nonsense);
            }
            match self.0.get(start..start + len) {
                Some(body) => (body.to_vec(), start + len),
                None => return Ok(None),
            }
        };
        self.0.drain(..used);
        Ok(Some(Response { status, body }))
    }
}

/// What is in chunks, and how much of the bytes that was.
fn unchunk(bytes: &[u8]) -> Result<Option<(Vec<u8>, usize)>, Nonsense> {
    let (mut body, mut at) = (Vec::new(), 0);
    loop {
        let rest = &bytes[at..];
        let Some(end) = rest.windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let size = core::str::from_utf8(&rest[..end]).map_err(|_| Nonsense)?;
        let size = size.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size, 16).map_err(|_| Nonsense)?;
        if body.len() + size > LONGEST {
            return Err(Nonsense);
        }
        let Some(chunk) = rest.get(end + 2..end + 4 + size) else {
            return Ok(None);
        };
        if !chunk.ends_with(b"\r\n") {
            return Err(Nonsense);
        }
        body.extend_from_slice(&chunk[..size]);
        at += end + 4 + size;
        if size == 0 {
            return Ok(Some((body, at)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_come_in_pieces_and_one_after_the_other() {
        let all: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 201 Created\r\nServer: x\r\ncontent-length: 5\r\n\r\nhelloHTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\nHTTP/1.1 204 No Content\r\n\r\n";
        for size in [1, 2, 7, all.len()] {
            let (mut reader, mut got) = (Reader::default(), Vec::new());
            for piece in all.chunks(size) {
                reader.feed(piece);
                while let Some(response) = reader.next().unwrap() {
                    got.push((response.status, response.body));
                }
            }
            assert_eq!(
                got,
                [
                    (201, b"hello".to_vec()),
                    (404, b"abcde".to_vec()),
                    (204, Vec::new())
                ]
            );
        }
    }

    #[test]
    fn nonsense_is_refused() {
        for bad in [
            &b"FTP/1.1 200 OK\r\n\r\n"[..],
            b"HTTP/1.1 x OK\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: many\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 99999999\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nfffffff\r\n",
        ] {
            let mut reader = Reader::default();
            reader.feed(bad);
            assert_eq!(reader.next(), Err(Nonsense));
        }
        let mut reader = Reader::default();
        reader.feed(&[b'a'; 20_000]);
        assert_eq!(reader.next(), Err(Nonsense));
    }
}
