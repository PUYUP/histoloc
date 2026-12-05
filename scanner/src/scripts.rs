//! Readers for Perl and shell scripts, where quotes, here-documents and patterns may hold a "#".

use crate::lines::{bom, eol, find, splice, word, Marks};

/// Here-documents announced on a line; their text starts on the next one.
struct Here {
    end: Vec<u8>,
    indent: bool, // the end may be indented
    tabs: bool,   // only with tabs (shell), not with spaces
}

/// Position after the here-documents that start at i, the beginning of a line.
fn skip_heres(d: &[u8], mut i: usize, heres: &mut Vec<Here>) -> usize {
    for h in heres.drain(..) {
        while i < d.len() {
            let e = eol(d, i);
            let mut l = d[i..e].strip_suffix(b"\r").unwrap_or(&d[i..e]);
            if h.indent {
                let n = l.iter().take_while(|b| **b == b'\t' || !h.tabs && **b == b' ').count();
                l = &l[n..];
            }
            i = (e + 1).min(d.len());
            if l == h.end {
                break;
            }
        }
    }
    i
}

fn closing(open: u8) -> u8 {
    match open {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        b => b,
    }
}

/// End of text between delimiters, i being the opening one.
fn delimited(d: &[u8], i: usize) -> usize {
    let (open, close) = (d[i], closing(d[i]));
    let (mut i, mut depth) = (i + 1, 1);
    while i < d.len() {
        match d[i] {
            b'\\' => i += 1,
            b if b == close => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            b if b == open => depth += 1,
            _ => {}
        }
        i += 1;
    }
    d.len()
}

/// Words after which a value follows, so that "/" starts a pattern.
const BEFORE_VALUE: [&[u8]; 34] = [
    b"if", b"unless", b"while", b"until", b"and", b"or", b"not", b"xor", b"split", b"grep", b"map", b"join", b"return", b"push", b"unshift", b"x", b"lt", b"gt",
    b"le", b"ge", b"eq", b"ne", b"cmp", b"when", b"print", b"elsif", b"foreach", b"for", b"do", b"else", b"defined", b"die", b"ok", b"like",
];

