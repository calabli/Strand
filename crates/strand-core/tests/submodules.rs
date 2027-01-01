//! Submodules and Git LFS pointers.

use std::path::Path;
use std::process::Command;

use strand_core::remote::Cancel;
use strand_core::submodules::{self, SubmoduleState};
use strand_core::Session;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn init(p: &Path) {
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.name", "林夏"]);
    git(p, &["config", "user.email", "linxia@example.com"]);
}

/// Submodule clones of local paths are blocked by default (git ≥ 2.38); allow them for the git that Strand runs too
fn allow_file_protocol() {
    // SAFETY: tests in this file all set the same values
    unsafe {
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        std::env::set_var("GIT_CONFIG_KEY_0", "protocol.file.allow");
        std::env::set_var("GIT_CONFIG_VALUE_0", "always");
    }
}

#[test]
fn list_update_and_states() {
    allow_file_protocol();
    let lib = tempfile::tempdir().unwrap();
    let l = lib.path();
    init(l);
    std::fs::write(l.join("lib.txt"), "v1\n").unwrap();
    git(l, &["add", "."]);
    git(l, &["commit", "-q", "-m", "库 v1"]);
    let v1 = git(l, &["rev-parse", "HEAD"]);

    let app = tempfile::tempdir().unwrap();
    let a = app.path();
    init(a);
    std::fs::write(a.join("a.txt"), "a\n").unwrap();
    git(a, &["submodule", "add", "-q", l.to_str().unwrap(), "vendor/lib"]);
    git(a, &["add", "."]);
    git(a, &["commit", "-q", "-m", "加子模块"]);

    let subs = submodules::list(a).unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].path, "vendor/lib");
    assert_eq!(subs[0].state, SubmoduleState::Clean);
    assert_eq!(subs[0].recorded.as_deref(), Some(v1.as_str()));
    assert_eq!(subs[0].url.as_deref(), Some(l.to_str().unwrap()));
    assert!(Session::open(a).unwrap().state().unwrap().submodules);

    // Changes inside the submodule
    std::fs::write(a.join("vendor/lib/lib.txt"), "changed\n").unwrap();
    let s = &submodules::list(a).unwrap()[0];
    assert_eq!((s.state, s.dirty), (SubmoduleState::Dirty, true));
    git(&a.join("vendor/lib"), &["checkout", "-q", "--", "."]);

    // Another commit checked out inside: Moved; update goes back to the recorded one
    std::fs::write(l.join("lib.txt"), "v2\n").unwrap();
    git(l, &["commit", "-q", "-am", "库 v2"]);
    git(&a.join("vendor/lib"), &["pull", "-q", "origin", "main"]);
    let s = &submodules::list(a).unwrap()[0];
    assert_eq!(s.state, SubmoduleState::Moved);
    assert_ne!(s.current, s.recorded);
    submodules::update(a, &["vendor/lib".to_string()], &Cancel::default(), &|_| {}).unwrap();
    let s = &submodules::list(a).unwrap()[0];
    assert_eq!((s.state, s.current.as_deref()), (SubmoduleState::Clean, Some(v1.as_str())));

    // A fresh clone: not initialized until updated
    let other = tempfile::tempdir().unwrap();
    let c = other.path().join("clone");
    git(other.path(), &["clone", "-q", a.to_str().unwrap(), "clone"]);
    let s = &submodules::list(&c).unwrap()[0];
    assert_eq!((s.state, s.current.as_deref()), (SubmoduleState::Uninitialized, None));
    submodules::update(&c, &[], &Cancel::default(), &|_| {}).unwrap();
    assert_eq!(submodules::list(&c).unwrap()[0].state, SubmoduleState::Clean);
    assert_eq!(std::fs::read_to_string(c.join("vendor/lib/lib.txt")).unwrap(), "v1\n");

    // Unknown path
    assert!(submodules::update(&c, &["nope".to_string()], &Cancel::default(), &|_| {}).is_err());
    // No .gitmodules: empty, and the repo state says so
    assert!(submodules::list(l).unwrap().is_empty());
    assert!(!Session::open(l).unwrap().state().unwrap().submodules);
}

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

/// Write an LFS pointer for `content` and, when `download`, the object in .git/lfs/objects
fn lfs_pointer(repo: &Path, content: &[u8], download: bool) -> String {
    let oid = sha256_hex(content);
    if download {
        let obj = repo.join(".git/lfs/objects").join(&oid[..2]).join(&oid[2..4]);
        std::fs::create_dir_all(&obj).unwrap();
        std::fs::write(obj.join(&oid), content).unwrap();
    }
    format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {}\n", content.len())
}

