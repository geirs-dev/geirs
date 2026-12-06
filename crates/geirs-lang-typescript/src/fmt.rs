//! Width-aware layout of the few constructs the generator writes, so its
//! output is exactly what Biome (`biome.json`: 2 spaces, line width 100,
//! double quotes, trailing commas) writes: a statement goes on one line
//! when it fits, else its group breaks one item per line. The compile test
//! runs `biome format` on every generated package and expects no change.
//!
//! Generated code only uses shapes this module lays out: calls (with
//! nested calls and atoms as arguments), union types, import lists,
//! function signatures, and object literals written expanded.

/// Biome's `lineWidth`.
pub const WIDTH: usize = 100;

/// Width of `s` in columns (characters).
pub fn width(s: &str) -> usize {
    s.chars().count()
}

/// `n` levels of indentation.
pub fn pad(n: usize) -> String {
    "  ".repeat(n)
}

/// An expression: an atom (anything that is never broken: identifiers,
/// member accesses, literals, template literals) or a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Atom(String),
    Call {
        callee: String,
        args: Vec<Expr>,
    },
    /// An array literal (Biome "hugs" it as the last argument of a call).
    Array(Vec<Expr>),
    /// An object literal: `(key, value)` entries, a `None` key is a
    /// spread. `expanded` objects are written one property per line even
    /// when they would fit (Biome keeps an object expanded when its first
    /// property starts on a new line); others break only when too long.
    Object {
        entries: Vec<(Option<String>, Expr)>,
        expanded: bool,
    },
    /// `<expr> as <type>` (`{ … } as const`): laid out like `expr`.
    As(Box<Expr>, String),
}

impl Expr {
    pub fn atom(s: impl Into<String>) -> Self {
        Self::Atom(s.into())
    }

    pub fn call(callee: impl Into<String>, args: Vec<Expr>) -> Self {
        Self::Call {
            callee: callee.into(),
            args,
        }
    }

    /// An object literal (see [`Expr::Object`]).
    pub fn object(entries: Vec<(Option<String>, Expr)>, expanded: bool) -> Self {
        Self::Object { entries, expanded }
    }

    /// `<expr> as const`.
    pub fn as_const(expr: Expr) -> Self {
        Self::As(Box::new(expr), "const".to_owned())
    }

    /// `true` for an arrow function atom (`() => x`, `(v: T) => v`).
    fn is_arrow(&self) -> bool {
        matches!(self, Self::Atom(a) if a.starts_with('(') && a.contains(") => "))
    }

    /// Prettier's "function composition" arguments: two arrow functions,
    /// or an argument that is a call taking an arrow function. Such calls
    /// always break one argument per line.
    fn is_composition(args: &[Expr]) -> bool {
        if args.len() <= 1 {
            return false;
        }
        let mut arrows = 0;
        for a in args {
            if a.is_arrow() {
                arrows += 1;
                if arrows > 1 {
                    return true;
                }
            } else if let Self::Call { args: inner, .. } = a
                && inner.iter().any(Expr::is_arrow)
            {
                return true;
            }
        }
        false
    }

    /// `true` when the expression cannot be written on one line (it holds
    /// an expanded object, an always-breaking array or a composition).
    fn will_break(&self) -> bool {
        match self {
            Self::Atom(_) => false,
            Self::Call { args, .. } => {
                Self::is_composition(args) || args.iter().any(Expr::will_break)
            }
            Self::Array(items) => self.always_breaks() || items.iter().any(Expr::will_break),
            Self::Object { entries, expanded } => {
                (*expanded && !entries.is_empty()) || entries.iter().any(|(_, v)| v.will_break())
            }
            Self::As(inner, _) => inner.will_break(),
        }
    }

    /// An array or object literal with something in it (a huggable last
    /// argument).
    fn huggable(&self) -> bool {
        match self {
            Self::Array(items) => !items.is_empty(),
            Self::Object { entries, .. } => !entries.is_empty(),
            Self::As(inner, _) => inner.huggable(),
            _ => false,
        }
    }

