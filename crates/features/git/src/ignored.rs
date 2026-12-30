//! 一個 checkout 裡被 `.gitignore` 忽略的東西，與最近一次有人在裡面動手的時間。

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use am_core::problem::Outcome;

use crate::changes::{checked, run};
use crate::git;

/// 忽略的與沒 commit 的，都是完整路徑
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Listing {
    /// 規則直接比對到的那一層：整個資料夾都忽略時只有資料夾；裡面有被追蹤的檔案時是其他檔案各自列出
    pub ignored: Vec<PathBuf>,
    /// 改過的、新增的、刪掉的
    pub changed: Vec<PathBuf>,
}

/// `git status --porcelain -z` 的一筆：兩個字元的狀態、空白、路徑。改名的後面多一筆原本的路徑
fn parse(top: &Path, output: &[u8]) -> Listing {
    let mut found = Listing::default();
    let mut entries = output.split(|byte| *byte == 0).filter(|one| !one.is_empty());
    while let Some(entry) = entries.next() {
        let Some((status, path)) = entry.split_at_checked(3) else {
            continue;
        };
        // 資料夾尾巴的 `/` 拿掉：同一個位置只有一種寫法，看是不是符號連結時也才不會跟過去
        let path = top.join(OsStr::from_bytes(path.strip_suffix(b"/").unwrap_or(path)));
        if status == b"!! " {
            found.ignored.push(path);
        } else {
            found.changed.push(path);
        }
        if status.starts_with(b"R") || status.starts_with(b"C") {
            entries.next();
        }
    }
    found
}

/// `top` 裡被忽略的與沒 commit 的
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn list(top: &Path) -> Outcome<Listing> {
    let args = ["status", "--porcelain", "-z", "--ignored=matching", "--untracked-files=normal"];
    let output = run(top, &[&args[..], &["--ignore-submodules=all"]].concat(), &[], None)?;
    // 檔名不一定是 UTF-8，成功時讀原本的位元組
    checked(&output, "git status ")?;
    Ok(parse(top, &output.stdout))
}

/// 這個 checkout 最後一次有動靜：commit、切換分支、暫存，或 `changed` 裡的檔案被改
#[must_use]
pub fn touched(top: &Path, changed: &[PathBuf]) -> Option<SystemTime> {
    let own = git(top, &["rev-parse", "--absolute-git-dir"]).ok().map(PathBuf::from);
    let kept = own.iter().flat_map(|own| [own.join("logs/HEAD"), own.join("index")]);
    let modified = |path: PathBuf| fs::symlink_metadata(path).ok()?.modified().ok();
    kept.chain(changed.iter().cloned()).filter_map(modified).max()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::SystemTime;

    use super::{Listing, list, parse, touched};

    fn git(directory: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.arg("-C").arg(directory).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(arguments);
        assert!(command.output().unwrap().status.success(), "{arguments:?}");
    }

    #[test]
    fn whole_folders_are_one_entry_unless_something_inside_is_tracked() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        git(top, &["init", "-q"]);
        fs::write(top.join(".gitignore"), "target/\nout/\nnode_modules\n.env\n*.log\nwt/\n").unwrap();
        for file in ["target/debug/a", "out/kept", "out/made", "node_modules/a/i", ".env", "新 名/a.log", "wt/x/f"] {
            let file = top.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "x").unwrap();
        }
        fs::create_dir_all(top.join("sub")).unwrap();
        symlink("../target", top.join("sub/node_modules")).unwrap();
        git(&top.join("wt/x"), &["init", "-q"]);
        git(top, &["add", ".gitignore"]);
        git(top, &["add", "-f", "out/kept"]);
        git(top, &["commit", "-qm", "first"]);
        fs::write(top.join("新 名/b"), "x").unwrap();
        fs::write(top.join("out/kept"), "changed").unwrap();

        let found = list(top).unwrap();
        let mut ignored: Vec<_> = found.ignored.iter().map(|one| one.strip_prefix(top).unwrap()).collect();
        ignored.sort_unstable();
        let expected = [".env", "node_modules", "out/made", "sub/node_modules", "target", "wt", "新 名/a.log"];
        assert_eq!(ignored, expected.map(Path::new));
        assert!(found.changed.contains(&top.join("out/kept")) && !found.changed.contains(&top.join("target")));
        assert!(touched(top, &found.changed).unwrap() <= SystemTime::now());
        assert_eq!(touched(&root.path().join("missing"), &[]), None);
    }

    #[test]
    fn a_renamed_file_is_one_entry() {
        let found = parse(Path::new("/r"), b"R  new\0old\0!! gone/\0?? more\0");
        let at = |names: &[&str]| names.iter().map(|name| Path::new("/r").join(name)).collect::<Vec<PathBuf>>();
        assert_eq!(found, Listing { ignored: at(&["gone"]), changed: at(&["new", "more"]) });
    }
}
