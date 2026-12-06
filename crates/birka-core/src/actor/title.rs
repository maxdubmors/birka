//! Best-effort readers of the title displayed by the selected harness (ADR 0017).
use std::{
    env,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use serde::Deserialize;

const CLAUDE_TAIL: u64 = 256 * 1024;

fn home() -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

pub(super) fn claude(id: &str) -> Option<String> {
    let dir = env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(home()?.join(".claude")))?;
    claude_title(&dir.join("projects"), id)
}

fn claude_title(projects: &Path, id: &str) -> Option<String> {
    if Path::new(id).file_name()?.to_str()? != id {
        return None;
    }
    let filename = format!("{id}.jsonl");
    fs::read_dir(projects)
        .ok()?
        .filter_map(std::result::Result::ok)
        .find_map(|dir| {
            let path = dir.path().join(&filename);
            if !fs::metadata(&path).ok()?.is_file() {
                return None;
            }
            last_claude_title(File::open(path).ok()?, id)
        })
}

fn last_claude_title(mut file: File, id: &str) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Record {
        r#type: String,
        custom_title: String,
        session_id: Option<String>,
    }

    let start = file.metadata().ok()?.len().saturating_sub(CLAUDE_TAIL);
    // Include the byte before the boundary to distinguish a complete first line.
    file.seek(SeekFrom::Start(start.saturating_sub(1))).ok()?;
    let mut tail = Vec::new();
    file.take(CLAUDE_TAIL + 1).read_to_end(&mut tail).ok()?;
    let mut lines = tail.split(|b| *b == b'\n');
    if start > 0 {
        lines.next();
    }
    lines.rev().find_map(|line| {
        let title: Record = serde_json::from_slice(line).ok()?;
        (title.r#type == "custom-title"
            && title
                .session_id
                .as_deref()
                .is_none_or(|session| session == id))
        .then_some(title.custom_title)
    })
}

pub(super) fn codex(id: &str) -> Option<String> {
    let path = home()?.join(".codex/session_index.jsonl");
    if !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    codex_title(BufReader::new(File::open(path).ok()?), id)
}

fn codex_title(index: impl BufRead, id: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Thread {
        id: String,
        thread_name: String,
    }
    let mut name = None;
    for line in index.split(b'\n') {
        if let Ok(entry) = serde_json::from_slice::<Thread>(&line.ok()?)
            && entry.id == id
        {
            name = Some(entry.thread_name);
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_complete_claude_title_records_in_the_final_256_kib_are_used() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        fs::create_dir(&project)?;
        let record = include_bytes!("fixtures/claude-title.jsonl");
        let path = project.join("session-0123456789.jsonl");
        fs::write(&path, record)?;
        assert_eq!(
            claude_title(dir.path(), "session-0123456789").as_deref(),
            Some("Review parser")
        );
        // Put the first byte of a complete title exactly at the tail boundary.
        let mut file = File::create(&path)?;
        file.write_all(b"older\n")?;
        file.write_all(record)?;
        file.write_all(&vec![b'x'; 256 * 1024 - record.len()])?;
        assert_eq!(
            claude_title(dir.path(), "session-0123456789").as_deref(),
            Some("Review parser")
        );
        file.write_all(b"x")?;
        assert_eq!(claude_title(dir.path(), "session-0123456789"), None);
        file.write_all(b"\n")?;
        file.write_all(br#"{"type":"custom-title","customTitle":"Untouched final byte"}"#)?;
        assert_eq!(
            claude_title(dir.path(), "session-0123456789").as_deref(),
            Some("Untouched final byte")
        );
        assert_eq!(
            claude_title(dir.path(), "../project/session-0123456789"),
            None
        );
        Ok(())
    }
}
