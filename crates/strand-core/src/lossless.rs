//! Text that remembers bytes which aren't UTF-8.
//!
//! Files in GBK and other encodings pass through `String` in places (conflict blocks, patches shown in the window).
//! `from_utf8_lossy` would turn their bytes into replacement characters for good; here each such byte becomes one
//! private-use character instead, so [`encode`] gives back exactly the bytes [`decode`] was given.

use std::borrow::Cow;

/// Byte `b` is kept as the character `BASE + b` (plane 16, practically never used in real text)
const BASE: u32 = 0x10_F700;

fn kept(c: char) -> Option<u8> {
    (BASE..BASE + 256).contains(&(c as u32)).then(|| (c as u32 - BASE) as u8)
}

fn keep(b: u8) -> char {
    char::from_u32(BASE + b as u32).expect("in the private use area")
}

/// Bytes to text; `encode(&decode(b)) == b` for any bytes
pub fn decode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            // A real character from the reserved range is kept byte by byte, or it would come back as one byte
            if kept(c).is_some() {
                out.extend(c.encode_utf8(&mut [0; 4]).bytes().map(keep));
            } else {
                out.push(c);
            }
        }
        out.extend(chunk.invalid().iter().map(|&b| keep(b)));
    }
    out
}

/// Text from [`decode`] back to its bytes; other text comes out as UTF-8
pub fn encode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        match kept(c) {
            Some(b) => out.push(b),
            None => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    out
}

/// Whether some bytes had to be kept, i.e. the content isn't plain UTF-8
pub fn has_kept(text: &str) -> bool {
    text.chars().any(|c| kept(c).is_some())
}

/// For showing: kept bytes become replacement characters
pub fn display(text: &str) -> Cow<'_, str> {
    if has_kept(text) { Cow::Owned(String::from_utf8_lossy(&encode(text)).into_owned()) } else { Cow::Borrowed(text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_bytes_survive() {
        let reserved = char::from_u32(BASE + 0x41).unwrap().to_string();
        let all: Vec<u8> = (0..=255).collect();
        for b in [b"plain".as_slice(), "\u{4e2d}\u{6587}".as_bytes(), b"\xd6\xd0\xce\xc4\n", reserved.as_bytes(), &all] {
            assert_eq!(encode(&decode(b)), b);
        }
        assert_eq!(decode("\u{4e2d}".as_bytes()), "\u{4e2d}");
        assert_eq!(display(&decode(b"a\xd6")), "a\u{fffd}");
    }
}
