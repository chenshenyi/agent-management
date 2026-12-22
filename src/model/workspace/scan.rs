//! 掃描匯入的資料夾：repo 是葉子，底下沒有任何 repo 的資料夾不列（根資料夾除外）。

use am_core::trf;
use std::fs;
use std::path::{Path, PathBuf};

/// 往下找的層數上限
const MAX_DEPTH: usize = 6;
/// 很大又不會放 repo 的資料夾
const SKIPPED: [&str; 3] = ["node_modules", "target", "Library"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub path: PathBuf,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Folder(Vec<Node>),
    Repository,
}

/// `.git` 是資料夾才算 repo；是檔案的是 linked worktree 或 submodule
fn is_repository(path: &Path) -> bool {
    path.join(".git").is_dir()
}

fn children(directory: &Path, depth: usize) -> Vec<Node> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        // file_type 不跟隨符號連結，連結成環也不會走進去
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && !SKIPPED.contains(&name.as_ref())
        })
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    paths.into_iter().filter_map(|path| visit(path, depth)).collect()
}

fn visit(path: PathBuf, depth: usize) -> Option<Node> {
    if is_repository(&path) {
        return Some(Node { path, kind: Kind::Repository });
    }
    if depth >= MAX_DEPTH {
        return None;
    }
    let found = children(&path, depth + 1);
    (!found.is_empty()).then_some(Node { path, kind: Kind::Folder(found) })
}

/// 掃一個根資料夾；讀不到（不存在或沒有權限）時回傳原因
pub fn scan(root: &Path) -> Result<Node, String> {
    fs::read_dir(root).map_err(|error| trf!("Could not read {root}: {error}", root = root.display(), error))?;
    let kind = if is_repository(root) { Kind::Repository } else { Kind::Folder(children(root, 1)) };
    Ok(Node { path: root.to_path_buf(), kind })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use super::{Kind, Node, scan};

    fn names(node: &Node, root: &Path, found: &mut Vec<String>) {
        let name = node.path.strip_prefix(root).unwrap().display().to_string();
        match &node.kind {
            Kind::Repository => found.push(format!("{name} (repo)")),
            Kind::Folder(children) => {
                found.push(name);
                for child in children {
                    names(child, root, found);
                }
            }
        }
    }

    #[test]
    fn repositories_are_leaves_and_empty_folders_are_hidden() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for path in ["a/b/repo/.git", "a/b/repo/inner/.git", "a/empty/deeper", ".hidden/repo/.git", "linked"] {
            fs::create_dir_all(root.join(path)).unwrap();
        }
        fs::write(root.join("linked/.git"), "gitdir: elsewhere").unwrap();
        symlink(root, root.join("a/loop")).unwrap();

        let mut found = Vec::new();
        names(&scan(root).unwrap(), root, &mut found);
        assert_eq!(found, ["", "a", "a/b", "a/b/repo (repo)"]);
    }

    #[test]
    fn root_is_kept_even_without_repositories() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(scan(directory.path()).unwrap().kind, Kind::Folder(Vec::new()));
        assert!(scan(&directory.path().join("missing")).unwrap_err().contains("Could not read"));
    }
}
