//! Code, comment, blank and text lines, told apart by reading a file the way its language does.
//!
//! Lines are git's lines: ended by "\n", the last one also without. Every line is exactly one of
//! - blank: white space only, wherever it stands
//! - code: something on it is neither white space nor part of a comment
//! - comment: the rest of a program's lines. In Python also a string that is a statement of its own
//!   (a docstring): like a comment, the program runs the same without it.
//! - text: lines of files that are no program: documentation, licences, test data, unknown files
//!
//! The four always add up to what `git diff --numstat` counts; `verify-lines` checks it. How the
//! lines of a language are told apart is checked against the language's own tools.

use tokei::LanguageType as L;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Lines {
    pub code: i64,
    pub comment: i64,
    pub blank: i64,
    pub text: i64,
}

impl Lines {
    pub fn total(&self) -> i64 {
        self.code + self.comment + self.blank + self.text
    }
}

/// Version of the memo rows made with line rules 2 (`blob_stats.ver`, `tree_stats.ver`). Raise it whenever
/// a reader changes how a file is counted: rows of other versions are never read, so nothing counted
/// by an earlier reader is reused. 2: first readers (5 Dec 2026); 3: AMD GPU assembly, HIP; 4: links are
/// one line of text, as submodules (6 Dec 2026); 5: Java, HTML, x86/ARM assembly, SQL, Swift, Kotlin; 6: Scheme,
/// Nix, Fish, Qt translations and forms, SageMath, XPM, Doxyfile, Cap'n Proto (8 Dec 2026); 7: PO files, Django and Jinja template comments; 8: GN, JSON comments, C#, Protocol Buffers,
/// Chromium's XML and C-like formats, more HTML extensions (8 Dec 2026); 9: Ruby, ERB, Lua, Vim script, Dart, Svelte,
/// Gradle, Apple's XML and Xcode formats, Flutter translations, .tmpl templates (8 Dec 2026).
/// A change to one reader alone may instead forget that reader's rows (and the folder totals holding
/// them) in a migration: 024 did so for HTML (Thymeleaf, unclosed "{#") on 9 Dec 2026.
pub const MEMO_VER: i32 = 9;

/// Memo version of a source's line rules.
pub fn memo_ver(rules: i32) -> i32 {
    if rules >= 2 { MEMO_VER } else { 1 }
}

pub const TEXT: &str = "Other text";
pub const BINARY: &str = "Binary";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reader {
    C,
    Cpp,
    Python,
    Perl,
    Shell,
    Cmake,
    Make,
    Yaml,
    Toml,
    Xml,
    M4,
    Dcl,
    Semicolon,
    Batch,
    Hash,
    Text,
    Go,
    Rust,
    Php,
    Java,
    Html,
    Sql,
    Swift,
    Kotlin,
    Js,
    Jsx,
    Css,
    Scss,
    Scheme,
    Nix,
    Gn,
    Jsonc,
    CSharp,
    Ruby,
    Erb,
    Lua,
    Vim,
    Dart,
    Svelte,
    Props,
    Gas(L), // assembly: AMD GPU syntax read here, other assemblers by tokei
    Tokei(L),
}

fn reader(l: L) -> Reader {
    match l {
        L::C | L::CHeader => Reader::C,
        L::Cpp | L::CppHeader | L::CppModule | L::ObjectiveC | L::ObjectiveCpp => Reader::Cpp,
        L::Python => Reader::Python,
        L::Perl => Reader::Perl,
        L::Sh | L::Bash | L::Ksh | L::Zsh => Reader::Shell,
        L::CMake => Reader::Cmake,
        L::Makefile | L::Automake => Reader::Make,
        L::Yaml => Reader::Yaml,
        L::Toml => Reader::Toml,
        L::Xml | L::Svg | L::Xaml | L::MsBuild | L::VisualStudioProject => Reader::Xml,
        L::M4 => Reader::M4,
        L::ModuleDef | L::Elisp => Reader::Semicolon,
        L::Batch => Reader::Batch,
        L::Dockerfile => Reader::Hash,
        L::Json => Reader::Jsonc,
        L::CSharp => Reader::CSharp,
        L::Protobuf => Reader::Cpp,
        L::Go => Reader::Go,
        L::Rust => Reader::Rust,
        L::Php => Reader::Php,
        L::Java => Reader::Java,
        L::Html => Reader::Html,
        L::Sql => Reader::Sql,
        L::Swift => Reader::Swift,
        L::Kotlin => Reader::Kotlin,
        L::JavaScript | L::TypeScript => Reader::Js,
        L::Jsx | L::Tsx => Reader::Jsx,
        L::Css => Reader::Css,
        L::AssemblyGAS | L::Assembly => Reader::Gas(l),
        L::Po => Reader::Hash,
        L::Scheme => Reader::Scheme,
        L::Nix => Reader::Nix,
        L::Fish => Reader::Shell,
        L::Sass | L::Less => Reader::Scss,
        L::Ruby | L::Rakefile => Reader::Ruby,
        L::RubyHtml => Reader::Erb,
        L::Lua => Reader::Lua,
        L::VimScript => Reader::Vim,
        L::Dart | L::Groovy => Reader::Dart,
        L::Svelte => Reader::Svelte,
        L::Markdown | L::Mdx | L::Text | L::ReStructuredText | L::AsciiDoc | L::Org | L::Djot => Reader::Text,
        _ => Reader::Tokei(l),
    }
}

