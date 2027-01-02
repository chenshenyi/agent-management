//! 匯入的 repo 用到哪些主機，與網站上的一個 repo 在本機的哪裡。先讀設定檔：repo 很多時不必每個都跑 git。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use am_git::remote::{web_address, web_url};
use am_git::request::remote_of;

fn config(repository: &Path) -> Option<String> {
    fs::read_to_string(repository.join(".git/config")).ok()
}

/// remote 的主機，小寫
pub fn hosts(repositories: &[PathBuf]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for text in repositories.iter().filter_map(|one| config(one)) {
        let addresses = text.lines().filter_map(|line| line.trim().strip_prefix("url")?.trim().strip_prefix('='));
        found.extend(addresses.filter_map(web_address).filter_map(|web| web.split('/').nth(2).map(str::to_lowercase)));
    }
    // ssh 設定裡取的別名不是主機
    found.retain(|host| host.contains('.'));
    found
}

/// 設定檔提到過這個名稱；讀不到的也算，留給 git 判斷
fn mentions(repository: &Path, web: &str) -> bool {
    let name = web.rsplit('/').next().unwrap_or_default().to_lowercase();
    config(repository).is_none_or(|text| text.to_lowercase().contains(&name))
}

/// 有 remote 是 `web`（`https://host/owner/repo`）的那一個；有好幾份時用 `origin` 就是它的，再不然第一個
pub fn locate(web: &str, repositories: &[PathBuf]) -> Option<PathBuf> {
    let known = repositories.iter().filter(|path| mentions(path, web));
    let known = known.filter_map(|path| Some((path, remote_of(path, web)?)));
    known.min_by_key(|(_, remote)| remote != "origin").map(|(path, _)| path.clone())
}

/// issue、release 這些分頁在 `repository` 看的就是 `web`；它只是 `upstream` 的不算
pub fn is_home(web: &str, repository: &Path) -> bool {
    web_url(repository).ok().flatten().is_some_and(|own| own.eq_ignore_ascii_case(web))
}

/// 分頁看的就是 `web` 的那一個，見 [`is_home`]
pub fn home(web: &str, repositories: &[PathBuf]) -> Option<PathBuf> {
    repositories.iter().find(|path| mentions(path, web) && is_home(web, path)).cloned()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{home, hosts, locate};

    fn repository(root: &Path, name: &str, remotes: &[(&str, &str)]) -> PathBuf {
        let top = root.join(name);
        let git = |arguments: &[&str]| {
            assert!(Command::new("git").args(arguments).status().unwrap().success(), "{arguments:?}");
        };
        let at = top.to_str().unwrap();
        git(&["init", "--quiet", at]);
        for (remote, url) in remotes {
            git(&["-C", at, "remote", "add", remote, url]);
        }
        top
    }

    #[test]
    fn a_fork_has_the_mrs_of_the_original_but_not_its_issues() {
        let root = tempfile::tempdir().unwrap();
        let fork = [("origin", "git@github.com:me/app.git"), ("upstream", "https://github.com/Team/App.git")];
        let fork = repository(root.path(), "fork", &fork);
        let other = repository(root.path(), "other", &[("origin", "ssh://git@git.example.com/g/s/r.git")]);
        let alias = repository(root.path(), "alias", &[("origin", "work:g/x.git")]);
        let mut all = vec![fork.clone(), other.clone(), alias];
        assert_eq!(hosts(&all).into_iter().collect::<Vec<_>>(), ["git.example.com", "github.com"]);
        let web = "https://github.com/team/app";
        assert_eq!((locate(web, &all), home(web, &all)), (Some(fork.clone()), None));
        assert_eq!(home("https://github.com/me/app", &all), Some(fork));
        assert_eq!(home("https://git.example.com/g/s/r", &all), Some(other));
        // 原本那個也在：用它，不用 fork
        let original = repository(root.path(), "original", &[("origin", "git@github.com:team/app.git")]);
        all.push(original.clone());
        assert_eq!((locate(web, &all), home(web, &all)), (Some(original.clone()), Some(original)));
        assert_eq!(locate("https://github.com/team/none", &all), None);
    }
}
