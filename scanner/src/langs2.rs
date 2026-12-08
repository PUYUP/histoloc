//! Readers for Ruby (and ERB templates), Lua, Vim script, Dart and Svelte. Like the readers in langs.rs,
//! each finds the comments of a file; every other line with something on it is code. Checked against
//! the languages' own tools (Ruby's Ripper, Dart's scanner, Svelte's parser, tree-sitter for Lua and
//! Vim script), see the README.

use crate::langs::{css, js, nested_block_comment, quoted};
use crate::lines::{bom, eol, word};

// ---------------------------------------------------------------------------------------------- Ruby

struct Here {
    id: Vec<u8>,
    indent: bool, // <<- and <<~: the end word may be indented
}

struct Rb<'a> {
    d: &'a [u8],
    out: Vec<(usize, usize)>,
    heres: Vec<Here>,
    end: usize,
}

/// Comment spans of a Ruby program, and where the program ends (`__END__`: what follows is text).
pub fn ruby(d: &[u8]) -> (Vec<(usize, usize)>, usize) {
    let mut r = Rb { d, out: Vec::new(), heres: Vec::new(), end: d.len() };
    rb_code(&mut r, bom(d), false);
    (r.out, r.end)
}

/// Words after which an expression starts (so "/" opens a pattern, "%" a literal).
const RB_BEFORE_VALUE: &[&[u8]] = &[
    b"if", b"unless", b"while", b"until", b"and", b"or", b"not", b"return", b"when", b"in", b"case", b"then", b"else",
    b"elsif", b"do", b"begin", b"yield", b"break", b"next", b"puts", b"print", b"p", b"raise", b"assert", b"refute",
    b"assert_match", b"assert_no_match", b"assert_equal", b"split", b"scan", b"gsub", b"sub", b"match", b"index",
];

fn rb_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn rb_word(b: u8) -> bool {
    word(b) || b >= 0x80
}