/// What the name of a file says about its language. Together with the content it decides the language
/// (`resolve`), so the counts of a blob can be kept per (sha, key).
pub fn name_key(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("makefile.") && (lower.ends_with(".inc") || crate::classify::lang_key(name).is_none()) {
        return "make".into();
    }
    if lower.ends_with(".ac") || lower == "configure.in" {
        return "m4".into();
    }
    // a template is in the language of the file made from it
    if let Some(inner) = name.strip_suffix(".in").or_else(|| name.strip_suffix(".tmpl")).filter(|n| !n.is_empty()) {
        return name_key(inner);
    }
    // ERB templates (Rails' .erb, Thor's .tt): Ruby in <% %>, around it the file they make
    if let Some(inner) = name.strip_suffix(".erb").or_else(|| name.strip_suffix(".tt")).filter(|n| !n.is_empty()) {
        let k = name_key(inner);
        return if k == "?" && name.ends_with(".erb") { format!("erb:{}", L::Html.name()) } else { format!("erb:{k}") };
    }
    // Ruby: build files, gem specifications, Rack and Builder files, CocoaPods
    if matches!(lower.as_str(), "gemfile" | "guardfile" | "vagrantfile" | "podfile" | "fastfile" | "appfile" | "brewfile" | "steepfile" | "capfile")
        || [".gemspec", ".ru", ".builder", ".jbuilder", ".podspec", ".thor"].iter().any(|e| lower.ends_with(e))
    {
        return L::Ruby.name().into();
    }
    if lower.ends_with(".rbs") {
        return "hash:RBS".into();
    }
    // Flutter and Apple: translations (.arb) are JSON; property lists, storyboards and schemes are XML;
    // Xcode projects have C comments; .properties have "#" and "!" comments; Gradle is Groovy
    if lower.ends_with(".arb") {
        return "json:ARB".into();
    }
    for (ext, name) in [(".plist", "Property list"), (".storyboard", "Storyboard"), (".xib", "Interface Builder"), (".xcscheme", "Xcode scheme"), (".xcworkspacedata", "Xcode workspace"), (".entitlements", "Entitlements")] {
        if lower.ends_with(ext) {
            return format!("xml:{name}");
        }
    }
    if lower.ends_with(".pbxproj") {
        return "c:Xcode project".into();
    }
    if lower.ends_with(".properties") {
        return "props".into();
    }
    if lower.ends_with(".gradle") {
        return "Gradle".into();
    }
    if lower.ends_with(".rc") && !lower.starts_with('.') {
        return "rc?".into();
    }
    if lower.ends_with(".com") {
        return "com?".into();
    }
    // Chromium: GN build files; translations (.xtb) and font glyphs (.glif) are XML; web test pages are
    // HTML; interface definitions and vector icons are read like C
    if lower.ends_with(".gn") || lower.ends_with(".gni") {
        return "gn".into();
    }
    for (ext, name) in [(".xtb", "XTB"), (".glif", "GLIF"), (".grd", "GRD"), (".grdp", "GRD")] {
        if lower.ends_with(ext) {
            return format!("xml:{name}");
        }
    }
    if lower.ends_with(".xht") || lower.ends_with(".xhtml") || lower.ends_with(".htm") {
        return L::Html.name().into();
    }
    if lower.ends_with(".pdl") {
        return "hash:PDL".into(); // DevTools protocol: "#" comments
    }
    for (ext, name) in [(".idl", "WebIDL"), (".mojom", "Mojom"), (".icon", "Vector icon")] {
        if lower.ends_with(ext) {
            return format!("c:{name}");
        }
    }
    // Qt: Designer forms and resource lists are XML; .ts files are XML translations or TypeScript (content)
    if lower.ends_with(".ui") || lower.ends_with(".qrc") {
        return "xml:Qt".into();
    }
    if lower.ends_with(".ts") {
        return "ts?".into();
    }
    // SageMath is Python; XPM images are C; Doxygen and Cap'n Proto have "#" comments
    if lower.ends_with(".sage") {
        return "sage".into();
    }
    if lower.ends_with(".xpm") {
        return "xpm".into();
    }
    if lower == "doxyfile" {
        return "hash:Doxyfile".into();
    }
    if lower.ends_with(".capnp") {
        return "hash:Cap'n Proto".into();
    }
    if lower == ".clang-format" || lower == "_clang-format" {
        return L::Yaml.name().into();
    }
    // HIP: C++ for GPUs; .amdgcn: AMD GPU assembly
    if lower.ends_with(".hip") {
        return L::Cpp.name().into();
    }
    if lower.ends_with(".amdgcn") {
        return format!("asm:{}", L::AssemblyGAS.name());
    }
    // Keys of languages whose reader changed after rules 2 were in use get a new name, so that counts
    // kept under the old one are not taken for the new reader: assembly (AMD GPU, 6 Dec 2026).
    match crate::classify::lang_key(name) {
        Some((_, k)) if k == crate::classify::INC => "inc2?".into(),
        Some((l, _)) if matches!(l, L::AssemblyGAS | L::Assembly) => format!("asm:{}", l.name()),
        Some((_, k)) => k,
        None => "?".into(),
    }
}