    /// Biome (like Prettier) "hugs" a last argument that is an array
    /// literal: the other arguments stay on the first line and only the
    /// array breaks, when the penultimate argument is not an array too and
    /// the first line fits.
    fn hugs(&self, column: usize) -> bool {
        let Self::Call { callee, args } = self else {
            return false;
        };
        let Some(last) = args.last() else {
            return false;
        };
        if !last.huggable() {
            return false;
        }
        let open = if matches!(last, Self::Array(_)) {
            "["
        } else {
            "{"
        };
        let n = args.len();
        if n >= 2 && std::mem::discriminant(&args[n - 2]) == std::mem::discriminant(last) {
            return false;
        }
        if args[..n - 1].iter().any(Expr::will_break) {
            return false;
        }
        let head: Vec<String> = args[..n - 1].iter().map(Expr::flat).collect();
        let first = if head.is_empty() {
            format!("{callee}({open}")
        } else {
            format!("{callee}({}, {open}", head.join(", "))
        };
        column + width(&first) <= WIDTH
    }

    /// Biome (like Prettier) always breaks an array of two or more arrays
    /// that each hold more than one element.
    fn always_breaks(&self) -> bool {
        match self {
            Self::Array(items) => {
                items.len() > 1
                    && items
                        .iter()
                        .all(|i| matches!(i, Self::Array(inner) if inner.len() > 1))
            }
            _ => false,
        }
    }

    /// The expression on one line.
    pub fn flat(&self) -> String {
        match self {
            Self::Atom(s) => s.clone(),
            Self::Call { callee, args } => {
                let args: Vec<String> = args.iter().map(Expr::flat).collect();
                format!("{callee}({})", args.join(", "))
            }
            Self::Array(items) => {
                let items: Vec<String> = items.iter().map(Expr::flat).collect();
                format!("[{}]", items.join(", "))
            }
            Self::Object { entries, .. } if entries.is_empty() => "{}".to_owned(),
            Self::Object { entries, .. } => {
                let parts: Vec<String> = entries
                    .iter()
                    .map(|(k, v)| match k {
                        Some(k) => format!("{k}: {}", v.flat()),
                        None => format!("...{}", v.flat()),
                    })
                    .collect();
                format!("{{ {} }}", parts.join(", "))
            }
            Self::As(inner, ty) => format!("{} as {ty}", inner.flat()),
        }
    }

    /// An array of number literals (Biome fills its lines).
    fn is_number_array(items: &[Expr]) -> bool {
        items.iter().all(|i| {
            matches!(i, Self::Atom(a) if !a.is_empty()
                && a.trim_start_matches('-').chars().all(|c| c.is_ascii_digit() || c == '.' || c == 'e' || c == '+' || c == '-'))
        })
    }

    /// The expression starting at column `column` (characters already on
    /// the line) at indentation level `indent`, followed on its last line
    /// by `trailing` more characters (`;`, `,`).
    pub fn render(&self, indent: usize, column: usize, trailing: usize) -> String {
        let flat = self.flat();
        if column + width(&flat) + trailing <= WIDTH && !self.will_break() {
            return flat;
        }
        match self {
            Self::Atom(s) => s.clone(),
            Self::Call { callee, args } if !Self::is_composition(args) && self.hugs(column) => {
                // `f(a, b, [` … `])`: the last argument (an array) breaks.
                let n = args.len();
                let head: Vec<String> = args[..n - 1].iter().map(Expr::flat).collect();
                let mut out = format!("{callee}(");
                for h in &head {
                    out.push_str(h);
                    out.push_str(", ");
                }
                let Some(last) = args.last() else {
                    return flat;
                };
                out.push_str(&last.broken(indent));
                out.push(')');
                out
            }
            Self::Call { callee, args } if !args.is_empty() => {
                let mut out = format!("{callee}(\n");
                let inner = indent + 1;
                for a in args {
                    out.push_str(&pad(inner));
                    out.push_str(&a.render(inner, inner * 2, 1));
                    out.push_str(",\n");
                }
                out.push_str(&pad(indent));
                out.push(')');
                out
            }
            Self::Array(items) if !items.is_empty() => self.broken(indent),
            Self::Object { entries, .. } if !entries.is_empty() => self.broken(indent),
            Self::As(inner, ty) => {
                format!(
                    "{} as {ty}",
                    inner.render(indent, column, trailing + 4 + width(ty))
                )
            }
            Self::Call { .. } | Self::Array(_) | Self::Object { .. } => flat,
        }
    }