#[test]
fn lfs_pointers_show_real_content() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    init(p);
    std::fs::write(p.join(".gitattributes"), "*.dat filter=lfs diff=lfs merge=lfs -text\n").unwrap();
    std::fs::write(p.join("big.dat"), lfs_pointer(p, b"line one\nline two\n", true)).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "加 LFS 文件"]);
    std::fs::write(p.join("big.dat"), lfs_pointer(p, b"line one\nline 2\n", true)).unwrap();
    std::fs::write(p.join("gone.dat"), lfs_pointer(p, b"never downloaded\n", false)).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "改 LFS 文件"]);
    let head = git(p, &["rev-parse", "HEAD"]);

    let s = Session::open(p).unwrap();
    assert!(s.state().unwrap().lfs);

    // File view: the downloaded content, not the pointer
    let t = s.file_text("big.dat", Some(&head)).unwrap();
    assert_eq!(t.text.as_deref(), Some("line one\nline 2\n"));
    assert!(t.lfs_missing.is_none());
    // Not downloaded: the pointer text, and which object is missing
    let t = s.file_text("gone.dat", Some(&head)).unwrap();
    assert!(t.text.unwrap().starts_with("version https://git-lfs"));
    assert_eq!(t.lfs_missing.unwrap().size, 17);
    assert_eq!(s.file_bytes("big.dat", Some(&head)).unwrap(), b"line one\nline 2\n");

    // Commit diff compares the real contents
    let fd = s.diff_commit(&head, "big.dat").unwrap();
    let text: Vec<String> = fd.hunks.iter().flat_map(|h| h.lines.iter().map(|l| format!("{:?}{}", l.kind, l.text))).collect();
    assert!(text.iter().any(|l| l.ends_with("line two")), "{text:?}");
    assert!(text.iter().any(|l| l.ends_with("line 2")), "{text:?}");
    assert!(!text.iter().any(|l| l.contains("oid sha256")), "{text:?}");

    // Worktree holding the real content (as git-lfs leaves it) against a pointer in HEAD: no difference
    std::fs::write(p.join("big.dat"), "line one\nline 2\n").unwrap();
    let fd = s.diff_worktree("big.dat", false, 3).unwrap();
    assert!(fd.hunks.is_empty(), "{:?}", fd.hunks);
    std::fs::write(p.join("big.dat"), "line one\nline 3\n").unwrap();
    let fd = s.diff_worktree("big.dat", false, 3).unwrap();
    let text: Vec<String> = fd.hunks.iter().flat_map(|h| h.lines.iter().map(|l| l.text.clone())).collect();
    assert!(text.contains(&"line 2".to_string()) && text.contains(&"line 3".to_string()), "{text:?}");

    // Versions diff (change chain) too
    let fd = s.file_diff_versions(Some(&format!("{head}~1")), "big.dat", Some(&head), "big.dat").unwrap();
    assert!(fd.hunks.iter().flat_map(|h| &h.lines).any(|l| l.text == "line two"));
}

/// A partial commit (some file with only some lines checked) adds the whole files through git, so clean filters run
/// (Git LFS turns big files into pointers this way); before, libgit2 added them raw.
#[test]
fn partial_commit_runs_clean_filters_for_whole_files() {
    use strand_core::model::{LineKind, LineRef, SelectedFile, Selection};
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    init(p);
    git(p, &["config", "filter.upper.clean", "tr a-z A-Z"]);
    git(p, &["config", "filter.upper.smudge", "cat"]);
    std::fs::write(p.join(".gitattributes"), "*.up filter=upper\n").unwrap();
    std::fs::write(p.join("a.up"), "abc\n").unwrap();
    std::fs::write(p.join("a.txt"), "1\n2\n3\n4\n5\n6\n7\n8\n9\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "初始"]);
    assert_eq!(git(p, &["show", "HEAD:a.up"]), "ABC");

    std::fs::write(p.join("a.up"), "abc\ndef\n").unwrap();
    std::fs::write(p.join("a.txt"), "1 改\n2\n3\n4\n5\n6\n7\n8\n9 改\n").unwrap();
    let s = Session::open(p).unwrap();
    // Only the first change of a.txt
    let diff = s.diff_worktree("a.txt", false, 3).unwrap();
    let mut lines = Vec::new();
    for (h, hunk) in diff.hunks.iter().enumerate() {
        for (l, line) in hunk.lines.iter().enumerate() {
            if line.kind != LineKind::Context && line.text.starts_with('1') {
                lines.push(LineRef { hunk: h as u32, line: l as u32 });
            }
        }
    }
    let sel = Selection {
        files: vec![
            SelectedFile { path: "a.txt".into(), old_path: None, whole: false, lines, stamp: None },
            SelectedFile { path: "a.up".into(), old_path: None, whole: true, lines: vec![], stamp: None },
        ],
    };
    s.commit_create("部分提交", &sel, false, None).unwrap();
    assert_eq!(git(p, &["show", "HEAD:a.up"]), "ABC\nDEF");
    assert_eq!(git(p, &["show", "HEAD:a.txt"]), "1 改\n2\n3\n4\n5\n6\n7\n8\n9");
}

/// Lines of a Git LFS file can't be picked: the diff says so and a partial commit is refused
#[test]
fn lfs_files_commit_whole_only() {
    use strand_core::model::{LineRef, SelectedFile, Selection};
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    init(p);
    std::fs::write(p.join(".gitattributes"), "*.dat filter=lfs diff=lfs merge=lfs -text\n").unwrap();
    std::fs::write(p.join("big.dat"), lfs_pointer(p, b"one\ntwo\n", true)).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "加 LFS 文件"]);
    // The worktree holds the real content (as git-lfs leaves it), then changes
    std::fs::write(p.join("big.dat"), "one\nTWO\n").unwrap();
    let s = Session::open(p).unwrap();
    let diff = s.diff_worktree("big.dat", false, 3).unwrap();
    assert!(diff.lfs);
    let sel = Selection { files: vec![SelectedFile { path: "big.dat".into(), old_path: None, whole: false, lines: vec![LineRef { hunk: 0, line: 1 }], stamp: None }] };
    let e = s.commit_create("只提交一行", &sel, false, None).unwrap_err();
    assert!(e.message.contains("LFS"), "{}", e.message);
    // A plain (non-LFS) diff isn't marked
    std::fs::write(p.join("n.txt"), "x\n").unwrap();
    git(p, &["add", "n.txt"]);
    git(p, &["commit", "-q", "-m", "n"]);
    std::fs::write(p.join("n.txt"), "y\n").unwrap();
    assert!(!Session::open(p).unwrap().diff_worktree("n.txt", false, 3).unwrap().lfs);
}