/// Language and reader of a file with this key and content.
fn resolve(key: &str, d: &[u8]) -> (String, Reader) {
    if is_binary(d) {
        return (BINARY.into(), Reader::Text);
    }
    match key {
        "make" => (L::Makefile.name().into(), Reader::Make),
        "xml:Qt" => ("Qt XML".into(), Reader::Xml),
        "gn" => ("GN".into(), Reader::Gn),
        "props" => ("Properties".into(), Reader::Props),
        "Gradle" => ("Gradle".into(), Reader::Dart),
        k if k.starts_with("json:") => (k[5..].to_string(), Reader::Jsonc),
        k if k.starts_with("erb:") => ("ERB".into(), Reader::Erb),
        k if k.starts_with("xml:") => (k[4..].to_string(), Reader::Xml),
        k if k.starts_with("c:") => (k[2..].to_string(), Reader::Cpp),
        "ts?" if d.trim_ascii_start().starts_with(b"<") => ("Qt Linguist".into(), Reader::Xml),
        "ts?" => (L::TypeScript.name().into(), Reader::Js),
        "sage" => ("SageMath".into(), Reader::Python),
        "xpm" => ("XPM".into(), Reader::C),
        k if k.starts_with("hash:") => (k[5..].to_string(), Reader::Hash),
        "m4" => ("Autoconf".into(), Reader::M4),
        "rc?" if d.windows(8).take(20_000).any(|w| w == b"#include") => ("Resource script".into(), Reader::C),
        "com?" if d.starts_with(b"$") => ("DCL".into(), Reader::Dcl),
        "inc?" | "inc2?" => {
            let (l, name) = crate::classify::include_language(d);
            (name.into(), if name == "Include file" { Reader::Text } else { reader(l) })
        }
        k if k.starts_with("asm:") => resolve(&k[4..], d),
        k => match L::from_name(k).or_else(|| crate::classify::language(&format!("x.{k}"))) {
            Some(l) if k.ends_with('?') => (l.name().into(), reader(l)),
            Some(l) => (k.to_string(), reader(l)),
            None => match shebang(d) {
                Some(l) => (l.name().into(), reader(l)),
                None => (TEXT.into(), Reader::Text),
            },
        },
    }
}

/// The language a key stands for when the content is not at hand (lists of changed files).
pub fn key_language(key: &str) -> String {
    match key {
        "make" => L::Makefile.name().into(),
        "m4" => "Autoconf".into(),
        "rc?" => "Resource script".into(),
        "com?" => "DCL".into(),
        "inc?" | "inc2?" => "Include file".into(),
        k if k.starts_with("asm:") => k[4..].to_string(),
        "?" => TEXT.into(),
        "xml:Qt" => "Qt XML".into(),
        "gn" => "GN".into(),
        "props" => "Properties".into(),
        k if k.starts_with("json:") => k[5..].to_string(),
        k if k.starts_with("erb:") => "ERB".into(),
        k if k.starts_with("xml:") => k[4..].to_string(),
        k if k.starts_with("c:") => k[2..].to_string(),
        "ts?" => L::TypeScript.name().into(),
        "sage" => "SageMath".into(),
        "xpm" => "XPM".into(),
        k if k.starts_with("hash:") => k[5..].to_string(),
        k => k.to_string(),
    }
}

fn shebang(d: &[u8]) -> Option<L> {
    let line = d.strip_prefix(b"#!")?.split(|b| *b == b'\n').next()?;
    let line = String::from_utf8_lossy(line);
    let mut words = line.split_whitespace();
    let first = words.next()?.rsplit('/').next()?.to_string();
    let prog = if first == "env" { words.find(|w| !w.starts_with('-') && !w.contains('='))?.rsplit('/').next()?.to_string() } else { first };
    let prog = prog.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    Some(match prog {
        "sh" | "dash" | "ash" => L::Sh,
        "bash" => L::Bash,
        "ksh" => L::Ksh,
        "zsh" => L::Zsh,
        "perl" => L::Perl,
        "python" | "pypy" => L::Python,
        "ruby" => L::Ruby,
        "node" | "nodejs" | "bun" => L::JavaScript,
        "deno" => L::TypeScript,
        "php" => L::Php,
        "awk" | "gawk" | "mawk" => L::AWK,
        "lua" => L::Lua,
        "tclsh" | "wish" | "expect" => L::Tcl,
        "fish" => L::Fish,
        "make" | "gmake" => L::Makefile,
        _ => return None,
    })
}

/// Language of a file and its lines.
pub fn count(name: &str, d: &[u8]) -> (String, Lines) {
    count_key(&name_key(name), d)
}

pub fn count_key(key: &str, d: &[u8]) -> (String, Lines) {
    let (lang, r) = resolve(key, d);
    if is_binary(d) {
        return (lang, Lines::default());
    }
    if r == Reader::Erb {
        let inner = key.strip_prefix("erb:").map_or(Reader::Html, |k| resolve(k, d).1);
        return (lang, erb_lines(inner, d));
    }
    (lang, read(r, d))
}

/// An ERB template: per line, what the tags hold (Ruby code, comments) and what the text around them
/// is in the language of the file the template makes.
fn erb_lines(inner: Reader, d: &[u8]) -> Lines {
    let mut n = Lines::default();
    for c in erb_classes(inner, d) {
        match c {
            3 => n.code += 1,
            2 => n.comment += 1,
            1 => n.text += 1,
            _ => n.blank += 1,
        }
    }
    n
}