    /// An array or object literal written one item per line (number
    /// arrays filled); anything else flat.
    fn broken(&self, indent: usize) -> String {
        match self {
            Self::Array(_) | Self::Object { .. } if !self.huggable() => self.flat(),
            Self::Array(items) if Self::is_number_array(items) => {
                // Biome fills number arrays: as many per line as fit.
                let inner = indent + 1;
                let mut out = "[\n".to_owned();
                let mut line = String::new();
                for a in items {
                    let item = format!("{},", a.flat());
                    if !line.is_empty() && inner * 2 + width(&line) + 1 + width(&item) > WIDTH {
                        out.push_str(&pad(inner));
                        out.push_str(&line);
                        out.push('\n');
                        line.clear();
                    }
                    if !line.is_empty() {
                        line.push(' ');
                    }
                    line.push_str(&item);
                }
                out.push_str(&pad(inner));
                out.push_str(&line);
                out.push('\n');
                out.push_str(&pad(indent));
                out.push(']');
                out
            }
            Self::Object { entries, .. } => {
                let mut out = "{\n".to_owned();
                let inner = indent + 1;
                for (k, v) in entries {
                    let lead = match k {
                        Some(k) => format!("{k}: "),
                        None => "...".to_owned(),
                    };
                    out.push_str(&statement(inner, &lead, v, ","));
                }
                out.push_str(&pad(indent));
                out.push('}');
                out
            }
            Self::Array(items) => {
                let mut out = "[\n".to_owned();
                let inner = indent + 1;
                for a in items {
                    out.push_str(&pad(inner));
                    out.push_str(&a.render(inner, inner * 2, 1));
                    out.push_str(",\n");
                }
                out.push_str(&pad(indent));
                out.push(']');
                out
            }
            Self::As(inner, ty) => format!("{} as {ty}", inner.broken(indent)),
            Self::Atom(_) | Self::Call { .. } => self.flat(),
        }
    }
}

/// Parses the simple expressions snippets are made of (identifiers, member
/// accesses, literals, template literals, calls) into an [`Expr`], so a
/// snippet can be laid out like generated code. Anything else is an atom.
pub fn parse_expr(code: &str) -> Expr {
    let code = code.trim();
    let chars: Vec<char> = code.chars().collect();
    if chars.last() != Some(&')') {
        return Expr::atom(code);
    }
    let Some(open) = matching_open(&chars) else {
        return Expr::atom(code);
    };
    let callee: String = chars[..open].iter().collect();
    let simple = !callee.is_empty()
        && callee
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.');
    if !simple {
        return Expr::atom(code);
    }
    let inner: String = chars[open + 1..chars.len() - 1].iter().collect();
    let args = split_args(&inner)
        .into_iter()
        .filter(|a| !a.trim().is_empty())
        .map(|a| parse_expr(&a))
        .collect();
    Expr::call(callee, args)
}

/// Index of the first top-level `(`, when the group it opens ends the
/// expression.
fn matching_open(chars: &[char]) -> Option<usize> {
    let mut depth = 0i32;
    let mut first_open = None;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '"' | '\'' | '`' => i = skip_string(chars, i),
            '(' | '[' | '{' => {
                if depth == 0 && chars[i] == '(' && first_open.is_none() {
                    first_open = Some(i);
                }
                depth += 1;
            }
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 && i + 1 < chars.len() {
                    return None;
                }
            }
            _ => {}
        }
        i += 1;
    }
    first_open
}

