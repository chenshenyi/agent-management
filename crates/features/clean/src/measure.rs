//! 量一個資料夾：佔多少、裡面最新的檔案是什麼時候的、有沒有 git repo。

use std::collections::BTreeSet;
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

/// `stat` 的一個 block 是幾個位元組，跟檔案系統的 block 大小無關
const BLOCK: u64 = 512;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Measured {
    /// 實際佔的空間。跟外面共用的（硬連結、APFS 的複本）清掉也不會空出來，這裡看不出來，所以是大約
    pub bytes: u64,
    pub newest: Option<SystemTime>,
    /// 裡面有 `.git`；worktree 與 submodule 的是檔案
    pub repository: bool,
    /// 它自己就是一個 git repo 或 worktree
    pub checkout: bool,
}

/// 量 `path`；不跟符號連結走，也不跨到別的磁碟。`cancel` 變成真的就停，結果不能用
#[must_use]
pub fn measure(path: &Path, cancel: &AtomicBool) -> Measured {
    let mut found = Measured::default();
    let Ok(top) = fs::symlink_metadata(path) else {
        return found;
    };
    let mut seen = BTreeSet::new();
    add(&mut found, &top, &mut seen);
    let mut waiting: Vec<PathBuf> = if top.is_dir() { vec![path.to_path_buf()] } else { Vec::new() };
    while let Some(folder) = waiting.pop() {
        if cancel.load(Ordering::Relaxed) {
            return found;
        }
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            // `DirEntry` 的 metadata 不跟符號連結走
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if entry.file_name() == ".git" {
                found.repository = true;
                found.checkout |= folder == path;
            }
            add(&mut found, &metadata, &mut seen);
            if metadata.is_dir() && metadata.dev() == top.dev() {
                waiting.push(entry.path());
            }
        }
    }
    found
}

/// 同一個檔案有好幾個硬連結時只算一次
fn add(found: &mut Measured, metadata: &Metadata, seen: &mut BTreeSet<(u64, u64)>) {
    if metadata.is_dir() || metadata.nlink() == 1 || seen.insert((metadata.dev(), metadata.ino())) {
        found.bytes = found.bytes.saturating_add(metadata.blocks().saturating_mul(BLOCK));
    }
    // 資料夾的時間不看：在裡面刪掉一個檔案也會變
    if !metadata.is_dir() {
        found.newest = found.newest.max(metadata.modified().ok());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::AtomicBool;

    use super::measure;

    #[test]
    fn links_are_not_followed_and_hard_links_count_once() {
        let root = tempfile::tempdir().unwrap();
        let [one, other] = ["one", "other"].map(|name| root.path().join(name));
        fs::create_dir_all(one.join("deep")).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(one.join("deep/a"), vec![1_u8; 100_000]).unwrap();
        fs::write(other.join("big"), vec![1_u8; 1_000_000]).unwrap();
        let go = AtomicBool::new(false);
        let plain = measure(&one, &go);
        assert!((100_000..200_000).contains(&plain.bytes), "{plain:?}");
        assert!(plain.newest.is_some() && !plain.repository);

        fs::hard_link(one.join("deep/a"), one.join("again")).unwrap();
        symlink(&other, one.join("link")).unwrap();
        assert!(measure(&one, &go).bytes < 200_000);

        fs::create_dir_all(one.join("deep/.git")).unwrap();
        fs::write(other.join(".git"), "gitdir: x").unwrap();
        let [inside, own] = [&one, &other].map(|folder| measure(folder, &go));
        assert!(inside.repository && !inside.checkout && own.repository && own.checkout);
        assert_eq!(measure(&root.path().join("missing"), &go).newest, None);
    }
}
