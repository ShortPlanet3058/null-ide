//! A web page as it shows in a browser, kept up to date: the folder it's in served on this
//! computer only (127.0.0.1, under a path nobody else knows), each page given a few lines
//! that reload it when one of the files it loaded changes (saved in Null or anywhere else).
//!
//! The browser does the drawing: the page's own CSS and JavaScript run as they will for
//! the people who visit it, which no drawing of Null's own could promise.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// A folder being served, while this lives (dropped: the server stops).
pub struct LivePreview {
    pub root: PathBuf,
    port: u16,
    secret: String,
    shared: Arc<Shared>,
}

struct Shared {
    stop: AtomicBool,
    /// Saves in Null (a server's files aren't looked at for changes): each one counts.
    saves: AtomicU64,
    /// The files pages loaded, and when each was last changed then.
    served: Mutex<Vec<(PathBuf, Option<SystemTime>)>>,
    /// Changes seen in those so far.
    changes: AtomicU64,
}

impl LivePreview {
    /// Serves `root` on a free port of this computer's own address.
    pub fn start(root: PathBuf) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let secret = secret();
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            saves: AtomicU64::new(0),
            served: Mutex::default(),
            changes: AtomicU64::new(0),
        });
        let (root_c, secret_c, shared_c) = (root.clone(), secret.clone(), shared.clone());
        std::thread::Builder::new().name("live-preview".into()).spawn(move || {
            for stream in listener.incoming() {
                if shared_c.stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let (root, secret, shared) = (root_c.clone(), secret_c.clone(), shared_c.clone());
                std::thread::spawn(move || answer(stream, &root, &secret, port, &shared));
            }
        })?;
        Ok(LivePreview { root, port, secret, shared })
    }

    /// The address of `file` (inside the root) as served.
    pub fn url_of(&self, file: &Path) -> Option<String> {
        let relative = file.strip_prefix(&self.root).ok()?;
        let parts: Vec<String> = relative
            .components()
            .filter_map(|c| match c {
                Component::Normal(part) => Some(url_escape(&part.to_string_lossy())),
                _ => None,
            })
            .collect();
        Some(format!("http://127.0.0.1:{}/{}/{}", self.port, self.secret, parts.join("/")))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// A file saved in Null: pages showing what's under the root load again.
    pub fn saved(&self, path: &Path) {
        if path.starts_with(&self.root) {
            self.shared.saves.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Drop for LivePreview {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // (The listener waits for one more connection to notice.)
        TcpStream::connect(("127.0.0.1", self.port)).ok();
    }
}

/// What makes the address unguessable to other pages in the browser: 128 random bits.
fn secret() -> String {
    let mut bytes = [0u8; 16];
    getrandom(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn getrandom(bytes: &mut [u8]) {
    use ring::rand::SecureRandom;
    if ring::rand::SystemRandom::new().fill(bytes).is_err() {
        // (Never on a working system; the time is better than zeros.)
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (now >> ((i % 16) * 8)) as u8;
        }
    }
}

fn url_escape(part: &str) -> String {
    let mut out = String::new();
    for byte in part.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn url_unescape(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The file a request's path names, inside `root`: None for anything that would leave it.
pub(crate) fn file_for(root: &Path, path: &str) -> Option<PathBuf> {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let mut file = root.to_path_buf();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let part = url_unescape(part)?;
        if part == "." || part == ".." || part.contains(['/', '\\']) || part.contains(':') {
            return None;
        }
        file.push(part);
    }
    Some(file)
}

/// What the page is told to run, last in its HTML: asks every half second whether what
/// it loaded changed, and loads again when it did.
const RELOAD: &str = r#"<script>(function(){var v=null;function ask(){fetch("__null/changed",{cache:"no-store"}).then(function(r){return r.text()}).then(function(t){if(v!==null&&t!==v){location.reload()}v=t}).catch(function(){}).then(function(){setTimeout(ask,500)})}ask()})();</script>"#;

fn answer(mut stream: TcpStream, root: &Path, secret: &str, port: u16, shared: &Shared) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    // The headers: only the host matters (a page on another name pointed at this address
    // can't reach it).
    let mut host = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("host")
        {
            host = value.trim().to_string();
        }
    }
    let mut parts = first.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let host_ok = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    let prefix = format!("/{secret}/");
    let Some(rest) = target.strip_prefix(&prefix).filter(|_| host_ok && matches!(method, "GET" | "HEAD")) else {
        return reply(&mut stream, "404 Not Found", "text/plain", b"Not here.", method == "HEAD");
    };
    // Asked by the page: what it loaded, as changed so far.
    if rest.ends_with("__null/changed") {
        let changed = changed(shared).to_string();
        return reply(&mut stream, "200 OK", "text/plain", changed.as_bytes(), false);
    }
    let Some(mut file) = file_for(root, rest) else {
        return reply(&mut stream, "404 Not Found", "text/plain", b"Not here.", method == "HEAD");
    };
    if crate::project_fs::is_dir(&file) {
        if !rest.is_empty() && !rest.ends_with('/') {
            // (So the page's own relative links resolve inside the folder.)
            let location = format!("{prefix}{rest}/");
            let head =
                format!("HTTP/1.1 301 Moved\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(head.as_bytes()).ok();
            return;
        }
        file.push("index.html");
    }
    let Ok(mut bytes) = crate::project_fs::read(&file) else {
        return reply(&mut stream, "404 Not Found", "text/plain", b"No such file.", method == "HEAD");
    };
    let kind = content_type(&file);
    {
        let mut served = shared.served.lock().unwrap_or_else(|e| e.into_inner());
        if !served.iter().any(|(p, _)| *p == file) {
            let when = modified(&file);
            served.push((file.clone(), when));
        }
    }
    if kind.starts_with("text/html") {
        bytes = with_reload(bytes);
    }
    reply(&mut stream, "200 OK", kind, &bytes, method == "HEAD");
}

/// The page with the reloading script added, at the end of its body (or its end).
pub(crate) fn with_reload(bytes: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(&bytes);
    let at = text.to_lowercase().rfind("</body>").unwrap_or(text.len());
    let mut page = text[..at].to_string();
    page.push_str(RELOAD);
    page.push_str(&text[at..]);
    page.into_bytes()
}

fn modified(file: &Path) -> Option<SystemTime> {
    if crate::remote::of(file).is_some() {
        return None;
    }
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// A number that goes up when a file pages loaded changes.
fn changed(shared: &Shared) -> u64 {
    let mut served = shared.served.lock().unwrap_or_else(|e| e.into_inner());
    let mut changes = 0;
    for (file, then) in served.iter_mut() {
        let now = modified(file);
        if now != *then {
            changes += 1;
            *then = now;
        }
    }
    drop(served);
    shared.changes.fetch_add(changes, Ordering::Relaxed) + changes + shared.saves.load(Ordering::Relaxed)
}

fn reply(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8], head_only: bool) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if stream.write_all(head.as_bytes()).is_ok() && !head_only {
        stream.write_all(body).ok();
    }
    stream.flush().ok();
    // Done sending, said before closing (Windows otherwise may reset the connection
    // while the answer is still being read).
    stream.shutdown(std::net::Shutdown::Write).ok();
    // (What's left of the request isn't read: the connection closes.)
    let mut rest = [0u8; 1];
    stream.set_nonblocking(true).ok();
    let _ = stream.read(&mut rest);
}

fn content_type(file: &Path) -> &'static str {
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" | "md" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_stay_inside_the_folder() {
        let root = Path::new("/site");
        assert_eq!(file_for(root, "css/a%20b.css?v=2"), Some(PathBuf::from("/site/css/a b.css")));
        assert_eq!(file_for(root, ""), Some(PathBuf::from("/site")));
        assert_eq!(file_for(root, "../etc/passwd"), None);
        assert_eq!(file_for(root, "a/%2e%2e/%2e%2e/x"), None);
        assert_eq!(file_for(root, "a%2Fb"), None);
        assert_eq!(file_for(root, "C:%5Cx"), None);
    }

    #[test]
    fn pages_get_the_reload_at_their_end() {
        let page = String::from_utf8(with_reload(b"<html><body><p>hi</p></body></html>".to_vec())).unwrap();
        assert!(page.ends_with("</script></body></html>"), "{page}");
        let bare = String::from_utf8(with_reload(b"<p>hi</p>".to_vec())).unwrap();
        assert!(bare.starts_with("<p>hi</p><script>"));
    }

    fn get(port: u16, path: &str, host: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        // (Windows can reset the connection as it closes: what arrived before is the answer.)
        let mut answer = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => answer.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset && !answer.is_empty() => break,
                Err(e) => panic!("{e}"),
            }
        }
        String::from_utf8(answer).unwrap()
    }

    #[test]
    fn serves_the_folder_and_says_when_it_changed() {
        let dir = crate::tools::test_dir("live-preview-serves");
        std::fs::create_dir_all(dir.join("css")).unwrap();
        std::fs::write(dir.join("index.html"), "<body>hello</body>").unwrap();
        std::fs::write(dir.join("css/site.css"), "body{}").unwrap();
        let live = LivePreview::start(dir.clone()).unwrap();
        let url = live.url_of(&dir.join("index.html")).unwrap();
        let path = url.split_once(&format!("{}", live.port())).unwrap().1.to_string();
        let host = format!("127.0.0.1:{}", live.port());
        let page = get(live.port(), &path, &host);
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("hello") && page.contains("__null/changed"));
        // The folder itself: its index.
        let folder = path.trim_end_matches("index.html");
        assert!(get(live.port(), folder, &host).contains("hello"));
        // Not without the secret, nor from another name, nor outside.
        assert!(get(live.port(), "/index.html", &host).starts_with("HTTP/1.1 404"));
        assert!(get(live.port(), &path, &format!("evil.test:{}", live.port())).starts_with("HTTP/1.1 404"));
        assert!(get(live.port(), &path.replace("index.html", "../x"), &host).starts_with("HTTP/1.1 404"));
        // Saved: the number the page asks for moves.
        let changed = path.replace("index.html", "__null/changed");
        let body = |answer: String| answer.rsplit("\r\n\r\n").next().unwrap().to_string();
        let before = body(get(live.port(), &changed, &host));
        live.saved(&dir.join("css/site.css"));
        let after = body(get(live.port(), &changed, &host));
        assert_ne!(before, after);
        drop(live);
        std::fs::remove_dir_all(&dir).ok();
    }
}
