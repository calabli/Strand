//! Function complexity: for each function in the files Git tracks, its cyclomatic complexity, its length in code lines
//! and its number of parameters, with the functions over the given limits listed.
//!
//! Functions are found from tokens, not a full parse (like lizard): comments and strings are skipped, then a function is
//! a name, a parameter list and a body. In C-style languages without a function keyword (C, C++, C#, Java, JavaScript,
//! TypeScript, Dart) that's `name(…) … {`, not after `if`, `while` and the like; Go, Rust, Kotlin, Swift and PHP also need
//! their keyword (`func`, `fn`, `fun`, `function`), and Python is `def name(…):` with the indented block as body.
//! JavaScript and TypeScript arrow functions count when they're named (`const f = (…) => {`); anonymous ones belong to
//! the function they're written in, and function types (`onClose: () => void;`) aren't functions.
//!
//! Cyclomatic complexity starts at 1 and adds one for each `if`, loop, `case`, `catch`, `&&`, `||` and `?:`, each arm
//! of a Rust `match` and each branch of a Kotlin `when` (not the catch-all ones). Lines are the lines with code on
//! them, without blank and comment lines.

use std::collections::HashMap;
use std::path::Path;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tokei::{Config, LanguageType};

use crate::code_lines::tracked_files;
use crate::stats::StatsOptions;
use crate::Result;

/// Larger files are left out: hand-written source files are never this large
const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// At most this many functions over the limits are returned (the worst first)
const MAX_LISTED: usize = 1000;

/// A function counts as too complex, too long or with too many parameters above these
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct ComplexityLimits {
    pub complexity: u32,
    /// Code lines
    pub lines: u32,
    pub params: u32,
}

