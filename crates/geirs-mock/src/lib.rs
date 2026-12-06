//! `geirs-mock`: serves conformance scenarios and records mismatches.
//!
//! Protocol (what every language's conformance runner does, per scenario):
//!
//! 1. `POST /__geirs/arm` with `{"scenario": "<spec>/<name>"}` → `204`
//!    (`404` for an unknown id). Arming resets the report.
//! 2. Call the generated client with base URL = the mock's root
//!    (`http://127.0.0.1:<port>`). The mock compares the request with the
//!    scenario's `request` and answers with its `response`, mismatch or not.
//! 3. `GET /__geirs/report` → `{"scenario", "requests", "mismatches": [..]}`.
//!    The scenario passes when `requests == 1`, `mismatches` is empty and
//!    the client returned what `expect` says.
//!
//! `GET /__geirs/scenarios` lists every loaded id. A request while nothing
//! is armed gets a `500` and is reported as a mismatch.
//!
//! Comparison rules (also in `docs/conformance.md`): method exactly; path
//! segment by segment after percent-decoding; query and form pairs grouped
//! by key (order kept within a key); only the listed headers and cookies;
//! JSON bodies semantically (key order ignored, numbers by value); text and
//! bytes exactly; multipart parts grouped by name (order kept within a
//! name), with `file_name`/`content_type` checked when given.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use futures_util::StreamExt;
use geirs_testkit::roundtrip::json_equal;
use geirs_testkit::scenario::{
    Body, CannedResponse, ExpectedRequest, PartValue, Scenario, ScenarioFile,
};
use serde::{Deserialize, Serialize};

/// The largest request body the mock reads.
pub const MAX_BODY: usize = 64 * 1024 * 1024;

/// Scenarios plus the state of the armed one.
#[derive(Debug, Default)]
pub struct Mock {
    scenarios: BTreeMap<String, Scenario>,
    state: Mutex<MockState>,
}

#[derive(Debug, Default)]
struct MockState {
    armed: Option<String>,
    requests: usize,
    mismatches: Vec<String>,
}

/// `GET /__geirs/report`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// The armed scenario id, if any.
    pub scenario: Option<String>,
    /// Requests received since it was armed.
    pub requests: usize,
    /// Differences between expected and received requests.
    pub mismatches: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Arm {
    scenario: String,
}

impl Mock {
    /// A mock serving these files; ids are `<spec>/<name>`.
    pub fn new(files: &[ScenarioFile]) -> Self {
        let mut scenarios = BTreeMap::new();
        for f in files {
            for s in &f.scenarios {
                scenarios.insert(format!("{}/{}", f.spec, s.name), s.clone());
            }
        }
        Self {
            scenarios,
            state: Mutex::new(MockState::default()),
        }
    }

    pub fn ids(&self) -> Vec<String> {
        self.scenarios.keys().cloned().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MockState> {
        // A panic while holding the lock cannot leave the state invalid.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The axum router of a mock.
pub fn router(mock: Arc<Mock>) -> Router {
    Router::new()
        .route("/__geirs/scenarios", get(list))
        .route("/__geirs/arm", post(arm))
        .route("/__geirs/report", get(report))
        .fallback(handle)
        .with_state(mock)
}

async fn list(State(mock): State<Arc<Mock>>) -> impl IntoResponse {
    axum::Json(mock.ids())
}

async fn arm(State(mock): State<Arc<Mock>>, body: Bytes) -> Response {
    let Ok(arm) = serde_json::from_slice::<Arm>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            "expected {\"scenario\": \"<spec>/<name>\"}",
        )
            .into_response();
    };
    if !mock.scenarios.contains_key(&arm.scenario) {
        return (
            StatusCode::NOT_FOUND,
            format!("unknown scenario `{}`", arm.scenario),
        )
            .into_response();
    }
    let mut st = mock.lock();
    *st = MockState {
        armed: Some(arm.scenario),
        ..MockState::default()
    };
    StatusCode::NO_CONTENT.into_response()
}

async fn report(State(mock): State<Arc<Mock>>) -> impl IntoResponse {
    let st = mock.lock();
    axum::Json(Report {
        scenario: st.armed.clone(),
        requests: st.requests,
        mismatches: st.mismatches.clone(),
    })
}

async fn handle(State(mock): State<Arc<Mock>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, MAX_BODY)
        .await
        .unwrap_or_default();
    let armed = {
        let mut st = mock.lock();
        st.requests += 1;
        st.armed.clone()
    };
    let Some(id) = armed else {
        mock.lock().mismatches.push(format!(
            "{} {}: no scenario is armed",
            parts.method, parts.uri
        ));
        return (StatusCode::INTERNAL_SERVER_ERROR, "no scenario armed").into_response();
    };
    let Some(scenario) = mock.scenarios.get(&id) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut mismatches = compare(&scenario.request, &parts, &bytes).await;
    {
        let mut st = mock.lock();
        if st.requests > 1 {
            mismatches.insert(0, format!("unexpected request #{}", st.requests));
        }
        st.mismatches.extend(mismatches);
    }
    canned(&scenario.response)
}