/// The index of the closing quote of the string starting at `start`.
fn skip_string(chars: &[char], start: usize) -> usize {
    let quote = chars[start];
    let mut i = start + 1;
    let mut nested = 0i32;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if quote == '`' {
            if c == '$' && chars.get(i + 1) == Some(&'{') {
                nested += 1;
                i += 2;
                continue;
            }
            if c == '}' && nested > 0 {
                nested -= 1;
                i += 1;
                continue;
            }
            if c == '`' && nested == 0 {
                return i;
            }
        } else if c == quote {
            return i;
        }
        i += 1;
    }
    chars.len()
}

fn split_args(inner: &str) -> Vec<String> {
    let chars: Vec<char> = inner.chars().collect();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '"' | '\'' | '`' => i = skip_string(&chars, i),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(chars[start..i].iter().collect());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(chars[start..].iter().collect());
    out
}

/// A statement line: `<indent><head><expr><tail>\n`, the expression broken
/// when the line does not fit.
pub fn statement(indent: usize, head: &str, expr: &Expr, tail: &str) -> String {
    let column = indent * 2 + width(head);
    // An unbreakable value after `key:` or `=` that does not fit moves to
    // the next line (Biome's "break after operator" layout).
    if let Expr::Atom(a) = expr
        && !a.starts_with('`')
        && column + width(a) + width(tail) > WIDTH
        && (head.ends_with(": ") || head.ends_with("= "))
    {
        return format!(
            "{}{}\n{}{a}{tail}\n",
            pad(indent),
            head.trim_end(),
            pad(indent + 1)
        );
    }
    let rendered = expr.render(indent, column, width(tail));
    // Prettier's "fluid" assignment layout: when what comes before the
    // value's first possible break does not fit, the value moves to the
    // next line. Only for the shapes the schema backends write (no-argument
    // calls and objects), so the layout of other code is unchanged.
    if (head.ends_with(": ") || head.ends_with("= "))
        && matches!(expr, Expr::Call { args, .. } if args.is_empty())
        && column + width(rendered.lines().next().unwrap_or_default()) + width(tail) > WIDTH
    {
        return format!(
            "{}{}\n{}{}{tail}\n",
            pad(indent),
            head.trim_end(),
            pad(indent + 1),
            expr.render(indent + 1, (indent + 1) * 2, width(tail))
        );
    }
    format!("{}{head}{rendered}{tail}\n", pad(indent))
}

/// `import { a, b } from "x";`, one name per line when it does not fit.
pub fn import_statement(head: &str, items: &[String], module: &str) -> String {
    let flat = format!("{head} {{ {} }} from {module};", items.join(", "));
    // Biome keeps an import of one name on one line, however long.
    if width(&flat) <= WIDTH || items.len() == 1 {
        return format!("{flat}\n");
    }
    let mut out = format!("{head} {{\n");
    for i in items {
        out.push_str(&format!("  {i},\n"));
    }
    out.push_str(&format!("}} from {module};\n"));
    out
}

/// A union type after `head` (`export type X =`, `name?:`) at `indent`:
/// `head A | B<tail>` on one line, else one `| member` per line.
pub fn union_type(indent: usize, head: &str, members: &[String], tail: &str) -> String {
    let flat = format!("{}{head} {}{tail}", pad(indent), members.join(" | "));
    if width(&flat) <= WIDTH || members.len() < 2 {
        return format!("{flat}\n");
    }
    let mut out = format!("{}{head}\n", pad(indent));
    for (i, m) in members.iter().enumerate() {
        out.push_str(&pad(indent + 1));
        out.push_str("| ");
        out.push_str(m);
        if i + 1 == members.len() {
            out.push_str(tail);
        }
        out.push('\n');
    }
    out
}