impl Default for ComplexityLimits {
    fn default() -> Self {
        Self { complexity: 10, lines: 80, params: 5 }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FunctionInfo {
    pub path: String,
    pub name: String,
    /// Where its name is (1-based)
    pub line: u32,
    /// Code lines, from its name to its end
    pub lines: u32,
    pub complexity: u32,
    pub params: u32,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct LanguageComplexity {
    /// tokei's name ("Go", "Java", "TypeScript")
    pub name: String,
    pub files: u64,
    pub functions: u64,
    /// The sum of the functions' complexity (for the average)
    pub complexity_sum: u64,
    /// Functions over any limit
    pub over: u64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Complexity {
    /// Most functions first
    pub languages: Vec<LanguageComplexity>,
    /// Files of a supported language
    pub files: u64,
    pub functions: u64,
    pub complexity_sum: u64,
    pub max_complexity: u32,
    pub max_lines: u32,
    pub max_params: u32,
    pub over_complexity: u64,
    pub over_lines: u64,
    pub over_params: u64,
    /// Functions over any limit, the most complex first (at most 1000)
    pub flagged: Vec<FunctionInfo>,
    pub flagged_total: u64,
    /// Tracked files that aren't a supported language, or are too large
    pub other_files: u64,
    /// Generated files left out
    pub skipped_files: u64,
}

/// Analyze the tracked files (only those under `opts.path` if given)
pub fn complexity(dir: &Path, opts: &StatsOptions, limits: ComplexityLimits) -> Result<Complexity> {
    let (paths, skipped_files) = tracked_files(dir, opts)?;
    let config = Config::default();
    let analyzed: Vec<Option<(LanguageType, Vec<Function>)>> = paths.par_iter().map(|p| analyze_file(&dir.join(p), &config)).collect();

    let mut c = Complexity { skipped_files, ..Default::default() };
    let mut by_lang: HashMap<LanguageType, LanguageComplexity> = HashMap::new();
    let mut flagged = Vec::new();
    for (path, r) in paths.iter().zip(analyzed) {
        let Some((lang, functions)) = r else {
            c.other_files += 1;
            continue;
        };
        c.files += 1;
        let l = by_lang.entry(lang).or_insert_with(|| LanguageComplexity { name: lang.name().to_string(), ..Default::default() });
        l.files += 1;
        for f in functions {
            l.functions += 1;
            l.complexity_sum += f.complexity as u64;
            c.max_complexity = c.max_complexity.max(f.complexity);
            c.max_lines = c.max_lines.max(f.lines);
            c.max_params = c.max_params.max(f.params);
            let (a, b, p) = (f.complexity > limits.complexity, f.lines > limits.lines, f.params > limits.params);
            c.over_complexity += a as u64;
            c.over_lines += b as u64;
            c.over_params += p as u64;
            if a || b || p {
                l.over += 1;
                flagged.push(FunctionInfo { path: path.clone(), name: f.name, line: f.line, lines: f.lines, complexity: f.complexity, params: f.params });
            }
        }
    }
    let mut languages: Vec<LanguageComplexity> = by_lang.into_values().collect();
    languages.sort_by(|a, b| b.functions.cmp(&a.functions).then_with(|| b.files.cmp(&a.files)).then_with(|| a.name.cmp(&b.name)));
    c.functions = languages.iter().map(|l| l.functions).sum();
    c.complexity_sum = languages.iter().map(|l| l.complexity_sum).sum();
    c.languages = languages;
    flagged.sort_by(|a, b| (b.complexity, b.lines, b.params).cmp(&(a.complexity, a.lines, a.params)).then_with(|| (&a.path, a.line).cmp(&(&b.path, b.line))));
    c.flagged_total = flagged.len() as u64;
    flagged.truncate(MAX_LISTED);
    c.flagged = flagged;
    Ok(c)
}

/// One file's language and functions; None if it isn't a regular file of a supported language, or is too large
fn analyze_file(path: &Path, config: &Config) -> Option<(LanguageType, Vec<Function>)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let lang = LanguageType::from_path(path, config)?;
    let syntax = Syntax::of(lang)?;
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some((lang, functions(&text, &syntax)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Function {
    pub name: String,
    pub line: u32,
    pub end_line: u32,
    pub lines: u32,
    pub complexity: u32,
    pub params: u32,
}

/// What the analysis needs to know about a language
#[derive(Debug, Clone, Copy, Default)]
struct Syntax {
    /// Python: `def` and indentation instead of braces, `#` comments
    python: bool,
    /// Functions must have this keyword before their name
    keyword: Option<&'static str>,
    /// `#` line comments (PHP)
    hash_comments: bool,
    /// Lines starting with `#` are preprocessor lines (C, C++, C#)
    preprocessor: bool,
    /// Regular expression literals and named arrow functions (JavaScript, TypeScript)
    js: bool,
    /// Backtick strings, possibly over several lines (JavaScript, TypeScript, Go)
    backticks: bool,
    /// `"""` strings over several lines
    triple_quotes: bool,
    /// Lifetimes, raw strings, strings over several lines and `match` arms
    rust: bool,
    /// `when` branches
    kotlin: bool,
    /// `cond ? a : b` exists
    ternary: bool,
    /// C# verbatim strings `@"…"`
    verbatim: bool,
    /// After a parameter list, this starts an expression body: `=>` (C#, Dart), `=` (Kotlin)
    expr_body: Option<&'static str>,
    /// Keywords that add a path
    branches: &'static [&'static str],
}

const C_BRANCHES: &[&str] = &["if", "for", "while", "case", "catch"];

impl Syntax {
    fn of(lang: LanguageType) -> Option<Syntax> {
        use LanguageType as L;
        let c = Syntax { ternary: true, branches: C_BRANCHES, ..Default::default() };
        Some(match lang {
            L::C | L::CHeader | L::Cpp | L::CppHeader => Syntax { preprocessor: true, ..c },
            L::CSharp => Syntax { preprocessor: true, verbatim: true, triple_quotes: true, expr_body: Some("=>"), branches: &["if", "for", "foreach", "while", "case", "catch"], ..c },
            L::Java => Syntax { triple_quotes: true, ..c },
            L::JavaScript | L::Jsx | L::TypeScript | L::Tsx => Syntax { js: true, backticks: true, ..c },
            L::Dart => Syntax { triple_quotes: true, expr_body: Some("=>"), ..c },
            L::Php => Syntax { keyword: Some("function"), hash_comments: true, branches: &["if", "elseif", "for", "foreach", "while", "case", "catch"], ..c },
            L::Swift => Syntax { keyword: Some("func"), triple_quotes: true, branches: &["if", "guard", "for", "while", "case", "catch"], ..c },
            L::Go => Syntax { keyword: Some("func"), backticks: true, ternary: false, branches: &["if", "for", "case"], ..c },
            L::Rust => Syntax { keyword: Some("fn"), rust: true, ternary: false, branches: &["if", "for", "while"], ..c },
            L::Kotlin => Syntax { keyword: Some("fun"), kotlin: true, expr_body: Some("="), triple_quotes: true, ternary: false, branches: &["if", "for", "while", "catch"], ..c },
            L::Python => Syntax { python: true, triple_quotes: true, ternary: false, branches: &["if", "elif", "for", "while", "except", "and", "or"], ..c },
            _ => return None,
        })
    }
}

/// The functions in a source text of a language
#[cfg(test)]
pub(crate) fn functions_in(text: &str, lang: LanguageType) -> Option<Vec<Function>> {
    Syntax::of(lang).map(|s| functions(text, &s))
}

fn functions(text: &str, sx: &Syntax) -> Vec<Function> {
    let toks = tokenize(text, sx);
    let mut found = if sx.python { python_functions(&toks, sx) } else { brace_functions(&toks, sx) };
    // Code lines: lines a token starts on
    let mut lines: Vec<u32> = toks.iter().map(|t| t.line).collect();
    lines.dedup();
    for f in &mut found {
        let from = lines.partition_point(|&l| l < f.line);
        let to = lines.partition_point(|&l| l <= f.end_line);
        f.lines = (to - from) as u32;
    }
    found.sort_by_key(|f| f.line);
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Punct,
    Str,
}

#[derive(Debug, Clone, Copy)]
struct Tok<'a> {
    kind: Kind,
    text: &'a str,
    line: u32,
    /// Column (in bytes) of its first character
    col: u32,
    /// Whitespace or a line start before it
    space: bool,
}

impl Tok<'_> {
    fn is(&self, p: &str) -> bool {
        self.kind == Kind::Punct && self.text == p
    }
    fn word(&self, w: &str) -> bool {
        self.kind == Kind::Word && self.text == w
    }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

const PUNCT2: &[&str] = &["&&", "||", "=>", "->", "::", "?.", "??", "?:"];

/// Words before which a `/` starts a regular expression rather than dividing
const BEFORE_REGEX: &[&str] = &["return", "typeof", "case", "do", "else", "in", "of", "yield", "await", "void", "delete", "throw", "new"];

fn tokenize<'a>(src: &'a str, sx: &Syntax) -> Vec<Tok<'a>> {
    let b = src.as_bytes();
    let n = b.len();
    let mut toks: Vec<Tok<'a>> = Vec::new();
    let (mut i, mut line, mut line_start, mut space) = (0usize, 1u32, 0usize, true);
    // Move past a newline inside a token or comment
    macro_rules! newline {
        ($at:expr) => {{
            line += 1;
            line_start = $at + 1;
        }};
    }
    while i < n {
        let c = b[i];
        if c == b'\n' {
            newline!(i);
            i += 1;
            space = true;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            space = true;
            continue;
        }
        let next = b.get(i + 1).copied().unwrap_or(0);
        let at_line_start = b[line_start..i].iter().all(|x| x.is_ascii_whitespace());
        // Comments
        let line_comment = (!sx.python && c == b'/' && next == b'/')
            || ((sx.python || sx.hash_comments) && c == b'#')
            || (sx.preprocessor && c == b'#' && at_line_start);
        if line_comment {
            while i < n && b[i] != b'\n' {
                // A preprocessor line goes on after a backslash at its end
                if sx.preprocessor && b[i] == b'\\' && b.get(i + 1) == Some(&b'\n') {
                    newline!(i + 1);
                    i += 1;
                }
                i += 1;
            }
            space = true;
            continue;
        }
        if !sx.python && c == b'/' && next == b'*' {
            i += 2;
            while i < n && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                if b[i] == b'\n' {
                    newline!(i);
                }
                i += 1;
            }
            i = (i + 2).min(n);
            space = true;
            continue;
        }
        let start = i;
        let (tline, col) = (line, (i - line_start) as u32);
        // A backslash at the end of the file escapes nothing: `end` can then be one past it
        let push = |toks: &mut Vec<Tok<'a>>, kind, end: usize, space: &mut bool| {
            toks.push(Tok { kind, text: &src[start..end.min(n)], line: tline, col, space: *space });
            *space = false;
        };
        // Rust: a lifetime or a char
        if sx.rust && c == b'\'' {
            let len = if next == b'\\' {
                b[i + 1..].iter().take(12).position(|&x| x == b'\'').map(|p| p + 1)
            } else {
                let ch = src[i + 1..].chars().next().map_or(1, char::len_utf8);
                (b.get(i + 1 + ch) == Some(&b'\'')).then_some(ch + 1)
            };
            match len {
                Some(len) => {
                    i += len + 1;
                    push(&mut toks, Kind::Str, i, &mut space);
                }
                None => {
                    i += 1;
                    while i < n && is_word_byte(b[i]) {
                        i += 1;
                    }
                    push(&mut toks, Kind::Word, i, &mut space);
                }
            }
            continue;
        }
        // Strings
        let verbatim = sx.verbatim && c == b'@' && next == b'"';
        if c == b'"' || c == b'\'' || (c == b'`' && sx.backticks) || verbatim {
            let q = if verbatim { b'"' } else { c };
            if verbatim {
                i += 1;
            }
            if sx.triple_quotes && q != b'`' && b[i..].starts_with(&[q, q, q]) {
                i += 3;
                while i < n && !b[i..].starts_with(&[q, q, q]) {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    if i < n && b[i] == b'\n' {
                        newline!(i);
                    }
                    i += 1;
                }
                i = (i + 3).min(n);
            } else {
                let multiline = q == b'`' || verbatim || sx.rust;
                i += 1;
                while i < n && b[i] != q {
                    if b[i] == b'\\' && !verbatim {
                        i += 1;
                    } else if verbatim && b[i] == b'"' {
                        break;
                    }
                    if i < n && b[i] == b'\n' {
                        if !multiline {
                            break;
                        }
                        newline!(i);
                    }
                    i += 1;
                }
                // `""` inside a verbatim string is a quote
                while verbatim && i + 1 < n && b[i] == b'"' && b[i + 1] == b'"' {
                    i += 2;
                    while i < n && b[i] != b'"' {
                        if b[i] == b'\n' {
                            newline!(i);
                        }
                        i += 1;
                    }
                }
                if i < n && b[i] == q {
                    i += 1;
                }
            }
            push(&mut toks, Kind::Str, i, &mut space);
            continue;
        }
        // JavaScript regular expressions
        if sx.js && c == b'/' {
            let regex = match toks.last() {
                None => true,
                Some(t) => match t.kind {
                    Kind::Punct => !matches!(t.text, ")" | "]"),
                    Kind::Word => BEFORE_REGEX.contains(&t.text),
                    Kind::Str => false,
                },
            };
            if regex {
                i += 1;
                let mut class = false;
                while i < n && b[i] != b'\n' && (class || b[i] != b'/') {
                    match b[i] {
                        b'\\' => i += 1,
                        b'[' => class = true,
                        b']' => class = false,
                        _ => {}
                    }
                    i += 1;
                }
                if i < n && b[i] == b'/' {
                    i += 1;
                }
                while i < n && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                push(&mut toks, Kind::Str, i, &mut space);
                continue;
            }
        }
        if is_word_byte(c) {
            while i < n && is_word_byte(b[i]) {
                i += 1;
            }
            let word = &src[start..i];
            // Rust raw strings: r"…", r#"…"#, br"…"
            if sx.rust && matches!(word, "r" | "br") && i < n && (b[i] == b'"' || b[i] == b'#') {
                let hashes = b[i..].iter().take_while(|&&x| x == b'#').count();
                if b.get(i + hashes) == Some(&b'"') {
                    i += hashes + 1;
                    let close: Vec<u8> = std::iter::once(b'"').chain(std::iter::repeat_n(b'#', hashes)).collect();
                    while i < n && !b[i..].starts_with(&close) {
                        if b[i] == b'\n' {
                            newline!(i);
                        }
                        i += 1;
                    }
                    i = (i + close.len()).min(n);
                    push(&mut toks, Kind::Str, i, &mut space);
                    continue;
                }
            }
            push(&mut toks, Kind::Word, i, &mut space);
            continue;
        }
        let len = if PUNCT2.iter().any(|p| b[i..].starts_with(p.as_bytes())) { 2 } else { src[i..].chars().next().map_or(1, char::len_utf8) };
        i += len;
        push(&mut toks, Kind::Punct, i, &mut space);
    }
    toks
}

