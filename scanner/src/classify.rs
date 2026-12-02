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

/// Bump when counting engine or rules change: memo rows with another ver are ignored.
pub const VER: i32 = 1;

pub const UNKNOWN_LANG: &str = "(unknown)";

pub fn language(name: &str) -> Option<LanguageType> {
    // tokei falls back to reading a shebang from disk for extension-less names.
    // Point it at a path that cannot exist so it never touches the local filesystem.
    let p = format!("/nonexistent-histoloc-path/{name}");
    LanguageType::from_path(p, &Config::default())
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
}

impl Counts {
    pub fn add(&mut self, o: &Counts) {
        self.files += o.files;
        self.code += o.code;
        self.comment += o.comment;
        self.blank += o.blank;
    }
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
                .map(|((l, k), c)| json!([l, k, c.files, c.code, c.comment, c.blank]))
                .collect(),
        )
    }

    pub fn from_json(v: &Value) -> Agg {
        let mut a = Agg::default();
        if let Some(rows) = v.as_array() {
            for r in rows {
                let g = |i: usize| r.get(i).and_then(Value::as_i64).unwrap_or(0);
                let s = |i: usize| r.get(i).and_then(Value::as_str).unwrap_or("").to_string();
                a.0.insert((s(0), s(1)), Counts { files: g(2), code: g(3), comment: g(4), blank: g(5) });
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
