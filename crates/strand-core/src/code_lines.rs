//! Lines of code by language: the files Git tracks, as they are in the working tree, split into code, comment and
//! blank lines per language (Go, Java, HTML…), with totals. The language comes from the file name, extension or
//! shebang, and the counting from tokei, which knows each language's comments and strings (a `//` inside a string
//! is code) and the languages embedded in others (a `<script>` in HTML is counted as HTML: what the file is).
//! Generated files are left out unless asked for, by the same rules as the contribution statistics; files that aren't
//! a known language (images, data) aren't counted, only reported.

use std::collections::HashMap;
use std::path::Path;

use rayon::prelude::*;
use serde::Serialize;
use tokei::{CodeStats, Config, LanguageType};

use crate::git_cli;
use crate::stats::{StatsOptions, attributes, is_generated, path_spec};
use crate::Result;

/// Larger files are left out: nobody writes 8 MB of code by hand, and reading them would be slow
const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct LanguageLines {
    /// tokei's name ("Go", "Java", "HTML"); empty in the totals
    pub name: String,
    pub files: u64,
    pub code: u64,
    pub comments: u64,
    pub blanks: u64,
}

impl LanguageLines {
    pub fn lines(&self) -> u64 {
        self.code + self.comments + self.blanks
    }

    fn add(&mut self, o: &LanguageLines) {
        self.files += o.files;
        self.code += o.code;
        self.comments += o.comments;
        self.blanks += o.blanks;
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct CodeLines {
    /// Most lines first
    pub languages: Vec<LanguageLines>,
    pub total: LanguageLines,
    /// Tracked files that aren't a known language, or are too large
    pub other_files: u64,
    /// Generated files left out
    pub skipped_files: u64,
}

/// The tracked files to count (only those under `opts.path` if given), and how many generated ones were left out
pub(crate) fn tracked_files(dir: &Path, opts: &StatsOptions) -> Result<(Vec<String>, u64)> {
    let spec = path_spec(opts)?;
    let mut args = vec!["ls-files", "-z", "--cached"];
    if let Some(spec) = &spec {
        args.extend(["--", spec.as_str()]);
    }
    let out = git_cli::run(dir, &args, None)?;
    let mut paths: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
    // A file with a conflict is listed once per side
    paths.dedup();

    let mut skipped_files = 0;
    if !opts.all_files {
        let marks = attributes(dir, &paths, &opts.exclude);
        let before = paths.len();
        paths.retain(|p| !marks.get(p).copied().unwrap_or_else(|| is_generated(p)));
        skipped_files = (before - paths.len()) as u64;
    }
    Ok((paths, skipped_files))
}

/// Count the tracked files (only those under `opts.path` if given)
pub fn code_lines(dir: &Path, opts: &StatsOptions) -> Result<CodeLines> {
    let (paths, skipped_files) = tracked_files(dir, opts)?;
    let config = Config::default();
    let (by_lang, other_files) = paths
        .par_iter()
        .map(|p| count_file(&dir.join(p), &config))
        .fold(
            || (HashMap::<LanguageType, LanguageLines>::new(), 0u64),
            |(mut m, other), r| match r {
                Some((lang, s)) => {
                    let e = m.entry(lang).or_default();
                    e.add(&LanguageLines { name: String::new(), files: 1, code: s.code as u64, comments: s.comments as u64, blanks: s.blanks as u64 });
                    (m, other)
                }
                None => (m, other + 1),
            },
        )
        .reduce(
            || (HashMap::new(), 0),
            |(mut a, ao), (b, bo)| {
                for (k, v) in b {
                    a.entry(k).or_default().add(&v);
                }
                (a, ao + bo)
            },
        );

    let mut languages: Vec<LanguageLines> = by_lang.into_iter().map(|(k, mut v)| (v.name = k.name().to_string(), v).1).collect();
    languages.sort_by(|a, b| b.lines().cmp(&a.lines()).then_with(|| a.name.cmp(&b.name)));
    let mut total = LanguageLines::default();
    for l in &languages {
        total.add(l);
    }
    Ok(CodeLines { languages, total, other_files, skipped_files })
}

/// One file's language and lines; None if it isn't a regular file of a known language (a submodule, a link, a
/// deleted file, an image) or is too large
fn count_file(path: &Path, config: &Config) -> Option<(LanguageType, CodeStats)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let lang = LanguageType::from_path(path, config)?;
    let text = std::fs::read(path).ok()?;
    let mut stats = lang.parse_from_slice(text, config).summarise();
    // tokei counts the prose of "literate" languages (Markdown, plain text…) as comments; in a document the prose is
    // the content, so it goes with code
    if lang.is_literate() {
        stats.code += std::mem::take(&mut stats.comments);
    }
    Some((lang, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").args(args).current_dir(dir).env("GIT_CONFIG_NOSYSTEM", "1").status().unwrap().success();
        assert!(ok, "git {args:?}");
    }

    fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        git(t.path(), &["init", "-q"]);
        for (p, text) in files {
            let f = t.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        git(t.path(), &["add", "-A"]);
        t
    }

    fn lang<'a>(c: &'a CodeLines, name: &str) -> &'a LanguageLines {
        c.languages.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("no {name} in {c:?}"))
    }

    #[test]
    fn splits_code_comments_and_blanks_per_language() {
        let t = repo(&[
            ("main.go", "package main\n\n// Entry point\nfunc main() {\n\ts := \"// not a comment\"\n\t_ = s\n}\n"),
            ("cmd/tool.go", "package cmd\n/* a\n   block */\n"),
            ("A.java", "class A {\n  /** Doc */\n  int x;\n\n}\n"),
            ("index.html", "<html>\n<!-- note -->\n<body></body>\n</html>\n"),
            ("logo.png", "\u{89}PNG"),
            ("notes.unknownext", "x\n"),
            ("pnpm-lock.yaml", "a: 1\nb: 2\n"),
        ]);
        let c = code_lines(t.path(), &StatsOptions::default()).unwrap();
        let go = lang(&c, "Go");
        assert_eq!((go.files, go.code, go.comments, go.blanks), (2, 6, 3, 1), "{go:?}");
        let java = lang(&c, "Java");
        assert_eq!((java.code, java.comments, java.blanks), (3, 1, 1));
        let html = lang(&c, "HTML");
        assert_eq!((html.code, html.comments), (3, 1));
        assert_eq!(c.total.lines(), c.languages.iter().map(LanguageLines::lines).sum::<u64>());
        assert_eq!(c.total.files, 4);
        assert_eq!(c.other_files, 2);
        // The lockfile is generated
        assert_eq!(c.skipped_files, 1);
        assert!(c.languages.iter().all(|l| l.name != "YAML"));
        // Most lines first
        assert_eq!(c.languages[0].name, "Go");

        let all = code_lines(t.path(), &StatsOptions { all_files: true, ..Default::default() }).unwrap();
        assert_eq!(lang(&all, "YAML").code, 2);
        assert_eq!(all.skipped_files, 0);
    }

    /// Prose in Markdown and plain text is content, not comments
    #[test]
    fn document_prose_counts_as_code() {
        let t = repo(&[("README.md", "# Title\n\nSome prose.\n\n```rust\nfn x() {}\n```\n"), ("notes.txt", "one\n\ntwo\n")]);
        let c = code_lines(t.path(), &StatsOptions::default()).unwrap();
        let md = lang(&c, "Markdown");
        assert_eq!((md.code, md.comments, md.blanks), (5, 0, 2), "{md:?}");
        let txt = lang(&c, "Plain Text");
        assert_eq!((txt.code, txt.comments, txt.blanks), (2, 0, 1), "{txt:?}");
    }

    #[test]
    fn a_folder_own_patterns_and_untracked_files() {
        let t = repo(&[("src/a.rs", "fn a() {}\n"), ("src/gen/b.rs", "fn b() {}\n"), ("tests/c.rs", "fn c() {}\n")]);
        std::fs::write(t.path().join("src/new.rs"), "fn untracked() {}\n").unwrap();
        let only_src = StatsOptions { path: Some("/src/".into()), exclude: vec!["src/gen/**".into()], ..Default::default() };
        let c = code_lines(t.path(), &only_src).unwrap();
        assert_eq!(lang(&c, "Rust").files, 1);
        assert_eq!(c.skipped_files, 1);
        assert!(code_lines(t.path(), &StatsOptions { path: Some("../x".into()), ..Default::default() }).is_err());
    }
}
