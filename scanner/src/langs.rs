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

/// End of a quoted string starting at i (the quote), with backslash escapes. `lines`: the string may
/// span lines; otherwise it ends with its line.
fn quoted(d: &[u8], mut i: usize, lines: bool) -> usize {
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
        assert_eq!(n("a.css", "a { b: url(//x/y.png); } /* c\n*/\n"), (1, 1, 0));
        assert_eq!(n("a.scss", "$a: 1; // c\n// c\nb { c: url(http://x); }\n"), (2, 1, 0));
        assert_eq!(n("a.ts", "let a = <T>b; // c\nlet c = x < y;\n// c\n"), (2, 1, 0));
    }
}
