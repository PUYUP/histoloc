//! Language detection, kind rules and the aggregate type shared by blobs and trees.
//!
//! Kind precedence: the OUTERMOST directory rule wins (vendor/x/tests/a.php -> vendor),
//! filename rules only apply when no directory rule matched. Because a tree's
//! stats are classified relative to the tree itself, a parent can re-apply its
//! own override on top of a memoized child, which keeps the tree memo
//! context-free and therefore shareable across paths, tags and repos.

use serde_json::{json, Value};
use std::collections::HashMap;
use tokei::{Config, LanguageType};

// Memo rows carry the version of the counting rules (`ver`): the line rules of the source, see
// scan::ScanOpts::rules. Rows of other rules are never read.

pub const UNKNOWN_LANG: &str = "(unknown)";

pub fn language(name: &str) -> Option<LanguageType> {
    // tokei falls back to reading a shebang from disk for extension-less names.
    // Point it at a path that cannot exist so it never touches the local filesystem.
    let p = format!("/nonexistent-histoloc-path/{name}");
    LanguageType::from_path(p, &Config::default())
}

/// Key under which the language of a file is asked for and remembered. The name decides, except for
/// include files: .inc is PHP, Assembly, C++ or Bitbake, and only the content tells. Their key is
/// INC; counts are stored as "inc:<language>", so the memo still depends on nothing but the file.
pub const INC: &str = "inc";
const INC_LANGUAGES: [&str; 6] = ["PHP", "GNU Style Assembly", "Assembly", "C++ Header", "Bitbake", "Include file"];

pub fn lang_key(name: &str) -> Option<(LanguageType, String)> {
    if name.len() > 4 && name.to_ascii_lowercase().ends_with(".inc") {
        return Some((LanguageType::Bitbake, INC.to_string()));
    }
    language(name).map(|l| (l, l.name().to_string()))
}

pub fn include_language(data: &[u8]) -> (LanguageType, &'static str) {
    use regex::bytes::Regex;
    use std::sync::LazyLock;
    static GNU: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^[ \t]*\.(macro|endm|include|text|data|globl|global|section|set|equ|if|ifdef|ifndef|ifc|else|endif|byte|short|long|word|quad|float|ascii|asciz|p2align|align|balign|type|size|rept|irp|endr|cfi_\w+|amdhsa_\w+|amdgpu_\w+)([ \t]|\r?$)").unwrap()
    });
    static NASM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?mi)^[ \t]*%(macro|endmacro|define|include|if|ifdef|ifndef|ifidn|elif|else|endif|assign|rep)\b").unwrap());
    static C: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[ \t]*#[ \t]*(include|define|undef|if|ifdef|ifndef|else|endif|pragma|error)\b|[;{}][ \t]*\r?$|^[ \t]*(/\*|//)").unwrap());
    static BB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^(inherit|require|SRC_URI|LICENSE|LIC_FILES_CHKSUM|SUMMARY|DESCRIPTION|DEPENDS|RDEPENDS|PACKAGES|FILES|EXTRA_OECONF|do_[a-z_]+)\b").unwrap()
    });
    let d = &data[..data.len().min(256 << 10)];
    if d.windows(5).any(|w| w.eq_ignore_ascii_case(b"<?php")) || d.trim_ascii_start().starts_with(b"<?") && !d.trim_ascii_start().starts_with(b"<?xml") {
        return (LanguageType::Php, "PHP");
    }
    let n = |r: &Regex| r.find_iter(d).count();
    let (gnu, nasm, c, bb) = (n(&GNU), n(&NASM), n(&C), n(&BB));
    // Assembly has comments and preprocessor lines like C, C has nothing like its directives
    if gnu > 0 && gnu >= nasm && gnu * 10 >= c {
        (LanguageType::AssemblyGAS, "GNU Style Assembly")
    } else if nasm > 0 && nasm * 10 >= c {
        (LanguageType::Assembly, "Assembly")
    } else if bb > 0 && bb * 2 >= c {
        (LanguageType::Bitbake, "Bitbake")
    } else if c > 0 {
        (LanguageType::CppHeader, "C++ Header")
    } else {
        (LanguageType::Bitbake, "Include file")
    }
}

/// Count a blob for a key: (key to store it under, (code, comment, blank)).
pub fn count_key(key: &str, lang: LanguageType, data: &[u8], large: bool) -> (String, (i64, i64, i64)) {
    let (key, lang) = if key == INC {
        let (l, name) = include_language(data);
        (format!("{INC}:{name}"), l)
    } else {
        (key.to_string(), lang)
    };
    (key, if large { (0, 0, 0) } else { count(lang, data) })
}