/// A tuple type after `head` (`export type X =`) at `indent`:
/// `head [a: A, b: B]<tail>` on one line, else one element per line.
pub fn tuple_type(indent: usize, head: &str, elements: &[String], tail: &str) -> String {
    let flat = format!("{}{head} [{}]{tail}", pad(indent), elements.join(", "));
    if width(&flat) <= WIDTH {
        return format!("{flat}\n");
    }
    let mut out = format!("{}{head} [\n", pad(indent));
    for e in elements {
        out.push_str(&pad(indent + 1));
        out.push_str(e);
        out.push_str(",\n");
    }
    out.push_str(&pad(indent));
    out.push(']');
    out.push_str(tail);
    out.push('\n');
    out
}

/// A function signature: `<head>(<params>)<tail>` (`head` is
/// `export function f`, `tail` is `: T {`), one parameter per line when it
/// does not fit.
pub fn signature(indent: usize, head: &str, params: &[String], tail: &str) -> String {
    let flat = format!("{}{head}({}){tail}", pad(indent), params.join(", "));
    if width(&flat) <= WIDTH || params.is_empty() {
        return format!("{flat}\n");
    }
    let mut out = format!("{}{head}(\n", pad(indent));
    for p in params {
        out.push_str(&pad(indent + 1));
        out.push_str(p);
        out.push_str(",\n");
    }
    out.push_str(&pad(indent));
    out.push(')');
    out.push_str(tail);
    out.push('\n');
    out
}

/// An object literal written expanded (Biome keeps an object expanded when
/// its first property starts on a new line): `<head>{\n  k: v,\n}<tail>`.
/// Entries are `(key, value)`; a `None` key is a spread (`...value`).
pub fn object(indent: usize, head: &str, entries: &[(Option<String>, Expr)], tail: &str) -> String {
    let mut out = format!("{}{head}{{\n", pad(indent));
    let inner = indent + 1;
    for (k, v) in entries {
        if let (Some(k), Expr::Atom(a)) = (k, v)
            && k == a
        {
            // Shorthand property: `{ query }`.
            out.push_str(&format!("{}{k},\n", pad(inner)));
            continue;
        }
        let lead = match k {
            Some(k) => format!("{k}: "),
            None => "...".to_owned(),
        };
        out.push_str(&statement(inner, &lead, v, ","));
    }
    out.push_str(&pad(indent));
    out.push('}');
    out.push_str(tail);
    out.push('\n');
    out
}

/// A JSDoc block at `indent` from paragraphs of text (`None` when there
/// is nothing to say). One short line stays `/** text */`.
pub fn doc_block(indent: usize, lines: &[String]) -> String {
    // Collapse leading/trailing blank lines and runs of blank lines.
    let mut clean: Vec<String> = Vec::new();
    for l in lines {
        let l = l.trim_end().to_owned();
        if l.is_empty() && clean.last().is_none_or(|p: &String| p.is_empty()) {
            continue;
        }
        clean.push(l);
    }
    while clean.last().is_some_and(String::is_empty) {
        clean.pop();
    }
    if clean.is_empty() {
        return String::new();
    }
    let p = pad(indent);
    if clean.len() == 1 {
        let one = format!("{p}/** {} */", clean[0]);
        if width(&one) <= WIDTH {
            return format!("{one}\n");
        }
    }
    let mut out = format!("{p}/**\n");
    for l in &clean {
        if l.is_empty() {
            out.push_str(&format!("{p} *\n"));
        } else {
            out.push_str(&format!("{p} * {l}\n"));
        }
    }
    out.push_str(&format!("{p} */\n"));
    out
}

/// Makes one line of spec text safe inside a JSDoc block: `*/` cannot end
/// the comment, and a leading `@` would start a tag.
pub fn sanitize_doc_line(l: &str) -> String {
    let mut s = l.replace("*/", "*\\/");
    if s.trim_start().starts_with('@') {
        s = s.replacen('@', "\\@", 1);
    }
    s
}

