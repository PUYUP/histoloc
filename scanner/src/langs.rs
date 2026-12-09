//! Readers for Go, Rust, PHP and JavaScript/TypeScript. Each finds the comments of a file; every other
//! line with something on it is code. Checked against the languages' own tools (go/parser, PHP's
//! token_get_all, Babel, tree-sitter), see the README.

use crate::lines::{bom, eol, find, word, Marks};

/// Mark comment spans (sorted, not overlapping) as comments and the rest as code.
pub fn apply(m: &mut Marks, spans: &[(usize, usize)]) {
    let mut i = 0;
    for &(a, b) in spans {
        m.mark(i, a, false);
        m.mark(a, b, true);
        i = b;
    }
    m.mark(i, m.d.len(), false);
}

/// As `apply`, for the bytes before `end` only.
pub fn apply_to(m: &mut Marks, spans: &[(usize, usize)], end: usize) {
    let mut i = 0;
    for &(a, b) in spans {
        m.mark(i, a.min(end), false);
        m.mark(a.min(end), b.min(end), true);
        i = b.min(end);
    }
    m.mark(i, end, false);
}

/// End of a quoted string starting at i (the quote), with backslash escapes. `lines`: the string may
/// span lines; otherwise it ends with its line.
pub(crate) fn quoted(d: &[u8], mut i: usize, lines: bool) -> usize {
    let q = d[i];
    i += 1;
    while i < d.len() {
        match d[i] {
            b'\\' => i += 2,
            b'\n' if !lines => return i,
            b if b == q => return i + 1,
            _ => i += 1,
        }
    }
    d.len()
}

