//! 逐行追溯與單一檔案的歷史；視窗與命令列共用。

use std::fs;
use std::path::{Component, Path, PathBuf};

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::blame::{self, Line};
use am_explorer::git::history::{self, Commit};
use am_git::history as commits;
use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};

use crate::actions::inspect::Target;

/// 這個功能的 extension
pub const PLUGIN: &str = "blame";

/// 檔案相對 repo 根目錄 `top` 的路徑（沒有 `./`、`..`）；`path` 相對 `top` 或是絕對路徑，檔案可以已經刪掉。
/// 資料夾、repo 外面的、裡面另一個 repo（submodule）的檔案都拒絕：在這個 repo 裡查不到它們的 commit
pub fn locate(top: &Path, path: &Path) -> Outcome<String> {
    let given = top.join(path);
    within(top, path, &fs::canonicalize(&given).unwrap_or(given))
}

/// 同 [`locate`]，但最後一段是連結時不解開：歷史問的是連結自己的
pub fn locate_entry(top: &Path, path: &Path) -> Outcome<String> {
    let mut given = top.join(path);
    if let (Some(parent), Some(name)) = (given.parent(), given.file_name())
        && let Ok(parent) = fs::canonicalize(parent)
    {
        given = parent.join(name);
    }
    within(top, path, &given)
}

fn within(top: &Path, path: &Path, given: &Path) -> Outcome<String> {
    let mut file = PathBuf::new();
    for part in given.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                file.pop();
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => file.push(part),
        }
    }
    let relative = file.strip_prefix(top).ok().and_then(Path::to_str).filter(|one| !one.is_empty() && !file.is_dir());
    let Some(relative) = relative else {
        return Err(Problem::Refused(trf!("{path} is not a file in this repo", path = path.display())));
    };
    if file.ancestors().skip(1).find(|folder| folder.join(".git").exists()) != Some(top) {
        let reason = tr("This file belongs to another repo inside this one; select that folder instead");
        return Err(Problem::Refused(reason.to_owned()));
    }
    Ok(relative.to_owned())
}

/// 工作目錄裡的檔案每一行是誰改的；`path` 見 [`locate`]
pub fn lines(target: &Target, path: &str) -> Outcome<Vec<Line>> {
    let top = target.repository()?;
    let path = locate(top, Path::new(path))?;
    commits::blame(top, &path).map(|output| blame::parse(&output)).map_err(|problem| {
        // 常見的原因說清楚，其他照 git 說的
        if am_git::commit_of(top, "HEAD").is_none() {
            Problem::Refused(tr("There are no commits yet").to_owned())
        } else if commits::tracked(top, &path).is_ok_and(|tracked| !tracked) {
            Problem::Refused(tr("This file is not in git yet").to_owned())
        } else {
            problem
        }
    })
}

/// 動到這個檔案的最近 `limit` 筆 commit，不跨改名；`path` 見 [`locate`]
pub fn history(target: &Target, path: &str, limit: usize) -> Outcome<Vec<Commit>> {
    let top = target.repository()?;
    Ok(history::parse(&commits::log_of(top, &locate_entry(top, Path::new(path))?, limit)?))
}

/// commit 在作者那個時區的日期；讀不懂是空字串
pub fn date(line: &Line) -> String {
    let parts = line.zone.split_at_checked(3).and_then(|(hours, minutes)| {
        let hours: i32 = hours.parse().ok()?;
        let minutes: i32 = minutes.parse().ok()?;
        let minutes = if line.zone.starts_with('-') { -minutes } else { minutes };
        Offset::from_seconds(hours.checked_mul(3600)?.checked_add(minutes.checked_mul(60)?)?).ok()
    });
    let zone = TimeZone::fixed(parts.unwrap_or(Offset::UTC));
    Timestamp::from_second(line.time)
        .map_or_default(|time| time.to_zoned_datetime(zone).strftime("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use am_explorer::git::blame::Line;

    #[test]
    fn only_files_of_this_repo_are_located() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap().join("shop");
        fs::create_dir_all(top.join(".git")).unwrap();
        fs::create_dir_all(top.join("lib/.git")).unwrap();
        fs::create_dir_all(top.join("src")).unwrap();
        fs::write(top.join("src/a.txt"), "a").unwrap();
        let whole = top.join("src/a.txt").display().to_string();
        for path in ["src/a.txt", "./src/a.txt", "src/../src/a.txt", &whole] {
            assert_eq!(super::locate(&top, Path::new(path)).unwrap(), "src/a.txt", "{path}");
        }
        // 刪掉的檔案也有歷史
        assert_eq!(super::locate(&top, Path::new("gone.txt")).unwrap(), "gone.txt");
        for path in ["", ".", "src", "../x", "/etc/hosts"] {
            let reason = super::locate(&top, Path::new(path)).unwrap_err().to_string();
            assert!(reason.contains("not a file in this repo"), "{path}: {reason}");
        }
        let nested = super::locate(&top, Path::new("lib/main.c")).unwrap_err().to_string();
        assert!(nested.contains("another repo"), "{nested}");
    }

    #[test]
    fn a_link_keeps_its_own_history_but_blames_its_target() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap().join("shop");
        fs::create_dir_all(top.join(".git")).unwrap();
        fs::write(top.join("real.md"), "a").unwrap();
        symlink("real.md", top.join("link.md")).unwrap();
        let whole = top.join("link.md");
        for path in [Path::new("link.md"), &whole] {
            assert_eq!(super::locate(&top, path).unwrap(), "real.md");
            assert_eq!(super::locate_entry(&top, path).unwrap(), "link.md");
        }
    }

    #[test]
    fn dates_follow_the_time_zone_of_the_author() {
        let on = |zone: &str| super::date(&Line { time: 1_700_000_000, zone: zone.to_owned(), ..Line::default() });
        // 2023-11-14 22:13:20 UTC
        for (zone, expected) in [("+0000", "2023-11-14"), ("+0800", "2023-11-15"), ("-1130", "2023-11-14")] {
            assert_eq!(on(zone), expected, "{zone}");
        }
        assert_eq!(on("junk"), "2023-11-14");
    }
}