pub fn perl(m: &mut Marks) {
    let d = m.d;
    let mut i = bom(d);
    let mut heres: Vec<Here> = Vec::new();
    let mut value = false; // the last thing was a value: "/" divides, "<<" shifts
    let mut after = b' '; // the last character that was no space
    while i < d.len() {
        let start = i;
        let line_start = i == 0 || d[i - 1] == b'\n';
        if line_start && d[i] == b'=' && d.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic()) {
            i = pod(d, i);
            m.mark(start, i, true);
            continue;
        }
        match d[i] {
            b'\n' => {
                i += 1;
                m.mark(start, i, false);
                if !heres.is_empty() {
                    let e = skip_heres(d, i, &mut heres);
                    m.mark(i, e, false);
                    i = e;
                }
                continue;
            }
            b' ' | b'\t' | b'\r' | 0x0c => {
                i += 1;
                continue;
            }
            b'#' => {
                i = eol(d, i);
                m.mark(start, i, true);
                continue;
            }
            b'"' | b'\'' | b'`' => {
                i = delimited(d, i);
                value = true;
            }
            b'$' => {
                i += 1;
                while d.get(i) == Some(&b'$') && d.get(i + 1).is_some_and(|b| word(*b) || b"${:".contains(b)) {
                    i += 1;
                }
                if d.get(i) == Some(&b'#') && d.get(i + 1).is_some_and(|b| word(*b) || b"${".contains(b)) {
                    i += 1; // $#list
                    while d.get(i) == Some(&b'$') {
                        i += 1;
                    }
                }
                i = match d.get(i) {
                    Some(b'{') if d.get(i + 1) == Some(&b'^') => find(d, i, b"}").map_or(d.len(), |p| p + 1),
                    Some(b'{') => i, // ${ name } or ${ code }: read as code
                    Some(b) if word(*b) || *b == b':' && d.get(i + 1) == Some(&b':') => name(d, i),
                    Some(b'^') => i + 2,
                    Some(b) if !b.is_ascii_whitespace() => i + 1, // $/ $' $" and others
                    _ => i,
                };
                value = true;
            }
            b'@' | b'%' | b'&' if !value && d.get(i + 1).is_some_and(|b| word(*b) || b"$:".contains(b)) => {
                i += 1;
                if d[i] != b'$' {
                    i = name(d, i);
                    value = true;
                }
            }
            b'<' if d[i..].starts_with(b"<<") => {
                let mut k = i + 2;
                let indent = d.get(k) == Some(&b'~');
                k += indent as usize;
                let h = match d.get(k) {
                    Some(q @ (b'"' | b'\'')) => find(&d[..eol(d, k)], k + 1, &[*q]).map(|e| (d[k + 1..e].to_vec(), e + 1)),
                    Some(b) if word(*b) && !b.is_ascii_digit() => {
                        let e = k + d[k..].iter().take_while(|b| word(**b)).count();
                        Some((d[k..e].to_vec(), e))
                    }
                    _ => None,
                };
                // "print $file <<END" looks like a shift: what tells is a line that ends the text
                let ends = |end: &[u8]| d[eol(d, i)..].split(|b| *b == b'\n').any(|l| if indent { l.trim_ascii() == end } else { l.strip_suffix(b"\r").unwrap_or(l) == end });
                i = match h.filter(|h| !value || ends(&h.0)) {
                    Some((end, e)) => {
                        heres.push(Here { end, indent, tabs: false });
                        value = true;
                        e
                    }
                    None => {
                        value = false;
                        i + 2
                    }
                };
            }
            b'/' if !value => {
                i = modifiers(d, delimited(d, i));
                value = true;
            }
            b'/' => {
                i += 1 + (d.get(i + 1) == Some(&b'/')) as usize; // "//": the value if defined
                value = false;
            }
            b if word(b) => {
                i = name(d, i);
                let w = &d[start..i];
                if line_start && matches!(w, b"__END__" | b"__DATA__") {
                    m.mark(start, i, false);
                    return perl_rest(m, i);
                }
                let mut k = i;
                while matches!(d.get(k), Some(b' ' | b'\t')) {
                    k += 1;
                }
                let file_test = after == b'-' && d[start - 1] == b'-' && w.len() == 1; // -s $file
                let key = after == b'>' && start >= 2 && d[..start].trim_ascii_end().ends_with(b"->")
                    || d[k..].starts_with(b"=>")
                    || after == b'{' && d.get(k) == Some(&b'}')
                    || d[..start].trim_ascii_end().ends_with(b"sub");
                let parts = match w {
                    _ if key || file_test => 0,
                    b"q" | b"qq" | b"qw" | b"qx" | b"qr" | b"m" => 1,
                    b"s" | b"tr" | b"y" => 2,
                    _ => 0,
                };
                // the delimiter may follow after spaces, "#" only directly
                let mut k = i;
                if parts > 0 {
                    while d.get(k).is_some_and(|b| b.is_ascii_whitespace()) {
                        k += 1;
                    }
                }
                let delim = d.get(k).filter(|b| !b.is_ascii_whitespace() && !(k > i && (**b == b'#' || word(**b))) && **b != b')' && !(k > i && b",;".contains(b)) && !(**b == b'=' && k > i));
                if let Some(open) = delim.filter(|_| parts > 0) {
                    let pair = closing(*open) != *open;
                    i = delimited(d, k);
                    if parts == 2 {
                        if pair {
                            while d.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
                                i += 1;
                            }
                            if i < d.len() {
                                i = delimited(d, i);
                            }
                        } else {
                            i = delimited(d, i - 1);
                        }
                    }
                    if matches!(w, b"m" | b"qr" | b"s" | b"tr" | b"y") {
                        i = modifiers(d, i);
                    }
                    value = true;
                } else {
                    value = key || !file_test && !BEFORE_VALUE.contains(&w);
                }
            }
            b => {
                i += 1;
                value = matches!(b, b')' | b']' | b'}');
            }
        }
        let i2 = i.min(d.len());
        m.mark(start, i2, false);
        i = i2;
        after = d[i - 1];
    }
}

/// The letters after a pattern, as in /x/gs.
fn modifiers(d: &[u8], i: usize) -> usize {
    i + d.get(i..).unwrap_or_default().iter().take_while(|b| b.is_ascii_alphabetic()).count()
}

fn name(d: &[u8], mut i: usize) -> usize {
    while i < d.len() && (word(d[i]) || d[i] == b':' && d.get(i + 1) == Some(&b':') || d[i] == b':' && d[i - 1] == b':') {
        i += 1;
    }
    i
}

