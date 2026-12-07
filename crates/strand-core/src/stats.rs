//! Contribution statistics for the current branch: commits and changed lines per author and per month, and when
//! commits are made (weekday × hour, in each author's own time zone). One `git log --shortstat` over a time range;
//! merge commits are left out (their changes are counted in the commits they merge). Authors are grouped by name and
//! email after .mailmap. In a partial clone file contents may be missing locally, so lines aren't counted there
//! (counting would download every changed file). Lines in lockfiles and minified files are left out unless asked
//! for: one dependency update rewrites thousands of them and would drown out the work people actually wrote.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::git_cli;
use crate::Result;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct AuthorStats {
    pub name: String,
    pub email: String,
    pub commits: u32,
    pub added: u64,
    pub deleted: u64,
    /// First and last commit in the range, Unix seconds
    pub first: i64,
    pub last: i64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct MonthStats {
    /// "2026-11"
    pub month: String,
    pub commits: u32,
    pub added: u64,
    pub deleted: u64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Contributions {
    /// Most commits first
    pub authors: Vec<AuthorStats>,
    /// Oldest first, months without commits included (between the first and the last commit)
    pub months: Vec<MonthStats>,
    /// Commits by weekday (0 = Monday) and hour, in the author's time zone
    pub heat: Vec<[u32; 24]>,
    pub commits: u32,
    pub added: u64,
    pub deleted: u64,
    /// Lines weren't counted (partial clone)
    pub no_lines: bool,
    /// Lines (added + deleted) in generated files that were left out of the counts
    pub skipped: u64,
}

const FORMAT: &str = "--format=%x1e%aN%x1f%aE%x1f%at%x1f%ad";

/// Statistics for HEAD's history since `since` (Unix seconds; None = all of it), by author date: the charts place
/// commits by author date, so the range must too. `git log --since` only knows the committer date, which is normally
/// the same or later (rebases and cherry-picks move it forward), so it serves as a quick pre-filter that returns a
/// superset, and [`parse`] drops the commits authored before `since`.
/// `all_files` counts lines in lockfiles and minified files too.
pub fn contributions(dir: &Path, since: Option<i64>, all_files: bool) -> Result<Contributions> {
    let no_lines = crate::log_filter::is_partial_clone(dir);
    let since_arg = since.map(|s| format!("--since=@{s}"));
    let mut args = vec!["-c", "core.quotepath=false", "log", "--no-merges", FORMAT, "--date=format:%Y-%m|%u|%H"];
    if !no_lines {
        args.push("--numstat");
    }
    if let Some(s) = &since_arg {
        args.push(s);
    }
    args.push("HEAD");
    let out = git_cli::run_env(dir, &args, None, &[("GIT_NO_LAZY_FETCH", "1")]).or_else(|e| {
        // No commits yet: nothing to count
        if git2::Repository::open(dir).is_ok_and(|r| r.head().is_err()) { Ok(String::new()) } else { Err(e) }
    })?;
    let mut c = parse(&out, since, all_files);
    c.no_lines = no_lines;
    Ok(c)
}

/// Read `git log` output in FORMAT (with --numstat, --shortstat or neither), keeping commits authored at or after
/// `since`. With --numstat, lines in generated files are left out unless `all_files`.
pub fn parse(out: &str, since: Option<i64>, all_files: bool) -> Contributions {
    let mut authors: HashMap<(String, String), AuthorStats> = HashMap::new();
    let mut months: HashMap<String, MonthStats> = HashMap::new();
    let mut heat = vec![[0u32; 24]; 7];
    let mut total = Contributions::default();
    for rec in out.split('\x1e').filter(|r| !r.trim().is_empty()) {
        let mut lines = rec.lines();
        let head = lines.next().unwrap_or("");
        let f: Vec<&str> = head.split('\x1f').collect();
        if f.len() < 4 {
            continue;
        }
        let time: i64 = f[2].parse().unwrap_or(0);
        if since.is_some_and(|s| time < s) {
            continue;
        }
        let (mut added, mut deleted) = (0, 0);
        for l in lines {
            if let Some((a, d, path)) = numstat(l) {
                if all_files || !is_generated(path) {
                    added += a;
                    deleted += d;
                } else {
                    total.skipped += a + d;
                }
            } else if l.contains("changed") {
                (added, deleted) = shortstat(l);
            }
        }
        let d: Vec<&str> = f[3].split('|').collect();
        let (month, wd, hour) = (d.first().copied().unwrap_or(""), d.get(1).and_then(|x| x.parse::<usize>().ok()), d.get(2).and_then(|x| x.parse::<usize>().ok()));

        let a = authors.entry((f[0].to_string(), f[1].to_lowercase())).or_insert_with(|| AuthorStats {
            name: f[0].to_string(),
            email: f[1].to_string(),
            first: time,
            last: time,
            ..Default::default()
        });
        a.commits += 1;
        a.added += added;
        a.deleted += deleted;
        a.first = a.first.min(time);
        a.last = a.last.max(time);

        if !month.is_empty() {
            let m = months.entry(month.to_string()).or_insert_with(|| MonthStats { month: month.to_string(), ..Default::default() });
            m.commits += 1;
            m.added += added;
            m.deleted += deleted;
        }
        if let (Some(w @ 1..=7), Some(h @ 0..=23)) = (wd, hour) {
            heat[w - 1][h] += 1;
        }
        total.commits += 1;
        total.added += added;
        total.deleted += deleted;
    }
    let mut authors: Vec<AuthorStats> = authors.into_values().collect();
    authors.sort_by(|a, b| b.commits.cmp(&a.commits).then(b.last.cmp(&a.last)));
    total.authors = authors;
    total.months = fill_months(months);
    total.heat = heat;
    total
}

/// "10\t2\tsrc/a.rs" → (10, 2, "src/a.rs"); binary files ("-\t-\t…") count no lines
fn numstat(l: &str) -> Option<(u64, u64, &str)> {
    let mut f = l.splitn(3, '\t');
    let (a, d, path) = (f.next()?, f.next()?, f.next()?);
    let n = |x: &str| if x == "-" { Some(0) } else { x.parse().ok() };
    Some((n(a)?, n(d)?, path))
}

/// Lockfiles and minified files: written by tools, not people. `path` may be a rename ("a => b", "dir/{a => b}/f").
pub fn is_generated(path: &str) -> bool {
    let p = path.rfind("=> ").map_or(path, |i| &path[i + 3..]);
    let name = p.rsplit('/').next().unwrap_or(p).trim_end_matches(['}', '"']);
    const LOCKS: &[&str] = &[
        "pnpm-lock.yaml", "package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "bun.lock", "bun.lockb", "deno.lock",
        "Cargo.lock", "Gemfile.lock", "poetry.lock", "Pipfile.lock", "uv.lock", "pdm.lock", "composer.lock", "go.sum",
        "Podfile.lock", "Package.resolved", "pubspec.lock", "mix.lock", "flake.lock", "packages.lock.json",
        "gradle.lockfile", "conan.lock", "paket.lock", "Manifest.toml",
    ];
    LOCKS.contains(&name) || [".min.js", ".min.css", ".min.mjs"].iter().any(|e| name.ends_with(e))
}

/// "3 files changed, 10 insertions(+), 2 deletions(-)" → (10, 2)
fn shortstat(l: &str) -> (u64, u64) {
    let mut r = (0, 0);
    for part in l.split(',') {
        let n: u64 = part.split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0);
        if part.contains("insertion") {
            r.0 = n;
        } else if part.contains("deletion") {
            r.1 = n;
        }
    }
    r
}

/// Sort the months and add the empty ones in between, so a chart's gaps show quiet months
fn fill_months(m: HashMap<String, MonthStats>) -> Vec<MonthStats> {
    let parse = |s: &str| -> Option<(i32, u32)> {
        let (y, mo) = s.split_once('-')?;
        Some((y.parse().ok()?, mo.parse().ok()?))
    };
    let mut keys: Vec<(i32, u32)> = m.keys().filter_map(|k| parse(k)).collect();
    keys.sort();
    let (Some(&first), Some(&last)) = (keys.first(), keys.last()) else { return Vec::new() };
    let mut out = Vec::new();
    let (mut y, mut mo) = first;
    while (y, mo) <= last {
        let k = format!("{y:04}-{mo:02}");
        out.push(m.get(&k).cloned().unwrap_or(MonthStats { month: k, ..Default::default() }));
        mo += 1;
        if mo > 12 {
            mo = 1;
            y += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_log() {
        let out = "\x1eLin Xia\x1flin@example.com\x1f1794645000\x1f2026-11|5|14\n\n 2 files changed, 10 insertions(+), 2 deletions(-)\n\
                   \x1eZhou\x1fzhou@example.com\x1f1789000000\x1f2026-09|1|09\n\n 1 file changed, 3 deletions(-)\n\
                   \x1eLin Xia\x1fLIN@example.com\x1f1789100000\x1f2026-09|7|23\n\n 1 file changed, 1 insertion(+)\n";
        let c = parse(out, None, false);
        assert_eq!((c.commits, c.added, c.deleted), (3, 11, 5));
        assert_eq!(c.authors.len(), 2);
        assert_eq!((c.authors[0].name.as_str(), c.authors[0].commits, c.authors[0].added), ("Lin Xia", 2, 11));
        assert_eq!(c.months.iter().map(|m| (m.month.as_str(), m.commits)).collect::<Vec<_>>(), vec![("2026-09", 2), ("2026-10", 0), ("2026-11", 1)]);
        assert_eq!((c.heat[4][14], c.heat[0][9], c.heat[6][23]), (1, 1, 1));
    }

    #[test]
    fn counts_a_real_repo() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git").args(args).current_dir(p).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap().status.success();
            assert!(ok, "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "A"]);
        git(&["config", "user.email", "a@example.com"]);
        std::fs::write(p.join("f.txt"), "1\n2\n3\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        std::fs::write(p.join("f.txt"), "1\n3\n4\n5\n").unwrap();
        git(&["commit", "-qam", "two"]);
        let c = contributions(p, None, false).unwrap();
        assert_eq!((c.commits, c.added, c.deleted, c.authors.len()), (2, 5, 1, 1));
        assert_eq!(c.months.len(), 1);
        assert_eq!(c.heat.iter().flatten().sum::<u32>(), 2);
        // A range that starts after both commits
        assert_eq!(contributions(p, Some(i64::from(i32::MAX)), false).unwrap().commits, 0);
    }

    #[test]
    fn leaves_out_generated_files_unless_asked() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git").args(args).current_dir(p).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap().status.success();
            assert!(ok, "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "A"]);
        git(&["config", "user.email", "a@example.com"]);
        std::fs::create_dir(p.join("web")).unwrap();
        std::fs::write(p.join("main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(p.join("Cargo.lock"), "x\n".repeat(500)).unwrap();
        std::fs::write(p.join("web/app.min.js"), "y\n".repeat(100)).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        // A commit that only touches the lockfile still counts as a commit
        std::fs::write(p.join("Cargo.lock"), "z\n".repeat(10)).unwrap();
        git(&["commit", "-qam", "deps"]);
        let c = contributions(p, None, false).unwrap();
        assert_eq!((c.commits, c.added, c.deleted, c.skipped), (2, 1, 0, 600 + 510));
        assert_eq!(c.authors[0].added, 1);
        let all = contributions(p, None, true).unwrap();
        assert_eq!((all.commits, all.added, all.deleted, all.skipped), (2, 611, 500, 0));
    }

    #[test]
    fn generated_names() {
        for g in ["Cargo.lock", "web/pnpm-lock.yaml", "a/{old => new}/yarn.lock", "x.txt => go.sum", "dist/app.min.js"] {
            assert!(is_generated(g), "{g}");
        }
        for n in ["src/lock.rs", "Cargo.toml", "app.js", "a/{yarn.lock => notes.md}"] {
            assert!(!is_generated(n), "{n}");
        }
    }

    #[test]
    fn range_uses_author_date() {
        // Authored long ago, committed recently (as after a rebase or cherry-pick): outside a recent range
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let git = |args: &[&str], env: &[(&str, &str)]| {
            let ok = std::process::Command::new("git").args(args).current_dir(p).env("GIT_CONFIG_GLOBAL", "/dev/null").envs(env.iter().copied()).output().unwrap().status.success();
            assert!(ok, "{args:?}");
        };
        git(&["init", "-q", "-b", "main"], &[]);
        git(&["config", "user.name", "A"], &[]);
        git(&["config", "user.email", "a@example.com"], &[]);
        std::fs::write(p.join("f.txt"), "1\n").unwrap();
        git(&["add", "."], &[]);
        git(&["commit", "-qm", "old"], &[("GIT_AUTHOR_DATE", "@1000000000 +0000"), ("GIT_COMMITTER_DATE", "@2000000000 +0000")]);
        std::fs::write(p.join("f.txt"), "1\n2\n").unwrap();
        git(&["commit", "-qam", "new"], &[("GIT_AUTHOR_DATE", "@2000000000 +0000"), ("GIT_COMMITTER_DATE", "@2000000000 +0000")]);
        let c = contributions(p, Some(1_900_000_000), false).unwrap();
        assert_eq!(c.commits, 1);
        assert_eq!(c.months.len(), 1);
        assert_eq!(c.authors[0].first, 2_000_000_000);
        assert_eq!(contributions(p, None, false).unwrap().commits, 2);
    }
}