fn erb_classes(inner: Reader, d: &[u8]) -> Vec<u8> {
    let (comments, tags) = crate::langs2::erb(d);
    let mut masked = d.to_vec();
    for &(a, b) in &tags {
        for x in &mut masked[a..b] {
            if *x != b'\n' {
                *x = b' ';
            }
        }
    }
    let outer = classes(if inner == Reader::Erb { Reader::Html } else { inner }, &masked);
    let mut m = Marks::new(d);
    m.per_line = Some(Vec::new());
    let (mut i, mut c) = (0, 0);
    for &(a, b) in &tags {
        m.skip(i, a);
        let mut j = a;
        while c < comments.len() && comments[c].0 < b {
            m.mark(j, comments[c].0, false);
            m.mark(comments[c].0, comments[c].1, true);
            j = comments[c].1;
            c += 1;
        }
        m.mark(j, b, false);
        i = b;
    }
    m.skip(i, d.len());
    m.finish();
    let tags = m.per_line.unwrap_or_default();
    outer.iter().enumerate().map(|(k, o)| (*o).max(tags.get(k).copied().unwrap_or(0))).collect()
}

/// Which lines of a program in this language are comments (for programs inside other files).
pub fn comment_lines(l: L, d: &[u8]) -> Vec<bool> {
    classes(reader(l), d).into_iter().map(|c| c == 2).collect()
}

/// The class of every line of a file (0 blank, 1 text, 2 comment, 3 code), for checking a reader.
pub fn line_classes(name: &str, d: &[u8]) -> Vec<u8> {
    key_classes(&name_key(name), d)
}

/// The class of every line of a blob stored under `key` (what churn keeps per file).
pub fn key_classes(key: &str, d: &[u8]) -> Vec<u8> {
    let (_, r) = resolve(key, d);
    if is_binary(d) {
        return Vec::new();
    }
    if r == Reader::Erb {
        let inner = key.strip_prefix("erb:").map_or(Reader::Html, |k| resolve(k, d).1);
        return erb_classes(inner, d);
    }
    classes(r, d)
}

/// The class of every line as a reader sees it: 0 blank, 1 text, 2 comment, 3 code.
fn classes(r: Reader, d: &[u8]) -> Vec<u8> {
    if let Reader::Tokei(_) = r {
        return d.split(|b| *b == b'\n').take(git_lines(d) as usize).map(|l| if l.trim_ascii().is_empty() { 0 } else { 3 }).collect();
    }
    let mut m = Marks::new(d);
    m.per_line = Some(Vec::new());
    read_into(r, &mut m);
    m.per_line.unwrap_or_default()
}

fn read(r: Reader, d: &[u8]) -> Lines {
    if let Reader::Tokei(l) = r {
        let (code, comment, blank) = crate::classify::count(l, d);
        let mut n = Lines { code, comment, blank, text: 0 };
        n.code += git_lines(d) - n.total();
        return n;
    }
    let mut m = Marks::new(d);
    read_into(r, &mut m);
    m.n
}

fn read_into(r: Reader, m: &mut Marks) {
    let d = m.d;
    let m = m;
    match r {
        Reader::C => c(m, false),
        Reader::Cpp => c(m, true),
        Reader::Python => python(m),
        Reader::Perl => crate::scripts::perl(m),
        Reader::Shell => crate::scripts::shell(m),
        Reader::Cmake => cmake(m),
        Reader::Toml => toml(m),
        Reader::Xml => xml(m),
        Reader::Yaml => yaml(m),
        Reader::Make => by_line(m, true, |l| l.starts_with(b"#")),
        // "#include" and the like belong to the C programs inside
        Reader::M4 => by_line(m, false, |l| l.starts_with(b"dnl") && !l.get(3).is_some_and(|b| word(*b)) || l.starts_with(b"#") && !l.get(1).is_some_and(|b| b.is_ascii_lowercase())),
        Reader::Dcl => by_line(m, false, |l| l.starts_with(b"!") || l.strip_prefix(b"$").is_some_and(|r| r.trim_ascii_start().starts_with(b"!"))),
        Reader::Semicolon => by_line(m, false, |l| l.starts_with(b";")),
        Reader::Batch => by_line(m, false, |l| {
            let l = l.strip_prefix(b"@").unwrap_or(l);
            l.starts_with(b"::") || l.len() >= 3 && l[..3].eq_ignore_ascii_case(b"rem") && !l.get(3).is_some_and(|b| word(*b))
        }),
        Reader::Hash => by_line(m, false, |l| l.starts_with(b"#")),
        Reader::Go => crate::langs::apply(m, &crate::langs::go(d)),
        Reader::Rust => crate::langs::apply(m, &crate::langs::rust(d)),
        Reader::Php => crate::langs::apply(m, &crate::langs::php(d)),
        Reader::Java => crate::langs::apply(m, &crate::langs::java(d)),
        // Django and Jinja templates: their comments are left out of the page as well
        Reader::Html if d.windows(2).any(|w| w == b"{%" || w == b"{#" || w == b"{{") && !crate::langs::is_thymeleaf(d) => {
            crate::langs::apply(m, &crate::langs::union(crate::langs::html(d), crate::langs::template_comments(d)))
        }
        Reader::Html => crate::langs::apply(m, &crate::langs::html(d)),
        Reader::Sql => crate::langs::apply(m, &crate::langs::sql(d)),
        Reader::Swift => crate::langs::apply(m, &crate::langs::swift(d)),
        Reader::Kotlin => crate::langs::apply(m, &crate::langs::kotlin(d)),
        // plain JavaScript may hold JSX too (WordPress, React projects)
        Reader::Js => crate::langs::apply(m, &crate::langs::js(d, false)),
        Reader::Jsx => crate::langs::apply(m, &crate::langs::js(d, true)),
        Reader::Scheme => crate::langs::apply(m, &crate::langs::scheme(d)),
        Reader::Gn => crate::langs::apply(m, &crate::langs::gn(d)),
        Reader::Jsonc => crate::langs::apply(m, &crate::langs::jsonc(d)),
        Reader::CSharp => crate::langs::apply(m, &crate::langs::csharp(d)),
        Reader::Nix => crate::langs::apply(m, &crate::langs::nix(d)),
        Reader::Gas(_) if crate::langs::is_amdgpu(d) => crate::langs::apply(m, &crate::langs::amdgpu(d)),
        Reader::Gas(_) => crate::langs::apply(m, &crate::langs::gas(d)),
        Reader::Css => crate::langs::apply(m, &crate::langs::css(d, false)),
        Reader::Scss => crate::langs::apply(m, &crate::langs::css(d, true)),
        Reader::Ruby => {
            let (spans, end) = crate::langs2::ruby(d);
            crate::langs::apply_to(m, &spans, end);
            m.text(end, d.len());
        }
        Reader::Erb => crate::langs::apply(m, &crate::langs2::erb(d).0),
        Reader::Lua => crate::langs::apply(m, &crate::langs2::lua(d)),
        Reader::Vim => crate::langs::apply(m, &crate::langs2::vim(d)),
        Reader::Dart => crate::langs::apply(m, &crate::langs2::dart(d)),
        Reader::Svelte => crate::langs::apply(m, &crate::langs2::svelte(d)),
        Reader::Props => by_line(m, false, |l| l.starts_with(b"#") || l.starts_with(b"!")),
        Reader::Text => m.text(0, d.len()),
        Reader::Tokei(_) => m.mark(0, d.len(), false),
    }
    m.finish();
}

