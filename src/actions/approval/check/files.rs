//! 要上傳的檔案：提出時認清楚是哪一份，送出前再看一次。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::actions::approval::refused;
use crate::model::approval::attached::Attached;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 一次最多幾個
const MOST: usize = 20;

/// 內容的雜湊，git 算的；很大的檔案也不會整個讀進記憶體
fn hash(path: &Path) -> Outcome<String> {
    let mut command = paths::command("git");
    command.args(["hash-object", "--no-filters", "--"]).arg(path).stdin(Stdio::null());
    let done = command.output().map_err(|error| Problem::io(tr("read"), path, &error))?;
    let text = String::from_utf8_lossy(&done.stdout).trim().to_owned();
    if done.status.success() && !text.is_empty() {
        return Ok(text);
    }
    refused(trf!("Could not read {path}", path = path.display()))
}

/// 真正的位置、大小與內容；不是一般檔案的不收
fn seen(path: &Path) -> Outcome<Attached> {
    let problem = |error| Problem::io(tr("open"), path, &error);
    let path = fs::canonicalize(path).map_err(problem)?;
    let about = fs::metadata(&path).map_err(problem)?;
    if !about.is_file() {
        return refused(trf!("{path} is not a file", path = path.display()));
    }
    if about.len() == 0 {
        return refused(trf!("{path} is empty", path = path.display()));
    }
    // `gh`、`glab` 把 `#` 後面的當成顯示的名稱；換行會讓卡片上看起來是別的檔案
    let strange = |one: char| one == '#' || one.is_control();
    if path.to_str().is_none_or(|text| text.contains(strange)) {
        return refused(trf!(
            "{path} has a character in its path that cannot be sent; rename it first",
            path = path.display()
        ));
    }
    Ok(Attached { hash: hash(&path)?, size: about.len(), path })
}

/// 相對的路徑從 `directory` 算起；已經記下內容的（改卡片的標題時）照舊
pub(super) fn check(directory: &Path, files: &mut [Attached]) -> Outcome {
    if files.is_empty() {
        return refused(tr("Use `release upload` to say which files"));
    }
    if files.len() > MOST {
        return refused(trf!("At most {count} files at a time", count = MOST));
    }
    for one in files.iter_mut().filter(|one| one.hash.is_empty()) {
        *one = seen(&directory.join(&one.path))?;
    }
    let mut names = BTreeSet::new();
    files
        .iter()
        .map(Attached::name)
        .find(|name| !names.insert(name.clone()))
        .map_or(Ok(()), |name| refused(trf!("Two of the files are called {name}", name)))
}

/// 使用者在視窗裡選的：確認框寫的就是這幾份，同意之後換過的不送
pub fn attach(paths: &[PathBuf]) -> Outcome<Vec<Attached>> {
    let mut files: Vec<Attached> = paths.iter().map(|one| Attached::new(one)).collect();
    check(Path::new("/"), &mut files)?;
    Ok(files)
}

/// 還是提出時的那一份；換過的不送
pub fn same(one: &Attached) -> Outcome {
    if seen(&one.path)? == *one {
        return Ok(());
    }
    refused(trf!("Nothing was sent: {path} is not the same file as when this was proposed", path = one.path.display()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::{check, same};
    use crate::model::approval::attached::Attached;

    #[test]
    fn what_was_looked_at_is_what_is_sent() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path().canonicalize().unwrap();
        let real = top.join("my app [1].zip");
        fs::write(&real, "one").unwrap();
        symlink(&real, top.join("link.zip")).unwrap();
        let mut files = [Attached::new("link.zip".as_ref())];
        check(&top, &mut files).unwrap();
        // 寫的是真正的檔案，不是連結的名字
        assert_eq!((files[0].path.as_path(), files[0].size, files[0].hash.len()), (real.as_path(), 3, 40));
        same(&files[0]).unwrap();
        fs::write(&real, "two").unwrap();
        assert!(same(&files[0]).is_err());
        // 再檢查一次也不會改成認新的內容
        let before = files.clone();
        check(&top, &mut files).unwrap();
        assert_eq!(files, before);
    }

    #[test]
    fn what_cannot_be_sent_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        fs::create_dir_all(top.join("sub")).unwrap();
        for (name, text) in [("a.zip", "a"), ("sub/a.zip", "b"), ("a#b.zip", "a"), ("empty", "")] {
            fs::write(top.join(name), text).unwrap();
        }
        let tried =
            |names: &[&str]| check(top, &mut names.iter().map(|one| Attached::new(one.as_ref())).collect::<Vec<_>>());
        assert!(tried(&["a.zip"]).is_ok());
        for names in [&[][..], &["sub"], &["nope"], &["empty"], &["a#b.zip"], &["a.zip", "sub/a.zip"]] {
            assert!(tried(names).is_err(), "{names:?}");
        }
    }
}
