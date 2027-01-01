//! Operations must not lose or damage content they weren't asked to touch: other encodings, unusual names and settings,
//! other windows and worktrees, messages, upstreams.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use strand_core::conflict::{ChangeMark, FileKind, Side};
use strand_core::model::{Selection, SelectedFile};
use strand_core::oplog::OpKind;
use strand_core::rebase::Step;
use strand_core::remote::{self, Cancel, PushOptions};
use strand_core::{ErrorCode, Session};

/// "中文" and "甲乙" in GBK
const GBK: &[u8] = b"\xd6\xd0\xce\xc4";
const GBK2: &[u8] = b"\xbc\xd7\xd2\xd2";

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(dir).env("GIT_EDITOR", "true").output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_string()
}

fn write(p: &Path, f: &str, s: impl AsRef<[u8]>) {
    let full = p.join(f);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, s).unwrap();
}

fn read(p: &Path, f: &str) -> Vec<u8> {
    std::fs::read(p.join(f)).unwrap_or_else(|e| panic!("{f}: {e}"))
}

fn init(p: &Path) {
    for (k, v) in [("user.name", "a"), ("user.email", "a@b.c"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
        git(p, &["config", k, v]);
    }
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    git(p, &["init", "-q", "-b", "main"]);
    init(p);
    write(p, "a.txt", "a1\n");
    write(p, "b.txt", "b1\n");
    commit(p, "init");
    d
}

fn commit(p: &Path, m: &str) {
    git(p, &["add", "-A"]);
    git(p, &["commit", "-q", "-m", m]);
}

/// Branch `o` gets one commit with `theirs`, main one with `mine`; main is checked out
fn diverge(p: &Path, file: &str, mine: impl AsRef<[u8]>, theirs: impl AsRef<[u8]>, their_msg: &str) {
    git(p, &["switch", "-q", "-c", "o"]);
    write(p, file, theirs);
    commit(p, their_msg);
    git(p, &["switch", "-q", "main"]);
    write(p, file, mine);
    commit(p, "mine");
}

fn pick(files: &[&str]) -> Selection {
    Selection { files: files.iter().map(|f| SelectedFile { path: f.to_string(), old_path: None, whole: true, lines: Vec::new(), stamp: None }).collect() }
}

fn marks(mine: &str, theirs: &str) -> HashMap<String, ChangeMark> {
    [("c1".to_string(), serde_json::from_value(serde_json::json!({ "mine": mine, "theirs": theirs })).unwrap())].into()
}

fn paths(p: &[&str]) -> Vec<String> {
    p.iter().map(|x| x.to_string()).collect()
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[test]
fn shelf_keeps_other_encodings() {
    let d = repo();
    let p = d.path();
    write(p, "gbk.txt", cat(&[GBK, b"\n"]));
    commit(p, "gbk");
    let (changed, new) = (cat(&[GBK, b"\n", GBK2, b"\n"]), cat(&[GBK2, b"\n"]));
    write(p, "gbk.txt", &changed);
    write(p, "new.txt", &new);
    let s = Session::open(p).unwrap();
    let e = s.shelf_save("x", &paths(&["gbk.txt", "new.txt"])).unwrap();
    assert_eq!(read(p, "gbk.txt"), cat(&[GBK, b"\n"]));
    assert!(!p.join("new.txt").exists());
    s.shelf_restore(e.id).unwrap();
    assert_eq!((read(p, "gbk.txt"), read(p, "new.txt")), (changed, new));
    assert!(git(p, &["status", "--short"]).contains("?? new.txt"));
}

#[test]
fn patch_text_keeps_other_encodings() {
    let d = repo();
    let p = d.path();
    let s = Session::open(p).unwrap();
    let new = cat(&[GBK, b"\n"]);
    write(p, "a.txt", &new);
    let text = s.patch_worktree(&pick(&["a.txt"])).unwrap();
    git(p, &["checkout", "-q", "."]);
    s.patch_apply(&text, false).unwrap();
    assert_eq!(read(p, "a.txt"), new);
}

#[test]
fn shelf_ignores_diff_settings() {
    let d = repo();
    let p = d.path();
    git(p, &["config", "diff.noprefix", "true"]);
    git(p, &["config", "diff.up.textconv", "tr a-z A-Z <"]);
    write(p, ".gitattributes", "b.txt diff=up\n");
    commit(p, "attr");
    write(p, "a.txt", "a2\n");
    write(p, "b.txt", "b2\n");
    let s = Session::open(p).unwrap();
    let e = s.shelf_save("x", &paths(&["a.txt", "b.txt"])).unwrap();
    s.shelf_restore(e.id).unwrap();
    assert_eq!((read(p, "a.txt"), read(p, "b.txt")), (b"a2\n".to_vec(), b"b2\n".to_vec()));
    // Same for the changes of some files of a commit
    commit(p, "two");
    let id = git(p, &["rev-parse", "HEAD"]);
    Session::open(p).unwrap().commit_files_apply(&id, &paths(&["b.txt"]), true).unwrap();
    assert_eq!(read(p, "b.txt"), b"b1\n");
}

#[test]
fn conflict_keeps_other_encodings() {
    let d = repo();
    let p = d.path();
    write(p, "g.txt", cat(&[GBK, b"\nx\nlast\n"]));
    commit(p, "gbk");
    diverge(p, "g.txt", cat(&[GBK, b"\nx\nmine", GBK2, b"\n"]), cat(&[GBK, b"\nx\ntheirs\n"]), "o");
    let s = Session::open(p).unwrap();
    assert!(s.branch_merge("o").is_err());
    // Shown as replacement characters, never as private ones
    let shown = serde_json::to_string(&s.merge_session().unwrap()).unwrap();
    assert!(shown.contains('\u{fffd}') && !shown.contains('\u{10f7d6}'));
    // Hand-edited: unchanged lines are fine, new non-ASCII text would mix encodings
    let custom = |lines: &[&str]| -> HashMap<String, ChangeMark> {
        [("c1".to_string(), serde_json::from_value(serde_json::json!({ "custom": lines })).unwrap())].into()
    };
    assert_eq!(s.merge_apply_file("g.txt", &custom(&["中文"])).unwrap_err().code, ErrorCode::InvalidRange);
    let mine_shown = String::from_utf8_lossy(&cat(&[b"mine", GBK2])).into_owned();
    s.merge_apply_file("g.txt", &custom(&[&mine_shown, "more"])).unwrap();
    let want = cat(&[GBK, b"\nx\nmine", GBK2, b"\nmore\n"]);
    assert_eq!(read(p, "g.txt"), want);
    s.merge_finish().unwrap();
    assert_eq!(Command::new("git").args(["show", "HEAD:g.txt"]).current_dir(p).output().unwrap().stdout, want);
}

#[test]
fn aborting_a_restore_keeps_other_changes() {
    let d = repo();
    let p = d.path();
    let mut s = Session::open(p).unwrap();
    write(p, "a.txt", "stashed\n");
    write(p, "loose.txt", "loose\n");
    s.stash_push(Some("x"), true).unwrap();
    write(p, "a.txt", "a2\n");
    commit(p, "a2");
    // Staged by hand, by adding a file, and not staged at all
    write(p, "b.txt", "b2\n");
    write(p, "new.txt", "new\n");
    git(p, &["add", "b.txt", "new.txt"]);
    write(p, "b.txt", "b3\n");
    let before = git(p, &["status", "--short"]);
    assert_eq!(s.stash_apply(0, true).unwrap_err().code, ErrorCode::Conflicts);
    let (_, op) = s.merge_abort_logged("中止取回", None).unwrap();
    assert!(op.is_some());
    assert_eq!(git(p, &["status", "--short"]), before);
    assert_eq!((read(p, "a.txt"), read(p, "b.txt"), read(p, "new.txt")), (b"a2\n".to_vec(), b"b3\n".to_vec(), b"new\n".to_vec()));
    assert_eq!(git(p, &["show", ":b.txt"]), "b2");
    assert!(!p.join("loose.txt").exists());
    assert_eq!(s.stash_list().unwrap().len(), 1);
    // Undoing the abort is back in the conflict, with everything the stash brought
    s.oplog_undo(None, false).unwrap();
    assert!(s.merge_session().unwrap().is_some());
    assert_eq!(read(p, "loose.txt"), b"loose\n");
    s.merge_abort().unwrap();
    assert_eq!(git(p, &["status", "--short"]), before);
    // The same for a shelf entry with a new file
    git(p, &["stash", "drop", "-q"]);
    git(p, &["reset", "-q", "--hard"]);
    write(p, "a.txt", "shelved\n");
    write(p, "u.txt", "u\n");
    let e = s.shelf_save("x", &paths(&["a.txt", "u.txt"])).unwrap();
    write(p, "a.txt", "a4\n");
    commit(p, "a4");
    write(p, "b.txt", "b4\n");
    git(p, &["add", "b.txt"]);
    assert_eq!(s.shelf_restore(e.id).unwrap_err().code, ErrorCode::Conflicts);
    s.merge_abort().unwrap();
    assert_eq!(git(p, &["status", "--short"]), "M  b.txt");
    assert_eq!(read(p, "a.txt"), b"a4\n");
}

#[test]
fn stash_with_existing_untracked_file_changes_nothing() {
    let d = repo();
    let p = d.path();
    let s = Session::open(p).unwrap();
    write(p, "a.txt", "s\n");
    write(p, "n.txt", "stashed\n");
    write(p, "n2.txt", "2\n");
    s.stash_push(Some("x"), true).unwrap();
    write(p, "n.txt", "mine\n");
    let e = s.stash_apply(0, true).unwrap_err();
    assert_eq!(e.code, ErrorCode::WorktreeConflict);
    assert_eq!(e.detail.unwrap()["files"], serde_json::json!(["n.txt"]));
    assert_eq!((read(p, "a.txt"), read(p, "n.txt")), (b"a1\n".to_vec(), b"mine\n".to_vec()));
    assert!(!p.join("n2.txt").exists());
    assert!(s.stash_branch(0, "nb").is_err());
    assert_eq!(git(p, &["branch", "--show-current"]), "main");
    std::fs::remove_file(p.join("n.txt")).unwrap();
    s.stash_apply(0, true).unwrap();
    assert_eq!(read(p, "n.txt"), b"stashed\n");
}

#[cfg(not(windows))]
#[test]
fn special_characters_in_paths_match_only_that_file() {
    let d = repo();
    let p = d.path();
    let (one, other) = ("app/[id]/page.tsx", "app/i/page.tsx");
    let reset = |v: &str| {
        write(p, one, v);
        write(p, other, v);
    };
    reset("1\n");
    commit(p, "pages");
    let dirty = || git(p, &["status", "--short"]);
    let s = Session::open(p).unwrap();
    reset("2\n");
    s.changes_discard(&paths(&[one])).unwrap();
    assert_eq!(dirty(), format!("M {other}"));
    reset("2\n");
    let e = s.shelf_save("x", &paths(&[one])).unwrap();
    assert_eq!(dirty(), format!("M {other}"));
    s.shelf_restore(e.id).unwrap();
    git(p, &["reset", "-q"]);
    s.commit_create("only one", &pick(&[one]), false, None).unwrap();
    assert_eq!(dirty(), format!("M {other}"));
    let mut s = Session::open(p).unwrap();
    write(p, one, "3\n");
    s.commit_amend(None, &pick(&[one]), false, None).unwrap();
    assert_eq!(dirty(), format!("M {other}"));
    s.reload().unwrap();
    // A name starting with ":" is a name too
    write(p, ":(top)x", "1\n");
    git(p, &["add", "--", ":(literal):(top)x"]);
    s.commit_create("colon", &pick(&[":(top)x"]), false, None).unwrap();
    assert_eq!(dirty(), format!("M {other}"));
}

/// Hooks get no literal-paths setting: their own patterns still work
#[cfg(unix)]
#[test]
fn commit_hooks_can_use_patterns() {
    use std::os::unix::fs::PermissionsExt;
    let d = repo();
    let p = d.path();
    write(p, ".git/hooks/pre-commit", "#!/bin/sh\ntest -n \"$(git diff --cached --name-only -- '*.txt')\"\n");
    std::fs::set_permissions(p.join(".git/hooks/pre-commit"), std::fs::Permissions::from_mode(0o755)).unwrap();
    write(p, "a.txt", "a2\n");
    Session::open(p).unwrap().commit_create("m", &pick(&["a.txt"]), false, None).unwrap();
}

/// More paths than a Windows command line holds
#[test]
fn many_files_at_once() {
    let d = repo();
    let p = d.path();
    let names: Vec<String> = (0..700).map(|i| format!("some/fairly/long/folder/name/for/this/test/file-number-{i:04}.txt")).collect();
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    let put = |v: &str| names.iter().for_each(|n| write(p, n, v));
    put("1\n");
    let s = Session::open(p).unwrap();
    git(p, &["add", "-A"]);
    let id = s.commit_create("many", &pick(&all), false, None).unwrap();
    assert_eq!(git(p, &["status", "--short"]), "");
    put("2\n");
    let e = s.shelf_save("x", &names).unwrap();
    assert_eq!(git(p, &["status", "--short"]), "");
    s.shelf_restore(e.id).unwrap();
    s.changes_discard(&names).unwrap();
    assert_eq!(git(p, &["status", "--short"]), "");
    s.commit_files_apply(&id, &names, true).unwrap();
    assert!(names.iter().all(|n| !p.join(n).exists()));
}

#[cfg(unix)]
#[test]
fn symlink_conflict_leaves_the_target_alone() {
    let d = repo();
    let p = d.path();
    let link = |to: &str| {
        let _ = std::fs::remove_file(p.join("l"));
        std::os::unix::fs::symlink(to, p.join("l")).unwrap();
    };
    link("c.txt");
    commit(p, "link");
    git(p, &["switch", "-q", "-c", "o"]);
    link("a.txt");
    commit(p, "o");
    git(p, &["switch", "-q", "main"]);
    link("b.txt");
    commit(p, "m");
    let s = Session::open(p).unwrap();
    assert!(s.branch_merge("o").is_err());
    let m = s.merge_session().unwrap().unwrap();
    assert_eq!((m.files[0].path.as_str(), m.files[0].kind), ("l", FileKind::Link));
    assert!(s.merge_apply_file("l", &marks("discard", "accept")).is_err());
    s.merge_take_file("l", Side::Theirs).unwrap();
    assert_eq!(std::fs::read_link(p.join("l")).unwrap(), Path::new("a.txt"));
    assert_eq!(read(p, "b.txt"), b"b1\n");
}

#[test]
fn aborting_a_fixup_puts_the_changes_back() {
    let d = repo();
    let p = d.path();
    for v in ["one", "two", "three"] {
        write(p, "a.txt", format!("{v}\n"));
        commit(p, v);
    }
    let target = git(p, &["rev-parse", "HEAD~1"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    write(p, "a.txt", "four\n");
    let mut s = Session::open(p).unwrap();
    let r = s.run_op("并入", OpKind::Commit, |s| s.commit_fixup(&target, &pick(&["a.txt"]), None));
    assert_eq!(r.unwrap_err().code, ErrorCode::Conflicts);
    s.merge_abort_logged("中止变基", None).unwrap();
    assert_eq!(git(p, &["rev-parse", "HEAD"]), head);
    assert_eq!(read(p, "a.txt"), b"four\n");
    // An ordinary rebase aborted later is left alone
    git(p, &["commit", "-qam", "four"]);
    diverge(p, "a.txt", "m\n", "o\n", "o");
    let head = git(p, &["rev-parse", "HEAD"]);
    let s = Session::open(p).unwrap();
    assert!(s.branch_rebase("o").is_err());
    s.merge_abort().unwrap();
    assert_eq!(git(p, &["rev-parse", "HEAD"]), head);
}

const HASH_MSG: &str = "#42 fix\n\nbody\n#43 also";

#[test]
fn message_lines_starting_with_hash_survive() {
    let last = |p: &Path| git(p, &["log", "-1", "--format=%B"]);
    // Cherry-pick and rebase that stop in conflicts
    let d = repo();
    let p = d.path();
    diverge(p, "a.txt", "m\n", "o\n", HASH_MSG);
    let id = git(p, &["rev-parse", "o"]);
    let s = Session::open(p).unwrap();
    assert!(s.commit_cherry_pick(&[id]).is_err());
    s.merge_take_file("a.txt", Side::Theirs).unwrap();
    // Files resolved so far are still known after the note was rewritten
    assert_eq!(s.merge_session().unwrap().unwrap().files.len(), 1);
    assert!(s.merge_finish().unwrap().done);
    assert_eq!(last(p), HASH_MSG);

    let d = repo();
    let p = d.path();
    diverge(p, "a.txt", "m\n", "o\n", "o");
    git(p, &["commit", "-q", "--amend", "-m", HASH_MSG]);
    let s = Session::open(p).unwrap();
    assert!(s.branch_rebase("o").is_err());
    s.merge_take_file("a.txt", Side::Mine).unwrap();
    assert!(s.merge_finish().unwrap().done);
    assert_eq!(last(p), HASH_MSG);

    // Squash, without and with a conflict
    for conflict in [false, true] {
        let d = repo();
        let p = d.path();
        write(p, "a.txt", "2\n");
        commit(p, "one");
        write(p, if conflict { "a.txt" } else { "b.txt" }, "3\n");
        commit(p, "middle");
        write(p, "a.txt", "4\n");
        commit(p, HASH_MSG);
        let s = Session::open(p).unwrap();
        let r = s.rebase_range(None).unwrap();
        // With the middle one dropped the last no longer applies cleanly
        let steps: Vec<Step> = ["pick", "drop", "squash"]
            .iter()
            .zip(&r.commits)
            .map(|(a, c)| serde_json::from_value(serde_json::json!({ "id": c.id, "action": a })).unwrap())
            .collect();
        let r = s.rebase_apply(&steps);
        assert_eq!(r.is_err(), conflict);
        if conflict {
            s.merge_take_file("a.txt", Side::Mine).unwrap();
            assert!(s.merge_finish().unwrap().done);
        }
        assert_eq!(last(p), format!("one\n\n{HASH_MSG}"), "conflict {conflict}");
    }
}

#[test]
fn a_line_of_equals_signs_is_not_a_conflict_marker() {
    let d = repo();
    let p = d.path();
    git(p, &["switch", "-q", "-c", "o"]);
    write(p, "doc.rst", "Install\n=======\ntext\n");
    write(p, "a.txt", "Title\n=======\no\n");
    commit(p, "o");
    git(p, &["switch", "-q", "main"]);
    write(p, "a.txt", "m\n");
    commit(p, "m");
    let s = Session::open(p).unwrap();
    assert!(s.branch_merge("o").is_err());
    // Real leftovers are still caught
    git(p, &["add", "a.txt"]);
    assert_eq!(s.merge_finish().unwrap_err().code, ErrorCode::ConflictMarkers);
    git(p, &["checkout", "o", "--", "a.txt"]);
    assert!(s.merge_finish().unwrap().done);
}

#[test]
fn cherry_pick_and_revert_resolved_to_nothing_finish() {
    let d = repo();
    let p = d.path();
    diverge(p, "a.txt", "m\n", "o\n", "o1");
    git(p, &["switch", "-q", "o"]);
    write(p, "b.txt", "b2\n");
    commit(p, "o2");
    git(p, &["switch", "-q", "main"]);
    let ids = [git(p, &["rev-parse", "o~1"]), git(p, &["rev-parse", "o"])];
    let s = Session::open(p).unwrap();
    assert_eq!(s.commit_cherry_pick(&ids).unwrap_err().code, ErrorCode::Conflicts);
    s.merge_take_file("a.txt", Side::Mine).unwrap();
    assert!(s.merge_finish().unwrap().done);
    assert_eq!((read(p, "a.txt"), read(p, "b.txt")), (b"m\n".to_vec(), b"b2\n".to_vec()));
    assert_eq!(git(p, &["log", "-1", "--format=%s"]), "o2");

    write(p, "a.txt", "m2\n");
    commit(p, "m2");
    let id = git(p, &["rev-parse", "HEAD"]);
    write(p, "a.txt", "m3\n");
    commit(p, "m3");
    let s = Session::open(p).unwrap();
    assert!(s.commit_revert(&id).is_err());
    s.merge_take_file("a.txt", Side::Mine).unwrap();
    assert!(s.merge_finish().unwrap().done);
    assert_eq!(git(p, &["log", "-1", "--format=%s"]), "m3");
}

#[test]
fn worktrees_keep_their_undo_objects_apart() {
    let d = repo();
    let p = d.path();
    let wd = tempfile::tempdir().unwrap();
    let wt = wd.path().join("wt");
    git(p, &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "side"]);
    git(p, &["switch", "-q", "-c", "f"]);
    write(p, "f.txt", "f\n");
    commit(p, "f");
    git(p, &["switch", "-q", "main"]);
    let mut main = Session::open(p).unwrap();
    main.run_op("delete", OpKind::Branch, |s| s.branch_delete("f", true)).unwrap();
    let mut linked = Session::open(&wt).unwrap();
    linked.run_op("tag", OpKind::Tag, |s| s.tag_create("t", "HEAD", None, false)).unwrap();
    git(p, &["reflog", "expire", "--expire=now", "--all"]);
    git(p, &["gc", "-q", "--prune=now"]);
    main.oplog_undo(None, false).unwrap();
    assert_eq!(git(p, &["log", "-1", "--format=%s", "f"]), "f");
    linked.oplog_undo(None, false).unwrap();
    // Removing the worktree releases its refs and only those
    linked.run_op("tag", OpKind::Tag, |s| s.tag_create("t2", "HEAD", None, false)).unwrap();
    assert!(git(p, &["for-each-ref", "refs/strand/wt"]).contains("refs/strand/wt/"));
    main.worktree_remove(wt.to_str().unwrap(), true).unwrap();
    assert_eq!(git(p, &["for-each-ref", "refs/strand/wt"]), "");
    assert_ne!(git(p, &["for-each-ref", "refs/strand/ops"]), "");
}

#[test]
fn two_windows_share_one_log() {
    let d = repo();
    let p = d.path();
    let (mut a, mut b) = (Session::open(p).unwrap(), Session::open(p).unwrap());
    a.oplog_list(10).unwrap();
    b.oplog_list(10).unwrap();
    let tag = |s: &mut Session, n: &str| {
        s.run_op(n, OpKind::Tag, |s| s.tag_create(n, "HEAD", None, false)).unwrap();
    };
    let labels = |s: &mut Session| s.oplog_list(10).unwrap().entries.into_iter().map(|e| e.label).collect::<Vec<_>>();
    tag(&mut a, "A");
    tag(&mut b, "B");
    assert_eq!(labels(&mut a), ["B", "A"]);
    assert_eq!(labels(&mut Session::open(p).unwrap()), ["B", "A"]);
    // Undo in one window; opening another doesn't take away its redo
    a.oplog_undo(None, false).unwrap();
    assert_eq!(labels(&mut Session::open(p).unwrap()), ["A"]);
    assert!(a.oplog_list(10).unwrap().can_redo);
    a.oplog_redo().unwrap();
    a.oplog_undo(None, false).unwrap();
    // A new step elsewhere ends it
    tag(&mut b, "C");
    let l = a.oplog_list(10).unwrap();
    assert!(!l.can_redo && l.can_undo);
    assert_eq!(labels(&mut a), ["C", "A"]);
    // Many at the same time: none is lost
    std::thread::scope(|sc| {
        for (i, s) in [&mut a, &mut b].into_iter().enumerate() {
            sc.spawn(move || (0..8).for_each(|n| { s.op_note(&format!("{i}-{n}"), OpKind::Push).unwrap(); }));
        }
    });
    assert_eq!(Session::open(p).unwrap().oplog_list(100).unwrap().entries.len(), 18);
}

#[test]
fn undo_works_with_sparse_checkout() {
    let d = repo();
    let p = d.path();
    let put = |v: &str| ["in/f", "out/f"].iter().for_each(|f| write(p, f, v));
    put("1\n");
    write(p, "out/gone", "x\n");
    commit(p, "dirs");
    git(p, &["switch", "-q", "-c", "o"]);
    put("2\n");
    std::fs::remove_file(p.join("out/gone")).unwrap();
    commit(p, "o");
    git(p, &["switch", "-q", "main"]);
    git(p, &["sparse-checkout", "set", "in"]);
    let mut s = Session::open(p).unwrap();
    s.run_op("sw", OpKind::Switch, |s| s.branch_switch("o", false)).unwrap();
    assert!(s.oplog_list(1).unwrap().can_undo);
    s.oplog_undo(None, false).unwrap();
    assert_eq!(read(p, "in/f"), b"1\n");
    assert!(!p.join("out").exists());
    let files = git(p, &["ls-files", "-t"]);
    assert!(files.contains("S out/f") && files.contains("S out/gone"), "{files}");
    assert_eq!(git(p, &["status", "--short"]), "");
    s.oplog_redo().unwrap();
    assert_eq!(read(p, "in/f"), b"2\n");
    assert!(!p.join("out").exists());
    assert_eq!(git(p, &["status", "--short"]), "");
}

struct Remote {
    me: tempfile::TempDir,
    bare: tempfile::TempDir,
    other: tempfile::TempDir,
}

fn with_remote() -> Remote {
    let me = repo();
    let bare = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    let url = bare.path().to_str().unwrap();
    git(me.path(), &["remote", "add", "origin", url]);
    git(me.path(), &["push", "-q", "-u", "origin", "main"]);
    git(other.path(), &["clone", "-q", url, "."]);
    init(other.path());
    Remote { me, bare, other }
}

#[test]
fn undoing_a_branch_delete_or_rename_restores_its_upstream() {
    let r = with_remote();
    let p = r.me.path();
    git(p, &["switch", "-q", "-c", "x.y/f"]);
    git(p, &["push", "-q", "-u", "origin", "x.y/f"]);
    git(p, &["switch", "-q", "main"]);
    let up = |b: &str| git(p, &["for-each-ref", "--format=%(upstream:short)", &format!("refs/heads/{b}")]);
    let config = |b: &str| git(p, &["config", "--get-regexp", &format!("^branch\\.{b}\\.")]);
    let mut s = Session::open(p).unwrap();
    s.run_op("delete", OpKind::Branch, |s| s.branch_delete("x.y/f", true)).unwrap();
    s.oplog_undo(None, false).unwrap();
    assert_eq!(up("x.y/f"), "origin/x.y/f");
    s.run_op("rename", OpKind::Branch, |s| s.branch_rename("x.y/f", "g")).unwrap();
    s.oplog_undo(None, false).unwrap();
    assert_eq!((up("x.y/f"), config("g")), ("origin/x.y/f".into(), String::new()));
    s.oplog_redo().unwrap();
    assert_eq!((up("g"), config("x.y/f")), ("origin/x.y/f".into(), String::new()));
}

#[test]
fn force_push_only_replaces_what_was_shown() {
    let r = with_remote();
    let (p, o) = (r.me.path(), r.other.path());
    git(p, &["commit", "-q", "--amend", "-m", "rewritten"]);
    let shown = remote::push_preview(p, None).unwrap();
    write(o, "new.txt", "theirs\n");
    commit(o, "someone else's");
    git(o, &["push", "-q"]);
    // The background fetch brings it in while the dialog is open
    remote::fetch(p, &Cancel::default(), &|_| {}).unwrap();
    let push = |expect: Option<String>| remote::push(p, &PushOptions { force: true, expect, ..Default::default() }, &Cancel::default(), &|_| {});
    let e = push(shown.remote_head).unwrap_err();
    assert_eq!(e.detail.unwrap()["reason"], "lease_stale");
    assert_eq!(git(r.bare.path(), &["log", "-1", "--format=%s", "main"]), "someone else's");
    // Looked at again: now it's what the user decided on
    push(remote::push_preview(p, None).unwrap().remote_head).unwrap();
    assert_eq!(git(r.bare.path(), &["log", "-1", "--format=%s", "main"]), "rewritten");
}

#[test]
fn branch_from_a_remote_branch_gets_its_own_target() {
    let r = with_remote();
    let p = r.me.path();
    let s = Session::open(p).unwrap();
    for (name, at) in [("feat", "origin/main"), ("feat2", "refs/remotes/origin/main")] {
        s.branch_create(name, Some(at), true).unwrap();
        let q = remote::push_preview(p, None).unwrap();
        assert_eq!((q.target, q.new_branch), (format!("origin/{name}"), true));
    }
    let wd = tempfile::tempdir().unwrap();
    let wt = wd.path().join("w");
    s.worktree_add(wt.to_str().unwrap(), "feat3", true, Some("origin/main")).unwrap();
    assert_eq!(remote::push_preview(&wt, None).unwrap().target, "origin/feat3");
    // The same name is still its upstream
    git(p, &["branch", "-D", "main"]);
    s.branch_create("main", Some("origin/main"), true).unwrap();
    assert_eq!(git(p, &["rev-parse", "--abbrev-ref", "main@{upstream}"]), "origin/main");
}

#[test]
fn a_tag_with_the_same_name_does_not_replace_the_branch() {
    let d = repo();
    let p = d.path();
    git(p, &["tag", "rel"]);
    git(p, &["branch", "work"]);
    git(p, &["switch", "-q", "-c", "rel"]);
    write(p, "r.txt", "r\n");
    commit(p, "on rel");
    git(p, &["switch", "-q", "main"]);
    let s = Session::open(p).unwrap();
    assert!(s.squash_message("rel", None).unwrap().contains("on rel"));
    s.branch_merge("rel").unwrap();
    assert_eq!(read(p, "r.txt"), b"r\n");
    git(p, &["switch", "-q", "work"]);
    write(p, "w.txt", "w\n");
    commit(p, "work");
    let s = Session::open(p).unwrap();
    s.branch_rebase("rel").unwrap();
    assert_eq!(read(p, "r.txt"), b"r\n");
}

/// Same for looking at the branch: jumping to it to compare, filtering the log, starting a worktree from it
#[test]
fn a_tag_with_the_same_name_does_not_hide_the_branch() {
    let d = repo();
    let p = d.path();
    git(p, &["tag", "rel"]);
    git(p, &["switch", "-q", "-c", "rel"]);
    write(p, "r.txt", "needle\n");
    commit(p, "on rel");
    git(p, &["switch", "-q", "main"]);
    let mut s = Session::open(p).unwrap();
    assert_eq!((s.log_locate("refs/heads/rel"), s.log_locate("refs/tags/rel")), (Some(0), Some(1)));
    let filter = |v: serde_json::Value| serde_json::from_value::<strand_core::log_filter::LogFilter>(v).unwrap();
    for f in [serde_json::json!({ "branch": "rel" }), serde_json::json!({ "branch": "rel", "first_parent": true })] {
        assert_eq!(s.log_query(&filter(f), Default::default(), 0, 10).unwrap().total, 2);
    }
    let changes = filter(serde_json::json!({ "branch": "rel", "text": "needle", "search_in": "changes" }));
    let t = std::time::Instant::now();
    while s.log_query(&changes, Default::default(), 0, 10).unwrap().total != 1 {
        assert!(t.elapsed().as_secs() < 20, "the change on the branch isn't found");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let wd = tempfile::tempdir().unwrap();
    let wt = wd.path().join("w");
    s.worktree_add(wt.to_str().unwrap(), "next", true, Some("rel")).unwrap();
    assert!(wt.join("r.txt").exists());
}

/// A tag called `origin/main` must not be taken for the remote branch
#[test]
fn a_tag_named_like_the_remote_branch_does_not_replace_it() {
    let r = with_remote();
    let (p, o) = (r.me.path(), r.other.path());
    let push = || remote::push(p, &PushOptions::default(), &Cancel::default(), &|_| {});
    let subject = |b: &str| git(r.bare.path(), &["log", "-1", "--format=%s", b]);
    git(p, &["tag", "origin/main"]);
    write(p, "a.txt", "2\n");
    commit(p, "two");
    git(p, &["push", "-q"]);
    // A branch with another name than its upstream
    git(p, &["switch", "-q", "-c", "work"]);
    let s = Session::open(p).unwrap();
    s.branch_set_upstream("work", Some("origin/main")).unwrap();
    write(p, "a.txt", "3\n");
    commit(p, "three");
    let q = remote::push_preview(p, None).unwrap();
    assert_eq!((q.target.as_str(), q.new_branch, q.commits.len()), ("origin/main", false, 1));
    push().unwrap();
    assert_eq!(subject("main"), "three");
    assert_eq!(git(r.bare.path(), &["branch", "--list", "work"]), "");
    // The pull preview compares with the branch
    git(o, &["pull", "-q"]);
    write(o, "a.txt", "theirs\n");
    commit(o, "theirs");
    git(o, &["push", "-q"]);
    write(p, "a.txt", "mine\n");
    commit(p, "mine");
    remote::fetch(p, &Cancel::default(), &|_| {}).unwrap();
    for mode in [remote::PullMode::Merge, remote::PullMode::Rebase] {
        let q = remote::pull_preview(p, mode).unwrap();
        assert_eq!((q.upstream.as_str(), q.incoming, q.ahead, q.conflicts.len()), ("origin/main", 1, 1, 1));
    }
    // So does pulling, and the names shown stay short
    assert_eq!(remote::pull(p, remote::PullMode::Merge, &Cancel::default(), &|_| {}).unwrap_err().code, ErrorCode::Conflicts);
    let m = Session::open(p).unwrap().merge_session().unwrap().unwrap();
    assert!(!serde_json::to_string(&m).unwrap().contains("refs/"), "{m:?}");
    git(p, &["merge", "--abort"]);
    git(p, &["reset", "-q", "--hard", "HEAD~1"]);
    let r = remote::pull(p, remote::PullMode::Merge, &Cancel::default(), &|_| {}).unwrap();
    assert_eq!((r.upstream.as_deref(), read(p, "a.txt")), (Some("origin/main"), b"theirs\n".to_vec()));
    // Checking out the remote branch tracks the branch
    git(p, &["branch", "-D", "main"]);
    let s = Session::open(p).unwrap();
    s.branch_checkout_remote("origin/main").unwrap();
    assert_eq!(git(p, &["rev-parse", "--symbolic-full-name", "main@{upstream}"]), "refs/remotes/origin/main");
    assert_eq!(git(p, &["log", "-1", "--format=%s", "refs/heads/main"]), "theirs");
}

/// The title is git's own, also when a tag has the branch's name and the full ref has to be used
#[test]
fn merge_titles_use_short_names() {
    let title = |p: &Path| git(p, &["log", "-1", "--format=%s"]);
    for tagged in [false, true] {
        let d = repo();
        let p = d.path();
        if tagged {
            git(p, &["tag", "o"]);
        }
        git(p, &["switch", "-q", "-c", "o"]);
        write(p, "o.txt", "o\n");
        commit(p, "o");
        git(p, &["switch", "-q", "main"]);
        write(p, "m.txt", "m\n");
        commit(p, "m");
        git(p, &["switch", "-q", "-c", "work"]);
        Session::open(p).unwrap().branch_merge("o").unwrap();
        assert_eq!(title(p), "Merge branch 'o' into work", "tagged {tagged}");
        assert!(p.join("o.txt").exists());

        let r = with_remote();
        let (p, o) = (r.me.path(), r.other.path());
        if tagged {
            git(p, &["tag", "origin/main"]);
        }
        write(o, "o.txt", "o\n");
        commit(o, "o");
        git(o, &["push", "-q"]);
        write(p, "m.txt", "m\n");
        commit(p, "m");
        remote::pull(p, remote::PullMode::Merge, &Cancel::default(), &|_| {}).unwrap();
        assert_eq!(title(p), "Merge remote-tracking branch 'origin/main'", "tagged {tagged}");
        assert!(p.join("o.txt").exists());
    }
}

/// Files committed after the stash leave with the checkout, so they aren't in the way
#[test]
fn branch_from_a_stash_whose_new_file_was_committed_since() {
    let d = repo();
    let p = d.path();
    let s = Session::open(p).unwrap();
    write(p, "n.txt", "stashed\n");
    write(p, "n2.txt", "2\n");
    s.stash_push(Some("x"), true).unwrap();
    write(p, "n.txt", "committed\n");
    commit(p, "n");
    // One that stays is still refused before anything changes
    write(p, "n2.txt", "mine\n");
    let e = s.stash_branch(0, "nb").unwrap_err();
    assert_eq!(e.detail.unwrap()["files"], serde_json::json!(["n2.txt"]));
    assert_eq!(git(p, &["branch", "--show-current"]), "main");
    std::fs::remove_file(p.join("n2.txt")).unwrap();
    s.stash_branch(0, "nb").unwrap();
    assert_eq!(git(p, &["branch", "--show-current"]), "nb");
    assert_eq!((read(p, "n.txt"), read(p, "n2.txt")), (b"stashed\n".to_vec(), b"2\n".to_vec()));
    assert!(s.stash_list().unwrap().is_empty());
}

/// The entry of a finished merge can't be written: its start isn't lost, and the next operation writes it
#[test]
fn a_finished_merge_is_logged_later_when_the_log_cannot_be_written() {
    let d = repo();
    let p = d.path();
    diverge(p, "a.txt", "m\n", "o\n", "o");
    let start = git(p, &["rev-parse", "HEAD"]);
    let mut s = Session::open(p).unwrap();
    s.run_op("merge", OpKind::Merge, |s| s.branch_merge("o")).unwrap_err();
    s.merge_take_file("a.txt", Side::Theirs).unwrap();
    assert!(s.merge_finish().unwrap().done);
    // Git's lock on the ref that keeps the entry's objects
    let block = p.join(".git/refs/strand/ops/1.lock");
    write(p, ".git/refs/strand/ops/1.lock", "");
    s.op_finish_pending().unwrap_err();
    let log: serde_json::Value = serde_json::from_slice(&read(p, ".git/strand/oplog.json")).unwrap();
    assert_eq!(log["pending"]["label"], "merge");
    std::fs::remove_file(block).unwrap();
    s.run_op("tag", OpKind::Tag, |s| s.tag_create("t", "HEAD", None, false)).unwrap();
    let labels: Vec<_> = s.oplog_list(10).unwrap().entries.into_iter().map(|e| e.label).collect();
    assert_eq!(labels, ["tag", "merge"]);
    s.oplog_undo(None, false).unwrap();
    s.oplog_undo(None, false).unwrap();
    assert_eq!(git(p, &["rev-parse", "HEAD"]), start);
}

#[test]
fn shelving_files_outside_the_sparse_checkout() {
    let d = repo();
    let p = d.path();
    write(p, "in/f", "1\n");
    write(p, "out/f", "1\n");
    commit(p, "dirs");
    git(p, &["sparse-checkout", "set", "in"]);
    write(p, "in/f", "2\n");
    write(p, "out/f", "2\n");
    write(p, "out/new", "new\n");
    let s = Session::open(p).unwrap();
    assert!(s.patch_worktree(&pick(&["out/f"])).unwrap().contains("+2"));
    let e = s.shelf_save("x", &paths(&["in/f", "out/f", "out/new"])).unwrap();
    assert_eq!(git(p, &["status", "--short"]), "");
    s.shelf_restore(e.id).unwrap();
    assert_eq!((read(p, "in/f"), read(p, "out/f"), read(p, "out/new")), (b"2\n".to_vec(), b"2\n".to_vec(), b"new\n".to_vec()));
}

/// A changed file no other program may read keeps snapshots from being taken, but not other files from being restored
#[cfg(windows)]
#[test]
fn restoring_works_while_another_file_is_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = repo();
    let p = d.path();
    let mut s = Session::open(p).unwrap();
    write(p, "a.txt", "stashed\n");
    s.stash_push(Some("x"), false).unwrap();
    write(p, "a.txt", "shelved\n");
    let e = s.shelf_save("x", &paths(&["a.txt"])).unwrap();
    write(p, "b.txt", "changed and locked\n");
    let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(p.join("b.txt")).unwrap();
    assert!(s.snapshot().is_err());
    let (_, op) = s.run_op("pop", OpKind::Stash, |s| s.stash_apply(0, true)).unwrap();
    assert!(op.is_none());
    assert_eq!(read(p, "a.txt"), b"stashed\n");
    git(p, &["checkout", "-q", "--", "a.txt"]);
    s.shelf_restore(e.id).unwrap();
    assert_eq!(read(p, "a.txt"), b"shelved\n");
    drop(held);
    assert_eq!(read(p, "b.txt"), b"changed and locked\n");
}
