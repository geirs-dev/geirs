//! Width-aware wrapping of a call or declaration: the one-line form when it
//! fits, else one part per line.
//!
//! The width rule is the one the Kotlin and Java generators have always
//! used: the one-line text (indent, opening, parts joined with `", "`,
//! closing) is measured in **bytes** (`str::len`), not characters, and fits
//! when it is `<= max_width`. Nothing else counts toward the width: the
//! wrapped form is never measured.

/// How the one-part-per-line form is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrapStyle<'a> {
    /// The full prefix of every part line (not relative to `indent`).
    pub part_indent: &'a str,
    /// `false`: every part ends with `,` and `close` is on its own line,
    /// prefixed with `indent` (Kotlin). `true`: the last part has `close`
    /// appended and no comma (the Java record header `…) {`).
    pub close_on_last: bool,
}

/// Joins `parts` into one line `indent + open + parts.join(", ") + close`
/// when it is at most `max_width` bytes (or when `parts` is empty), else
/// returns `indent + open`, one line per part, and the closing text (see
/// [`WrapStyle`]).
pub fn wrap_parts<S: AsRef<str>>(
    indent: &str,
    open: &str,
    parts: &[S],
    close: &str,
    max_width: usize,
    style: WrapStyle<'_>,
) -> Vec<String> {
    let joined = parts
        .iter()
        .map(AsRef::as_ref)
        .collect::<Vec<_>>()
        .join(", ");
    let one = format!("{indent}{open}{joined}{close}");
    if one.len() <= max_width || parts.is_empty() {
        return vec![one];
    }
    let mut out = vec![format!("{indent}{open}")];
    let last = parts.len() - 1;
    for (i, p) in parts.iter().enumerate() {
        let p = p.as_ref();
        if style.close_on_last && i == last {
            out.push(format!("{}{p}{close}", style.part_indent));
        } else {
            out.push(format!("{}{p},", style.part_indent));
        }
    }
    if !style.close_on_last {
        out.push(format!("{indent}{close}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: WrapStyle<'static> = WrapStyle {
        part_indent: "    ",
        close_on_last: false,
    };

    fn parts(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("p{i}")).collect()
    }

    #[test]
    fn exactly_at_the_limit_stays_on_one_line() {
        // "f(" + "p0, p1" + ")" = 9 bytes.
        let p = parts(2);
        assert_eq!(wrap_parts("", "f(", &p, ")", 9, K), vec!["f(p0, p1)"]);
    }

    #[test]
    fn one_over_the_limit_wraps() {
        let p = parts(2);
        assert_eq!(
            wrap_parts("", "f(", &p, ")", 8, K),
            vec!["f(", "    p0,", "    p1,", ")"]
        );
    }

    #[test]
    fn indent_counts_toward_the_width() {
        let p = parts(2);
        assert_eq!(wrap_parts("  ", "f(", &p, ")", 11, K).len(), 1);
        assert_eq!(
            wrap_parts(
                "  ",
                "f(",
                &p,
                ")",
                10,
                WrapStyle {
                    part_indent: "      ",
                    ..K
                }
            ),
            vec!["  f(", "      p0,", "      p1,", "  )"]
        );
    }

    #[test]
    fn width_is_measured_in_bytes() {
        // "é" is 2 bytes: "f(éé)" is 7 bytes but 5 chars.
        let p = vec!["éé".to_owned()];
        assert_eq!(wrap_parts("", "f(", &p, ")", 7, K).len(), 1);
        assert_eq!(wrap_parts("", "f(", &p, ")", 6, K).len(), 3);
    }

    #[test]
    fn empty_parts_never_wrap() {
        let p: Vec<String> = Vec::new();
        assert_eq!(wrap_parts("", "f(", &p, ")", 0, K), vec!["f()"]);
    }

    #[test]
    fn close_on_last_is_the_java_record_layout() {
        let j = WrapStyle {
            part_indent: "        ",
            close_on_last: true,
        };
        let p = parts(2);
        assert_eq!(
            wrap_parts("", "public record R(", &p, ") {", 20, j),
            vec!["public record R(", "        p0,", "        p1) {"]
        );
        // "public record R(p0, p1) {" is 25 bytes.
        assert_eq!(
            wrap_parts("", "public record R(", &p, ") {", 25, j).len(),
            1
        );
        assert_eq!(
            wrap_parts("", "public record R(", &p, ") {", 24, j).len(),
            3
        );
    }
}
