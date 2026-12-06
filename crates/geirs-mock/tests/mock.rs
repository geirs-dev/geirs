//! Drives the `geirs-mock` binary with a hand-written HTTP/1.1 client
//! (`std::net::TcpStream`): it serves the whole corpus, answers canned
//! responses, and reports mismatched requests.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

use geirs_mock::Report;

struct Server {
    child: Child,
    addr: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start() -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_geirs-mock"))
        .args(["--exit-on-stdin-close"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let addr = line
        .trim()
        .strip_prefix("geirs-mock listening on http://")
        .unwrap_or_else(|| panic!("unexpected first line {line:?}"))
        .to_owned();
    Server { child, addr }
}

struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// Sends `head` (request line + headers, CRLF-separated, without the final
/// blank line) and `body`; reads the whole response (`Connection: close`).
fn send(addr: &str, head: &str, body: &[u8]) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    let mut req = format!(
        "{head}\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    req.extend_from_slice(body);
    s.write_all(&req).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(": "))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.to_owned()))
        .collect();
    let mut body = raw[split + 4..].to_vec();
    // Chunked bodies (axum streams some): decode the simple case.
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut out = Vec::new();
        let mut rest = &body[..];
        loop {
            let nl = rest.windows(2).position(|w| w == b"\r\n").unwrap();
            let len = usize::from_str_radix(std::str::from_utf8(&rest[..nl]).unwrap(), 16).unwrap();
            if len == 0 {
                break;
            }
            out.extend_from_slice(&rest[nl + 2..nl + 2 + len]);
            rest = &rest[nl + 2 + len + 2..];
        }
        body = out;
    }
    Resp {
        status,
        headers,
        body,
    }
}

fn arm(addr: &str, id: &str) {
    let body = format!("{{\"scenario\": {id:?}}}");
    let r = send(
        addr,
        "POST /__geirs/arm HTTP/1.1\r\nContent-Type: application/json",
        body.as_bytes(),
    );
    assert_eq!(r.status, 204, "{}", String::from_utf8_lossy(&r.body));
}

fn report(addr: &str) -> Report {
    let r = send(addr, "GET /__geirs/report HTTP/1.1", b"");
    serde_json::from_slice(&r.body).unwrap()
}

const EVERY_STYLE: &str = "GET /items/7.json?verbose=2&tags=a&tags=b%20c&ids=1%7C2%7C3&q=a/b?c&filter%5Bcolor%5D=red&range%5Bgte%5D=2024-01-01&range%5Blte%5D=2024-12-31&labels=x&labels=y&attrs%5Benv%5D=prod&window%5Bfrom%5D=a&window%5Bto%5D=b HTTP/1.1\r\nX-Request-Id: 123e4567-e89b-12d3-a456-426614174000\r\nCookie: other=1; session=s1";

#[test]
fn serves_the_whole_corpus() {
    let server = start();
    let r = send(&server.addr, "GET /__geirs/scenarios HTTP/1.1", b"");
    let ids: Vec<String> = serde_json::from_slice(&r.body).unwrap();
    let files =
        geirs_testkit::scenario::load_dir(&geirs_testkit::scenario::scenarios_dir()).unwrap();
    let total: usize = files.iter().map(|(_, f)| f.scenarios.len()).sum();
    assert_eq!(ids.len(), total);
    assert!(ids.contains(&"acme/multipart_form_only_model".to_owned()));
    // Unknown ids are refused.
    let r = send(
        &server.addr,
        "POST /__geirs/arm HTTP/1.1",
        b"{\"scenario\": \"nope/x\"}",
    );
    assert_eq!(r.status, 404);
}

/// A response with `chunk_size` arrives in pieces of that size, each as its
/// own HTTP chunk (a stream client sees lines split across reads).
#[test]
fn chunk_size_serves_the_body_in_pieces() {
    let server = start();
    arm(&server.addr, "streaming/ndjson_lines");
    // `send` joins the chunks; read the raw frames instead.
    let mut s = TcpStream::connect(&server.addr).unwrap();
    s.write_all(
        format!(
            "GET /rows HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/x-ndjson\r\n\r\n",
            server.addr
        )
        .as_bytes(),
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let mut rest = &raw[split + 4..];
    let (mut sizes, mut body) = (Vec::new(), Vec::new());
    loop {
        let nl = rest.windows(2).position(|w| w == b"\r\n").unwrap();
        let len = usize::from_str_radix(std::str::from_utf8(&rest[..nl]).unwrap(), 16).unwrap();
        if len == 0 {
            break;
        }
        sizes.push(len);
        body.extend_from_slice(&rest[nl + 2..nl + 2 + len]);
        rest = &rest[nl + 2 + len + 2..];
    }
    assert_eq!(body, b"{\"n\": 1}\n\n{\"n\": 2}\r\n{\"n\": 3}");
    assert!(
        sizes.len() > 3 && sizes.iter().all(|n| *n <= 3),
        "{sizes:?}"
    );
    assert!(report(&server.addr).mismatches.is_empty());
}

#[test]
fn matching_request_gets_the_canned_response() {
    let server = start();
    arm(&server.addr, "params-styles/every_style");
    let r = send(&server.addr, EVERY_STYLE, b"");
    assert_eq!(r.status, 200);
    let rep = report(&server.addr);
    assert_eq!(rep.scenario.as_deref(), Some("params-styles/every_style"));
    assert_eq!(rep.requests, 1);
    assert!(rep.mismatches.is_empty(), "{:#?}", rep.mismatches);

    arm(&server.addr, "constraints/query_params");
    let r = send(
        &server.addr,
        "GET /search?limit=10&q=red+shoes HTTP/1.1",
        b"",
    );
    assert_eq!(r.status, 200);
    assert!(
        r.headers
            .iter()
            .any(|(k, v)| k == "content-type" && v == "application/json")
    );
    let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body["slug"], "red-shoes");
    assert!(report(&server.addr).mismatches.is_empty());
}