/// Words that are followed by `(` but aren't function names
const NOT_NAMES: &[&str] = &[
    "if", "for", "foreach", "while", "switch", "catch", "return", "sizeof", "typeof", "alignof", "decltype", "noexcept", "static_assert",
    "alignas", "requires", "new", "delete", "using", "lock", "fixed", "synchronized", "try", "with", "function", "func", "fn", "fun", "do",
    "else", "when", "guard", "defer", "go", "select", "super", "this", "base", "await", "yield", "throw", "case", "in", "of", "and", "or",
    "not", "assert", "match", "loop", "unsafe", "checked", "unchecked", "nameof", "default", "elseif", "foreach", "array", "list", "isset",
    "empty", "echo", "print", "def", "lambda", "async", "operator", "constructor_",
];

/// Parameters in the tokens between a list's parentheses: top-level items, without the receiver (`self`, `this`) or a
/// lone `void`, `*` or `/`
fn count_params(toks: &[Tok]) -> u32 {
    let mut count = 0;
    let mut depth = 0i32;
    let mut item: Vec<&Tok> = Vec::new();
    let mut flush = |item: &mut Vec<&Tok>| {
        let first = item.iter().find(|t| !(t.is("&") || t.word("mut") || t.text.starts_with('\'')));
        let skip = match first {
            None => true,
            Some(t) => {
                matches!(t.text, "self" | "cls")
                    || (t.text == "this" && item.len() <= 2 || t.text == "this" && item.get(1).is_some_and(|x| x.is(":")))
                    || (item.len() == 1 && matches!(t.text, "void" | "*" | "/"))
            }
        };
        if !skip {
            count += 1;
        }
        item.clear();
    };
    for t in toks {
        if t.kind == Kind::Punct {
            match t.text {
                "(" | "[" | "{" | "<" => depth += 1,
                ")" | "]" | "}" | ">" => depth = (depth - 1).max(0),
                "," if depth == 0 => {
                    flush(&mut item);
                    continue;
                }
                _ => {}
            }
        }
        item.push(t);
    }
    flush(&mut item);
    count
}

