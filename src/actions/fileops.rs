//! 在資料夾裡新增、改名、移動、刪除（移到垃圾桶）檔案與資料夾。路徑都相對資料夾根目錄，不能跑到根目錄外面，
//! 也不會蓋掉已經存在的東西。

use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::relative::{join, parent_of};

/// macOS 的垃圾桶指令；沒有的系統就不刪（不做永久刪除）
const TRASH: &str = "/usr/bin/trash";
/// 不讓操作的資料夾
const PROTECTED: &str = ".git";

fn refused<T>(message: &str) -> Outcome<T> {
    Err(Problem::Refused(message.to_owned()))
}

/// 檢查名稱：不空、不含 `/`、不是 `.` 或 `..`
fn valid_name(name: &str) -> Outcome<&str> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return refused(tr("A name cannot be empty, contain /, or be . or .."));
    }
    Ok(name)
}

/// 把相對路徑接到根目錄後面，檢查沒有跑出去。`must_exist` 為真時，路徑本身也要存在。
/// 連結只看連結本身，不跟著走（改名、刪除作用在連結）
fn resolve(root: &Path, relative: &str, must_exist: bool) -> Outcome<PathBuf> {
    let relative = Path::new(relative);
    let mut safe = PathBuf::new();
    for part in relative.components() {
        match part {
            Component::Normal(name) => safe.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return refused(tr("The path has to be inside the folder, without .. or an absolute path"));
            }
        }
    }
    if safe.as_os_str().is_empty() && must_exist {
        return refused(tr("This cannot be done to the folder itself"));
    }
    if safe.components().next().is_some_and(|first| first.as_os_str() == PROTECTED) {
        return refused(tr(".git is left alone"));
    }
    if safe.components().next().is_some_and(|first| first.as_os_str() == ".jj") {
        return refused(tr(".jj is left alone"));
    }
    let real_root = fs::canonicalize(root).map_err(|error| Problem::io(tr("open"), root, &error))?;
    let full = real_root.join(&safe);
    // 上一層要真的在根目錄裡（路徑中間有連結指到外面也不行）
    if let Some(parent) = full.parent() {
        if !parent.is_dir() {
            return Err(Problem::Refused(trf!(
                "The parent folder does not exist: {parent}",
                parent = relative_of(root, parent)
            )));
        }
        let real_parent = fs::canonicalize(parent).map_err(|error| Problem::io(tr("open"), parent, &error))?;
        if !real_parent.starts_with(&real_root) {
            return refused(tr("The path has to be inside the folder"));
        }
    }
    if must_exist && fs::symlink_metadata(&full).is_err() {
        return Err(Problem::Refused(trf!("Could not find {safe}", safe = safe.display())));
    }
    Ok(full)
}

fn relative_of(root: &Path, full: &Path) -> String {
    let real_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    full.strip_prefix(real_root).unwrap_or(full).to_string_lossy().into_owned()
}

/// `relative` 指到的檔案（連結跟著走）；最後不在根目錄裡就拒絕
pub fn existing(root: &Path, relative: &str) -> Outcome<PathBuf> {
    let full = resolve(root, relative, true)?;
    let real = fs::canonicalize(&full).map_err(|error| Problem::io(tr("open"), &full, &error))?;
    let real_root = fs::canonicalize(root).map_err(|error| Problem::io(tr("open"), root, &error))?;
    if !real.starts_with(real_root) {
        return refused(tr("The path has to be inside the folder"));
    }
    Ok(full)
}