#[test]
fn mismatched_request_is_reported() {
    let server = start();
    arm(&server.addr, "params-styles/every_style");
    // Wrong path, a missing header, a wrong cookie, tags out of order, an extra parameter.
    let r = send(
        &server.addr,
        "GET /items/8.json?verbose=2&tags=b%20c&tags=a&ids=1%7C2%7C3&q=a/b?c&filter%5Bcolor%5D=red&range%5Bgte%5D=2024-01-01&range%5Blte%5D=2024-12-31&labels=x&labels=y&attrs%5Benv%5D=prod&window%5Bfrom%5D=a&window%5Bto%5D=b&extra=1 HTTP/1.1\r\nCookie: session=s2",
        b"",
    );
    // The canned response is still sent.
    assert_eq!(r.status, 200);
    let rep = report(&server.addr);
    let all = rep.mismatches.join("\n");
    assert!(all.contains("path is `/items/8.json`"), "{all}");
    assert!(all.contains("header `X-Request-Id` missing"), "{all}");
    assert!(all.contains("cookie `session` is \"s2\""), "{all}");
    assert!(all.contains("query parameter `tags`"), "{all}");
    assert!(all.contains("unexpected query parameter `extra`"), "{all}");
    assert_eq!(rep.mismatches.len(), 5, "{all}");

    // A second request for the same arming is reported too.
    send(&server.addr, EVERY_STYLE, b"");
    let rep = report(&server.addr);
    assert_eq!(rep.requests, 2);
    assert!(
        rep.mismatches
            .iter()
            .any(|m| m.contains("unexpected request #2"))
    );
}

#[test]
fn bodies_are_compared() {
    let server = start();
    // JSON: key order and number formatting do not matter; the read-only field must be absent.
    arm(
        &server.addr,
        "defaults-and-examples/json_body_without_read_only_field",
    );
    let r = send(
        &server.addr,
        "POST /things HTTP/1.1\r\nContent-Type: application/json",
        br#"{"secret": "s3", "tags": ["a"], "size": 3.0, "name": "box"}"#,
    );
    assert_eq!(r.status, 201);
    assert!(
        report(&server.addr).mismatches.is_empty(),
        "{:?}",
        report(&server.addr)
    );
    arm(
        &server.addr,
        "defaults-and-examples/json_body_without_read_only_field",
    );
    send(
        &server.addr,
        "POST /things HTTP/1.1\r\nContent-Type: application/json",
        br#"{"name": "box", "size": 3, "tags": ["a"], "secret": "s3", "version": 9}"#,
    );
    let rep = report(&server.addr);
    assert!(
        rep.mismatches.iter().any(|m| m.starts_with("JSON body is")),
        "{rep:?}"
    );

    // Multipart: parts by name, file name and content type checked.
    let boundary = "XyZ";
    let part = |name: &str, extra: &str, data: &[u8]| {
        let mut v = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{extra}\r\n\r\n"
        )
        .into_bytes();
        v.extend_from_slice(data);
        v.extend_from_slice(b"\r\n");
        v
    };
    let mut body = Vec::new();
    body.extend(part("name", "", b"archive"));
    body.extend(part(
        "file",
        "; filename=\"data.zip\"\r\nContent-Type: application/zip",
        b"PK\x03\x04",
    ));
    body.extend(part("dry_run", "", b"true"));
    body.extend(format!("--{boundary}--\r\n").into_bytes());
    let head =
        format!("POST /upload HTTP/1.1\r\nContent-Type: multipart/form-data; boundary={boundary}");
    arm(&server.addr, "multipart/file_and_text_parts");
    let r = send(&server.addr, &head, &body);
    assert_eq!(r.status, 204);
    assert!(
        report(&server.addr).mismatches.is_empty(),
        "{:?}",
        report(&server.addr)
    );

    let mut bad = Vec::new();
    bad.extend(part("file", "; filename=\"other.zip\"", b"PK\x03\x04"));
    bad.extend(part("name", "", b"archive"));
    bad.extend(part("name", "", b"again"));
    bad.extend(format!("--{boundary}--\r\n").into_bytes());
    arm(&server.addr, "multipart/file_and_text_parts");
    send(&server.addr, &head, &bad);
    let all = report(&server.addr).mismatches.join("\n");
    assert!(all.contains("file name is Some(\"other.zip\")"), "{all}");
    assert!(all.contains("content type is None"), "{all}");
    assert!(all.contains("part `dry_run` #1 missing"), "{all}");
    assert!(all.contains("unexpected multipart part `name`"), "{all}");
}