/// Keys to look up in the memo: for include files every language it may have turned out to be.
pub fn stored_keys<T: Copy>(rules: i32, keys: &[(T, String)]) -> Vec<(T, String)> {
    keys.iter()
        .flat_map(|(o, k)| if k == INC && rules < 2 { INC_LANGUAGES.iter().map(|l| (*o, format!("{INC}:{l}"))).collect() } else { vec![(*o, k.clone())] })
        .collect()
}

/// Language and counts of a blob asked for under `key`.
pub fn find<T: Copy + Eq + std::hash::Hash>(counts: &BlobCounts<T>, oid: &T, key: &str) -> Option<(String, Counts)> {
    if let Some((l, c)) = counts.get(&(*oid, key.to_string())) {
        return Some((l.clone(), *c));
    }
    if key != INC {
        return None;
    }
    INC_LANGUAGES.iter().find_map(|l| counts.get(&(*oid, format!("{INC}:{l}"))).map(|c| (l.to_string(), c.1)))
}

pub fn dir_kind(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    Some(match n.as_str() {
        "test" | "tests" | "__tests__" | "spec" | "specs" | "testing" | "testdata" | "web_tests"
        | "layouttests" => "tests",
        "vendor" | "third_party" | "third-party" | "thirdparty" | "node_modules" | "external"
        | "extern" | "deps" | "bower_components" => "vendor",
        "doc" | "docs" | "documentation" => "docs",
        "example" | "examples" | "samples" => "examples",
        _ => return None,
    })
}

pub fn file_kind(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    let tests = n.ends_with("_test.go")
        || n.ends_with("test.php")
        || n.ends_with("_test.py")
        || (n.starts_with("test_") && n.ends_with(".py"))
        || n.ends_with("_test.cc")
        || n.ends_with("_unittest.cc")
        || n.ends_with("_browsertest.cc")
        || n.ends_with("_spec.rb")
        || n.ends_with("_test.rb");
    if tests || n.contains(".test.") || n.contains(".spec.") {
        return Some("tests");
    }
    if n.ends_with(".min.js")
        || n.ends_with(".min.css")
        || n.ends_with(".pb.go")
        || n.ends_with("_pb2.py")
        || n.ends_with(".pb.cc")
        || n.ends_with(".pb.h")
        || n.contains(".generated.")
        || n == "package-lock.json"
        || n == "composer.lock"
        || n == "yarn.lock"
        || n == "cargo.lock"
    {
        return Some("generated");
    }
    None
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub files: i64,
    pub code: i64,
    pub comment: i64,
    pub blank: i64,
    pub text: i64, // lines of what is no program (line rules 2)
}

impl Counts {
    pub fn add(&mut self, o: &Counts) {
        self.files += o.files;
        self.code += o.code;
        self.comment += o.comment;
        self.blank += o.blank;
        self.text += o.text;
    }
}

/// Blobs counted so far: (sha, key) -> (language, counts). The key is what the name of a file says:
/// with line rules 1 the language, with rules 2 `lines::name_key`.
pub type BlobCounts<T> = HashMap<(T, String), (String, Counts)>;

/// Key of a file name under the line rules of a source; None = not counted (rules 1 only).
pub fn blob_key(rules: i32, name: &str) -> Option<String> {
    if rules >= 2 {
        Some(crate::lines::name_key(name))
    } else {
        lang_key(name).map(|x| x.1)
    }
}

/// Count a blob: (key to store it under, language, counts).
pub fn count_blob(rules: i32, key: &str, data: &[u8], max_bytes: usize) -> (String, String, Counts) {
    if rules >= 2 {
        let (lang, l) = crate::lines::count_key(key, data);
        return (key.to_string(), lang, Counts { files: 1, code: l.code, comment: l.comment, blank: l.blank, text: l.text });
    }
    let t = if key == INC { LanguageType::Bitbake } else { LanguageType::from_name(key).or_else(|| language(&format!("x.{key}"))).unwrap_or(LanguageType::Text) };
    let (stored, (code, comment, blank)) = count_key(key, t, data, data.len() > max_bytes);
    (stored.clone(), stored, Counts { files: 1, code, comment, blank, text: 0 })
}

/// (language, kind) -> counts
#[derive(Clone, Default, Debug)]
pub struct Agg(pub HashMap<(String, String), Counts>);

impl Agg {
    pub fn add(&mut self, lang: &str, kind: &str, c: &Counts) {
        self.0.entry((lang.to_string(), kind.to_string())).or_default().add(c);
    }

    /// Merge `o` into self; when `kind_override` is set every row of `o` gets that kind.
    pub fn merge(&mut self, o: &Agg, kind_override: Option<&str>) {
        for ((lang, kind), c) in &o.0 {
            self.add(lang, kind_override.unwrap_or(kind), c);
        }
    }


    pub fn to_json(&self) -> Value {
        let mut rows: Vec<_> = self.0.iter().collect();
        rows.sort_by(|a, b| a.0.cmp(b.0));
        Value::Array(
            rows.into_iter()
                .map(|((l, k), c)| if c.text == 0 { json!([l, k, c.files, c.code, c.comment, c.blank]) } else { json!([l, k, c.files, c.code, c.comment, c.blank, c.text]) })
                .collect(),
        )
    }