/// Lines as git counts them.
pub fn git_lines(d: &[u8]) -> i64 {
    d.iter().filter(|b| **b == b'\n').count() as i64 + d.last().is_some_and(|b| *b != b'\n') as i64
}

/// git's rule: a NUL byte in the first 8000 bytes means binary, and binary files have no lines.
pub fn is_binary(d: &[u8]) -> bool {
    d[..d.len().min(8000)].contains(&0)
}

pub struct Marks<'a> {
    pub d: &'a [u8],
    code: bool, // what the current line has had so far
    comment: bool,
    text: bool,
    n: Lines,
    per_line: Option<Vec<u8>>, // the class of every line, when asked for
}

impl<'a> Marks<'a> {
    fn new(d: &'a [u8]) -> Self {
        Marks { d, code: false, comment: false, text: false, n: Lines::default(), per_line: None }
    }

    fn end_line(&mut self) {
        let class = match (self.code, self.comment, self.text) {
            (true, ..) => {
                self.n.code += 1;
                3
            }
            (_, true, _) => {
                self.n.comment += 1;
                2
            }
            (.., true) => {
                self.n.text += 1;
                1
            }
            _ => {
                self.n.blank += 1;
                0
            }
        };
        if let Some(p) = &mut self.per_line {
            p.push(class);
        }
        (self.code, self.comment, self.text) = (false, false, false);
    }

    /// Bytes a..b belong to code or to a comment.
    pub fn mark(&mut self, a: usize, b: usize, comment: bool) {
        for i in a..b.min(self.d.len()) {
            match self.d[i] {
                b'\n' => self.end_line(),
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => {}
                _ if comment => self.comment = true,
                _ => self.code = true,
            }
        }
    }

    /// Bytes a..b are left to another reading: only their line ends count.
    fn skip(&mut self, a: usize, b: usize) {
        for i in a..b.min(self.d.len()) {
            if self.d[i] == b'\n' {
                self.end_line();
            }
        }
    }

    pub fn text(&mut self, a: usize, b: usize) {
        for i in a..b.min(self.d.len()) {
            match self.d[i] {
                b'\n' => self.end_line(),
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => {}
                _ => self.text = true,
            }
        }
    }

    fn finish(&mut self) {
        if self.d.last().is_some_and(|b| *b != b'\n') {
            self.end_line();
        }
    }
}

pub fn find(d: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    d.get(from..)?.windows(what.len()).position(|w| w == what).map(|p| from + p)
}

/// Length of a line splice (backslash, then the end of the line) at i, 0 when there is none.
pub fn splice(d: &[u8], i: usize) -> usize {
    match d.get(i..) {
        Some([b'\\', b'\n', ..]) => 2,
        Some([b'\\', b'\r', b'\n', ..]) => 3,
        _ => 0,
    }
}

pub fn bom(d: &[u8]) -> usize {
    if d.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 }
}

