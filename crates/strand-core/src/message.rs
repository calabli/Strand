//! Commit messages with lines that start with `#`.
//!
//! When git finishes a stopped merge, cherry-pick or rebase, or squashes commits, the message goes through its message
//! editor, and git then removes every line that starts with the comment character: "#42 fix login" would lose its title.
//! So these commands run with a comment character that no line of the messages starts with.

use crate::repo::Session;

/// The characters git itself chooses from with `core.commentChar=auto`
const CHARS: &[u8] = b"#;@!$%^&|:";

const SCISSORS: &[u8] = b" ------------------------ >8 ------------------------";

fn starts_line(text: &[u8], c: u8) -> bool {
    text.split(|&b| b == b'\n').any(|l| l.first() == Some(&c))
}

/// A comment character that starts no line in these messages, `first` if possible
fn free_char(texts: &[Vec<u8>], first: u8) -> Option<u8> {
    std::iter::once(first).chain(CHARS.iter().copied()).find(|&c| texts.iter().all(|t| !starts_line(t, c)))
}

fn option(c: u8) -> String {
    format!("core.commentChar={}", c as char)
}

/// The note git adds at the end of the message of a stopped operation ("# Conflicts:" and the files)
pub(crate) struct Note {
    /// Where it starts in the message
    start: usize,
    /// What its lines start with, normally `#`
    prefix: Vec<u8>,
    pub files: Vec<String>,
}

pub(crate) fn conflicts_note(msg: &[u8]) -> Option<Note> {
    let mut lines: Vec<(usize, &[u8])> = Vec::new();
    let mut at = 0;
    for l in msg.split_inclusive(|&b| b == b'\n') {
        lines.push((at, l.trim_ascii_end()));
        at += l.len();
    }
    let i = lines.iter().rposition(|(_, l)| l.ends_with(b" Conflicts:"))?;
    let prefix = lines[i].1.strip_suffix(b" Conflicts:")?.to_vec();
    if prefix.is_empty() || prefix.iter().any(u8::is_ascii_whitespace) {
        return None;
    }
    let mut files = Vec::new();
    for (_, l) in &lines[i + 1..] {
        match l.strip_prefix(prefix.as_slice()) {
            Some(rest) => files.extend(rest.strip_prefix(b"\t").map(|f| String::from_utf8_lossy(f).into_owned())),
            None if l.is_empty() => {}
            None => return None,
        }
    }
    if files.is_empty() {
        return None;
    }
    // With commit.cleanup=scissors the note begins at the scissors line
    let cut = [prefix.as_slice(), SCISSORS].concat();
    let start = lines[..i].iter().find(|(_, l)| *l == cut).map_or(lines[i].0, |x| x.0);
    Some(Note { start, prefix, files })
}

/// The message with its note rewritten to use the comment character `c`
fn with_note_char(msg: &[u8], note: &Note, c: u8) -> Vec<u8> {
    let mut out = msg[..note.start].to_vec();
    for l in msg[note.start..].split_inclusive(|&b| b == b'\n') {
        match l.strip_prefix(note.prefix.as_slice()) {
            Some(rest) => {
                out.push(c);
                out.extend_from_slice(rest);
            }
            None => out.extend_from_slice(l),
        }
    }
    out
}

impl Session {
    /// The messages of the commits named in a rebase todo list
    fn todo_messages(&self, todo: &str) -> Vec<Vec<u8>> {
        let Ok(repo) = self.git2() else { return Vec::new() };
        todo.lines()
            .filter(|l| !l.starts_with("exec "))
            .filter_map(|l| l.split_whitespace().find(|w| w.len() >= 7 && w.bytes().all(|b| b.is_ascii_hexdigit())))
            .filter_map(|id| repo.revparse_single(id).and_then(|o| o.peel_to_commit()).ok())
            .map(|c| c.message_raw_bytes().to_vec())
            .collect()
    }

    /// The `-c` option for starting a rebase with this todo list; `None` when every candidate is taken
    pub(crate) fn comment_char_for_todo(&self, todo: &str) -> Option<String> {
        free_char(&self.todo_messages(todo), b'#').map(option)
    }

    /// The `-c` option for continuing the stopped operation. Git has already written its note to the message, so when
    /// that uses a character the message needs, the note is rewritten with another one.
    pub(crate) fn comment_char_for_continue(&self) -> Option<String> {
        let git_dir = self.git2().ok()?.path().to_path_buf();
        // Stopped in the middle of squashing: git's own headings are spread through this file, so keep their character
        if let Some(&c) = std::fs::read(git_dir.join("rebase-merge/message-squash")).ok().as_deref().and_then(<[u8]>::first) {
            return CHARS.contains(&c).then(|| option(c));
        }
        // A rebase continues with its own copy of the message; depending on the git version it has the note too
        let files: Vec<(std::path::PathBuf, Vec<u8>, Option<Note>)> = ["MERGE_MSG", "rebase-merge/message"]
            .iter()
            .filter_map(|f| {
                let path = git_dir.join(f);
                let msg = std::fs::read(&path).ok()?;
                let note = conflicts_note(&msg);
                Some((path, msg, note))
            })
            .collect();
        let mut texts = self.todo_messages(&std::fs::read_to_string(git_dir.join("rebase-merge/git-rebase-todo")).unwrap_or_default());
        texts.extend(files.iter().map(|(_, msg, note)| msg[..note.as_ref().map_or(msg.len(), |n| n.start)].to_vec()));
        let now = files.iter().filter_map(|(_, _, n)| n.as_ref()).find(|n| n.prefix.len() == 1).map_or(b'#', |n| n.prefix[0]);
        let c = free_char(&texts, now)?;
        for (path, msg, note) in &files {
            if let Some(n) = note.as_ref().filter(|n| n.prefix != [c]) {
                std::fs::write(path, with_note_char(msg, n, c)).ok()?;
            }
        }
        Some(option(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_rewrites_the_note() {
        let msg = b"#42 fix\n\n#43 also\n\n# Conflicts:\n#\ta.txt\n#\tb.txt\n";
        let n = conflicts_note(msg).unwrap();
        assert_eq!(n.files, ["a.txt", "b.txt"]);
        assert_eq!(free_char(&[msg[..n.start].to_vec()], b'#'), Some(b';'));
        assert_eq!(with_note_char(msg, &n, b';'), b"#42 fix\n\n#43 also\n\n; Conflicts:\n;\ta.txt\n;\tb.txt\n");
        // The words in an ordinary message aren't a note
        assert!(conflicts_note(b"Fix Conflicts:\nsome text\n").is_none());
        assert!(conflicts_note(b"plain\n").is_none());
        let cut = b"t\n\n# ------------------------ >8 ------------------------\n# Do not modify\n#\n# Conflicts:\n#\ta\n";
        assert_eq!(conflicts_note(cut).unwrap().start, 3);
    }
}