    pub fn from_json(v: &Value) -> Agg {
        let mut a = Agg::default();
        if let Some(rows) = v.as_array() {
            for r in rows {
                let g = |i: usize| r.get(i).and_then(Value::as_i64).unwrap_or(0);
                let s = |i: usize| r.get(i).and_then(Value::as_str).unwrap_or("").to_string();
                a.0.insert((s(0), s(1)), Counts { files: g(2), code: g(3), comment: g(4), blank: g(5), text: g(6) });
            }
        }
        a
    }
}

/// Kind a (language, kind) bucket is reported under: Markdown and MDX outside any special
/// directory are docs, not source. Applied when stats leave the memo, never inside it, so the
/// memo stays valid for sources with the rule off (`sources.markdown_docs`) and VER is unchanged.
/// `move_markdown_to_docs` in db/migrations/006_markdown_docs.sql is the same rule in SQL.
pub fn report_kind<'a>(kind: &'a str, lang: &str, markdown_docs: bool) -> &'a str {
    if markdown_docs && kind == "src" && matches!(lang, "Markdown" | "MDX") {
        "docs"
    } else {
        kind
    }
}

/// Count lines of one blob. Returns (code, comment, blank).
pub fn count(lang: LanguageType, data: &[u8]) -> (i64, i64, i64) {
    let s = lang.parse_from_slice(data, &Config::default()).summarise();
    (s.code as i64, s.comments as i64, s.blanks as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_languages_without_touching_disk() {
        assert_eq!(language("main.rs"), Some(LanguageType::Rust));
        assert_eq!(language("welcome.blade.php"), Some(LanguageType::Blade));
        assert_eq!(language("Makefile"), Some(LanguageType::Makefile));
        assert_eq!(language("LICENSE"), None);
    }

    #[test]
    fn include_files_by_content() {
        for (text, lang, comments) in [
            ("<?php\n/* a\n   b */\n$x = 1;\n", "PHP", 2),
            ("// Netra tactic.\n\t.include \"primitives.inc\"\n\t.macro LOAD symbol\n\tv_mov_b32 v0, 1\n\t.endm\n", "GNU Style Assembly", 1),
            ("; comment\n%macro MOVE 2\n  mov %1, %2\n%endmacro\n", "Assembly", 1),
            ("// Generated\n#define A 1\n{0x01, 0x02},\nint f() {\n  return 1;\n}\n", "C++ Header", 1),
            ("SUMMARY = \"x\"\nSRC_URI = \"git://x;branch=main\"\n# note\ninherit cmake\n", "Bitbake", 1),
            ("just some words\nand more\n", "Include file", 0),
        ] {
            let (t, key) = lang_key("dir.x.inc").unwrap();
            assert_eq!(key, INC);
            let (stored, c) = count_key(&key, t, text.as_bytes(), false);
            let counts = HashMap::from([((7u8, stored.clone()), (stored.clone(), Counts { files: 1, code: c.0, comment: c.1, blank: c.2, text: 0 }))]);
            assert!(stored_keys(1, &[(7u8, key.clone())]).contains(&(7, stored)), "{lang}");
            let (found, c) = find(&counts, &7, &key).unwrap();
            assert_eq!((found.as_str(), c.comment), (lang, comments), "{text}");
        }
        assert_eq!(lang_key("recipe.bb").unwrap().1, "Bitbake");
        assert_eq!(lang_key(".inc").map(|x| x.1), language(".inc").map(|x| x.name().to_string()));
    }

    #[test]
    fn block_comment_context_matters() {
        let php = b"<?php\n/*\n$a = 1;\n$b = 2;\n*/\n$c = 3;\n\n";
        let (code, comment, blank) = count(LanguageType::Php, php);
        assert_eq!((code, comment, blank), (2, 4, 1));
    }

    #[test]
    fn markdown_outside_special_directories_is_docs() {
        for name in ["README.md", "cost.mdx"] {
            let l = language(name).unwrap().name();
            assert_eq!(report_kind("src", l, true), "docs");
            assert_eq!(report_kind("src", l, false), "src");
            assert_eq!(report_kind("vendor", l, true), "vendor");
            assert_eq!(report_kind("tests", l, true), "tests");
        }
        assert_eq!(report_kind("src", "TypeScript", true), "src");
    }

    #[test]
    fn outermost_directory_kind_wins() {
        let mut inner = Agg::default();
        inner.add("PHP", "tests", &Counts { files: 1, code: 10, ..Default::default() });
        let mut outer = Agg::default();
        outer.merge(&inner, dir_kind("vendor"));
        assert!(outer.0.contains_key(&("PHP".into(), "vendor".into())));
    }
}