#[test]
fn requests_without_an_armed_scenario_fail() {
    let server = start();
    let r = send(&server.addr, "GET /anything HTTP/1.1", b"");
    assert_eq!(r.status, 500);
    assert!(report(&server.addr).mismatches[0].contains("no scenario is armed"));
}

/// Encodes a scenario's expected request the canonical way and checks the
/// mock finds no mismatch: every scenario in the corpus is self-consistent.
#[tokio::test]
async fn every_scenario_accepts_its_own_request() {
    use base64::Engine;
    use geirs_testkit::scenario::{Body, PartValue};
    let files =
        geirs_testkit::scenario::load_dir(&geirs_testkit::scenario::scenarios_dir()).unwrap();
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.decode(s).unwrap();
    let mut failures = Vec::new();
    for (_, f) in &files {
        for s in &f.scenarios {
            let r = &s.request;
            let mut uri = r.path.clone();
            if !r.query.is_empty() {
                uri.push('?');
                uri.push_str(
                    &form_urlencoded::Serializer::new(String::new())
                        .extend_pairs(&r.query)
                        .finish(),
                );
            }
            let mut b = axum::http::Request::builder()
                .method(r.method.as_str())
                .uri(uri);
            for (k, v) in &r.headers {
                b = b.header(k, v);
            }
            if !r.cookies.is_empty() {
                let c: Vec<String> = r.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
                b = b.header("cookie", c.join("; "));
            }
            let body: Vec<u8> = match &r.body {
                None => Vec::new(),
                Some(Body::Json(v)) => {
                    if !r
                        .headers
                        .keys()
                        .any(|k| k.eq_ignore_ascii_case("content-type"))
                    {
                        b = b.header("content-type", "application/json");
                    }
                    v.to_string().into_bytes()
                }
                Some(Body::Text(t)) => t.clone().into_bytes(),
                Some(Body::BytesBase64(x)) => b64(x),
                Some(Body::Events(_) | Body::Lines(_)) => {
                    failures.push(format!("{}: events/lines in a request", s.name));
                    Vec::new()
                }
                Some(Body::Form(pairs)) => {
                    if !r
                        .headers
                        .keys()
                        .any(|k| k.eq_ignore_ascii_case("content-type"))
                    {
                        b = b.header("content-type", "application/x-www-form-urlencoded");
                    }
                    form_urlencoded::Serializer::new(String::new())
                        .extend_pairs(pairs)
                        .finish()
                        .into_bytes()
                }
                Some(Body::Multipart(parts)) => {
                    b = b.header("content-type", "multipart/form-data; boundary=BND");
                    let mut out = Vec::new();
                    for p in parts {
                        let mut head = format!(
                            "--BND\r\nContent-Disposition: form-data; name=\"{}\"",
                            p.name
                        );
                        if let Some(f) = &p.file_name {
                            head.push_str(&format!("; filename=\"{f}\""));
                        }
                        let ct = p.content_type.clone().or(match &p.value {
                            PartValue::Json(_) => Some("application/json".into()),
                            _ => None,
                        });
                        if let Some(ct) = ct {
                            head.push_str(&format!("\r\nContent-Type: {ct}"));
                        }
                        head.push_str("\r\n\r\n");
                        out.extend(head.into_bytes());
                        out.extend(match &p.value {
                            PartValue::Text(t) => t.clone().into_bytes(),
                            PartValue::Json(j) => j.to_string().into_bytes(),
                            PartValue::BytesBase64(x) => b64(x),
                        });
                        out.extend(b"\r\n");
                    }
                    out.extend(b"--BND--\r\n");
                    out
                }
            };
            let (parts, ()) = b.body(()).unwrap().into_parts();
            let m = geirs_mock::compare(r, &parts, &body).await;
            if !m.is_empty() {
                failures.push(format!("{}/{}: {m:?}", f.spec, s.name));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A response with `abort` serves its pieces and then breaks the
/// connection: no terminating zero-length chunk arrives (a stream client
/// fails while reading), and the request still counts once.
#[test]
fn abort_breaks_the_connection_without_the_final_chunk() {
    let server = start();
    arm(&server.addr, "streaming/sse_connection_dropped");
    let mut s = TcpStream::connect(&server.addr).unwrap();
    s.write_all(
        format!(
            "GET /text HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: text/event-stream\r\n\r\n",
            server.addr
        )
        .as_bytes(),
    )
    .unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw); // a reset is as good as a close
    let text = String::from_utf8_lossy(&raw);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(text.contains("id: 1"), "{text}");
    assert!(
        !text.ends_with("0\r\n\r\n"),
        "the body was terminated: {text:?}"
    );
    let r = report(&server.addr);
    assert_eq!(r.requests, 1);
    assert!(r.mismatches.is_empty(), "{:?}", r.mismatches);
}