/// Ruby code from i; inside "#{...}" (`interp`) it ends after the closing brace.
fn rb_code(r: &mut Rb, mut i: usize, interp: bool) -> usize {
    let d = r.d;
    let mut value = false; // the last token ends a value: "/" divides, "%" takes the remainder
    let mut depth = 0usize;
    let mut after_dot = false;
    while i < d.len() {
        let line_start = i == 0 || d[i - 1] == b'\n';
        let space_before = i > 0 && matches!(d[i - 1], b' ' | b'\t');
        let next = d.get(i + 1).copied();
        let next_space = next.is_none_or(rb_space);
        let dot = after_dot;
        after_dot = false;
        match d[i] {
            b'\n' => {
                i += 1;
                if !r.heres.is_empty() {
                    i = rb_heres(r, i);
                }
                value = false;
            }
            b' ' | b'\t' | b'\r' => {
                i += 1;
                after_dot = dot;
            }
            b'\\' => i += 2,
            b'#' => {
                let e = eol(d, i);
                r.out.push((i, e));
                i = e;
            }
            b'=' if line_start && d[i..].starts_with(b"=begin") && d.get(i + 6).is_none_or(|b| rb_space(*b)) => {
                let s = i;
                i = eol(d, i);
                while i < d.len() {
                    i += 1; // the newline
                    if d[i..].starts_with(b"=end") && d.get(i + 4).is_none_or(|b| rb_space(*b)) {
                        i = eol(d, i);
                        break;
                    }
                    i = eol(d, i);
                }
                r.out.push((s, i.min(d.len())));
            }
            b'_' if line_start && !interp && d[i..].starts_with(b"__END__") && matches!(&d[i + 7..], [] | [b'\n', ..] | [b'\r', b'\n', ..]) => {
                r.end = i + 7;
                return d.len();
            }
            b'"' | b'`' => {
                i = rb_string(r, i + 1, d[i], true);
                value = true;
            }
            b'\'' => {
                i = rb_string(r, i + 1, b'\'', false);
                value = true;
            }
            b'?' if (!value || space_before && !next_space) && !next_space => {
                // a character: ?a ?" ?\n
                let n = d[i + 1];
                let len = if n == b'\\' { 2 + utf8_len(d.get(i + 2).copied().unwrap_or(0)) } else { utf8_len(n) };
                if n == b'\\' || !d.get(i + 1 + len).is_some_and(|b| rb_word(*b)) {
                    i += 1 + len;
                    value = true;
                } else {
                    i += 1;
                    value = false;
                }
            }
            b':' if next == Some(b':') => {
                i += 2;
                value = false;
                after_dot = true;
            }
            b':' if matches!(next, Some(b'"' | b'\'')) => {
                i = rb_string(r, i + 2, d[i + 1], d[i + 1] == b'"');
                value = true;
            }
            b':' if next.is_some_and(|b| rb_word(b) || b == b'@' || b == b'$') => {
                i += 2;
                while i < d.len() && (rb_word(d[i]) || d[i] == b'@') {
                    i += 1;
                }
                if matches!(d.get(i), Some(b'?' | b'!' | b'=')) && !matches!(d.get(i + 1), Some(b'=' | b'>' | b'~')) {
                    i += 1;
                }
                value = true;
            }
            b':' if !value && next.is_some_and(|b| b"+-*/%<>=!~^&|[".contains(&b)) => {
                // an operator's name, as in :/ or :<<
                i += 1;
                while i < d.len() && b"+-*/%<>=!~^&|[]@".contains(&d[i]) {
                    i += 1;
                }
                value = true;
            }
            b'%' if (!value || space_before && !next_space && next != Some(b'=')) && rb_percent(d, i).is_some() => {
                let (k, interp_lit, pattern) = rb_percent(d, i).unwrap();
                i = rb_string(r, k + 1, d[k], interp_lit);
                if pattern {
                    i += d[i..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
                }
                value = true;
            }
            b'/' if !value || space_before && !next_space && next != Some(b'=') => {
                i = rb_string(r, i + 1, b'/', true);
                i += d[i..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
                value = true;
            }
            b'<' if next == Some(b'<') && (!value || space_before && !d.get(i + 2).is_none_or(|b| rb_space(*b))) && rb_heredoc(d, i + 2).is_some() => {
                let (here, e) = rb_heredoc(d, i + 2).unwrap();
                r.heres.push(here);
                i = e;
                value = true;
            }
            b'$' if next.is_some_and(|b| !rb_word(b) && !rb_space(b)) => {
                i += 2; // $' $" $/ $~ ...
                value = true;
            }
            b'{' => {
                depth += 1;
                i += 1;
                value = false;
            }
            b'}' => {
                if interp && depth == 0 {
                    return i + 1;
                }
                depth = depth.saturating_sub(1);
                i += 1;
                value = true;
            }
            b')' | b']' => {
                i += 1;
                value = true;
            }
            b'.' => {
                i += 1;
                value = false;
                after_dot = d.get(i) != Some(&b'.');
            }
            b'&' if next == Some(b'.') => {
                i += 2;
                value = false;
                after_dot = true;
            }
            b if rb_word(b) || b == b'@' => {
                let s = i;
                while i < d.len() && (rb_word(d[i]) || d[i] == b'@') {
                    i += 1;
                }
                // a method's name may end in ? or !
                if matches!(d.get(i), Some(b'?' | b'!')) && !matches!(d.get(i + 1), Some(b'=' | b':')) && !d[s].is_ascii_digit() {
                    let q = d[i] == b'?';
                    // "x ?a : b" stays a condition; "empty?" is a name
                    if !q || !d.get(i + 1).is_some_and(|b| rb_word(*b)) {
                        i += 1;
                    }
                }
                let w = &d[s..i];
                if dot {
                    value = true;
                } else if w == b"def" {
                    // the name may be an operator: def /(other), def `(cmd), def <<(x)
                    let mut k = i;
                    while matches!(d.get(k), Some(b' ' | b'\t')) {
                        k += 1;
                    }
                    if let Some(self_dot) = d.get(k..).filter(|t| t.starts_with(b"self.")) {
                        k += 5;
                        let _ = self_dot;
                    }
                    if d.get(k).is_some_and(|b| b"+-*/%<>=!~^&|[`".contains(b)) {
                        while k < d.len() && b"+-*/%<>=!~^&|[]`@".contains(&d[k]) {
                            k += 1;
                        }
                        i = k;
                    }
                    value = true;
                } else {
                    value = !RB_BEFORE_VALUE.contains(&w);
                }
            }
            _ => {
                i += 1;
                value = false;
            }
        }
    }
    d.len()
}

fn utf8_len(b: u8) -> usize {
    match b {
        0xf0.. => 4,
        0xe0.. => 3,
        0xc0.. => 2,
        _ => 1,
    }
}

/// A % literal at i: (position of its opening delimiter, interpolates, is a pattern).
fn rb_percent(d: &[u8], i: usize) -> Option<(usize, bool, bool)> {
    let mut k = i + 1;
    let kind = *d.get(k)?;
    let letter = b"qQwWiIrsx".contains(&kind);
    if letter {
        k += 1;
    }
    let delim = *d.get(k)?;
    if delim.is_ascii_alphanumeric() || rb_space(delim) || delim >= 0x80 || !letter && delim == b'=' {
        return None;
    }
    let interp = !letter || b"QWIrx".contains(&kind);
    Some((k, interp, kind == b'r'))
}

/// A here document's start after "<<": its end word and where the start ends.
fn rb_heredoc(d: &[u8], mut i: usize) -> Option<(Here, usize)> {
    let indent = matches!(d.get(i), Some(b'~' | b'-'));
    if indent {
        i += 1;
    }
    match *d.get(i)? {
        q @ (b'"' | b'\'' | b'`') => {
            let e = i + 1 + d[i + 1..].iter().position(|b| *b == q || *b == b'\n')?;
            (d[e] == q).then(|| (Here { id: d[i + 1..e].to_vec(), indent }, e + 1))
        }
        b if b.is_ascii_alphabetic() || b == b'_' => {
            let e = i + d[i..].iter().take_while(|b| word(**b)).count();
            Some((Here { id: d[i..e].to_vec(), indent }, e))
        }
        _ => None,
    }
}

/// Skip the bodies of the here documents started on the line before i.
fn rb_heres(r: &mut Rb, mut i: usize) -> usize {
    let d = r.d;
    for h in std::mem::take(&mut r.heres) {
        while i < d.len() {
            let e = eol(d, i);
            let mut line = &d[i..e];
            if line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            if h.indent {
                line = line.trim_ascii_start();
            }
            i = (e + 1).min(d.len());
            if line == h.id.as_slice() {
                break;
            }
        }
    }
    i
}

/// A string from i (after its opening delimiter) to after its closing one. Brackets nest.
fn rb_string(r: &mut Rb, mut i: usize, open: u8, interp: bool) -> usize {
    let d = r.d;
    let close = match open {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        b => b,
    };
    let mut nest = 0usize;
    while i < d.len() {
        match d[i] {
            b'\\' => i += 2,
            b'#' if interp && d.get(i + 1) == Some(&b'{') => i = rb_code(r, i + 2, true),
            b'\n' if !r.heres.is_empty() => {
                i += 1;
                i = rb_heres(r, i);
            }
            b if b == close && nest == 0 => return i + 1,
            b if b == close => {
                nest -= 1;
                i += 1;
            }
            b if b == open && open != close => {
                nest += 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    d.len()
}

// ----------------------------------------------------------------------------------------------- ERB

/// ERB tags of a template: comment spans (inside the tags) and where the tags are. Outside the tags is
/// the text of the file the template makes.
pub fn erb(d: &[u8]) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let (mut comments, mut tags) = (Vec::new(), Vec::new());
    let mut i = 0;
    while let Some(p) = crate::lines::find(d, i, b"<%") {
        if d.get(p + 2) == Some(&b'%') {
            i = p + 3; // <%% writes "<%"
            continue;
        }
        let close = crate::lines::find(d, p + 2, b"%>").unwrap_or(d.len());
        let end = (close + 2).min(d.len());
        tags.push((p, end));
        if d.get(p + 2) == Some(&b'#') {
            comments.push((p, end));
        } else {
            let mut a = p + 2;
            while matches!(d.get(a), Some(b'=' | b'-')) && a < close {
                a += 1;
            }
            let b = if close > a && d[close - 1] == b'-' { close - 1 } else { close };
            let (spans, _) = ruby(&d[a..b]);
            comments.extend(spans.into_iter().map(|(s, e)| (a + s, a + e)));
        }
        i = end;
    }
    (comments, tags)
}

// ----------------------------------------------------------------------------------------------- Lua

/// Lua: "--" to the end of the line, "--[[ ... ]]" (with "=" between the brackets: "--[==[ ... ]==]"),
/// strings and long strings. A first line starting with "#" is skipped by Lua: a comment.
pub fn lua(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = bom(d);
    if d.get(i) == Some(&b'#') {
        let e = eol(d, i);
        out.push((i, e));
        i = e;
    }
    while i < d.len() {
        match d[i] {
            b'-' if d.get(i + 1) == Some(&b'-') => {
                let s = i;
                i = match lua_long(d, i + 2) {
                    Some(e) => e,
                    None => eol(d, i),
                };
                out.push((s, i));
            }
            b'"' | b'\'' => i = quoted(d, i, false),
            b'[' => i = lua_long(d, i).unwrap_or(i + 1),
            _ => i += 1,
        }
    }
    out
}

/// A long bracket at i ("[[" or "[==["): where it ends.
fn lua_long(d: &[u8], i: usize) -> Option<usize> {
    if d.get(i) != Some(&b'[') {
        return None;
    }
    let level = d[i + 1..].iter().take_while(|b| **b == b'=').count();
    if d.get(i + 1 + level) != Some(&b'[') {
        return None;
    }
    let mut close = vec![b']'];
    close.extend(std::iter::repeat_n(b'=', level));
    close.push(b']');
    Some(crate::lines::find(d, i + 2 + level, &close).map_or(d.len(), |p| p + close.len()))
}

// ---------------------------------------------------------------------------------------- Vim script

/// Vim script, line by line. A line starting with `"` is a comment (also `"\ ` between continued
/// lines); in Vim9 script (a file starting with `vim9script`, or a `def` function) comments start
/// with `#` and `"` starts a string. Here documents (`let x =<< END`) are text of the program; the
/// Lua inside `lua << EOF` is read as Lua.
pub fn vim(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = bom(d);
    let mut vim9_file = false;
    let mut checked = false;
    let mut defs: Vec<bool> = Vec::new(); // functions open around the line: true for def (Vim9)
    let mut keymap = false; // after "loadkeymap": a table of keys, comments start with `"`
    let mut in_str = false; // a "string" left open at the end of the line, continued on the next
    while i < d.len() {
        let e = eol(d, i);
        let line = &d[i..e];
        let t = line.trim_ascii_start();
        if keymap {
            if t.starts_with(b"\"") {
                out.push((i, e));
            }
            i = (e + 1).min(d.len());
            continue;
        }
        let w = t.trim_ascii_end();
        if w.len() >= 5 && b"loadkeymap".starts_with(w) {
            keymap = true;
        }
        let t = &t[t.iter().take_while(|b| matches!(b, b':' | b' ' | b'\t')).count()..];
        let next = (e + 1).min(d.len());
        if !checked && !t.is_empty() && !t.starts_with(b"\"") && !t.starts_with(b"#") {
            vim9_file = t.starts_with(b"vim9script") && !t.get(10).is_some_and(|b| word(*b));
            checked = true;
        }
        let vim9 = defs.last().copied().unwrap_or(vim9_file);
        // the last continued line may add only a comment: \" ...
        let continued = t.starts_with(b"\\");
        let continued_comment = !vim9 && continued && !in_str && {
            let r = t[1..].trim_ascii_start();
            let last = !d[next..eol(d, next)].trim_ascii_start().starts_with(b"\\");
            last && r.starts_with(b"\"") && !r[1..].contains(&b'"')
        };
        if !(t.starts_with(b"\"") && !vim9) && !continued_comment {
            in_str = vim_open_string(if continued { &t[1..] } else { t }, continued && in_str);
        }
        if !vim9 && t.starts_with(b"\"") || vim9 && t.starts_with(b"#") && !t.starts_with(b"#{") || continued_comment {
            out.push((i, e));
            i = next;
            continue;
        }
        let w = first_words(t);
        match w.as_slice() {
            [b"def" | b"def!", ..] | [b"export" | b"static" | b"public", b"def" | b"def!", ..] => defs.push(true),
            [f, ..] if is_function(f) => defs.push(false),
            [b"export" | b"static" | b"public", f, ..] if is_function(f) => defs.push(false),
            [f, ..] if f.starts_with(b"enddef") || is_endfunction(f) => {
                defs.pop();
            }
            _ => {}
        }
        i = next;
        if let Some((marker, trim, script)) = vim_heredoc(t) {
            let body = i;
            let mut body_end = d.len();
            while i < d.len() {
                let e = eol(d, i);
                let l = &d[i..e];
                let l = if trim { l.trim_ascii_start() } else { l };
                let l = l.strip_suffix(b"\r").unwrap_or(l);
                if l == marker.as_slice() {
                    body_end = i;
                    i = (e + 1).min(d.len());
                    break;
                }
                i = (e + 1).min(d.len());
            }
            if let Some(l) = script {
                // whole comment lines of the script inside
                let mut k = body;
                for c in crate::lines::comment_lines(l, &d[body..body_end]) {
                    let e = eol(d, k);
                    if c {
                        out.push((k, e));
                    }
                    k = (e + 1).min(d.len());
                }
            }
        }
    }
    out
}

/// Whether a "string" is still open at the end of these bytes.
fn vim_open_string(s: &[u8], mut open: bool) -> bool {
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'\\' if open => i += 1,
            b'"' => open = !open,
            b'\'' if !open => i += s[i + 1..].iter().position(|b| *b == b'\'').map_or(s.len(), |p| p + 1),
            _ => {}
        }
        i += 1;
    }
    open
}

fn first_words(t: &[u8]) -> Vec<&[u8]> {
    t.split(|b| matches!(b, b' ' | b'\t' | b'(')).filter(|w| !w.is_empty()).take(3).collect()
}

fn is_function(w: &[u8]) -> bool {
    let w = w.strip_suffix(b"!").unwrap_or(w);
    w.len() >= 2 && b"function".starts_with(w) && w.starts_with(b"fu")
}

fn is_endfunction(w: &[u8]) -> bool {
    w.len() >= 4 && b"endfunction".starts_with(w) && w.starts_with(b"endf")
}

/// A here document started on this line: its end marker, whether it may be indented, the language inside.
fn vim_heredoc(t: &[u8]) -> Option<(Vec<u8>, bool, Option<tokei::LanguageType>)> {
    let p = crate::lines::find(t, 0, b"<<")?;
    let head = &t[..p];
    let w = head.split(|b| matches!(b, b' ' | b'\t')).find(|w| !w.is_empty()).unwrap_or_default();
    let script = matches!(w, b"lua" | b"python" | b"python3" | b"py" | b"py3" | b"pyx" | b"pythonx" | b"perl" | b"ruby" | b"tcl" | b"mzscheme");
    let assign = head.trim_ascii_end().ends_with(b"=") && matches!(w, b"let" | b"var" | b"const" | b"final" | b"cons" | b"const!");
    if !script && !assign || head[head.trim_ascii_end().len()..].len() != head.len() - head.trim_ascii_end().len() {
        return None;
    }
    let mut rest: Vec<&[u8]> = t[p + 2..].split(|b| matches!(b, b' ' | b'\t' | b'\r')).filter(|w| !w.is_empty()).collect();
    let mut trim = false;
    while let Some(w) = rest.first() {
        match *w {
            b"trim" => trim = true,
            b"eval" => {}
            _ => break,
        }
        rest.remove(0);
    }
    let marker = match rest.as_slice() {
        [] if script => b".".to_vec(),
        [m] => m.to_vec(),
        _ => return None,
    };
    if assign && !marker.first().is_some_and(|b| b.is_ascii_uppercase() || !b.is_ascii_lowercase()) {
        return None;
    }
    use tokei::LanguageType as L;
    let lang = match w {
        b"lua" => Some(L::Lua),
        b"python" | b"python3" | b"py" | b"py3" | b"pyx" | b"pythonx" => Some(L::Python),
        b"perl" => Some(L::Perl),
        b"ruby" => Some(L::Ruby),
        _ => None,
    };
    Some((marker, trim, lang))
}

// ---------------------------------------------------------------------------------------------- Dart

/// Dart (and Groovy, Gradle): "//", nested "/* */", strings ('', "", ''' ''', """ """, raw r'') with
/// ${...} inside.
pub fn dart(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    dart_code(d, bom(d), &mut out, false);
    out
}

fn dart_code(d: &[u8], mut i: usize, out: &mut Vec<(usize, usize)>, interp: bool) -> usize {
    let mut depth = 0usize;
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
            b'r' if matches!(d.get(i + 1), Some(b'"' | b'\'')) && (i == 0 || !word(d[i - 1])) => {
                i = dart_string(d, i + 1, true, out);
            }
            b'"' | b'\'' => i = dart_string(d, i, false, out),
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                if interp && depth == 0 {
                    return i + 1;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }
    d.len()
}

/// A string from its opening quote at i.
fn dart_string(d: &[u8], i: usize, raw: bool, out: &mut Vec<(usize, usize)>) -> usize {
    let q = d[i];
    let triple = d.get(i..i + 3) == Some(&[q, q, q][..]);
    let mut i = i + if triple { 3 } else { 1 };
    while i < d.len() {
        match d[i] {
            b'\\' if !raw => i += 2,
            b'\n' if !triple => return i,
            b'$' if !raw && d.get(i + 1) == Some(&b'{') => i = dart_code(d, i + 2, out, true),
            b if b == q && (!triple || d.get(i..i + 3) == Some(&[q, q, q][..])) => return i + if triple { 3 } else { 1 },
            _ => i += 1,
        }
    }
    d.len()
}

// -------------------------------------------------------------------------------------------- Svelte

/// Svelte components: HTML comments, the script (JavaScript or TypeScript), the style (CSS, or SCSS,
/// Less), and the JavaScript expressions in braces in the markup.
pub fn svelte(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = bom(d);
    while i < d.len() {
        match d[i] {
            b'<' if d[i..].starts_with(b"<!--") => {
                let e = crate::lines::find(d, i + 4, b"-->").map_or(d.len(), |p| p + 3);
                out.push((i, e));
                i = e;
            }
            b'<' if d.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/') => {
                let s = i + 1 + (d[i + 1] == b'/') as usize;
                let mut j = s;
                while j < d.len() && !matches!(d[j], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/' | b'{') {
                    j += 1;
                }
                let tag = &d[s..j];
                let attrs_start = j;
                // attributes: quoted values, and expressions in braces (which may hold ">")
                while j < d.len() && d[j] != b'>' {
                    match d[j] {
                        b'"' | b'\'' => {
                            let q = d[j];
                            j += 1;
                            while j < d.len() && d[j] != q {
                                if d[j] == b'{' {
                                    j = svelte_expr(d, j, &mut out);
                                } else {
                                    j += 1;
                                }
                            }
                            j += 1;
                        }
                        b'{' => j = svelte_expr(d, j, &mut out),
                        // a value without quotes runs to white space: href=//example.com
                        b'=' if !matches!(d.get(j + 1), Some(b'"' | b'\'' | b'{')) => {
                            j += 1;
                            while j < d.len() && !matches!(d[j], b' ' | b'\t' | b'\n' | b'\r' | b'>') {
                                j += 1;
                            }
                        }
                        // comments between attributes (Svelte 5)
                        b'/' if d.get(j + 1) == Some(&b'/') => {
                            let e = eol(d, j);
                            out.push((j, e));
                            j = e;
                        }
                        b'/' if d.get(j + 1) == Some(&b'*') => {
                            let e = crate::lines::find(d, j + 2, b"*/").map_or(d.len(), |p| p + 2);
                            out.push((j, e));
                            j = e;
                        }
                        _ => j += 1,
                    }
                }
                let attrs = &d[attrs_start..j.min(d.len())];
                let body = (j + 1).min(d.len());
                let closing = d[i + 1] == b'/';
                if !closing && attrs.last() != Some(&b'/') && (tag == b"script" || tag == b"style") {
                    let end = crate::lines::find(d, body, if tag == b"script" { b"</script" } else { b"</style" }).unwrap_or(d.len());
                    let spans = if tag == b"script" {
                        js(&d[body..end], false)
                    } else {
                        let lang = |l: &[u8]| crate::lines::find(attrs, 0, l).is_some();
                        css(&d[body..end], lang(b"scss") || lang(b"less") || lang(b"sass"))
                    };
                    out.extend(spans.into_iter().map(|(s, e)| (body + s, body + e)));
                    i = end;
                } else {
                    i = body;
                }
            }
            b'{' => i = svelte_expr(d, i, &mut out),
            _ => i += 1,
        }
    }
    out
}

/// A JavaScript expression in braces from i (at "{") to after its closing brace.
fn svelte_expr(d: &[u8], mut i: usize, out: &mut Vec<(usize, usize)>) -> usize {
    let mut depth = 0usize;
    while i < d.len() {
        match d[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return i;
                }
            }
            b'"' | b'\'' => i = quoted(d, i, false),
            b'`' => {
                i += 1;
                while i < d.len() && d[i] != b'`' {
                    match d[i] {
                        b'\\' => i += 2,
                        b'$' if d.get(i + 1) == Some(&b'{') => i = svelte_expr(d, i + 1, out),
                        _ => i += 1,
                    }
                }
                i += 1;
            }
            b'/' if d.get(i + 1) == Some(&b'/') => {
                let e = eol(d, i);
                out.push((i, e));
                i = e;
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                let e = crate::lines::find(d, i + 2, b"*/").map_or(d.len(), |p| p + 2);
                out.push((i, e));
                i = e;
            }
            _ => i += 1,
        }
    }
    d.len().min(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(spans: &[(usize, usize)], d: &str) -> Vec<char> {
        // per line: c code, m comment, b blank
        let d = d.as_bytes();
        let mut out = Vec::new();
        let (mut code, mut com) = (false, false);
        for (i, b) in d.iter().enumerate() {
            let in_c = spans.iter().any(|(s, e)| *s <= i && i < *e);
            match b {
                b'\n' => {
                    out.push(if code { 'c' } else if com { 'm' } else { 'b' });
                    (code, com) = (false, false);
                }
                b' ' | b'\t' | b'\r' => {}
                _ if in_c => com = true,
                _ => code = true,
            }
        }
        out
    }

    #[test]
    fn ruby_reader() {
        let cases: &[(&str, &str)] = &[
            ("# a\nx = 1 # b\n", "mc"),
            ("=begin\nx\n=end\ny\n", "mmmc"),
            ("x = <<~EOS\n  # not\n  EOS\n# yes\n", "cccm"),
            ("a = %w[# b]\n# c\n", "cm"),
            ("x = \"#{y # z\n}\"\n# c\n", "ccm"),
            ("x = y / 2 # d\n# e\n", "cm"),
            ("x = foo.split /#/\n# e\n", "cm"),
            ("c = ?#\n# e\n", "cm"),
            ("h = $'\n# e\n", "cm"),
            ("class << self\n  # e\nend\n", "cmc"),
            ("def /(o)\n  # e\nend\n", "cmc"),
            ("s = :\"a#b\"\n# e\n", "cm"),
            ("a = x ? 'b' : 'c' # e\n# f\n", "cm"),
            ("foo(<<-A, <<B)\n#a\n  A\n#b\nB\n# c\n", "cccccm"),
        ];
        for (src, want) in cases {
            let (spans, _) = ruby(src.as_bytes());
            assert_eq!(lines(&spans, src).iter().collect::<String>(), *want, "{src:?}");
        }
        let (_, end) = ruby(b"x\n__END__\n# data\n");
        assert_eq!(end, 9);
    }

    #[test]
    fn erb_reader() {
        let src = "<%# a %>\n<% if x # b %>\n<%= y %>\n<%% z %>\n";
        let (c, t) = erb(src.as_bytes());
        assert_eq!(lines(&c, src).iter().collect::<String>(), "mccc");
        assert_eq!(t.len(), 3);
    }

    #[test]
    fn lua_reader() {
        let src = "#!/usr/bin/lua\n-- a\nx = '--' --[==[\nb\n]==] y = [[\n-- c\n]]\n";
        assert_eq!(lines(&lua(src.as_bytes()), src).iter().collect::<String>(), "mmcmccc");
    }

    #[test]
    fn vim_reader() {
        let src = "\" a\nlet x = 1 \" b\nlet y =<< trim END\n  \" c\n  END\nlua << EOF\n-- d\nx = 1\nEOF\ndef F()\n  # e\n  \"s\"->G()\nenddef\n";
        assert_eq!(lines(&vim(src.as_bytes()), src).iter().collect::<String>(), "mcccccmcccmcc");
    }

    #[test]
    fn dart_reader() {
        let src = "// a\nvar s = '${x /* y */}' // b\n/* c /* d */ e */\nvar r = r'//';\n";
        assert_eq!(lines(&dart(src.as_bytes()), src).iter().collect::<String>(), "mcmc");
    }

    #[test]
    fn svelte_reader() {
        let src = "<script lang=\"ts\">\n  // a\n  let x: number = 1;\n</script>\n<!-- b -->\n<button onclick={() => {\n  // c\n  x++;\n}}>{x}</button>\n<style lang=\"scss\">\n  // d\n  p { color: red; }\n</style>\n";
        assert_eq!(lines(&svelte(src.as_bytes()), src).iter().collect::<String>(), "cmccmcmcccmcc");
    }
}