fn decode_b64(s: &str) -> Vec<u8> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(clean)
        .unwrap_or_default()
}

fn canned(r: &CannedResponse) -> Response {
    let status = StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let (default_ct, body): (&str, Vec<u8>) = match &r.body {
        None => ("", Vec::new()),
        Some(Body::Json(v)) => ("application/json", v.to_string().into_bytes()),
        Some(Body::Text(t)) => ("text/plain; charset=utf-8", t.clone().into_bytes()),
        Some(Body::BytesBase64(b)) => ("application/octet-stream", decode_b64(b)),
        Some(Body::Form(pairs)) => (
            "application/x-www-form-urlencoded",
            form_urlencoded::Serializer::new(String::new())
                .extend_pairs(pairs)
                .finish()
                .into_bytes(),
        ),
        Some(Body::Multipart(_) | Body::Events(_) | Body::Lines(_)) => (
            "text/plain",
            b"this body kind is not served (streams are served as `text`)".to_vec(),
        ),
    };
    let mut headers = HeaderMap::new();
    for (k, v) in &r.headers {
        if let (Ok(k), Ok(v)) = (HeaderName::try_from(k.as_str()), HeaderValue::from_str(v)) {
            headers.insert(k, v);
        }
    }
    if !default_ct.is_empty() && !headers.contains_key("content-type") {
        headers.insert("content-type", HeaderValue::from_static(default_ct));
    }
    if r.abort {
        // The body in pieces, then an error instead of the final chunk: hyper
        // drops the connection, and the client's read fails.
        let n = r.chunk_size.filter(|n| *n > 0).unwrap_or(body.len().max(1));
        let mut items: Vec<Result<Bytes, std::io::Error>> = body
            .chunks(n)
            .map(|c| Ok(Bytes::copy_from_slice(c)))
            .collect();
        items.push(Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            "geirs-mock: scenario aborts the response",
        )));
        let stream = futures_util::stream::iter(items).then(|b| async move {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            b
        });
        return (status, headers, axum::body::Body::from_stream(stream)).into_response();
    }
    match r.chunk_size {
        Some(n) if n > 0 && !body.is_empty() => {
            // One write per piece, a pause in between: the client sees each
            // piece on its own (lines and UTF-8 characters split anywhere).
            let pieces: Vec<Bytes> = body.chunks(n).map(Bytes::copy_from_slice).collect();
            let stream = futures_util::stream::iter(pieces).then(|b| async move {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                Ok::<_, Infallible>(b)
            });
            (status, headers, axum::body::Body::from_stream(stream)).into_response()
        }
        _ => (status, headers, body).into_response(),
    }
}