/// Documentation: to the end of the "=cut" line.
fn pod(d: &[u8], mut i: usize) -> usize {
    while i < d.len() {
        let e = eol(d, i);
        let cut = d[i..e].starts_with(b"=cut") && !d.get(i + 4).is_some_and(|b| word(*b));
        i = (e + 1).min(d.len());
        if cut {
            break;
        }
    }
    i
}

/// After __END__ there is no program any more, only documentation and text.
fn perl_rest(m: &mut Marks, mut i: usize) {
    let d = m.d;
    while i < d.len() {
        if d[i - 1] == b'\n' && d[i] == b'=' && d.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic()) {
            let e = pod(d, i);
            m.mark(i, e, true);
            i = e;
        } else {
            let e = (eol(d, i) + 1).min(d.len());
            m.text(i, e);
            i = e;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum In {
    Quote,      // "..."
    Command(i32), // $( ... ), with the parentheses open in it
    Backtick,
    Brace, // ${ ... }
}

pub fn shell(m: &mut Marks) {
    let d = m.d;
    let mut i = bom(d);
    let mut heres: Vec<Here> = Vec::new();
    let mut stack: Vec<In> = Vec::new();
    while i < d.len() {
        let start = i;
        let top = stack.last().copied();
        let quoted = matches!(top, Some(In::Quote)) || matches!(top, Some(In::Brace)) && stack.iter().rev().find(|x| **x != In::Brace) == Some(&In::Quote);
        match d[i] {
            b'\\' => i += splice(d, i).max(2),
            b'\n' => {
                i += 1;
                if !heres.is_empty() && !quoted {
                    i = skip_heres(d, i, &mut heres);
                }
            }
            b'"' => {
                i += 1;
                if top == Some(In::Quote) {
                    stack.pop();
                } else {
                    stack.push(In::Quote);
                }
            }
            b'`' => {
                i += 1;
                match stack.iter().rposition(|x| *x == In::Backtick) {
                    Some(p) => stack.truncate(p),
                    None => stack.push(In::Backtick),
                }
            }
            b'$' if d.get(i + 1) == Some(&b'\'') && !quoted => {
                i = delimited(d, i + 1);
            }
            b'$' if d[i..].starts_with(b"$((") => {
                // arithmetic, or a command that starts with a subshell
                let (mut k, mut depth) = (i + 3, 2);
                while k < d.len() && depth > 0 {
                    depth += (d[k] == b'(') as i32 - (d[k] == b')') as i32;
                    k += 1;
                }
                if d[i..k].ends_with(b"))") && !d[i..k].contains(&b'\n') {
                    i = k;
                } else {
                    i += 2;
                    stack.push(In::Command(0));
                }
            }
            b'$' if d.get(i + 1) == Some(&b'(') => {
                i += 2;
                stack.push(In::Command(0));
            }
            b'$' if d.get(i + 1) == Some(&b'{') => {
                i += 2;
                stack.push(In::Brace);
                i += matches!(d.get(i), Some(b'#')) as usize;
            }
            b'$' => i += 1 + matches!(d.get(i + 1), Some(b'#' | b'$' | b'?' | b'!')) as usize,
            b'}' if top == Some(In::Brace) => {
                i += 1;
                stack.pop();
            }
            b'\'' if !quoted => i = find(d, i + 1, b"'").map_or(d.len(), |p| p + 1),
            b'(' if !quoted => {
                i += 1;
                if let Some(In::Command(n)) = stack.last_mut() {
                    *n += 1;
                }
            }
            b')' if !quoted => {
                i += 1;
                match stack.last_mut() {
                    Some(In::Command(0)) => {
                        stack.pop();
                    }
                    Some(In::Command(n)) => *n -= 1,
                    _ => {}
                }
            }
            b'#' if !quoted && top != Some(In::Brace) && (i == 0 || d[i - 1].is_ascii_whitespace() || b";&|()`".contains(&d[i - 1])) => {
                i = eol(d, i);
                if top == Some(In::Backtick) {
                    i = find(&d[..i], start, b"`").unwrap_or(i);
                }
                m.mark(start, i, true);
                continue;
            }
            b'<' if !quoted && d[i..].starts_with(b"<<<") => i += 3,
            b'<' if !quoted && d[i..].starts_with(b"<<") => {
                let mut k = i + 2;
                let indent = d.get(k) == Some(&b'-');
                k += indent as usize;
                while matches!(d.get(k), Some(b' ' | b'\t')) {
                    k += 1;
                }
                let mut end = Vec::new();
                while k < d.len() && !d[k].is_ascii_whitespace() && !b";&|<>()`".contains(&d[k]) {
                    match d[k] {
                        q @ (b'"' | b'\'') => {
                            let e = find(&d[..eol(d, k)], k + 1, &[q]).unwrap_or(k);
                            end.extend_from_slice(&d[(k + 1).min(e)..e]);
                            k = e + 1;
                        }
                        b'\\' => {
                            end.extend(d.get(k + 1));
                            k += 2;
                        }
                        b => {
                            end.push(b);
                            k += 1;
                        }
                    }
                }
                if !end.is_empty() {
                    heres.push(Here { end, indent, tabs: true });
                }
                i = k;
            }
            _ => i += 1,
        }
        i = i.min(d.len());
        m.mark(start, i, false);
    }
}

#[cfg(test)]
mod tests {
    use crate::lines::count;

    fn n(name: &str, text: &str) -> (i64, i64, i64, i64) {
        let (_, l) = count(name, text.as_bytes());
        assert_eq!(l.total(), crate::lines::git_lines(text.as_bytes()), "{text}");
        (l.code, l.comment, l.blank, l.text)
    }

    #[test]
    fn perl() {
        for (text, want) in [
            ("my $x = 1; # c\n# c\n\n", (1, 1, 1, 0)),
            ("=head1 NAME\n\ntext\n\n=cut\nf();\n", (1, 3, 2, 0)),
            ("print <<EOM . <<'B';\n# text\nEOM\n# t\nB\n# c\n", (5, 1, 0, 0)),
            ("$a =~ s#x#y#;\n$n = $#list;\n# c\n", (2, 1, 0, 0)),
            ("$a = $b / 2; # '\n# c\n$c =~ /[\"']/;\n# c\n", (2, 2, 0, 0)),
            ("if($x =~ m{\n# t\n}) {\n# c\n}\n", (4, 1, 0, 0)),
            ("$h{s} = 1; y => 2;\n# c\n", (1, 1, 0, 0)),
            ("print $f <<A;\n# t\nA\n$x = $y <<B;\n# c\n", (4, 1, 0, 0)),
            ("$x //= 1;\n# c's\n$y = $x // 2;\n# c\n", (2, 2, 0, 0)),
            ("s;/\\*(.|\\n)*\\*/;;g;\nif (m;/\\*;)\n# c\n", (2, 1, 0, 0)),
            ("f([/a/s], qr{b}s);\n# c\n", (1, 1, 0, 0)),
            ("if(-s $f) {\n# c;s;\n}\n", (2, 1, 0, 0)),
            ("$s = $1 << 2;\n# c\n", (1, 1, 0, 0)),
            ("$/ = \"a\"; $' ;\n# c\n", (1, 1, 0, 0)),
            ("x;\n__END__\n\nwords\n=pod\na\n=cut\nwords\n", (2, 3, 1, 2)),
        ] {
            assert_eq!(n("a.pl", text), want, "{text}");
        }
    }

    #[test]
    fn shell() {
        for (text, want) in [
            ("#!/bin/sh\n# c\necho \"a # b\n# text\"\n", (2, 2, 0, 0)),
            ("cat <<EOF\n# t\n\nEOF\n# c\n", (3, 1, 1, 0)),
            ("cat <<-'E O'\n\t# t\n\tE O\n# c\n", (3, 1, 0, 0)),
            ("a=${x#*/}; b=$#; c=${#x}\n# c\n", (1, 1, 0, 0)),
            ("a=\"$(b \"c # d\" # c\n)\"\n# c\n", (2, 1, 0, 0)),
            ("a=$((1 << 2))\n# c\n", (1, 1, 0, 0)),
            ("echo 'it'\\''s'\n# don't\nx\n", (2, 1, 0, 0)),
            ("a=`b \"c\" 2>&1`\n# c\n", (1, 1, 0, 0)),
        ] {
            assert_eq!(n("a.sh", text), want, "{text}");
        }
    }
}
