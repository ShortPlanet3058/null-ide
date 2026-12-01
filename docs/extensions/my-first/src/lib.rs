use serde::Deserialize;
use serde_json::{Value, json};

/// What Null sends: the command's id and the selected text.
#[derive(Deserialize)]
struct Request {
    command: String,
    text: String,
}

/// What the extension does with it.
fn run(request: Request) -> Value {
    match request.command.as_str() {
        "bullets" => json!({ "text": bullets(&request.text) }),
        other => json!({ "error": format!("no command called {other}") }),
    }
}

/// Each line made a "- " item, or back to plain lines if they all are already.
fn bullets(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let all_bullets = lines.iter().filter(|l| !l.trim().is_empty()).all(|l| l.starts_with("- "));
    lines
        .iter()
        .map(|line| match (line.trim().is_empty(), all_bullets) {
            (true, _) => line.to_string(),
            (false, true) => line[2..].to_string(),
            (false, false) => format!("- {line}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------- Null's side of it: copy as it is ----------

#[unsafe(no_mangle)]
pub extern "C" fn null_alloc(len: i32) -> i32 {
    let mut room = Vec::<u8>::with_capacity(len as usize);
    let at = room.as_mut_ptr();
    std::mem::forget(room);
    at as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn null_run(at: i32, len: i32) -> i64 {
    let bytes = unsafe { Vec::from_raw_parts(at as *mut u8, len as usize, len as usize) };
    let answer = match serde_json::from_slice(&bytes) {
        Ok(request) => run(request),
        Err(e) => json!({ "error": e.to_string() }),
    };
    let answer: &'static [u8] = serde_json::to_vec(&answer).unwrap_or_default().leak();
    (answer.as_ptr() as i64) << 32 | answer.len() as i64
}