fn decode_segment(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

fn group(pairs: impl IntoIterator<Item = (String, String)>) -> BTreeMap<String, Vec<String>> {
    let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (k, v) in pairs {
        m.entry(k).or_default().push(v);
    }
    m
}

fn compare_pairs(
    what: &str,
    expected: &[(String, String)],
    actual: Vec<(String, String)>,
) -> Vec<String> {
    let want = group(expected.iter().cloned());
    let got = group(actual);
    let mut out = Vec::new();
    for (k, v) in &want {
        match got.get(k) {
            None => out.push(format!("{what} `{k}` missing (expected {v:?})")),
            Some(g) if g != v => out.push(format!("{what} `{k}` is {g:?}, expected {v:?}")),
            Some(_) => {}
        }
    }
    for (k, v) in &got {
        if !want.contains_key(k) {
            out.push(format!("unexpected {what} `{k}` = {v:?}"));
        }
    }
    out
}

fn content_type(headers: &HeaderMap) -> String {
    headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn essence(ct: &str) -> String {
    ct.split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Every difference between the expected request and the received one.
pub async fn compare(
    expected: &ExpectedRequest,
    parts: &axum::http::request::Parts,
    body: &[u8],
) -> Vec<String> {
    let mut out = Vec::new();
    if !parts.method.as_str().eq_ignore_ascii_case(&expected.method) {
        out.push(format!(
            "method is {}, expected {}",
            parts.method, expected.method
        ));
    }
    let got_path: Vec<String> = parts.uri.path().split('/').map(decode_segment).collect();
    let want_path: Vec<String> = expected.path.split('/').map(decode_segment).collect();
    if got_path != want_path {
        out.push(format!(
            "path is `{}`, expected `{}`",
            parts.uri.path(),
            expected.path
        ));
    }
    let query: Vec<(String, String)> =
        form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
    out.extend(compare_pairs("query parameter", &expected.query, query));
    for (k, v) in &expected.headers {
        let got: Vec<&str> = parts
            .headers
            .get_all(k.as_str())
            .iter()
            .filter_map(|h| h.to_str().ok())
            .collect();
        if got.is_empty() {
            out.push(format!("header `{k}` missing (expected {v:?})"));
        } else if !got.iter().any(|g| g == v) {
            out.push(format!("header `{k}` is {got:?}, expected {v:?}"));
        }
    }
    if !expected.cookies.is_empty() {
        let mut jar = BTreeMap::new();
        for h in parts.headers.get_all("cookie") {
            for c in h.to_str().unwrap_or_default().split(';') {
                if let Some((k, v)) = c.trim().split_once('=') {
                    jar.insert(k.to_owned(), v.to_owned());
                }
            }
        }
        for (k, v) in &expected.cookies {
            match jar.get(k) {
                None => out.push(format!("cookie `{k}` missing (expected {v:?})")),
                Some(g) if g != v => out.push(format!("cookie `{k}` is {g:?}, expected {v:?}")),
                Some(_) => {}
            }
        }
    }
    out.extend(compare_body(expected.body.as_ref(), &parts.headers, body).await);
    out
}

async fn compare_body(expected: Option<&Body>, headers: &HeaderMap, body: &[u8]) -> Vec<String> {
    let ct = content_type(headers);
    let mut out = Vec::new();
    match expected {
        None => {
            if !body.is_empty() {
                out.push(format!("unexpected request body ({} bytes)", body.len()));
            }
        }
        Some(Body::Json(want)) => {
            if !essence(&ct).contains("json") {
                out.push(format!("content type is `{ct}`, expected JSON"));
            }
            match serde_json::from_slice::<serde_json::Value>(body) {
                Ok(got) if json_equal(&got, want) => {}
                Ok(got) => out.push(format!("JSON body is {got}, expected {want}")),
                Err(e) => out.push(format!("body is not JSON: {e}")),
            }
        }
        Some(Body::Text(want)) => {
            let got = String::from_utf8_lossy(body);
            if got != *want {
                out.push(format!("text body is {got:?}, expected {want:?}"));
            }
        }
        Some(Body::BytesBase64(want)) => {
            let want = decode_b64(want);
            if body != want.as_slice() {
                out.push(format!(
                    "body bytes differ ({} bytes, expected {})",
                    body.len(),
                    want.len()
                ));
            }
        }
        Some(Body::Form(want)) => {
            if essence(&ct) != "application/x-www-form-urlencoded" {
                out.push(format!(
                    "content type is `{ct}`, expected application/x-www-form-urlencoded"
                ));
            }
            let got = form_urlencoded::parse(body)
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            out.extend(compare_pairs("form field", want, got));
        }
        Some(Body::Events(_) | Body::Lines(_)) => {
            out.push("`events`/`lines` are not request bodies".to_owned());
        }
        Some(Body::Multipart(want)) => match parse_multipart(&ct, body).await {
            Err(e) => out.push(format!("body is not multipart/form-data: {e}")),
            Ok(got) => {
                let mut by_name: BTreeMap<&str, Vec<&ReceivedPart>> = BTreeMap::new();
                for p in &got {
                    by_name.entry(p.name.as_str()).or_default().push(p);
                }
                let mut used: BTreeMap<&str, usize> = BTreeMap::new();
                for w in want {
                    let i = used.entry(w.name.as_str()).or_default();
                    let Some(g) = by_name.get(w.name.as_str()).and_then(|v| v.get(*i)) else {
                        out.push(format!("multipart part `{}` #{} missing", w.name, *i + 1));
                        continue;
                    };
                    *i += 1;
                    let at = format!("multipart part `{}`", w.name);
                    match &w.value {
                        PartValue::Text(t) => {
                            if g.data != t.as_bytes() {
                                out.push(format!(
                                    "{at} is {:?}, expected {t:?}",
                                    String::from_utf8_lossy(&g.data)
                                ));
                            }
                        }
                        PartValue::Json(j) => {
                            match serde_json::from_slice::<serde_json::Value>(&g.data) {
                                Ok(v) if json_equal(&v, j) => {}
                                Ok(v) => out.push(format!("{at} is {v}, expected {j}")),
                                Err(e) => out.push(format!("{at} is not JSON: {e}")),
                            }
                        }
                        PartValue::BytesBase64(b) => {
                            if g.data != decode_b64(b) {
                                out.push(format!("{at}: bytes differ"));
                            }
                        }
                    }
                    if let Some(f) = &w.file_name
                        && g.file_name.as_deref() != Some(f.as_str())
                    {
                        out.push(format!(
                            "{at} file name is {:?}, expected {f:?}",
                            g.file_name
                        ));
                    }
                    if let Some(c) = &w.content_type
                        && g.content_type.as_deref().map(essence) != Some(essence(c))
                    {
                        out.push(format!(
                            "{at} content type is {:?}, expected {c:?}",
                            g.content_type
                        ));
                    }
                }
                for (name, parts) in &by_name {
                    let expected = used.get(name).copied().unwrap_or(0);
                    if parts.len() > expected {
                        out.push(format!(
                            "unexpected multipart part `{name}` ({} sent, {expected} expected)",
                            parts.len()
                        ));
                    }
                }
            }
        },
    }
    out
}

/// One received multipart part.
#[derive(Debug, Clone)]
pub struct ReceivedPart {
    pub name: String,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

async fn parse_multipart(content_type: &str, body: &[u8]) -> Result<Vec<ReceivedPart>, String> {
    let boundary = multer::parse_boundary(content_type).map_err(|e| e.to_string())?;
    let data = Bytes::copy_from_slice(body);
    let stream = futures_util::stream::once(async move { Ok::<_, Infallible>(data) });
    let mut mp = multer::Multipart::new(stream, boundary);
    let mut parts = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|e| e.to_string())? {
        let name = field.name().unwrap_or_default().to_owned();
        let file_name = field.file_name().map(str::to_owned);
        let content_type = field.content_type().map(ToString::to_string);
        let data = field.bytes().await.map_err(|e| e.to_string())?.to_vec();
        parts.push(ReceivedPart {
            name,
            file_name,
            content_type,
            data,
        });
    }
    Ok(parts)
}