/// The alternatives of a union type, as text.
pub fn member_texts(code: &geirs_plugin::Code) -> Vec<String> {
    code.members().iter().map(ToString::to_string).collect()
}

/// An object literal on one line when it fits, else expanded.
pub fn inline_object(
    indent: usize,
    head: &str,
    entries: &[(Option<String>, Expr)],
    tail: &str,
) -> String {
    let parts: Vec<String> = entries
        .iter()
        .map(|(k, v)| match k {
            Some(k) if matches!(v, Expr::Atom(a) if a == k) => k.clone(),
            Some(k) => format!("{k}: {}", v.flat()),
            None => format!("...{}", v.flat()),
        })
        .collect();
    let flat = format!("{}{head}{{ {} }}{tail}", pad(indent), parts.join(", "));
    if width(&flat) <= WIDTH {
        return format!("{flat}\n");
    }
    object(indent, head, entries, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_break_one_argument_per_line() {
        let e = Expr::call(
            "asInteger",
            vec![
                Expr::atom("o.someVeryLongPropertyNameThatGoesOnAndOn"),
                Expr::atom("`${path}.some_very_long_property_name_x`"),
            ],
        );
        assert_eq!(
            statement(0, "const a1 = ", &e, ";"),
            "const a1 = asInteger(\n  o.someVeryLongPropertyNameThatGoesOnAndOn,\n  `${path}.some_very_long_property_name_x`,\n);\n"
        );
        let short = Expr::call("f", vec![Expr::atom("a")]);
        assert_eq!(statement(1, "return ", &short, ";"), "  return f(a);\n");
    }

    #[test]
    fn unions_and_imports() {
        let members: Vec<String> = (0..5).map(|i| format!("Member{i}WithAName")).collect();
        assert_eq!(
            union_type(0, "export type U =", &members[..2], ";"),
            "export type U = Member0WithAName | Member1WithAName;\n"
        );
        let long: Vec<String> = (0..8).map(|i| format!("Member{i}WithAName")).collect();
        assert!(
            union_type(0, "export type U =", &long, ";")
                .starts_with("export type U =\n  | Member0")
        );
        let items: Vec<String> = (0..10).map(|i| format!("item{i}xxxxxx")).collect();
        assert!(import_statement("import", &items, "\"./x.js\"").starts_with("import {\n  item0"));
    }

    #[test]
    fn parses_snippets() {
        let e = parse_expr("JSON.stringify(encodeX(value.body))");
        assert_eq!(
            e,
            Expr::call(
                "JSON.stringify",
                vec![Expr::call("encodeX", vec![Expr::atom("value.body")])]
            )
        );
        assert_eq!(e.flat(), "JSON.stringify(encodeX(value.body))");
        let t = parse_expr("asArray(v, `${path}.a(b, c)`, f(\")\", x))");
        assert_eq!(t.flat(), "asArray(v, `${path}.a(b, c)`, f(\")\", x))");
        assert_eq!(
            parse_expr("a === b ? c(d) : e(f)"),
            Expr::atom("a === b ? c(d) : e(f)")
        );
        assert_eq!(parse_expr("f(a)(b)"), Expr::atom("f(a)(b)"));
        assert_eq!(
            parse_expr("value.toISOString()").flat(),
            "value.toISOString()"
        );
    }

    #[test]
    fn docs() {
        assert_eq!(doc_block(0, &["Hello".into()]), "/** Hello */\n");
        assert_eq!(
            doc_block(1, &["a".into(), String::new(), String::new(), "b".into()]),
            "  /**\n   * a\n   *\n   * b\n   */\n"
        );
        assert_eq!(sanitize_doc_line("b */ @c"), "b *\\/ @c");
        assert_eq!(sanitize_doc_line(" @x"), " \\@x");
        assert_eq!(doc_block(0, &[String::new()]), "");
    }
}