pub fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// C, C++ and Objective-C. Code the preprocessor would leave out (`#if 0`) is still code.
fn c(m: &mut Marks, cpp: bool) {
    let d = m.d;
    let mut i = bom(d);
    while i < d.len() {
        let start = i;
        match d[i] {
            b'/' if d.get(i + 1) == Some(&b'/') => {
                while i < d.len() && d[i] != b'\n' {
                    i += splice(d, i).max(1);
                }
                m.mark(start, i, true);
            }
            b'/' if d.get(i + 1) == Some(&b'*') => {
                i = find(d, i + 2, b"*/").map_or(d.len(), |e| e + 2);
                m.mark(start, i, true);
            }
            q @ (b'"' | b'\'') => {
                i += 1;
                // an unfinished string ends with its line, as in "#error don't"
                while i < d.len() && d[i] != b'\n' {
                    if d[i] == b'\\' {
                        i += splice(d, i).max(2);
                        continue;
                    }
                    i += 1;
                    if d[i - 1] == q {
                        break;
                    }
                }
                m.mark(start, i, false);
            }
            b if word(b) => {
                while i < d.len() && (word(d[i]) || (cpp && b.is_ascii_digit() && d[i] == b'\'' && d.get(i + 1).is_some_and(|x| word(*x)))) {
                    i += 1;
                }
                if cpp && d.get(i) == Some(&b'"') && matches!(&d[start..i], b"R" | b"LR" | b"uR" | b"UR" | b"u8R") {
                    if let Some(p) = find(d, i, b"(").filter(|p| p - i <= 17) {
                        let end = [b")", &d[i + 1..p], b"\""].concat();
                        i = find(d, p, &end).map_or(d.len(), |e| e + end.len());
                    }
                }
                m.mark(start, i, false);
            }
            _ => {
                i += 1;
                m.mark(start, i, false);
            }
        }
    }
}

/// End of a Python string whose quotes start at i. Replacement fields of f-strings may hold strings
/// with the same quotes (Python 3.12).
fn python_string(d: &[u8], i: usize, f: bool, raw: bool) -> usize {
    let q = d[i];
    let triple = d.get(i + 1) == Some(&q) && d.get(i + 2) == Some(&q);
    let mut i = i + if triple { 3 } else { 1 };
    while i < d.len() {
        match d[i] {
            b'\\' => i += splice(d, i).max(if raw && matches!(d.get(i + 1), Some(b'{' | b'}')) { 1 } else { 2 }),
            b'\n' if !triple => return i,
            b if b == q && !triple => return i + 1,
            b if b == q && d.get(i + 1) == Some(&q) && d.get(i + 2) == Some(&q) => return i + 3,
            b'{' if f && d.get(i + 1) == Some(&b'{') => i += 2,
            b'{' if f => i = python_field(d, i + 1, q, triple),
            _ => i += 1,
        }
    }
    d.len()
}

