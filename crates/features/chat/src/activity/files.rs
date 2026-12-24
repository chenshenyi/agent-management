//! 背景任務的輸出檔在哪裡。事件裡寫的路徑不拿來開：位置自己組，一路上有 symlink、不是一般檔案或不是自己的都不讀。
//!
//! 2026-12-24（claude 2.1.356）：指令的輸出在 `<暫存位置>/claude-<uid>/<工作目錄>/<session id>/tasks/<任務>.output`，
//! 任務結束後還在；subagent 的對話在 `<設定目錄>/projects/<工作目錄>/<session id>/subagents/agent-<任務>.jsonl`。

use std::fs::{self, File};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use super::Kind;

/// 在哪裡找、找誰的
#[derive(Debug, Clone, Copy)]
pub struct Places<'path> {
    /// Claude Code 的暫存位置
    pub temporary: &'path Path,
    /// Claude Code 的設定目錄
    pub config: &'path Path,
    /// 檔案要屬於這個使用者（uid）
    pub owner: u32,
}

/// 只當檔名的一部分用：不能換到別的資料夾
fn plain_name(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn open_in(folder: &Path, name: &str, owner: u32) -> Option<File> {
    if fs::canonicalize(folder).ok()? != folder {
        return None;
    }
    let path = folder.join(name);
    // 先看種類再開：開具名管道會一直等
    let seen = fs::symlink_metadata(&path).ok().filter(|one| one.is_file() && one.uid() == owner)?;
    let file = File::open(&path).ok()?;
    let opened = file.metadata().ok()?;
    ((opened.dev(), opened.ino()) == (seen.dev(), seen.ino())).then_some(file)
}

/// 任務的輸出檔（subagent 是它的對話紀錄）；找不到或不能讀是 `None`
#[must_use]
pub fn open(places: Places<'_>, session: &str, kind: Kind, id: &str) -> Option<File> {
    if !plain_name(id) || !plain_name(session) {
        return None;
    }
    let (root, folder, name) = match kind {
        Kind::Command => {
            let root = fs::canonicalize(places.temporary).ok()?.join(format!("claude-{}", places.owner));
            (root, "tasks", format!("{id}.output"))
        }
        Kind::Agent => {
            (fs::canonicalize(places.config.join("projects")).ok()?, "subagents", format!("agent-{id}.jsonl"))
        }
    };
    let projects = fs::read_dir(&root).ok()?.filter_map(Result::ok);
    projects.map(|one| one.path().join(session).join(folder)).find_map(|one| open_in(&one, &name, places.owner))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Read as _;
    use std::os::unix::fs::{MetadataExt as _, symlink};
    use std::path::Path;

    use super::{Kind, Places, open};

    fn read(root: &Path, owner: u32, kind: Kind, id: &str) -> Option<String> {
        let places = Places { temporary: root, config: root, owner };
        let mut text = String::new();
        open(places, "s1", kind, id)?.read_to_string(&mut text).unwrap();
        Some(text)
    }

    #[test]
    fn only_ordinary_files_in_the_expected_folder_are_read() {
        let held = tempfile::tempdir().unwrap();
        let root = held.path();
        let owner = fs::metadata(root).unwrap().uid();
        let base = root.join(format!("claude-{owner}"));
        let tasks = base.join("-work/s1/tasks");
        fs::create_dir_all(tasks.join("folder.output")).unwrap();
        fs::write(tasks.join("b1.output"), "hello").unwrap();
        fs::write(root.join("secret.output"), "secret").unwrap();
        symlink(root.join("secret.output"), tasks.join("link.output")).unwrap();
        assert_eq!(read(root, owner, Kind::Command, "b1").as_deref(), Some("hello"));
        for id in ["link", "folder", "missing", "", "../../../../secret", "/etc/passwd"] {
            assert_eq!(read(root, owner, Kind::Command, id), None, "{id}");
        }
        assert_eq!(read(root, owner.wrapping_add(1), Kind::Command, "b1"), None, "別人的");

        // 中間的資料夾是指到別處的 symlink
        let elsewhere = root.join("elsewhere/s1/tasks");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("b2.output"), "elsewhere").unwrap();
        symlink(root.join("elsewhere"), base.join("-linked")).unwrap();
        assert_eq!(read(root, owner, Kind::Command, "b2"), None);

        let agents = root.join("projects/-work/s1/subagents");
        fs::create_dir_all(&agents).unwrap();
        fs::write(agents.join("agent-a1.jsonl"), "{}").unwrap();
        assert_eq!(read(root, owner, Kind::Agent, "a1").as_deref(), Some("{}"));
    }
}
