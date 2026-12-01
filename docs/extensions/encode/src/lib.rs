//! An extension for Null: the selection (or the file) encoded or decoded, as Base64 or as
//! a URL's part. See docs/extensions.md, "Commands".

use serde::Deserialize;
use serde_json::{Value, json};

/// What Null asks.
#[derive(Deserialize)]
struct Request {
    command: String,
    text: String,
}

/// What this extension does: an answer for Null, `{"text": …}`, `{"message": …}` or
/// `{"error": …}`.
fn run(request: Request) -> Value {
    let text = request.text;
    let decoded = |bytes: Option<Vec<u8>>, what: &str| match bytes.map(String::from_utf8) {
        Some(Ok(text)) => json!({ "text": text }),
        Some(Err(_)) => json!({ "error": format!("that {what} isn't text once decoded") }),
        None => json!({ "error": format!("that isn't {what}") }),
    };
    match request.command.as_str() {
        "base64-encode" => json!({ "text": base64_encode(text.as_bytes()) }),
        "base64-decode" => decoded(base64_decode(text.trim()), "Base64"),
        "url-encode" => json!({ "text": url_encode(&text) }),
        "url-decode" => decoded(url_decode(&text), "URL encoding"),
        other => json!({ "error": format!("no command called {other}") }),
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut n, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        // URL-safe Base64 too (- and _).
        let value = match c {
            b'-' => 62,
            b'_' => 63,
            c => ALPHABET.iter().position(|a| *a == c)? as u32,
        };
        n = n << 6 | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    Some(out)
}

fn url_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn url_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    Some(out)
}

// ---------- What every extension needs: Null's side of it (copy as it is) ----------

/// Room for the request Null writes.
#[unsafe(no_mangle)]
pub extern "C" fn null_alloc(len: i32) -> i32 {
    let mut room = Vec::<u8>::with_capacity(len as usize);
    let at = room.as_mut_ptr();
    std::mem::forget(room);
    at as i32
}

/// Runs the request at `at` (`len` bytes of JSON): where the answer is, `at << 32 | len`.
#[unsafe(no_mangle)]
pub extern "C" fn null_run(at: i32, len: i32) -> i64 {
    // SAFETY: Null wrote `len` bytes where `null_alloc(len)` said.
    let bytes = unsafe { Vec::from_raw_parts(at as *mut u8, len as usize, len as usize) };
    let answer = match serde_json::from_slice(&bytes) {
        Ok(request) => run(request),
        Err(e) => json!({ "error": e.to_string() }),
    };
    // Kept: each run has a memory of its own, gone once Null has read the answer.
    let answer: &'static [u8] = serde_json::to_vec(&answer).unwrap_or_default().leak();
    (answer.as_ptr() as i64) << 32 | answer.len() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_both_ways() {
        for text in ["", "f", "fo", "foo", "foob", "fooba", "foobar", "héllo"] {
            let encoded = base64_encode(text.as_bytes());
            assert_eq!(base64_decode(&encoded).unwrap(), text.as_bytes(), "{encoded}");
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert!(base64_decode("not base64!").is_none());
    }

    #[test]
    fn url_both_ways() {
        assert_eq!(url_encode("a b&c=é"), "a%20b%26c%3D%C3%A9");
        assert_eq!(url_decode("a%20b+c%C3%A9").unwrap(), "a b cé".as_bytes());
        assert!(url_decode("%zz").is_none());
    }
}