/// Nested `/* ... */` block comment (used by SQL, Swift, Kotlin).
pub(crate) fn nested_block_comment(d: &[u8], mut i: usize) -> usize {
    i += 2;
    let mut depth = 1usize;
    while i < d.len() && depth > 0 {
        if d[i..].starts_with(b"/*") {
            depth += 1;
            i += 2;
        } else if d[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    i
}

/// Swift: `//`, nested `/* ... */`, `#"...""#` / `"""..."""` strings with `\#(...)` interpolation.
pub fn swift(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    swift_code(d, bom(d), &mut out, false);
    out
}

fn swift_code(d: &[u8], mut i: usize, out: &mut Vec<(usize, usize)>, in_interp: bool) -> usize {
    let mut parens = 0usize;
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let s = i;
                i = eol(d, i + 2);
                out.push((s, i));
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let s = i;
                i = nested_block_comment(d, i);
                out.push((s, i));
            }
            b'#' => {
                let mut hashes = 0usize;
                while d.get(i + hashes) == Some(&b'#') {
                    hashes += 1;
                }
                if d.get(i + hashes) == Some(&b'"') {
                    i = swift_string(d, i + hashes, hashes, out);
                } else {
                    i += hashes;
                }
            }
            b'"' => i = swift_string(d, i, 0, out),
            b'(' if in_interp => {
                parens += 1;
                i += 1;
            }
            b')' if in_interp => {
                if parens == 0 {
                    return i + 1;
                }
                parens -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    d.len()
}

fn swift_string(d: &[u8], mut i: usize, hashes: usize, out: &mut Vec<(usize, usize)>) -> usize {
    let multi = d.get(i..i + 3) == Some(b"\"\"\"");
    i += if multi { 3 } else { 1 };
    while i < d.len() {
        if d[i] == b'\n' && !multi {
            return i;
        }
        if d[i] == b'\\' && d.get(i + 1..i + 1 + hashes).is_some_and(|s| s.iter().all(|b| *b == b'#')) {
            let after = i + 1 + hashes;
            if d.get(after) == Some(&b'(') {
                i = swift_code(d, after + 1, out, true);
                continue;
            }
            i = (after + 1).min(d.len());
            continue;
        }
        let qlen = if multi { 3 } else { 1 };
        if (multi && d.get(i..i + 3) == Some(b"\"\"\"") || !multi && d[i] == b'"')
            && d.get(i + qlen..i + qlen + hashes).is_some_and(|s| s.iter().all(|b| *b == b'#'))
        {
            return i + qlen + hashes;
        }
        i += 1;
    }
    d.len()
}

/// Kotlin: `//`, nested `/* ... */`, `'...'`, `` `...` ``, `"..."` and `"""..."""` with `${...}`.
pub fn kotlin(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    kotlin_code(d, bom(d), &mut out, false);
    out
}

fn kotlin_code(d: &[u8], mut i: usize, out: &mut Vec<(usize, usize)>, in_interp: bool) -> usize {
    let mut braces = 0usize;
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let s = i;
                i = eol(d, i + 2);
                out.push((s, i));
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let s = i;
                i = nested_block_comment(d, i);
                out.push((s, i));
            }
            b'"' if d.get(i..i + 3) == Some(b"\"\"\"") => i = kotlin_string(d, i + 3, true, out),
            b'"' => i = kotlin_string(d, i + 1, false, out),
            b'\'' => i = quoted(d, i, false),
            b'`' => {
                i += 1;
                while i < d.len() && d[i] != b'`' && d[i] != b'\n' {
                    i += 1;
                }
                if i < d.len() && d[i] == b'`' {
                    i += 1;
                }
            }
            b'{' if in_interp => {
                braces += 1;
                i += 1;
            }
            b'}' if in_interp => {
                if braces == 0 {
                    return i + 1;
                }
                braces -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    d.len()
}

fn kotlin_string(d: &[u8], mut i: usize, raw: bool, out: &mut Vec<(usize, usize)>) -> usize {
    while i < d.len() {
        if !raw && d[i] == b'\\' {
            i = (i + 2).min(d.len());
            continue;
        }
        if !raw && d[i] == b'\n' {
            return i;
        }
        if d[i] == b'$' && d.get(i + 1) == Some(&b'{') {
            i = kotlin_code(d, i + 2, out, true);
            continue;
        }
        if raw && d.get(i..i + 3) == Some(b"\"\"\"") {
            return i + 3;
        }
        if !raw && d[i] == b'"' {
            return i + 1;
        }
        i += 1;
    }
    d.len()
}

/// PostgreSQL / SQL: `--` line comments, nested `/* ... */` block comments, standard `'...'`
/// (with `''` escapes), `E'...'` C-escape strings, `"..."` identifiers, and `$tag$...$tag$`.
pub fn sql(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b'-' if d.get(i + 1) == Some(&b'-') => {
                let s = i;
                i = eol(d, i + 2);
                out.push((s, i));
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let s = i;
                i = nested_block_comment(d, i);
                out.push((s, i));
            }
            b'e' | b'E' if d.get(i + 1) == Some(&b'\'') && (i == 0 || !word(d[i - 1])) => {
                i = sql_escape_string(d, i + 2);
            }
            b'\'' | b'"' => i = sql_quote(d, i),
            b'$' => {
                if let Some(tag_end) = sql_dollar_tag(d, i) {
                    let tag = &d[i..tag_end];
                    i = find(d, tag_end, tag).map_or(d.len(), |e| e + tag.len());
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn sql_quote(d: &[u8], mut i: usize) -> usize {
    let q = d[i];
    i += 1;
    while i < d.len() {
        if d[i] == q {
            if d.get(i + 1) == Some(&q) {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    d.len()
}

fn sql_escape_string(d: &[u8], mut i: usize) -> usize {
    while i < d.len() {
        match d[i] {
            b'\\' => i = (i + 2).min(d.len()),
            b'\'' if d.get(i + 1) == Some(&b'\'') => i += 2,
            b'\'' => return i + 1,
            _ => i += 1,
        }
    }
    d.len()
}

fn sql_dollar_tag(d: &[u8], i: usize) -> Option<usize> {
    if d.get(i + 1) == Some(&b'$') {
        return Some(i + 2);
    }
    let first = *d.get(i + 1)?;
    if !(first.is_ascii_alphabetic() || first == b'_' || first >= 0x80) {
        return None;
    }
    let mut j = i + 2;
    while j < d.len() {
        let b = d[j];
        if b == b'$' {
            return Some(j + 1);
        }
        if !(b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80) {
            return None;
        }
        j += 1;
    }
    None
}

/// HTML5: `<!-- ... -->` (plus `--!>` and abrupt `<!-->` / `<!--->`), attribute quotes,
/// `<textarea>` / `<title>` RCDATA, and embedded JS/CSS in `<script>` / `<style>`.
pub fn html(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        let Some(rel) = d[i..].iter().position(|b| *b == b'<') else { break };
        i += rel;
        if d[i..].starts_with(b"<!--") {
            let end = if d.get(i + 4) == Some(&b'>') {
                i + 5
            } else if d.get(i + 4..i + 6) == Some(b"->") {
                i + 6
            } else {
                let mut j = i + 4;
                while j < d.len() {
                    if d[j..].starts_with(b"-->") {
                        j += 3;
                        break;
                    }
                    if d[j..].starts_with(b"--!>") {
                        j += 4;
                        break;
                    }
                    j += 1;
                }
                j
            };
            out.push((i, end));
            i = end;
            continue;
        }
        if matches!(d.get(i + 1), Some(b'!' | b'/' | b'?')) {
            i = d[i + 2..].iter().position(|b| *b == b'>').map_or(d.len(), |p| i + 2 + p + 1);
            continue;
        }
        if d.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic()) {
            let name_start = i + 1;
            let mut j = name_start;
            while j < d.len() && !matches!(d[j], b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'>' | b'/') {
                j += 1;
            }
            let tag = &d[name_start..j];
            let attrs_start = j;
            while j < d.len() && d[j] != b'>' {
                if matches!(d[j], b'"' | b'\'') {
                    let q = d[j];
                    j += 1;
                    while j < d.len() && d[j] != q {
                        j += 1;
                    }
                    if j < d.len() {
                        j += 1;
                    }
                } else {
                    j += 1;
                }
            }
            let attrs = &d[attrs_start..j];
            let body_start = if j < d.len() { j + 1 } else { d.len() };
            // <textarea/> in XHTML (and SVG, MathML) closes itself: there is no body to read
            if j > attrs_start && d[j - 1] == b'/' {
                i = body_start;
                continue;
            }
            if tag.eq_ignore_ascii_case(b"script") {
                let (body_end, after) = html_close(d, body_start, b"script");
                if html_script_is_js(attrs) {
                    for (s, e) in js(&d[body_start..body_end], false) {
                        out.push((body_start + s, body_start + e));
                    }
                }
                i = after;
            } else if tag.eq_ignore_ascii_case(b"style") {
                let (body_end, after) = html_close(d, body_start, b"style");
                for (s, e) in css(&d[body_start..body_end], false) {
                    out.push((body_start + s, body_start + e));
                }
                i = after;
            } else if tag.eq_ignore_ascii_case(b"textarea") || tag.eq_ignore_ascii_case(b"title") {
                let (_, after) = html_close(d, body_start, tag);
                i = after;
            } else {
                i = body_start;
            }
            continue;
        }
        i += 1;
    }
    out
}

fn html_close(d: &[u8], from: usize, tag: &[u8]) -> (usize, usize) {
    let mut i = from;
    while i + 2 + tag.len() <= d.len() {
        if d[i] == b'<'
            && d[i + 1] == b'/'
            && d[i + 2..i + 2 + tag.len()].eq_ignore_ascii_case(tag)
            && matches!(d.get(i + 2 + tag.len()), Some(b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'>' | b'/') | None)
        {
            let after = d[i + 2 + tag.len()..].iter().position(|b| *b == b'>').map_or(d.len(), |p| i + 2 + tag.len() + p + 1);
            return (i, after);
        }
        i += 1;
    }
    (d.len(), d.len())
}

fn html_script_is_js(attrs: &[u8]) -> bool {
    let mut i = 0;
    while i < attrs.len() {
        while i < attrs.len() && matches!(attrs[i], b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'/') {
            i += 1;
        }
        let ns = i;
        while i < attrs.len() && !matches!(attrs[i], b'=' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'/') {
            i += 1;
        }
        let name = &attrs[ns..i];
        while i < attrs.len() && matches!(attrs[i], b' ' | b'\t' | b'\n' | b'\r' | b'\x0c') {
            i += 1;
        }
        let mut val: &[u8] = b"";
        if i < attrs.len() && attrs[i] == b'=' {
            i += 1;
            while i < attrs.len() && matches!(attrs[i], b' ' | b'\t' | b'\n' | b'\r' | b'\x0c') {
                i += 1;
            }
            if i < attrs.len() && matches!(attrs[i], b'"' | b'\'') {
                let q = attrs[i];
                i += 1;
                let vs = i;
                while i < attrs.len() && attrs[i] != q {
                    i += 1;
                }
                val = &attrs[vs..i];
                if i < attrs.len() {
                    i += 1;
                }
            } else {
                let vs = i;
                while i < attrs.len() && !matches!(attrs[i], b' ' | b'\t' | b'\n' | b'\r' | b'\x0c') {
                    i += 1;
                }
                val = &attrs[vs..i];
            }
        }
        if name.eq_ignore_ascii_case(b"type") {
            let v = val.trim_ascii();
            return v.is_empty()
                || v.eq_ignore_ascii_case(b"module")
                || v.eq_ignore_ascii_case(b"text/javascript")
                || v.eq_ignore_ascii_case(b"application/javascript")
                || v.eq_ignore_ascii_case(b"application/ecmascript")
                || v.eq_ignore_ascii_case(b"text/ecmascript");
        }
    }
    true
}

/// Java: `//` (no line splice), `/* ... */`, strings, chars, and `""" ... """` text blocks.
pub fn java(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let s = i;
                i = eol(d, i + 2);
                out.push((s, i));
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let s = i;
                i = find(d, i + 2, b"*/").map_or(d.len(), |e| e + 2);
                out.push((s, i));
            }
            b'"' if d.get(i..i + 3) == Some(b"\"\"\"") => {
                i += 3;
                while i < d.len() {
                    if d[i] == b'\\' {
                        i = (i + 2).min(d.len());
                    } else if d.get(i..i + 3) == Some(b"\"\"\"") {
                        i += 3;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'"' | b'\'' => i = quoted(d, i, false),
            _ => i += 1,
        }
    }
    out
}

/// Go. Directives (//go:build, //go:embed, //line ...) and the C code above `import "C"` change the
/// program, so they are code.
pub fn go(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                let t = &d[i..e];
                let directive = [&b"//go:"[..], b"//line ", b"//export ", b"//extern ", b"//+build", b"// +build"].iter().any(|p| t.starts_with(p));
                if !directive {
                    spans.push((i, e));
                }
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'"' | b'\'' => i = quoted(d, i, false),
            b'`' => i = find(d, i + 1, b"`").map_or(d.len(), |p| p + 1),
            b'i' if d[i..].starts_with(b"import") && (i == 0 || !word(d[i - 1])) => {
                let mut k = i + 6;
                while matches!(d.get(k), Some(b' ' | b'\t')) {
                    k += 1;
                }
                if d[k..].starts_with(b"\"C\"") {
                    // the comment group right above: no blank line in between
                    let mut end = i;
                    while let Some(&(a, b)) = spans.last() {
                        if d[b..end].iter().filter(|c| **c == b'\n').count() > 1 || !d[b..end].iter().all(|c| c.is_ascii_whitespace()) {
                            break;
                        }
                        spans.pop();
                        end = a;
                    }
                }
                i += 6;
            }
            b if word(b) => {
                while i < d.len() && word(d[i]) {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    spans
}

/// Rust: comments nest; doc comments (///, //!) are comments too.
pub fn rust(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = bom(d);
    if d[i..].starts_with(b"#!") && !d[i..].starts_with(b"#![") {
        let e = eol(d, i);
        spans.push((i, e));
        i = e;
    }
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let (start, mut depth) = (i, 0);
                while i < d.len() {
                    if d[i..].starts_with(b"/*") {
                        depth += 1;
                        i += 2;
                    } else if d[i..].starts_with(b"*/") {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                spans.push((start, i.min(d.len())));
            }
            b'"' => i = quoted(d, i, true),
            b'\'' => {
                // a character ('a', '\n', 'é') or a lifetime ('a)
                if d.get(i + 1) == Some(&b'\\') {
                    i = quoted(d, i, false);
                } else {
                    let len = d.get(i + 1).map_or(1, |b| match b {
                        0xf0.. => 4,
                        0xe0.. => 3,
                        0xc0.. => 2,
                        _ => 1,
                    });
                    i += if d.get(i + 1 + len) == Some(&b'\'') { len + 2 } else { 1 };
                }
            }
            b if word(b) => {
                let s = i;
                while i < d.len() && word(d[i]) {
                    i += 1;
                }
                let w = &d[s..i];
                if matches!(w, b"r" | b"br" | b"cr") {
                    let hashes = d[i..].iter().take_while(|b| **b == b'#').count();
                    if d.get(i + hashes) == Some(&b'"') {
                        let end = [&b"\""[..], &vec![b'#'; hashes]].concat();
                        i = find(d, i + hashes + 1, &end).map_or(d.len(), |p| p + end.len());
                    }
                } else if matches!(w, b"b" | b"c") && d.get(i) == Some(&b'"') {
                    i = quoted(d, i, true);
                } else if w == b"b" && d.get(i) == Some(&b'\'') {
                    i = quoted(d, i, false);
                }
            }
            _ => i += 1,
        }
    }
    spans
}

/// PHP. What stands outside <?php ... ?> is output of the program, so code. "?>" ends a line comment.
pub fn php(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0;
    loop {
        // outside: up to the next opening tag
        let Some(open) = find(d, i, b"<?") else { break };
        i = open + 2;
        if d.len() >= i + 3 && d[i..i + 3].eq_ignore_ascii_case(b"php") {
            i += 3;
        } else if d.get(i) == Some(&b'=') {
            i += 1;
        } else if d[i..].starts_with(b"xml") {
            continue;
        }
        i = php_code(d, i, &mut spans, false);
    }
    spans
}

/// PHP code from i up to "?>" (returns the position after it), or with `brace` up to the "}" that
/// closes an expression inside a string.
fn php_code(d: &[u8], mut i: usize, spans: &mut Vec<(usize, usize)>, brace: bool) -> usize {
    let mut depth = 0;
    while i < d.len() {
        match d[i] {
            b'?' if d.get(i + 1) == Some(&b'>') && !brace => return i + 2,
            b'#' if d.get(i + 1) != Some(&b'[') => i = php_line_comment(d, i, spans),
            b'/' if d.get(i + 1) == Some(&b'/') => i = php_line_comment(d, i, spans),
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'\'' => i = quoted(d, i, true),
            q @ (b'"' | b'`') => i = php_string(d, i + 1, spans, Some(q)),
            b'<' if d[i..].starts_with(b"<<<") => {
                let mut k = i + 3;
                while matches!(d.get(k), Some(b' ' | b'\t')) {
                    k += 1;
                }
                let quote = d.get(k).copied().filter(|b| *b == b'\'' || *b == b'"');
                k += quote.is_some() as usize;
                let s = k;
                while k < d.len() && word(d[k]) {
                    k += 1;
                }
                let id = &d[s..k];
                if id.is_empty() {
                    i += 3;
                    continue;
                }
                // the text ends at a line that starts (after indentation) with the identifier
                let mut p = eol(d, k) + 1;
                let mut end = d.len();
                while p < d.len() {
                    let t = d[p..].iter().take_while(|b| **b == b' ' || **b == b'\t').count();
                    if d[p + t..].starts_with(id) && !d.get(p + t + id.len()).is_some_and(|b| word(*b)) {
                        end = p + t + id.len();
                        break;
                    }
                    p = eol(d, p) + 1;
                }
                if quote != Some(b'\'') {
                    // interpolation: {$x["a"]}
                    php_string(&d[..end - id.len()], eol(d, k) + 1, spans, None);
                }
                i = end;
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                if brace && depth == 0 {
                    return i + 1;
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    d.len()
}

fn php_line_comment(d: &[u8], i: usize, spans: &mut Vec<(usize, usize)>) -> usize {
    let e = eol(d, i);
    let e = find(&d[..e], i, b"?>").unwrap_or(e);
    spans.push((i, e));
    e
}

/// A string with interpolation, from i (after the opening quote) to after the closing one (`q`), or to
/// the end of `d` for here-documents.
fn php_string(d: &[u8], mut i: usize, spans: &mut Vec<(usize, usize)>, q: Option<u8>) -> usize {
    while i < d.len() {
        match d[i] {
            b'\\' => i += 2,
            b'{' if d.get(i + 1) == Some(&b'$') => i = php_code(d, i + 1, spans, true),
            b if Some(b) == q => return i + 1,
            _ => i += 1,
        }
    }
    d.len()
}

/// Is this assembly for AMD GPUs (LLVM's AMDGPU syntax), or another with ";" comments such as NASM? GNU
/// assemblers for other processors and Go's use ";" and "#" otherwise.
pub fn is_amdgpu(d: &[u8]) -> bool {
    use regex::bytes::Regex;
    use std::sync::LazyLock;
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[ \t]*(;|\.amdgcn_target|\.amdhsa_|[sv]_(mov|load|store|waitcnt|add|mul|and|or|lshl|cmp|cbranch|endpgm|nop)[a-z0-9_]*[ \t]|[sv]_endpgm)").unwrap());
    RE.is_match(&d[..d.len().min(1 << 20)])
}

/// GNU/Clang/Go assembly (x86, x86_64, ARM, ARM64): `//`, `/* ... */`, and `#` or `@` before
/// any code on the line (except C preprocessor directives like `#include`/`#define`/`#if`).
pub fn gas(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = bom(d);
    let mut line_code = false;
    while i < d.len() {
        match d[i] {
            b'\n' => {
                line_code = false;
                i += 1;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'#' if !line_code && !is_cpp_directive(&d[i + 1..]) => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'@' if !line_code => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'"' | b'\'' => {
                line_code = true;
                i = quoted(d, i, false);
            }
            _ => {
                line_code = true;
                i += 1;
            }
        }
    }
    spans
}

fn is_cpp_directive(after_hash: &[u8]) -> bool {
    let rest = after_hash.trim_ascii_start();
    let len = rest.iter().position(|b| !b.is_ascii_alphabetic()).unwrap_or(rest.len());
    matches!(
        &rest[..len],
        b"include" | b"define" | b"undef" | b"if" | b"ifdef" | b"ifndef" | b"elif" | b"else" | b"endif" | b"pragma" | b"error" | b"warning" | b"line"
    )
}

/// AMD GPU assembly, as LLVM's assembler reads it: ";" and "//" start a comment anywhere, "#" only at the
/// start of a line, and /* */.
pub fn amdgpu(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = bom(d);
    let mut start = true; // nothing but white space so far on this line
    while i < d.len() {
        match d[i] {
            b'\n' => {
                start = true;
                i += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' => {
                i += 1;
                continue;
            }
            b';' => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'#' if start => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'"' => i = quoted(d, i, false),
            _ => i += 1,
        }
        start = false;
    }
    spans
}

/// Scheme (Guix): ";" to the end of the line and #| |# nested. A datum after #; is code.
pub fn scheme(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b';' => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'#' if d.get(i + 1) == Some(&b'|') => {
                let (start, mut depth) = (i, 0);
                while i < d.len() {
                    if d[i..].starts_with(b"#|") {
                        depth += 1;
                        i += 2;
                    } else if d[i..].starts_with(b"|#") {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                spans.push((start, i.min(d.len())));
            }
            b'#' if d.get(i + 1) == Some(&b'\\') => i += 3, // a character such as #\; or #\"
            b'"' => i = quoted(d, i, true),
            _ => i += 1,
        }
    }
    spans
}

/// Nix: "#" to the end of the line, /* */, and strings ("..." and ''...'') with ${...} inside.
pub fn nix(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    nix_code(d, bom(d), &mut spans, false);
    spans
}

fn nix_code(d: &[u8], mut i: usize, spans: &mut Vec<(usize, usize)>, brace: bool) -> usize {
    let mut depth = 0;
    while i < d.len() {
        match d[i] {
            b'#' => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'"' => {
                i += 1;
                while i < d.len() && d[i] != b'"' {
                    i = match d[i] {
                        b'\\' => i + 2,
                        b'$' if d.get(i + 1) == Some(&b'{') => nix_code(d, i + 2, spans, true),
                        _ => i + 1,
                    };
                }
                i += 1;
            }
            b'\'' if d.get(i + 1) == Some(&b'\'') => {
                i += 2;
                while i < d.len() {
                    if d[i..].starts_with(b"'''") || d[i..].starts_with(b"''$") || d[i..].starts_with(b"''\\") {
                        i += 3; // escapes inside ''...''
                    } else if d[i..].starts_with(b"''") {
                        i += 2;
                        break;
                    } else if d[i..].starts_with(b"${") {
                        i = nix_code(d, i + 2, spans, true);
                    } else {
                        i += 1;
                    }
                }
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                if brace && depth == 0 {
                    return i + 1;
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    d.len()
}

/// Comments of Django and Jinja templates: {# ... #}, and Django's {% comment %} ... {% endcomment %}.
/// They are left out of the page, so the page is the same without them.
pub fn template_comments(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while let Some(p) = find(d, i, b"{") {
        i = p;
        if d[i..].starts_with(b"{#") {
            // unclosed is no comment: Jinja refuses the template, Django shows it as text
            // (and Thymeleaf's ${#dates...} is no template comment at all)
            match find(d, i + 2, b"#}") {
                Some(q) => {
                    spans.push((i, q + 2));
                    i = q + 2;
                }
                None => i += 2,
            }
        } else if d[i..].starts_with(b"{%") && tag_name(d, i) == b"comment" {
            let mut k = i;
            let mut e = d.len();
            while let Some(q) = find(d, k + 2, b"{%") {
                if tag_name(d, q) == b"endcomment" {
                    e = find(d, q, b"%}").map_or(d.len(), |r| r + 2);
                    break;
                }
                k = q;
            }
            spans.push((i, e));
            i = e;
        } else {
            i += 1;
        }
    }
    spans
}

/// A Thymeleaf template: its th: attributes. Its expressions (${#temporals...}) look like Jinja
/// comments, but its own comments are HTML comments.
pub fn is_thymeleaf(d: &[u8]) -> bool {
    d.windows(9).any(|w| w == b"xmlns:th=") || d.windows(4).any(|w| matches!(w[0], b' ' | b'\t' | b'\n') && &w[1..] == b"th:")
}

/// The word after "{%" (and an optional "-" of Jinja's whitespace control).
fn tag_name(d: &[u8], i: usize) -> &[u8] {
    let mut k = i + 2;
    while matches!(d.get(k), Some(b' ' | b'\t' | b'-' | b'+')) {
        k += 1;
    }
    let n = d[k..].iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'_').count();
    &d[k..k + n]
}

/// Two sorted lists of spans as one, overlapping spans joined.
pub fn union(a: Vec<(usize, usize)>, b: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut all: Vec<(usize, usize)> = a.into_iter().chain(b).collect();
    all.sort();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (s, e) in all {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

/// GN, Chromium's build files: "#" to the end of the line, strings "..." with backslash escapes.
pub fn gn(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b'#' => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'"' => i = quoted(d, i, false),
            _ => i += 1,
        }
    }
    spans
}

/// JSON, also with the comments that many readers allow (// and /* */), which strict JSON has none of.
pub fn jsonc(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'"' | b'\'' => i = quoted(d, i, false),
            _ => i += 1,
        }
    }
    spans
}

/// C#: // and /* */, strings "..." with escapes, verbatim @"..." where "" is a quote, raw """...""",
/// characters 'x', and interpolation {...} in $"..." which may hold strings of its own.
pub fn csharp(d: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    cs_code(d, bom(d), &mut spans, false);
    spans
}

fn cs_code(d: &[u8], mut i: usize, spans: &mut Vec<(usize, usize)>, brace: bool) -> usize {
    let mut depth = 0;
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'\'' => i = quoted(d, i, false),
            b'@' | b'$' | b'"' => {
                // prefixes: @, $, $@, @$, and $$ for raw strings
                let mut k = i;
                let (mut verbatim, mut interp) = (false, false);
                while matches!(d.get(k), Some(b'@' | b'$')) {
                    verbatim |= d[k] == b'@';
                    interp |= d[k] == b'$';
                    k += 1;
                }
                if d.get(k) != Some(&b'"') {
                    i = k.max(i + 1);
                    continue;
                }
                i = cs_string(d, k, verbatim, interp, spans);
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                if brace && depth == 0 {
                    return i + 1;
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    d.len()
}

fn cs_string(d: &[u8], i: usize, verbatim: bool, interp: bool, spans: &mut Vec<(usize, usize)>) -> usize {
    let quotes = d[i..].iter().take_while(|b| **b == b'"').count();
    if quotes >= 3 {
        // raw string: ends with as many quotes as it starts with
        let end = vec![b'"'; quotes];
        return find(d, i + quotes, &end).map_or(d.len(), |p| p + quotes);
    }
    let mut k = i + 1;
    while k < d.len() {
        match d[k] {
            b'\\' if !verbatim => k += 2,
            b'"' if verbatim && d.get(k + 1) == Some(&b'"') => k += 2,
            b'"' => return k + 1,
            b'\n' if !verbatim => return k,
            b'{' if interp && d.get(k + 1) == Some(&b'{') => k += 2,
            b'{' if interp => k = cs_code(d, k + 1, spans, true),
            _ => k += 1,
        }
    }
    d.len()
}

/// CSS, and with `slashes` Sass/SCSS and Less, where "//" starts a comment outside url(...).
pub fn css(d: &[u8], slashes: bool) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                spans.push((i, e));
                i = e;
            }
            b'/' if slashes && d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                spans.push((i, e));
                i = e;
            }
            b'"' | b'\'' => i = quoted(d, i, false),
            b'\\' => i += 2,
            b'u' | b'U' if d.len() >= i + 4 && d[i..i + 4].eq_ignore_ascii_case(b"url(") && (i == 0 || !word(d[i - 1]) && d[i - 1] != b'-') => {
                let mut k = i + 4;
                while matches!(d.get(k), Some(b' ' | b'\t')) {
                    k += 1;
                }
                i = if matches!(d.get(k), Some(b'"' | b'\'')) { k } else { find(&d[..eol(d, k)], k, b")").map_or(eol(d, k), |p| p + 1) };
            }
            _ => i += 1,
        }
    }
    spans
}

/// Words after which an expression follows, so that "/" starts a regular expression.
const JS_BEFORE_VALUE: [&[u8]; 15] = [
    b"return", b"typeof", b"instanceof", b"in", b"of", b"new", b"delete", b"void", b"throw", b"case", b"do", b"else", b"yield", b"await", b"extends",
];

/// JavaScript and TypeScript, with JSX where `jsx`: text inside elements is shown, so it is code.
pub fn js(d: &[u8], jsx: bool) -> Vec<(usize, usize)> {
    let mut r = Js { d, jsx, spans: Vec::new() };
    let mut i = bom(d);
    if d[i..].starts_with(b"#!") {
        let e = eol(d, i);
        r.spans.push((i, e));
        i = e;
    }
    r.code(i, false);
    r.spans
}

struct Js<'a> {
    d: &'a [u8],
    jsx: bool,
    spans: Vec<(usize, usize)>,
}

impl Js<'_> {
    /// Code from i to the end, or with `brace` to after the "}" that closes it.
    fn code(&mut self, mut i: usize, brace: bool) -> usize {
        let d = self.d;
        let mut depth = 0;
        let mut value = false; // the last token was a value: "/" divides, "<" compares
        while i < d.len() {
            let b = d[i];
            match b {
                b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c => {
                    i += 1;
                    continue;
                }
                b'/' if d.get(i + 1) == Some(&b'/') => {
                    let e = eol(d, i);
                    self.spans.push((i, e));
                    i = e;
                    continue;
                }
                b'/' if d.get(i + 1) == Some(&b'*') => {
                    let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                    self.spans.push((i, e));
                    i = e;
                    continue;
                }
                b'\'' | b'"' => {
                    i = quoted(d, i, false);
                    value = true;
                }
                b'`' => {
                    i = self.template(i + 1);
                    value = true;
                }
                b'/' if !value => {
                    i = regex(d, i);
                    value = true;
                }
                b'<' if !value && self.jsx && d.get(i + 1).is_some_and(|c| *c == b'>' || c.is_ascii_alphabetic()) && !generic(d, i + 1) => {
                    i = self.element(i);
                    value = true;
                }
                b'{' => {
                    depth += 1;
                    i += 1;
                    value = false;
                }
                b'}' => {
                    if brace && depth == 0 {
                        return i + 1;
                    }
                    depth -= 1;
                    i += 1;
                    value = true;
                }
                b')' | b']' => {
                    i += 1;
                    value = true;
                }
                b if word(b) || b == b'$' || b == b'#' => {
                    let s = i;
                    while i < d.len() && (word(d[i]) || d[i] == b'$' || d[i] == b'#') {
                        i += 1;
                    }
                    // numbers with exponents and dots stay one token
                    if b.is_ascii_digit() {
                        while i < d.len() && (word(d[i]) || d[i] == b'.') {
                            i += 1;
                        }
                    }
                    let w = &d[s..i];
                    // a property name (x.return) is a value, the keyword is not
                    let prop = s > 0 && d[s - 1] == b'.' && !(s > 1 && d[s - 2] == b'.');
                    value = prop || !JS_BEFORE_VALUE.contains(&w);
                }
                b'.' if d.get(i + 1).is_some_and(|c| c.is_ascii_digit()) => {
                    i += 1;
                    while i < d.len() && (word(d[i]) || d[i] == b'.') {
                        i += 1;
                    }
                    value = true;
                }
                _ => {
                    i += 1;
                    // a++ and a-- leave a value; everything else is an operator or punctuation
                    value = matches!(b, b'+' | b'-') && i >= 2 && d[i - 2] == b && value;
                }
            }
        }
        d.len()
    }

    /// From i (after the backquote) to after the closing one.
    fn template(&mut self, mut i: usize) -> usize {
        let d = self.d;
        while i < d.len() {
            match d[i] {
                b'\\' => i += 2,
                b'`' => return i + 1,
                b'$' if d.get(i + 1) == Some(&b'{') => i = self.code(i + 2, true),
                _ => i += 1,
            }
        }
        d.len()
    }

    /// A JSX element from its "<" to after its end.
    fn element(&mut self, mut i: usize) -> usize {
        let d = self.d;
        i += 1;
        // the name, with type arguments in TypeScript: <List<{ id: string }> ...>
        while i < d.len() && (word(d[i]) || b".:-".contains(&d[i])) {
            i += 1;
        }
        if d.get(i) == Some(&b'<') {
            let mut depth = 0;
            while i < d.len() {
                match d[i] {
                    b'<' => depth += 1,
                    b'>' if d[i - 1] != b'=' => {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        }
        // the attributes
        while i < d.len() {
            match d[i] {
                b'/' if d.get(i + 1) == Some(&b'>') => return i + 2,
                b'>' => {
                    i += 1;
                    break;
                }
                b'{' => i = self.code(i + 1, true),
                q @ (b'"' | b'\'') => i = find(d, i + 1, &[q]).map_or(d.len(), |p| p + 1),
                b'/' if d.get(i + 1) == Some(&b'*') => {
                    let e = find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                    self.spans.push((i, e));
                    i = e;
                }
                b'/' if d.get(i + 1) == Some(&b'/') => {
                    let e = eol(d, i);
                    self.spans.push((i, e));
                    i = e;
                }
                _ => i += 1,
            }
        }
        // children: text, elements and expressions, up to the closing tag
        while i < d.len() {
            match d[i] {
                b'<' if d.get(i + 1) == Some(&b'/') => return find(d, i, b">").map_or(d.len(), |p| p + 1),
                b'<' => i = self.element(i),
                b'{' => i = self.code(i + 1, true),
                _ => i += 1,
            }
        }
        d.len()
    }
}

/// "<T," or "<T extends": the type parameters of a generic arrow function, not an element.
fn generic(d: &[u8], i: usize) -> bool {
    let n = d[i..].iter().take_while(|b| word(**b)).count();
    let rest = &d[i + n..];
    rest.starts_with(b",") || rest.starts_with(b" extends ")
}

/// End of a regular expression literal starting at i.
fn regex(d: &[u8], mut i: usize) -> usize {
    i += 1;
    let mut class = false;
    while i < d.len() {
        match d[i] {
            b'\\' => i += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => {
                i += 1;
                return i + d[i..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
            }
            b'\n' => return i,
            _ => {}
        }
        i += 1;
    }
    d.len()
}

#[cfg(test)]
mod tests {
    use crate::lines::count;

    fn n(name: &str, text: &str) -> (i64, i64, i64) {
        let (_, l) = count(name, text.as_bytes());
        assert_eq!(l.total(), crate::lines::git_lines(text.as_bytes()), "{text}");
        (l.code, l.comment, l.blank)
    }

    #[test]
    fn go() {
        for (text, want) in [
            ("// c\npackage a\n\n/* c\n*/\nvar s = \"// no\" // c\n", (2, 3, 1)),
            ("//go:build linux\n\n//go:embed x\nvar b []byte\n", (3, 0, 1)),
            ("// #include <a.h>\n// int f();\nimport \"C\"\n", (3, 0, 0)),
            ("// c\n\nimport \"C\"\n", (1, 1, 1)),
            ("s := `\n// text\n`\nr := '\"'\n// c\n", (4, 1, 0)),
        ] {
            assert_eq!(n("a.go", text), want, "{text}");
        }
    }

    #[test]
    fn rust() {
        for (text, want) in [
            ("/// doc\nfn f<'a>(x: &'a str) {}\n/* a /* b */\n c */\n", (1, 3, 0)),
            ("let s = r#\"\n// t\"#;\nlet c = '\"'; // c\n// c\n", (3, 1, 0)),
            ("let b = b'\\''; let l = 'x;\n// c\n", (1, 1, 0)),
            ("let r#type = 1;\n// c\n", (1, 1, 0)),
        ] {
            assert_eq!(n("a.rs", text), want, "{text}");
        }
    }

    #[test]
    fn php() {
        for (text, want) in [
            ("<html>\n<?php // c ?>\n<?php\n# c\n#[Attr]\n$a = \"{$b[\"#\"]}\"; /* c\n*/\n", (5, 2, 0)),
            ("<?php\n$s = <<<EOT\n  # text {$x['a']}\n  EOT;\n// c\n", (4, 1, 0)),
            ("<?php\n$s = <<<'EOT'\n/* t\nEOT;\n// c\n", (4, 1, 0)),
            ("<?php echo 1; // c ?> <b>\n", (1, 0, 0)),
        ] {
            assert_eq!(n("a.php", text), want, "{text}");
        }
    }

    #[test]
    fn js() {
        for (text, want) in [
            ("#!/usr/bin/env node\n// c\nconst a = '// no'; /* c */\n", (1, 2, 0)),
            ("const r = /[/]\\//g; // c\nconst x = a / b / c;\n// c\n", (2, 1, 0)),
            ("const t = `a ${b ? `// n` : '}'}\n// t`;\n// c\n", (2, 1, 0)),
            ("if (x) return /re/.test(y);\n// c\n", (1, 1, 0)),
        ] {
            assert_eq!(n("a.js", text), want, "{text}");
        }
        for (text, want) in [
            ("const e = <a href=\"//x\">\n  http://text\n  {/* c */}\n  <b>{x /* c */}</b>\n</a>;\n// c\n", (5, 1, 0)),
            ("const f = <T,>(x: T) => x < 1;\n// c\n", (1, 1, 0)),
            ("x = <L<{ id: string }> a={1}>\n// text\n</L>;\n// c\n", (3, 1, 0)),
            ("return (\n  <>\n    // text\n  </>\n);\n", (5, 0, 0)),
        ] {
            assert_eq!(n("a.tsx", text), want, "{text}");
        }
        assert_eq!(n("k.s", "s_nop 0 # mid\n  # c\n.ascii \"x;y\" // c\ns_mov_b32 s0, 1 ;; c\n/* c\n*/ s_endpgm\n"), (4, 2, 0));
        assert_eq!(n("k.hip", "// c\n__global__ void k() {}\n"), (1, 1, 0));
        assert_eq!(n("a.scm", ";; c\n(define a \"; no\") #| c\n|#\n#;(x)\n(display #\\;)\n"), (3, 2, 0));
        assert_eq!(n("a.nix", "# c\n{ a = \"#${b}\"; /* c */\n  s = ''\n    # text\n  ''; }\n"), (4, 1, 0));
        assert_eq!(n("de.ts", "<?xml version=\"1.0\"?>\n<TS>\n<!-- c -->\n</TS>\n"), (3, 1, 0));
        assert_eq!(n("a.ts", "// c\nlet a = 1;\n"), (1, 1, 0));
        assert_eq!(n("p.sage", "# c\nx = 1\n"), (1, 1, 0));
        assert_eq!(n("c.fish", "# c\nset -l a \"#x\"\n"), (1, 1, 0));
        assert_eq!(n("t.html", "{# c #}\n<p>{{ a }}</p>\n{% comment %}\n<p>x</p>\n{% endcomment %}\n<!-- c -->\n"), (1, 5, 0));
        // Thymeleaf: ${#...} is an expression; unclosed {# is no comment anywhere
        assert_eq!(n("t.html", "<html xmlns:th=\"x\">\n<p th:text=\"${#dates.format(d)}\">x</p>\n<p>{# c #}</p>\n</html>\n"), (4, 0, 0));
        assert_eq!(n("t.html", "<p>{{ a }}</p>\n<p>${#arr[@]}</p>\n<p>y</p>\n"), (3, 0, 0));
        assert_eq!(n("de.po", "# c\n#~ msgid \"old\"\nmsgid \"a\"\nmsgstr \"\"\n\"# text\"\n"), (3, 2, 0));
        assert_eq!(n("BUILD.gn", "# c\nsources = [ \"a#b.cc\" ]  # c\n"), (1, 1, 0));
        assert_eq!(n("a.json", "{\n  // c\n  \"a\": \"//x\", /* c */\n  \"b\": 1\n}\n"), (4, 1, 0));
        assert_eq!(n("a.cs", "var p = @\"C:\\dir\\\";\n// c\nvar s = $\"{(x ? \"}\" : \"y\")}\"; /* c */\n\"\"\"\n// raw\n\"\"\";\n"), (5, 1, 0));
        assert_eq!(n("a.mojom", "// c\ninterface A { B(string s); };\n"), (1, 1, 0));
        assert_eq!(n("de.xtb", "<?xml version=\"1.0\" ?>\n<!-- c -->\n<translationbundle/>\n"), (2, 1, 0));
        assert_eq!(n("t.xht", "<p>a</p>\n<!-- c -->\n"), (1, 1, 0));
        assert_eq!(n("t.xhtml", "<textarea id=\"a\"/>\n<!-- c -->\n<p/>\n"), (2, 1, 0));
        assert_eq!(n("a.css", "a { b: url(//x/y.png); } /* c\n*/\n"), (1, 1, 0));
        assert_eq!(n("a.scss", "$a: 1; // c\n// c\nb { c: url(http://x); }\n"), (2, 1, 0));
        assert_eq!(n("a.ts", "let a = <T>b; // c\nlet c = x < y;\n// c\n"), (2, 1, 0));
    }

    #[test]
    fn java_reader() {
        for (text, want) in [
            ("class A {\n  // c \\\n  int x = 1;\n  String s = \"/* not\"; /* c\n  */\n}\n", (4, 2, 0)),
            ("class B {\n  String tb = \"\"\"\n    // not a comment\n    /* also not */\n    \\\"\\\"\\\"\n    \"\"\";\n  /** doc\n   * line\n   */\n  char q = '\"'; // c\n}\n", (8, 3, 0)),
            (
                "package demo;\n\n/**\n * Javadoc comment\n * with multiple lines\n */\npublic class EdgeCases {\n    // trailing backslash should NOT splice next line \\\n    int afterBackslashComment = 1;\n\n    String s1 = \"/* not a comment */ // also not\";\n    String s2 = \"escaped quote \\\" // still string\";\n    char q1 = '\"'; // comment after char\n    char q2 = '\\'';\n\n    String tb = \"\"\"\n        // inside text block\n        /* also inside text block */\n        \\\"\\\"\\\" still inside\n        \"\"\"; // comment after text block\n\n    /* multi-line\n       comment */ int inlineCode = 2;\n}\n",
                (14, 6, 4),
            ),
        ] {
            assert_eq!(n("A.java", text), want, "{text}");
        }
    }

    #[test]
    fn html_reader() {
        for (text, want) in [
            ("<!DOCTYPE html>\n<!-- c\n-->\n<div title=\"<!-- not -->\">\n  <textarea><!-- literal --></textarea>\n  <title><!-- literal --></title>\n  <!--> <!-- c --!>\n</div>\n", (5, 3, 0)),
            ("<script>\n// js comment\nconst x = '<!--';\n</script>\n<script type=\"application/json\">\n{\"a\": \"// not js\"}\n</script>\n<style>\n/* css\n*/ body { color: red; }\n</style>\n", (9, 2, 0)),
        ] {
            assert_eq!(n("index.html", text), want, "{text}");
        }
    }

    #[test]
    fn gas_x86_arm() {
        for (text, want) in [
            ("# x86 comment\n#define FOO 1\nmovq $1, %rax # inline\nnop ; nop\n.asciz \"/* not */ // not\"\n/* multi\n   comment */\n", (4, 3, 0)),
            ("@ arm32 comment\nmov x0, #42 // arm64\n  # full line\n.text\n", (2, 2, 0)),
        ] {
            assert_eq!(n("a.s", text), want, "{text}");
        }
    }

    #[test]
    fn sql_postgres() {
        for (text, want) in [
            ("-- line comment\nSELECT 1; /* outer /* inner */\nstill comment */\nSELECT 'it''s -- not /* comment */';\n", (2, 2, 0)),
            ("SELECT 'backslash \\'; -- comment after literal backslash\nSELECT E'escaped \\' -- still string';\nSELECT \"col--name\", $tag$\n-- inside dollar quote\n/* also inside */\n$tag$;\n-- end\n", (6, 1, 0)),
        ] {
            assert_eq!(n("a.sql", text), want, "{text}");
        }
    }

    #[test]
    fn swift_and_kotlin() {
        assert_eq!(
            n("A.swift", "// c \\\nlet a = 1\n/* outer /* inner */ still */\nlet s = #\"/* not */ \\#(1 /* c */ + 2) \\#\"x\"#\"#\nlet m = \"\"\"\n// text\n\"\"\"\n"),
            (5, 2, 0)
        );
        assert_eq!(
            n("A.kt", "// c \\\nval a = 1\n/* outer /* inner */ */\nfun `// id`() {}\nval r = \"\"\"\\/* not */ ${1 /* c */}\"\"\"\n"),
            (3, 2, 0)
        );
    }
}