fn exists_already(full: &Path) -> Outcome {
    if fs::symlink_metadata(full).is_ok() {
        return Err(Problem::Refused(trf!(
            "There is already something called {name}",
            name = full.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
    Ok(())
}

/// 在 `parent`（相對根目錄，空字串是根目錄）新增空檔案，回傳新檔案的相對路徑
pub fn create_file(root: &Path, parent: &str, name: &str) -> Outcome<String> {
    let relative = join(parent, valid_name(name)?);
    let full = resolve(root, &relative, false)?;
    exists_already(&full)?;
    // create_new：搶在檢查之後才出現也一樣失敗，不會蓋掉
    File::options()
        .write(true)
        .create_new(true)
        .open(&full)
        .map_err(|error| Problem::io(tr("create"), &full, &error))?;
    Ok(relative_of(root, &full))
}

/// 在 `parent` 新增資料夾，回傳相對路徑
#[expect(clippy::create_dir, reason = "已經存在要失敗，不能用 create_dir_all 默默略過")]
pub fn create_folder(root: &Path, parent: &str, name: &str) -> Outcome<String> {
    let relative = join(parent, valid_name(name)?);
    let full = resolve(root, &relative, false)?;
    exists_already(&full)?;
    fs::create_dir(&full).map_err(|error| Problem::io(tr("create"), &full, &error))?;
    Ok(relative_of(root, &full))
}

/// 搬到 `to`（相對根目錄，上一層要已經存在）；改名就是同一層換名字。目的地已經有東西就拒絕
pub fn move_entry(root: &Path, from: &str, to: &str) -> Outcome<String> {
    let source = resolve(root, from, true)?;
    let target = resolve(root, to, false)?;
    if source == target {
        return refused(tr("The old and new locations are the same"));
    }
    if target.starts_with(&source) {
        return refused(tr("Cannot move it into itself"));
    }
    exists_already(&target)?;
    fs::rename(&source, &target).map_err(|error| Problem::io(tr("move"), &source, &error))?;
    Ok(relative_of(root, &target))
}

/// 在原本的資料夾裡換名字，回傳新的相對路徑
pub fn rename(root: &Path, relative: &str, new_name: &str) -> Outcome<String> {
    let name = valid_name(new_name)?;
    move_entry(root, relative, &join(parent_of(relative), name))
}

/// 移到垃圾桶（可以從垃圾桶拿回來）
pub fn trash(root: &Path, relative: &str) -> Outcome {
    move_to_trash(&resolve(root, relative, true)?)
}

/// 把一個絕對路徑移到垃圾桶；沒有 `/usr/bin/trash` 的系統不做永久刪除
pub fn move_to_trash(full: &Path) -> Outcome {
    if !Path::new(TRASH).is_file() {
        return refused(tr(
            "This macOS has no trash command, and nothing is deleted permanently; delete it in Finder instead",
        ));
    }
    let output = Command::new(TRASH)
        .arg("--stopOnError")
        .arg(full)
        .output()
        .map_err(|error| Problem::io(tr("run"), Path::new(TRASH), &error))?;
    if !output.status.success() || fs::symlink_metadata(full).is_ok() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(Problem::Fatal(trf!("Could not move it to the Trash: {detail}", detail)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::{create_file, create_folder, move_entry, rename, resolve};

    #[test]
    fn creates_inside_the_root_and_never_overwrites() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(create_folder(root.path(), "", "src").unwrap(), "src");
        assert_eq!(create_file(root.path(), "src", "a.txt").unwrap(), "src/a.txt");
        fs::write(root.path().join("src/a.txt"), "keep").unwrap();
        for (parent, name) in [("src", "a.txt"), ("", "../x"), ("", "a/b"), ("", " "), ("", ".."), ("../out", "x")] {
            assert!(create_file(root.path(), parent, name).is_err(), "{parent:?} {name:?}");
        }
        assert_eq!(fs::read_to_string(root.path().join("src/a.txt")).unwrap(), "keep");
    }

    #[test]
    fn rename_and_move_refuse_to_replace_or_leave() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("d/inner")).unwrap();
        fs::write(root.path().join("a"), "a").unwrap();
        fs::write(root.path().join("b"), "b").unwrap();
        assert_eq!(rename(root.path(), "a", "c").unwrap(), "c");
        assert!(rename(root.path(), "c", "b").unwrap_err().to_string().contains("already"));
        assert_eq!(move_entry(root.path(), "c", "d/c").unwrap(), "d/c");
        for (from, to) in [("d", "d/inner/d"), ("b", "../b"), ("missing", "z"), ("b", "/tmp/z"), ("d", "d")] {
            assert!(move_entry(root.path(), from, to).is_err(), "{from} → {to}");
        }
        assert_eq!(fs::read_to_string(root.path().join("b")).unwrap(), "b");
    }

    #[test]
    fn symlinks_to_the_outside_and_git_are_off_limits() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), root.path().join("link")).unwrap();
        fs::create_dir_all(root.path().join(".git")).unwrap();
        assert!(resolve(root.path(), "link/x", false).is_err());
        assert!(resolve(root.path(), ".git/config", false).is_err());
        assert!(resolve(root.path(), "", true).is_err());
        // 連結本身可以操作（改名、刪除作用在連結，不是它指向的地方）
        assert_eq!(rename(root.path(), "link", "link2").unwrap(), "link2");
        assert!(outside.path().exists());
    }
}