/// The end of a replacement field. Before Python 3.12 the quotes of the string itself could not
/// appear in it, so nothing is lost by reading them as a string of the field.
fn python_field(d: &[u8], mut i: usize, q: u8, triple: bool) -> usize {
    let mut depth = 0;
    while i < d.len() {
        match d[i] {
            b'}' if depth == 0 => return i + 1,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b':' if depth == 0 => {
                // format specification: text with fields of its own
                i += 1;
                while i < d.len() && d[i] != b'}' && d[i] != q && (triple || d[i] != b'\n') {
                    i = if d[i] == b'{' { python_field(d, i + 1, q, triple) } else { i + 1 };
                }
                return if d.get(i) == Some(&b'}') { i + 1 } else { i };
            }
            b'"' | b'\'' => {
                let p = (1..=2).take_while(|k| i >= *k && d[i - k].is_ascii_alphabetic()).last().unwrap_or(0);
                let has = |c: &[u8]| d[i - p..i].iter().any(|b| c.contains(b));
                i = python_string(d, i, has(b"fFtT"), has(b"rR"));
                continue;
            }
            b'#' if triple => {
                while i < d.len() && d[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    d.len()
}

fn python(m: &mut Marks) {
    let d = m.d;
    let mut i = bom(d);
    let mut depth = 0i32;
    let mut fresh = true; // nothing of the current statement has been seen yet
    let mut block = false; // the statement takes a body, which may follow on the same line: def f(): "doc"
    while i < d.len() {
        let start = i;
        match d[i] {
            b'\n' => {
                i += 1;
                m.mark(start, i, false);
                fresh |= depth <= 0;
            }
            b' ' | b'\t' | b'\r' | 0x0c => i += 1,
            b'#' => {
                i = find(d, i, b"\n").unwrap_or(d.len());
                m.mark(start, i, true);
            }
            b'\\' if splice(d, i) > 0 => {
                // the statement goes on: the next line must not look like a new one
                let s = splice(d, i);
                i += s;
                m.mark(start, i, false);
                fresh = false;
            }
            b => {
                let mut p = i;
                while p < d.len() && word(d[p]) {
                    p += 1;
                }
                let quote = matches!(d.get(p), Some(b'"' | b'\'')) && p - i <= 2 && d[i..p].iter().all(|b| b"rRbBuUfFtT".contains(b));
                if quote {
                    let has = |c: &[u8]| d[start..p].iter().any(|b| c.contains(b));
                    i = python_string(d, p, has(b"fFtT"), has(b"rR"));
                    let alone = fresh && !has(b"bBfFtT") && {
                        let mut e = i;
                        while matches!(d.get(e), Some(b' ' | b'\t' | b'\r' | 0x0c)) {
                            e += 1;
                        }
                        matches!(d.get(e), None | Some(b'\n' | b'#'))
                    };
                    m.mark(start, i, alone);
                } else {
                    i = p.max(i + 1);
                    if fresh {
                        block = [&b"def"[..], b"class", b"async", b"if", b"elif", b"else", b"for", b"while", b"with", b"try", b"except", b"finally"].contains(&&d[start..i]);
                    }
                    match b {
                        b'(' | b'[' | b'{' => depth += 1,
                        b')' | b']' | b'}' => depth -= 1,
                        _ => {}
                    }
                    m.mark(start, i, false);
                }
                fresh = depth <= 0 && (b == b';' || b == b':' && block);
            }
        }
    }
}

/// End of the line that starts at i, without its "\n".
pub fn eol(d: &[u8], i: usize) -> usize {
    d[i..].iter().position(|b| *b == b'\n').map_or(d.len(), |p| i + p)
}

/// Languages where only whole lines matter. `joined`: a comment goes on after a backslash.
fn by_line(m: &mut Marks, joined: bool, is_comment: impl Fn(&[u8]) -> bool) {
    let d = m.d;
    let (mut i, mut goes_on) = (bom(d), false);
    while i < d.len() {
        let e = eol(d, i);
        let l = d[i..e].trim_ascii();
        let comment = goes_on || is_comment(l);
        goes_on = joined && comment && l.ends_with(b"\\");
        m.mark(i, e + 1, comment);
        i = e + 1;
    }
}

fn xml(m: &mut Marks) {
    let d = m.d;
    let mut i = bom(d);
    while i < d.len() {
        let next = d[i..].iter().position(|b| *b == b'<').map_or(d.len(), |p| i + p);
        m.mark(i, next, false);
        i = next;
        let (end, comment): (&[u8], bool) = match d.get(i..) {
            Some(r) if r.starts_with(b"<!--") => (b"-->", true),
            Some(r) if r.starts_with(b"<![CDATA[") => (b"]]>", false),
            _ => (b"<", false),
        };
        let e = if end == b"<" { (i + 1).min(d.len()) } else { find(d, i + 4, end).map_or(d.len(), |p| p + end.len()) };
        m.mark(i, e, comment);
        i = e;
    }
}

fn cmake(m: &mut Marks) {
    let d = m.d;
    // "[==[" at i: the matching "]==]" ends it
    let bracket = |i: usize| -> Option<usize> {
        let eq = d.get(i + 1..)?.iter().take_while(|b| **b == b'=').count();
        if d.get(i) != Some(&b'[') || d.get(i + 1 + eq) != Some(&b'[') {
            return None;
        }
        let end = [&b"]"[..], &vec![b'='; eq], b"]"].concat();
        Some(find(d, i + 2 + eq, &end).map_or(d.len(), |p| p + end.len()))
    };
    let mut i = bom(d);
    while i < d.len() {
        let start = i;
        match d[i] {
            b'#' => {
                i = bracket(i + 1).unwrap_or_else(|| eol(d, i));
                m.mark(start, i, true);
                continue;
            }
            b'"' => {
                i += 1;
                while i < d.len() && d[i] != b'"' {
                    i += if d[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'\\' => i += 2,
            _ => i = bracket(i).unwrap_or(i + 1),
        }
        i = i.min(d.len());
        m.mark(start, i, false);
    }
}

fn toml(m: &mut Marks) {
    let d = m.d;
    let mut i = bom(d);
    while i < d.len() {
        let start = i;
        match d[i] {
            b'#' => {
                i = eol(d, i);
                m.mark(start, i, true);
                continue;
            }
            q @ (b'"' | b'\'') => {
                let triple = d[i..].starts_with(&[q, q, q]);
                i += if triple { 3 } else { 1 };
                while i < d.len() {
                    if q == b'"' && d[i] == b'\\' {
                        i += 2;
                    } else if triple && d[i..].starts_with(&[q, q, q]) {
                        i += 3;
                        break;
                    } else if !triple && (d[i] == q || d[i] == b'\n') {
                        i += (d[i] == q) as usize;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
        i = i.min(d.len());
        m.mark(start, i, false);
    }
}

/// Lines of block scalars (after "|" or ">") and of quoted text are content, also when they start with "#".
fn yaml(m: &mut Marks) {
    let d = m.d;
    let mut i = bom(d);
    let mut block: Option<isize> = None; // indentation the lines of a block scalar must exceed
    let mut quote: Option<u8> = None;
    while i < d.len() {
        let e = eol(d, i);
        let line = &d[i..e];
        let t = line.trim_ascii();
        let indent = line.iter().take_while(|b| **b == b' ').count() as isize;
        if t.is_empty() {
            m.mark(i, e + 1, false);
            i = e + 1;
            continue;
        }
        if quote.is_none() && block.is_some_and(|b| indent > b) {
            m.mark(i, e + 1, false);
            i = e + 1;
            continue;
        }
        block = None;
        if quote.is_none() && t.starts_with(b"#") {
            m.mark(i, e + 1, true);
            i = e + 1;
            continue;
        }
        let mut parent = -1isize; // column of the innermost key or "-" of this line
        let mut k = indent as usize;
        let mut value = true; // a value may start here
        let mut last = k; // start of the last word
        while k < line.len() {
            if let Some(q) = quote {
                match line[k] {
                    b'\\' if q == b'"' => k += 1,
                    b if b == q && q == b'\'' && line.get(k + 1) == Some(&q) => k += 1,
                    b if b == q => quote = None,
                    _ => {}
                }
                k += 1;
                continue;
            }
            let space_after = line.get(k + 1).is_none_or(|b| b.is_ascii_whitespace());
            match line[k] {
                b'#' if k > 0 && line[k - 1].is_ascii_whitespace() => break,
                q @ (b'"' | b'\'') if value => quote = Some(q),
                b'-' if value && space_after => {
                    parent = k as isize;
                    last = k + 2;
                }
                b':' if space_after => {
                    parent = last as isize;
                    value = true;
                }
                b'[' | b'{' | b',' => value = true,
                b'|' | b'>' if value && line[k + 1..].iter().take_while(|b| !b.is_ascii_whitespace()).all(|b| b"+-123456789".contains(b)) => {
                    let rest = line[k..].iter().skip_while(|b| !b.is_ascii_whitespace()).find(|b| !b.is_ascii_whitespace());
                    if matches!(rest, None | Some(b'#')) {
                        block = Some(parent);
                    }
                    break;
                }
                b' ' | b'\t' => {}
                b'!' | b'&' if value => {
                    while k + 1 < line.len() && !line[k + 1].is_ascii_whitespace() {
                        k += 1;
                    }
                }
                _ => value = false,
            }
            k += 1;
        }
        m.mark(i, e + 1, false);
        i = e + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (code, comment, blank)
    fn n(name: &str, text: &str) -> (i64, i64, i64) {
        let (_, l) = count(name, text.as_bytes());
        assert_eq!((l.total(), l.text), (git_lines(text.as_bytes()), 0), "{text}");
        (l.code, l.comment, l.blank)
    }

    #[test]
    fn c_like_a_compiler() {
        for (text, want) in [
            ("int a; // x\n/* b\n\n c */\nint d; /* e */\n", (2, 2, 1)),
            ("if(c == '\"')\n  x();\n/* a comment */\n", (2, 1, 0)), // a quote character is no string
            ("if(c == '\\'')\n// a comment\n", (1, 1, 0)),
            ("s = \"/* no\";\n// yes */\n", (1, 1, 0)),
            ("s = \"a\\\n// still a string\";\n", (2, 0, 0)),
            ("// a comment \\\ngoes on\nint a;", (1, 2, 0)),
            ("#error don't\n// a comment\n", (1, 1, 0)),
            ("#if 0\nint a;\n#endif\n \t\r\n", (3, 0, 1)),
            ("", (0, 0, 0)),
        ] {
            assert_eq!(n("a.c", text), want, "{text}");
        }
        assert_eq!(n("a.cpp", "a = R\"x(\n// text )\"\n)x\";\nb = 1'000;\n// c\n"), (4, 1, 0));
    }

    #[test]
    fn python_docstrings_are_comments() {
        for (text, want) in [
            ("\"\"\"Module.\n\nText\n\"\"\"\nimport a  # why\n", (1, 3, 1)),
            ("def f():\n    '''Doc'''\n    return 1\n", (2, 1, 0)),
            ("x = \"\"\"\n# text\n\"\"\"\n# comment\n", (3, 1, 0)),
            ("f(\n    \"\"\"an\n    argument\"\"\"\n)\n", (4, 0, 0)),
            ("def f(): r\"\"\"Doc\nmore\n\"\"\"\n", (1, 2, 0)),
            ("x: 'A'\ny = a[b:\n'c'\n]\n", (4, 0, 0)),
            ("x = \\\n  \"text\"\n", (2, 0, 0)),
            ("f'''{x}'''\n", (1, 0, 0)), // evaluated, so it does something
            ("a = f\"{d[\"#k\"]}\"\n# c\n", (1, 1, 0)),
            ("a = f'{x:{w}}' '#'\n# c\n", (1, 1, 0)),
            ("x = r'\\' # '\n# c\n", (1, 1, 0)),
        ] {
            assert_eq!(n("a.py", text), want, "{text}");
        }
    }

    #[test]
    fn build_files_and_data() {
        for (name, text, want) in [
            ("CMakeLists.txt", "#[[ a\nb ]] set(x \"\n# text\n\")\n# c\nf([=[\n# t\n]=])\n", (6, 2, 0)),
            ("Makefile", "# a \\\n b\nx: y\n\t# c\n", (1, 3, 0)),
            ("a.yml", "# c\nrun: |\n  # shell\n\n  x\n# c\n- a: >-  # why\n    # t\n  # c\nb: \"\n  # t\"\n# c\n", (7, 4, 1)),
            ("a.toml", "# c\na = \"\"\"\n# text\n\"\"\"\n", (3, 1, 0)),
            ("a.xml", "<a><!-- c\nc -->\n<!-- c -->\n<![CDATA[\n<!-- t\n]]></a>\n", (4, 2, 0)),
            ("configure.ac", "dnl c\n# c\nAC_X([\n#include <a.h>\n])\n", (3, 2, 0)),
            ("a.com", "$! c\n$ ! c\n$ x\n", (1, 2, 0)),
        ] {
            assert_eq!(n(name, text), want, "{text}");
        }
    }

    #[test]
    fn languages_and_text() {
        for (name, text, lang, want) in [
            ("test12", "<a>\n\nb", TEXT, (0, 2, 1)),
            ("README.md", "# T\n\ntext\n", "Markdown", (0, 2, 1)),
            ("tool", "#!/usr/bin/env perl\n# c\nf();\n", "Perl", (1, 0, 0)),
            ("a.h.in", "int a;\n", "C Header", (1, 0, 0)),
            ("a.mo", "a\0b\n", BINARY, (0, 0, 0)),
            ("de.po", "msgid \"a\"\n", "PO File", (1, 0, 0)),
        ] {
            let (l, n) = count(name, text.as_bytes());
            assert_eq!((l.as_str(), (n.code, n.text, n.blank)), (lang, want), "{name}");
        }
    }
}
