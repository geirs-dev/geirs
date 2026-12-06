//! JSON pointers in URI-fragment form (`#/a/b~1c`) and `$ref` parsing.

use serde_json::Value;

/// Escapes one pointer segment (`~` → `~0`, `/` → `~1`).
pub fn escape(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

/// Unescapes one pointer segment (`~1` → `/`, `~0` → `~`).
pub fn unescape(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

/// Appends a segment to a pointer: `child("#/a", "b/c")` is `#/a/b~1c`.
pub fn child(pointer: &str, segment: &str) -> String {
    format!("{pointer}/{}", escape(segment))
}

/// The unescaped segments of a pointer (`#/a/b~1c` → `["a", "b/c"]`).
pub fn segments(pointer: &str) -> Vec<String> {
    let body = pointer.strip_prefix('#').unwrap_or(pointer);
    if body.is_empty() {
        return Vec::new();
    }
    body.trim_start_matches('/')
        .split('/')
        .map(unescape)
        .collect()
}

/// The last unescaped segment of a pointer, if any.
pub fn last_segment(pointer: &str) -> Option<String> {
    segments(pointer).pop()
}

/// Looks a pointer up in a JSON value.
pub fn lookup<'a>(root: &'a Value, pointer: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in segments(pointer) {
        cur = match cur {
            Value::Object(m) => m.get(&seg)?,
            Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// Why a `$ref` cannot be followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefError {
    /// Points to another document (`other.yaml#/Foo`, `https://…`). Not
    /// supported in v1; a future resolver can load the target document here.
    External(String),
    /// Malformed fragment.
    Invalid(String),
}

/// Parses an internal `$ref` into a canonical pointer (`#/…`, percent-decoded,
/// segments re-escaped).
pub fn parse_ref(reference: &str) -> Result<String, RefError> {
    let Some(fragment) = reference.strip_prefix('#') else {
        return Err(RefError::External(reference.to_owned()));
    };
    let decoded = percent_decode(fragment)
        .ok_or_else(|| RefError::Invalid(format!("bad percent-encoding in `{reference}`")))?;
    if decoded.is_empty() {
        return Ok("#".to_owned());
    }
    if !decoded.starts_with('/') {
        return Err(RefError::Invalid(format!(
            "`{reference}` is not a JSON pointer (plain-name anchors are not supported)"
        )));
    }
    let mut out = String::from("#");
    for seg in decoded[1..].split('/') {
        if seg.contains('~') && !valid_tilde(seg) {
            return Err(RefError::Invalid(format!(
                "`{reference}` has an invalid `~` escape"
            )));
        }
        out.push('/');
        out.push_str(&escape(&unescape(seg)));
    }
    Ok(out)
}

/// Where a `$ref` points, before any file is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefTarget {
    /// `#/a/b`: a pointer into the same document (canonical `#/…` form).
    Internal(String),
    /// `other.yaml#/a/b`: a relative file path (percent-decoded, never
    /// absolute) and a canonical fragment pointer (`#` when there is none).
    File { path: String, fragment: String },
    /// A URI with a scheme (`https://…`) or a network-path (`//host/…`).
    Url(String),
}

/// Parses a `$ref` URI reference into a [`RefTarget`].
///
/// An absolute path (`/etc/x.yaml`) is [`RefError::External`]; a NUL byte, a
/// backslash, a `?query` or bad percent-encoding is [`RefError::Invalid`].
/// [`parse_ref`] is unchanged and still treats every non-`#` reference as
/// external.
pub fn parse_uri_ref(reference: &str) -> Result<RefTarget, RefError> {
    if reference.starts_with('#') {
        return parse_ref(reference).map(RefTarget::Internal);
    }
    if reference.starts_with("//") || has_scheme(reference) {
        return Ok(RefTarget::Url(reference.to_owned()));
    }
    let (path, fragment) = match reference.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (reference, None),
    };
    if path.contains('?') {
        return Err(RefError::Invalid(format!(
            "`{reference}` has a query string; only plain file paths are supported"
        )));
    }
    let decoded = percent_decode(path)
        .ok_or_else(|| RefError::Invalid(format!("bad percent-encoding in `{reference}`")))?;
    if decoded.contains('\0') || decoded.contains('\\') {
        return Err(RefError::Invalid(format!(
            "`{reference}` has a NUL or backslash in its path"
        )));
    }
    if decoded.starts_with('/') {
        return Err(RefError::External(reference.to_owned()));
    }
    let fragment = match fragment {
        Some(f) => parse_ref(&format!("#{f}"))?,
        None => "#".to_owned(),
    };
    Ok(RefTarget::File {
        path: decoded,
        fragment,
    })
}

fn has_scheme(r: &str) -> bool {
    let Some(colon) = r.find(':') else {
        return false;
    };
    let head = &r[..colon];
    let mut chars = head.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !head.contains('/')
}

fn valid_tilde(seg: &str) -> bool {
    let b = seg.as_bytes();
    b.iter()
        .enumerate()
        .all(|(i, &c)| c != b'~' || matches!(b.get(i + 1), Some(b'0' | b'1')))
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_round_trips() {
        assert_eq!(child("#/paths", "/a/{id}"), "#/paths/~1a~1{id}");
        assert_eq!(
            segments("#/paths/~1a~1{id}/get"),
            ["paths", "/a/{id}", "get"]
        );
        assert_eq!(segments("#/a~0b"), ["a~b"]);
        assert_eq!(segments("#"), Vec::<String>::new());
    }

    #[test]
    fn refs() {
        assert_eq!(
            parse_ref("#/components/schemas/Foo").unwrap(),
            "#/components/schemas/Foo"
        );
        assert_eq!(parse_ref("#/paths/~1a%7Bid%7D").unwrap(), "#/paths/~1a{id}");
        assert_eq!(parse_ref("#/a~0~1").unwrap(), "#/a~0~1");
        assert!(matches!(
            parse_ref("other.yaml#/Foo"),
            Err(RefError::External(_))
        ));
        assert!(matches!(parse_ref("#Foo"), Err(RefError::Invalid(_))));
        assert!(matches!(parse_ref("#/a~2"), Err(RefError::Invalid(_))));
    }

    #[test]
    fn uri_refs() {
        assert_eq!(
            parse_uri_ref("#/a/b").unwrap(),
            RefTarget::Internal("#/a/b".into())
        );
        assert_eq!(
            parse_uri_ref("a/with%20space.yaml#/X~1Y").unwrap(),
            RefTarget::File {
                path: "a/with space.yaml".into(),
                fragment: "#/X~1Y".into()
            }
        );
        assert_eq!(
            parse_uri_ref("../b.json").unwrap(),
            RefTarget::File {
                path: "../b.json".into(),
                fragment: "#".into()
            }
        );
        assert!(matches!(
            parse_uri_ref("https://x.dev/a.yaml#/A"),
            Ok(RefTarget::Url(_))
        ));
        assert!(matches!(
            parse_uri_ref("//host/a.yaml"),
            Ok(RefTarget::Url(_))
        ));
        assert!(matches!(parse_uri_ref("C:/a.yaml"), Ok(RefTarget::Url(_))));
        assert!(matches!(
            parse_uri_ref("/etc/a.yaml"),
            Err(RefError::External(_))
        ));
        assert!(matches!(
            parse_uri_ref("a.yaml?x=1"),
            Err(RefError::Invalid(_))
        ));
        assert!(matches!(
            parse_uri_ref("a%00.yaml"),
            Err(RefError::Invalid(_))
        ));
        assert!(matches!(
            parse_uri_ref("a.yaml#Foo"),
            Err(RefError::Invalid(_))
        ));
        assert!(matches!(
            parse_uri_ref("a%zz.yaml"),
            Err(RefError::Invalid(_))
        ));
    }

    #[test]
    fn lookup_works() {
        let v = serde_json::json!({"a": {"b/c": [1, {"d~": 2}]}});
        assert_eq!(lookup(&v, "#/a/b~1c/1/d~0"), Some(&serde_json::json!(2)));
        assert_eq!(lookup(&v, "#/a/x"), None);
    }
}
