//! Serves the NDJSON protocol as a real subprocess and verifies the request
//! line length bound returns a structured error instead of buffering
//! unbounded input.

use std::io::{Read, Write};
use std::process::{Command, Stdio};

#[test]
fn oversized_request_line_returns_a_structured_error() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_moni"))
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn moni serve");

    // Just over the 16 MiB bound, with no newline inside the payload.
    let oversized = vec![b'a'; 16 * 1024 * 1024 + 16];
    {
        let stdin = child.stdin.as_mut().expect("stdin piped");
        stdin.write_all(&oversized).expect("write oversized line");
        stdin.write_all(b"\n").expect("terminate the line");
    }
    drop(child.stdin.take());

    let mut stdout = child.stdout.take().expect("stdout piped");
    let mut output = String::new();
    stdout.read_to_string(&mut output).expect("read responses");
    let status = child.wait().expect("wait for serve");
    assert!(
        status.success(),
        "serve ends cleanly after the structured error"
    );

    let line = output
        .lines()
        .next()
        .filter(|line| !line.trim().is_empty())
        .expect("the error response is written");
    let response: serde_json::Value =
        serde_json::from_str(line).expect("the response is one JSON object");
    assert_eq!(
        response["error"]["code"], "request_too_large",
        "the oversized line is rejected with the structured code"
    );
}