/// The index of the `(` matching the `)` at `close`, looking back
fn open_of(toks: &[Tok], close: usize) -> Option<usize> {
    let mut depth = 0;
    for j in (0..=close).rev() {
        if toks[j].is(")") {
            depth += 1;
        } else if toks[j].is("(") {
            depth -= 1;
            if depth == 0 {
                return Some(j);
            }
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Plain,
    Match,
    When,
    /// TypeScript: the members of an interface or an object type, where `name: (a) => b` declares a type, not a function
    Types,
}

struct Frame {
    /// This block is the body of found[i]
    func: Option<usize>,
    kind: BlockKind,
    /// Parentheses open inside this block
    parens: i32,
    /// Opened inside parentheses (an object or a lambda in an argument or default value)
    in_parens: bool,
    /// A function waiting for its body while its return type is read: `function f(): { a: string } {`
    waiting: Option<Pending>,
}

/// A name and parameter list waiting for a `{`
struct Pending {
    name: String,
    line: u32,
    params: u32,
    /// Tokens since its `)`
    tail: u32,
    /// A `:` or `->` came after its `)`: a return type or an initializer list, so a later `(…)` is part of it
    locked: bool,
    /// Parentheses open where its body starts: 1 for an arrow function passed to a call that is given a name
    /// (`const onSave = useCallback(() => {`)
    depth: i32,
}

/// A parameter list being read
struct Candidate {
    name: String,
    line: u32,
    open: usize,
    /// The stack depth of the block it's in
    frame: usize,
}

fn brace_functions(toks: &[Tok], sx: &Syntax) -> Vec<Function> {
    let mut found: Vec<Function> = Vec::new();
    let mut stack = vec![Frame { func: None, kind: BlockKind::Plain, parens: 0, in_parens: false, waiting: None }];
    let mut pending: Option<Pending> = None;
    // Parameter lists being read, each in the block (stack depth) it started in, so a call's `(` doesn't pair with a `)` inside a callback passed to it
    let mut candidates: Vec<Candidate> = Vec::new();
    let current = |stack: &[Frame]| stack.iter().rev().find_map(|f| f.func);
    // Tokens before this index belong to an expression body already added
    let mut skip_until = 0usize;

    for (i, t) in toks.iter().enumerate() {
        let parens = stack.last().map_or(0, |f| f.parens);
        let here = candidates.last().is_some_and(|c| c.frame == stack.len());
        // Complexity of the function this token is in (an expression body found ahead already counted its own)
        if i >= skip_until
            && let Some(f) = current(&stack)
            && adds_path(toks, i, sx, stack.last().map(|f| (f.kind, f.parens)))
        {
            found[f].complexity += 1;
        }

        if t.kind == Kind::Punct {
            match t.text {
                "(" => {
                    if parens == 0 && !here && !pending.as_ref().is_some_and(|p| p.locked)
                        && let Some((name, line)) = function_name(toks, i, sx) {
                            candidates.push(Candidate { name, line, open: i, frame: stack.len() });
                            pending = None;
                        }
                    stack.last_mut().unwrap().parens += 1;
                    continue;
                }
                ")" => {
                    let f = stack.last_mut().unwrap();
                    f.parens = (f.parens - 1).max(0);
                    if f.parens == 0 && here
                        && let Some(c) = candidates.pop() {
                            let params = count_params(&toks[c.open + 1..i]);
                            pending = Some(Pending { name: c.name, line: c.line, params, tail: 0, locked: false, depth: 0 });
                            continue;
                        }
                    continue;
                }
                // A named arrow function, or one passed to a call that is given a name; with a block body it waits for its `{`,
                // with an expression body it ends where the expression does
                "=>" if sx.js && stack.last().is_some_and(|f| f.kind == BlockKind::Types) => continue,
                "=>" if sx.js && (parens == 0 || parens == 1) => {
                    let p = if parens == 0 { named_arrow(toks, i) } else { wrapped_arrow(toks, i) };
                    if let Some(p) = p {
                        // The call it's passed to isn't a function declaration
                        if here {
                            candidates.pop();
                        }
                        if toks.get(i + 1).is_some_and(|n| n.is("{")) {
                            pending = Some(p);
                        } else {
                            skip_until = expression_function(toks, i, p, sx, &mut found);
                            pending = None;
                        }
                    } else if parens == 0 {
                        pending = None;
                    }
                    continue;
                }
                "{" if sx.js && opens_types(toks, i, stack.last().map(|f| f.kind), parens) => {
                    // A function's return type keeps the function waiting for its body
                    let waiting = pending.take().filter(|p| p.locked && parens == p.depth);
                    stack.push(Frame { func: None, kind: BlockKind::Types, parens: 0, in_parens: parens > 0, waiting });
                    continue;
                }
                "{" => {
                    let func = match pending.take() {
                        Some(p) if parens == p.depth => {
                            found.push(Function { name: p.name, line: p.line, end_line: t.line, lines: 0, complexity: 1, params: p.params });
                            Some(found.len() - 1)
                        }
                        _ => None,
                    };
                    if parens == 0 && here {
                        candidates.pop();
                    }
                    let kind = if func.is_some() { BlockKind::Plain } else { block_kind(toks, i, sx) };
                    stack.push(Frame { func, kind, parens: 0, in_parens: parens > 0, waiting: None });
                    continue;
                }
                "}" => {
                    if stack.len() > 1 {
                        let frame = stack.pop().unwrap();
                        if let Some(f) = frame.func {
                            found[f].end_line = t.line;
                        }
                        // Lists started inside the block end with it
                        candidates.retain(|c| c.frame <= stack.len());
                        if frame.waiting.is_some() {
                            pending = frame.waiting;
                            continue;
                        }
                        if frame.in_parens {
                            continue;
                        }
                    }
                    pending = None;
                    candidates.retain(|c| c.frame < stack.len());
                    continue;
                }
                _ => {}
            }
        }
        // Between a parameter list and its body: types, qualifiers, an initializer list, a where clause
        if parens == 0 && !here
            && let Some(p) = &mut pending {
                // `int Twice(int x) => x * 2;` (C#, Dart), `fun twice(x: Int) = x * 2` (Kotlin)
                if sx.expr_body.is_some_and(|e| t.is(e)) && p.depth == 0 {
                    let p = pending.take().unwrap();
                    skip_until = expression_function(toks, i, p, sx, &mut found);
                    continue;
                }
                p.tail += 1;
                let allowed = match t.kind {
                    Kind::Word | Kind::Str => true,
                    Kind::Punct => matches!(t.text, "." | "::" | "*" | "&" | "[" | "]" | "<" | ">" | "," | ":" | "->" | "?" | "|" | "!" | "@" | "#"),
                };
                if t.is(":") || t.is("->") {
                    p.locked = true;
                }
                if !allowed || p.tail > 80 {
                    pending = None;
                }
            }
    }
    // Bodies left open at the end of the file end on its last line
    let last = toks.last().map_or(1, |t| t.line);
    for f in stack.iter().filter_map(|f| f.func) {
        found[f].end_line = last;
    }
    found
}

/// The function name before the `(` at `open`, and its line: a word that isn't a keyword, past generic parameters
/// (`name<T>(`); in a language with a function keyword, only after that keyword
fn function_name(toks: &[Tok], open: usize, sx: &Syntax) -> Option<(String, u32)> {
    let mut j = open.checked_sub(1)?;
    if toks[j].is(">") {
        let mut depth = 0;
        loop {
            if toks[j].is(">") {
                depth += 1;
            } else if toks[j].is("<") {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            j = j.checked_sub(1)?;
        }
        j = j.checked_sub(1)?;
    }
    let name = &toks[j];
    if name.kind != Kind::Word || NOT_NAMES.contains(&name.text) || name.text.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    let before = j.checked_sub(1).map(|k| &toks[k]);
    match sx.keyword {
        Some(kw) => {
            // The keyword starts the declaration: `func (r *T) Name(`, `pub fn name<T>(`, `fun <T> List<T>.name(`
            let mut k = j;
            loop {
                k = k.checked_sub(1)?;
                let t = &toks[k];
                if t.word(kw) {
                    break;
                }
                if t.is(";") || t.is("{") || t.is("}") || j - k > 30 {
                    return None;
                }
            }
        }
        None => {
            // Not a call on something (`a.b(`), a constructor call (`new A(`) or an annotation (`@A(`)
            if before.is_some_and(|b| b.is(".") || b.is("?.") || b.is("@") || b.word("new")) {
                return None;
            }
        }
    }
    Some((name.text.to_string(), name.line))
}

/// A named JavaScript arrow function whose body starts after the `=>` at `arrow`: `const f = (a, b) => {`,
/// `f: async x => {`, `const f = (a: A): B => {`
fn named_arrow(toks: &[Tok], arrow: usize) -> Option<Pending> {
    let (k, params) = arrow_params(toks, arrow)?;
    if toks[k].is(":") && declares_type(toks, arrow) {
        return None;
    }
    let mut at = k.checked_sub(1)?;
    if toks[k].is("=") {
        let before = at.checked_sub(1).map(|b| &toks[b]);
        // `type F = (a: A) => B`
        if before.is_some_and(|b| b.word("type")) {
            return None;
        }
        // `const f: (a: A) => B = (a) => …`: the name is before the type
        if before.is_some_and(|b| b.is("=>")) {
            let (colon, _) = arrow_params(toks, at - 1)?;
            if !toks[colon].is(":") {
                return None;
            }
            at = colon.checked_sub(1)?;
        }
    } else if !toks[k].is(":") {
        return None;
    }
    let name = toks.get(at).filter(|t| t.kind == Kind::Word)?;
    Some(Pending { name: name.text.to_string(), line: name.line, params, tail: 0, locked: false, depth: 0 })
}

/// Whether the arrow after `name: (…)` is in a type rather than a function in an object: its "body" ends with `;` (object
/// members end with `,`), is followed by `=` (a typed variable), or is the name of a built-in type
fn declares_type(toks: &[Tok], arrow: usize) -> bool {
    const TYPES: &[&str] = &["void", "string", "number", "boolean", "unknown", "any", "never", "object", "bigint", "symbol"];
    let Some(body) = toks.get(arrow + 1) else { return true };
    let after = toks.get(arrow + 2);
    if body.is("{") {
        return false;
    }
    if body.kind == Kind::Word && TYPES.contains(&body.text) && after.is_none_or(|a| a.kind == Kind::Punct && !a.is("(") || a.line > body.line) {
        return true;
    }
    if body.word("Promise") && after.is_some_and(|a| a.is("<")) || after.is_some_and(|a| a.is("=")) {
        return true;
    }
    toks.get(expression_end(toks, arrow + 1)).is_some_and(|t| t.is(";"))
}

/// Whether the `{` at `open` starts an interface or an object type (TypeScript). `parent` is the kind of the block it's in
/// and `parens` the parentheses open there.
fn opens_types(toks: &[Tok], open: usize, parent: Option<BlockKind>, parens: i32) -> bool {
    if parent == Some(BlockKind::Types) {
        return true;
    }
    let Some(prev) = open.checked_sub(1).map(|k| &toks[k]) else { return false };
    // `A & {`, `A | {`, `useState<{`, `x as {`
    if prev.is("&") || prev.is("|") || prev.is("<") || prev.word("as") {
        return true;
    }
    // What the statement (or, inside parentheses, the item) before it starts with
    let mut depth = 0;
    let mut ternary = false;
    // Past the start of the statement, when it has no `;` before it
    let mut ended = false;
    for j in (open.saturating_sub(200)..open).rev() {
        let t = &toks[j];
        if t.is(")") || t.is("]") || t.is("}") {
            // The end of an earlier block or statement, not a destructuring pattern being typed
            if depth == 0 && t.is("}") && !toks[j + 1].is(":") && !toks[j + 1].is("=") {
                return false;
            }
            depth += 1;
        } else if t.is("(") || t.is("[") || t.is("{") {
            if depth == 0 {
                // `(a, b: {` and `({ a }: {` are parameters; `f(c ? a : {` isn't
                return t.is("(") && parens > 0 && prev.is(":") && !ternary;
            }
            depth -= 1;
        } else if depth == 0 {
            // `case 1: {` and `default: {` are blocks
            if t.is(";") || t.word("case") || t.word("default") {
                return false;
            }
            ended |= toks[j + 1].line > t.line && !continues(t, &toks[j + 1]);
            if t.is(",") && parens > 0 {
                return prev.is(":") && !ternary;
            }
            // `a?: {` is an optional member
            ternary |= t.is("?") && !toks[j + 1].is(":");
            let names = toks.get(j + 1).is_some_and(|n| n.kind == Kind::Word) && !j.checked_sub(1).is_some_and(|b| toks[b].is("."));
            if names && (t.word("interface") || (t.word("type") && prev.is("="))) {
                return true;
            }
            if prev.is(":") && !ternary && !ended && (t.word("const") || t.word("let") || t.word("var") || t.word("function")) {
                return true;
            }
        }
    }
    false
}

/// The parameters of the arrow function whose `=>` is at `arrow`: (the token index before them, their count)
fn arrow_params(toks: &[Tok], arrow: usize) -> Option<(usize, u32)> {
    let k = arrow.checked_sub(1)?;
    let (first, params) = if toks[k].kind == Kind::Word {
        (k, 1)
    } else {
        // The parameter list, maybe followed by a return type
        let close = (k.saturating_sub(40)..=k).rev().find(|&j| toks[j].is(")") && toks.get(j + 1).is_some_and(|n| n.is(":") || n.is("=>")))?;
        let open = open_of(toks, close)?;
        (open, count_params(&toks[open + 1..close]))
    };
    let mut before = first.checked_sub(1)?;
    if toks[before].word("async") {
        before = before.checked_sub(1)?;
    }
    Some((before, params))
}

/// An arrow function passed as the first argument of a call whose result is given a name: `const onSave = useCallback((e) => {`,
/// `const total = useMemo(() => …, [items])`. It takes the name.
fn wrapped_arrow(toks: &[Tok], arrow: usize) -> Option<Pending> {
    let (mut k, params) = arrow_params(toks, arrow)?;
    if !toks[k].is("(") {
        return None;
    }
    // The function called, maybe on an object (`React.useCallback`)
    k = k.checked_sub(1)?;
    if toks[k].kind != Kind::Word {
        return None;
    }
    if k >= 2 && toks[k - 1].is(".") && toks[k - 2].kind == Kind::Word {
        k -= 2;
    }
    k = k.checked_sub(1)?;
    if !toks[k].is("=") {
        return None;
    }
    let name = toks.get(k.checked_sub(1)?).filter(|t| t.kind == Kind::Word && !NOT_NAMES.contains(&t.text))?;
    Some(Pending { name: name.text.to_string(), line: name.line, params, tail: 0, locked: false, depth: 1 })
}

/// Add the function whose expression body starts after `start` (its `=>` or `=`), counting the paths in it;
/// returns the index after its last token
fn expression_function(toks: &[Tok], start: usize, p: Pending, sx: &Syntax, found: &mut Vec<Function>) -> usize {
    let end = expression_end(toks, start + 1);
    let mut complexity = 1;
    // Blocks inside it, for `when` and `match` arms: (kind, parentheses open in it)
    let mut blocks: Vec<(BlockKind, i32)> = Vec::new();
    for j in start + 1..end {
        if adds_path(toks, j, sx, Some(blocks.last().copied().unwrap_or((BlockKind::Plain, 0)))) {
            complexity += 1;
        }
        let t = &toks[j];
        match t.text {
            "{" if t.kind == Kind::Punct => blocks.push((block_kind(toks, j, sx), 0)),
            "}" if t.kind == Kind::Punct => {
                blocks.pop();
            }
            "(" if t.kind == Kind::Punct => {
                if let Some(b) = blocks.last_mut() {
                    b.1 += 1;
                }
            }
            ")" if t.kind == Kind::Punct => {
                if let Some(b) = blocks.last_mut() {
                    b.1 -= 1;
                }
            }
            _ => {}
        }
    }
    let end_line = toks[end.saturating_sub(1).max(start)].line;
    found.push(Function { name: p.name, line: p.line, end_line, lines: 0, complexity, params: p.params });
    end
}

/// Where an expression starting at `from` ends (the index after its last token): at a `;` or `,` outside brackets,
/// a bracket closing one opened before it, or a new line that doesn't continue it
fn expression_end(toks: &[Tok], from: usize) -> usize {
    let mut depth = 0i32;
    let mut j = from;
    while j < toks.len() {
        let t = &toks[j];
        if depth == 0 && j > from {
            if t.is(";") || t.is(",") {
                break;
            }
            if t.line > toks[j - 1].line && !continues(&toks[j - 1], t) {
                break;
            }
        }
        if t.kind == Kind::Punct {
            match t.text {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        j += 1;
    }
    j
}

/// Whether an expression goes on from `prev` at the end of a line to `next` at the start of the following one
fn continues(prev: &Tok, next: &Tok) -> bool {
    let operator_end = prev.kind == Kind::Punct && !matches!(prev.text, ")" | "]" | "}");
    let operator_start = next.kind == Kind::Punct && next.text.starts_with(['.', '?', ':', '&', '|', '+', '-', '*', '/', '%', '=', '<', '>', '^']);
    operator_end || operator_start || prev.word("else") || next.word("else")
}

/// Whether the token at `i` adds a path: a branch keyword, `&&`, `||`, a spaced ternary `?`, a Rust `match` arm or a Kotlin `when` arm.
/// `top` is the innermost block's kind and the parentheses open in it.
fn adds_path(toks: &[Tok], i: usize, sx: &Syntax, top: Option<(BlockKind, i32)>) -> bool {
    let t = &toks[i];
    let next = toks.get(i + 1);
    match t.kind {
        Kind::Word => sx.branches.contains(&t.text),
        Kind::Punct => match t.text {
            "&&" | "||" => true,
            "?" => sx.ternary && t.space && next.is_some_and(|n| !(n.kind == Kind::Punct && matches!(n.text, ":" | ")" | "," | "." | "=" | "]" | ">" | ";"))),
            "=>" => sx.rust && top == Some((BlockKind::Match, 0)) && i > 0 && !toks[i - 1].word("_"),
            "->" => sx.kotlin && top == Some((BlockKind::When, 0)) && i > 0 && !toks[i - 1].word("else"),
            _ => false,
        },
        Kind::Str => false,
    }
}

/// A Rust `match { … }` or Kotlin `when { … }` block opened at `open`: their arms add to the complexity
fn block_kind(toks: &[Tok], open: usize, sx: &Syntax) -> BlockKind {
    let word = if sx.rust {
        "match"
    } else if sx.kotlin {
        "when"
    } else {
        return BlockKind::Plain;
    };
    let mut depth = 0;
    for j in (open.saturating_sub(40)..open).rev() {
        let t = &toks[j];
        if t.is(")") {
            depth += 1;
        } else if t.is("(") {
            depth -= 1;
        } else if depth == 0 && (t.is(";") || t.is("{") || t.is("}") || t.is("=>") || t.is("->")) {
            break;
        } else if depth == 0 && t.word(word) {
            return if sx.rust { BlockKind::Match } else { BlockKind::When };
        }
    }
    BlockKind::Plain
}

/// Python: `def name(…):` and the lines indented under it
fn python_functions(toks: &[Tok], sx: &Syntax) -> Vec<Function> {
    let mut found: Vec<Function> = Vec::new();
    // Open functions: (index in found, indentation of their `def` line)
    let mut open: Vec<(usize, u32)> = Vec::new();
    let mut depth = 0i32;
    let mut line_indent = 0u32;
    let mut prev_line = 0u32;
    let mut prev_end = 0u32;
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        let starts_line = depth == 0 && t.line != prev_line;
        if starts_line {
            line_indent = t.col;
            while open.last().is_some_and(|&(_, indent)| indent >= t.col) {
                let (f, _) = open.pop().unwrap();
                found[f].end_line = prev_end;
            }
        }
        if let Some(&(f, _)) = open.last() {
            let adds = (t.kind == Kind::Word && sx.branches.contains(&t.text)) || (starts_line && t.word("case"));
            if adds {
                found[f].complexity += 1;
            }
        }
        if depth == 0 && t.word("def")
            && let (Some(name), Some(paren)) = (toks.get(i + 1), toks.get(i + 2))
                && name.kind == Kind::Word && paren.is("(") {
                    // Find the closing parenthesis
                    let mut d = 0;
                    let close = (i + 2..toks.len()).find(|&j| {
                        if toks[j].is("(") || toks[j].is("[") || toks[j].is("{") {
                            d += 1;
                        } else if toks[j].is(")") || toks[j].is("]") || toks[j].is("}") {
                            d -= 1;
                        }
                        d == 0
                    });
                    if let Some(close) = close {
                        let params = count_params(&toks[i + 3..close]);
                        found.push(Function { name: name.text.to_string(), line: name.line, end_line: name.line, lines: 0, complexity: 1, params });
                        open.push((found.len() - 1, line_indent));
                        for t in &toks[i..=close] {
                            prev_line = t.line;
                            prev_end = t.line;
                        }
                        i = close + 1;
                        continue;
                    }
                }
        if t.kind == Kind::Punct {
            match t.text {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = (depth - 1).max(0),
                _ => {}
            }
        }
        prev_line = t.line;
        prev_end = t.line;
        i += 1;
    }
    for (f, _) in open {
        found[f].end_line = prev_end;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn funcs(lang: LanguageType, text: &str) -> Vec<(String, u32, u32, u32)> {
        functions_in(text, lang).unwrap().into_iter().map(|f| (f.name, f.complexity, f.lines, f.params)).collect()
    }

    fn one(lang: LanguageType, text: &str) -> (String, u32, u32, u32) {
        let f = funcs(lang, text);
        assert_eq!(f.len(), 1, "{f:?}");
        f.into_iter().next().unwrap()
    }

    #[test]
    fn go_counts_branches_and_parameters() {
        let src = r#"package main

// grade: if inside a comment doesn't count
func grade(score int, name string) string {
	if score < 0 || score > 100 {
		return "if && invalid"
	}

	if score >= 90 {
		return "A"
	} else if score >= 60 {
		return "pass"
	}
	return `fail
if`
}

func (s *Server) Run(a, b int) (int, error) {
	for _, x := range s.xs {
		switch x {
		case 1:
		case 2:
		default:
		}
	}
	return 0, nil
}
"#;
        let f = funcs(LanguageType::Go, src);
        assert_eq!(f[0], ("grade".into(), 5, 11, 2));
        assert_eq!(f[1], ("Run".into(), 4, 10, 2));
    }

    #[test]
    fn java_methods_not_calls_or_control_flow() {
        let src = r#"
public class A {
    @Test(timeout = 10)
    public int f(int a, List<Map<String, Integer>> b) throws IOException {
        int x = a > 0 ? 1 : 2;
        try { call(a, b); } catch (IOException e) { if (a && b) {} }
        Runnable r = new Runnable() { public void run() {} };
        return x;
    }
    A(int x) { this(x, 1); }
}
"#;
        let f = funcs(LanguageType::Java, src);
        let names: Vec<_> = f.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["f", "run", "A"]);
        assert_eq!((f[0].1, f[0].3), (5, 2));
        assert_eq!(f[2].3, 1);
    }

    #[test]
    fn typescript_functions_methods_and_named_arrows() {
        let src = r#"
export function load(path: string, opts?: Options): Promise<void> {
  const re = /[{(]/g;
  return fetch(`${path}{`).then((r) => { if (r.ok) {} });
}
class Store {
  get(key: string) { return this.m?.get(key) ?? null; }
  async save(this: Store, a: number, b = { x: 1, y: 2 }) {
    for (const k of a) { while (k) {} }
  }
}
const handler = async (e: Event): Promise<boolean> => {
  return e.ok ? true : false;
};
items.forEach((x) => { if (x) {} });
"#;
        let f = funcs(LanguageType::TypeScript, src);
        let got: Vec<_> = f.iter().map(|f| (f.0.as_str(), f.1, f.3)).collect();
        assert_eq!(got, [("load", 2, 2), ("get", 1, 1), ("save", 3, 2), ("handler", 2, 1)]);
    }

    #[test]
    fn named_callbacks_inside_components_count_on_their_own() {
        let src = r#"
export function App({ a }: Props) {
  const [x, setX] = useState(0);
  const onSave = useCallback(async (e: Event) => {
    if (e.ok && a) { save(); }
  }, [a]);
  const total = useMemo(() => (a ? x + 1 : x), [a, x]);
  const label = (n: number) => n > 1 ? "many" : "one";
  const pick = React.useCallback((k) => { for (const i of k) {} }, []);
  useEffect(() => { if (x) {} }, [x]);
  return a ? <div /> : null;
}
"#;
        let f = funcs(LanguageType::Tsx, src);
        let got: Vec<_> = f.iter().map(|f| (f.0.as_str(), f.1, f.2, f.3)).collect();
        assert_eq!(
            got,
            [("App", 3, 11, 1), ("onSave", 3, 3, 1), ("total", 2, 1, 0), ("label", 2, 1, 1), ("pick", 2, 1, 1)]
        );
    }

    #[test]
    fn typescript_types_are_not_functions() {
        let src = r#"
interface Props {
  onClose: () => void;
  pick: (a: string, b: number) => Item
  nested: { run: (x: number) => Item, stop(): { ok: boolean } };
}
type F = (a: string) => Item;
type Host = { open: (to: Place) => Item };
export function View({ a, b }: { a: string; b: (x: number) => Item }, opts: { done: () => Item }): { ok: boolean } {
  if (a) return run({ go: (x) => x && b(x), stop: () => { if (a) {} } });
  return a ? { one: () => a } : { two: () => a };
}
const typed: (a: number) => number = (a) => a || 1;
class C { cb: (x: number) => Item; handle = (x: number) => x; }
const api = { load: (id: string) => call(id), save: (id: string) => (id ? put(id) : null) };
"#;
        let f = funcs(LanguageType::TypeScript, src);
        let got: Vec<_> = f.iter().map(|f| (f.0.as_str(), f.1, f.3)).collect();
        assert_eq!(
            got,
            [("View", 3, 2), ("go", 2, 1), ("stop", 2, 0), ("one", 1, 0), ("two", 1, 0), ("typed", 2, 1), ("handle", 1, 1), ("load", 1, 1), ("save", 2, 1)]
        );
    }

    /// Without semicolons, a `const` in an earlier statement doesn't make a `case` or labeled block a type
    #[test]
    fn blocks_after_labels_without_semicolons() {
        let src = r#"
function f(k) {
  switch (k) {
    case 1:
      const a = g
      return a
    case 2: {
      const two = (x) => { if (x) { y() } }
      return two
    }
    default: {
      const other = (x) => x || 1
      return other
    }
  }
}
const b = g
outer: {
  const inner = (x) => x && 1
}
const typed: {
  run: (x: number) => Item
} = { go: (x) => x }
interface Props
{
  pick: (a: string) => Item
}
"#;
        let f = funcs(LanguageType::TypeScript, src);
        let mut got: Vec<_> = f.iter().map(|f| (f.0.as_str(), f.1)).collect();
        got.sort();
        assert_eq!(got, [("f", 3), ("go", 1), ("inner", 2), ("other", 2), ("two", 2)]);
    }

    /// Files cut off anywhere (an unfinished string, regex or comment, a backslash as the last byte) must not panic
    #[test]
    fn unfinished_sources_do_not_panic() {
        use LanguageType as L;
        for l in [L::C, L::CSharp, L::Java, L::JavaScript, L::Tsx, L::Dart, L::Php, L::Swift, L::Go, L::Rust, L::Kotlin, L::Python] {
            for s in ["int a = \"abc\\", "x = /ab\\", "x = /[\\", "'\\", "`a\\", "@\"a\\", "\"\"\"a\\", "r#\"a", "#define X \\", "/* a", "'提"] {
                functions_in(s, l);
            }
            let src = "fn f(a: &'a str) { let s = \"\\提\"; g(r#\"x\"#, '\\n', /[/\\]/g, `${a}`) } /* 交 */ const h = (b) => b ? {} : [];\n";
            for (i, _) in src.char_indices() {
                functions_in(&src[..i], l);
                functions_in(&src[i..], l);
            }
        }
    }

    #[test]
    fn expression_bodies_kotlin_csharp_dart() {
        let kt = r#"
class A {
    fun twice(x: Int) = x * 2
    fun name(x: Int): String = when (x) {
        1 -> "one"
        else -> if (x > 9) "big" else "some"
    }
    fun chain(xs: List<Int>) = xs
        .filter { it > 0 }
        .map { it * 2 }
    fun block(a: Int): Int {
        return if (a > 0) a else 0
    }
}
"#;
        let f = funcs(LanguageType::Kotlin, kt);
        let got: Vec<_> = f.iter().map(|f| (f.0.as_str(), f.1, f.2, f.3)).collect();
        assert_eq!(got, [("twice", 1, 1, 1), ("name", 3, 4, 1), ("chain", 1, 3, 1), ("block", 2, 3, 1)]);

        let cs = "class A {\n  public int Twice(int x) => x > 0 ? x * 2 : 0;\n  public void Run(int a, int b) { if (a > b) {} }\n}\n";
        let f = funcs(LanguageType::CSharp, cs);
        assert_eq!(f, [("Twice".into(), 2, 1, 1), ("Run".into(), 2, 1, 2)]);

        let dart = "int twice(int x) => x * 2;\nvoid main() {\n  print(twice(2));\n}\n";
        let f = funcs(LanguageType::Dart, dart);
        assert_eq!(f, [("twice".into(), 1, 1, 1), ("main".into(), 1, 3, 0)]);
    }

    #[test]
    fn rust_functions_match_arms_and_receivers() {
        let src = r##"
impl<'a> Parser<'a> {
    pub fn next<T: Into<String>>(&mut self, kind: Kind, s: T) -> Result<Option<(u8, u8)>, E> where T: Clone {
        let q = '{';
        let raw = r#"fn fake() { if }"#;
        match kind {
            Kind::A => 1,
            Kind::B | Kind::C if s.ok() => 2,
            _ => 3,
        };
        Ok(None)
    }
}
fn main() { let f = |x| x + 1; }
"##;
        let f = funcs(LanguageType::Rust, src);
        assert_eq!(f[0].0, "next");
        assert_eq!((f[0].1, f[0].3), (4, 2));
        assert_eq!(f[1], ("main".into(), 1, 1, 0));
    }

    #[test]
    fn kotlin_needs_its_keyword_and_counts_when_branches() {
        let src = r#"
fun describe(x: Int): String {
    list.forEach(x) { println(it) }
    return when (x) {
        1 -> "one"
        2 -> "two"
        else -> "many"
    }
}
"#;
        assert_eq!(one(LanguageType::Kotlin, src), ("describe".into(), 3, 8, 1));
    }

    #[test]
    fn c_preprocessor_and_cpp_initializers() {
        let src = r#"
#if FOO
#define X(a) if (a) {
#endif
static int sum(int *xs, size_t n) {
    int s = 0;
    for (size_t i = 0; i < n; i++) s += xs[i];
    return s;
}
int none(void) { return 0; }
"#;
        let f = funcs(LanguageType::C, src);
        assert_eq!(f, [("sum".into(), 2, 5, 2), ("none".into(), 1, 1, 0)]);
        let cpp = "Foo::Foo(int a, int b) : x(a), y(b) {\n  if (a) {}\n}\n";
        assert_eq!(one(LanguageType::Cpp, cpp), ("Foo".into(), 2, 3, 2));
    }

    #[test]
    fn python_blocks_by_indentation() {
        let src = r#"
class A:
    def f(self, a, *, b=(1, 2)):
        """Docstring with if and or."""
        if a and b:
            return [x for x in a if x]
        # if in a comment
        return None

    async def g(cls, *args, **kw):
        match kw:
            case {"a": 1}:
                pass
            case _:
                pass

def top():
    pass
"#;
        let f = funcs(LanguageType::Python, src);
        assert_eq!(f[0], ("f".into(), 5, 5, 2));
        assert_eq!(f[1], ("g".into(), 3, 6, 2));
        assert_eq!(f[2], ("top".into(), 1, 2, 0));
    }

    #[test]
    fn swift_ternary_needs_spaces() {
        let src = "func f(a: Int?, b: Int) -> Int {\n  let x = a?.value ?? 0\n  guard b > 0 else { return 0 }\n  return b > 1 ? x : 0\n}\n";
        assert_eq!(one(LanguageType::Swift, src), ("f".into(), 3, 5, 2));
    }

    fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(t.path()).env("GIT_CONFIG_NOSYSTEM", "1").status().unwrap().success());
        git(&["init", "-q"]);
        for (p, text) in files {
            let f = t.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        git(&["add", "-A"]);
        t
    }

    #[test]
    fn totals_limits_and_the_listed_functions() {
        let branches = (0..12).map(|i| format!("  if (a == {i}) {{ b++; }}\n")).collect::<String>();
        let t = repo(&[
            ("src/big.js", &format!("function big(a, b, c, d, e, f) {{\n{branches}}}\nfunction small() {{ return 1; }}\n")),
            ("src/ok.go", "package x\nfunc ok() {}\n"),
            ("README.md", "# x\n"),
            ("dist/app.min.js", "function m(a){if(a){}}\n"),
        ]);
        let c = complexity(t.path(), &StatsOptions::default(), ComplexityLimits::default()).unwrap();
        assert_eq!((c.files, c.functions, c.other_files, c.skipped_files), (2, 3, 1, 1));
        assert_eq!((c.max_complexity, c.max_params), (13, 6));
        assert_eq!((c.over_complexity, c.over_lines, c.over_params), (1, 0, 1));
        assert_eq!(c.flagged.len(), 1);
        assert_eq!((c.flagged[0].path.as_str(), c.flagged[0].name.as_str(), c.flagged[0].line), ("src/big.js", "big", 1));
        assert_eq!(c.languages[0].name, "JavaScript");
        assert_eq!((c.languages[0].functions, c.languages[0].over), (2, 1));

        let strict = complexity(t.path(), &StatsOptions::default(), ComplexityLimits { complexity: 100, lines: 5, params: 10 }).unwrap();
        assert_eq!((strict.over_complexity, strict.over_lines, strict.over_params), (0, 1, 0));
        let only_go = complexity(t.path(), &StatsOptions { path: Some("src/ok.go".into()), ..Default::default() }, ComplexityLimits::default()).unwrap();
        assert_eq!((only_go.files, only_go.functions), (1, 1));
    }
}
