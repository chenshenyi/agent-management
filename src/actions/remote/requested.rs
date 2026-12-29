//! 網站上請使用者 review 的 MR。背景定時用一次查詢問全部，對應到匯入的 repo 之後記在 `review-requests.json`（XDG cache）；
//! 待處理總覽只讀這份檔案，不連網。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::review::PLUGIN;
use crate::actions::{Context, plugins, worktree};
use crate::model::approval::{Item, kind};
use am_core::file;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::address::{self, Address};
use am_forge::pull::{self, Requested};
use am_git::remote::web_address;
use am_git::request::remote_of;

/// 平常多久查一次，與總覽開著時多久查一次（秒）
pub const EVERY: i64 = 5 * 60;
pub const EVERY_WHILE_WATCHING: i64 = 60;
/// 處理之後這麼久以內一律不列（秒）：網站的搜尋還沒更新時，別人剛好留言也不能讓它又跑出來
const GRACE: i64 = 3 * 60;
/// 處理過的記多久（秒）：網站的搜尋晚一點才更新
const REMEMBER: i64 = 24 * 3600;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asked {
    pub url: String,
    pub title: String,
    /// 匯入的哪個 repo
    pub directory: PathBuf,
    /// 什麼時候開始列在這裡（Unix 秒）；消失過再出現的是另一次
    pub since: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// 上次查到是什麼時候（Unix 秒）
    checked: i64,
    /// `github.com/owner/repo#7`、`gitlab.example.com/group/repo!7` → 那個 MR
    requests: BTreeMap<String, Asked>,
    /// 在這裡處理過的 → 什麼時候
    handled: BTreeMap<String, i64>,
}

impl Saved {
    /// 換成網站現在的答案，`found` 是匯入的 repo 裡的，`answered` 是哪幾個 MR 的網站有回答（沒回答的照舊）。
    /// 還在列的保留原本的時間；處理之後沒有新動靜的是網站還沒更新，不列
    fn merge(&mut self, found: Vec<(Requested, PathBuf)>, answered: impl Fn(&Address) -> bool, now: i64) {
        let silent = |key: &str| Address::named(key).is_some_and(|one| !answered(&one));
        let kept = self.requests.iter().filter(|(key, _)| silent(key));
        let mut listed: BTreeMap<String, Asked> = kept.map(|(key, one)| (key.clone(), one.clone())).collect();
        for (one, directory) in found {
            let key = one.address.to_string();
            let updated = one.updated.parse::<Timestamp>().map_or(now, Timestamp::as_second);
            if self.handled.get(&key).is_some_and(|at| updated <= *at || now.saturating_sub(*at) < GRACE) {
                continue;
            }
            let since = self.requests.get(&key).map_or(now, |before| before.since);
            let title = format!("{}{} {}", one.address.forge.sigil(), one.address.number, one.title);
            listed.insert(key, Asked { url: one.url, title, directory, since });
        }
        self.requests = listed;
        self.handled.retain(|_, at| now.saturating_sub(*at) < REMEMBER);
        self.checked = now;
    }

    fn settle(&mut self, key: &str, now: i64) {
        self.requests.remove(key);
        self.handled.insert(key.to_owned(), now);
    }
}

fn path(context: &Context) -> PathBuf {
    context.local.cache().join("review-requests.json")
}

fn update(context: &Context, change: impl FnOnce(&mut Saved)) -> Outcome {
    let path = path(context);
    // 只是快取：讀不懂就重新來過
    if file::load::<Saved>(&path).is_err() {
        drop(fs::remove_file(&path));
    }
    file::update(&path, &context.local.cache().join("review-requests.lock"), |saved| {
        change(saved);
        Ok(())
    })
}

/// 該再查一次了；背景定時看
pub fn due(context: &Context, now: i64, every: i64) -> bool {
    let checked = || file::load::<Saved>(&path(context)).unwrap_or_default().checked;
    context.enabled("attention") && context.enabled(PLUGIN) && now.saturating_sub(checked()) >= every
}

/// 上次查到的；repo 不在了，或已經不在匯入的資料夾裡的不列
pub fn list(context: &Context) -> Outcome<Vec<(String, Asked)>> {
    let saved = file::load::<Saved>(&path(context)).unwrap_or_default();
    if saved.requests.is_empty() {
        return Ok(Vec::new());
    }
    let on = |key: &str| address::split(key).is_some_and(|(forge, _, _)| context.enabled(plugins::host(forge)));
    let roots = context.workspace.load()?.roots;
    let there = |one: &Asked| one.directory.is_dir() && roots.iter().any(|root| one.directory.starts_with(root));
    Ok(saved.requests.into_iter().filter(|(key, one)| on(key) && there(one)).collect())
}

/// `repository` 是不是 `web` 這個 repo，是的話用哪個 remote。先看設定檔提不提到它的名稱，不必每個 repo 都跑好幾次 git
fn matches(repository: &Path, name: &str, web: &str) -> Option<String> {
    let config = fs::read_to_string(repository.join(".git/config")).map(|text| text.to_lowercase());
    if config.is_ok_and(|text| !text.contains(&name.to_lowercase())) {
        return None;
    }
    remote_of(repository, web)
}

/// 匯入的 repo 裡是它的那一個；有好幾份時用 `origin` 就是它的，再不然第一個
fn locate(one: &Requested, repositories: &[PathBuf]) -> Option<PathBuf> {
    let web = one.address.web();
    let known = repositories.iter().filter_map(|path| Some((path, matches(path, one.address.name(), &web)?)));
    known.min_by_key(|(_, remote)| remote != "origin").map(|(path, _)| path.clone())
}

/// 匯入的 repo 用到的、可能是 GitLab 的主機。只讀設定檔：repo 很多時不必每個都跑 git
fn gitlab_hosts(repositories: &[PathBuf]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for repository in repositories {
        let config = fs::read_to_string(repository.join(".git/config")).unwrap_or_default();
        let addresses = config.lines().filter_map(|line| line.trim().strip_prefix("url")?.trim().strip_prefix('='));
        let hosts = addresses.filter_map(web_address).filter(|web| Forge::GitLab.serves(Some(web)));
        found.extend(hosts.filter_map(|web| web.split('/').nth(2).map(str::to_lowercase)));
    }
    // ssh 設定裡取的別名不是主機
    found.retain(|host| host.contains('.'));
    found
}

/// 問網站現在有哪些並記下來。問不到的那一台照舊：不知道有沒有，不是沒有。要連網，在背景執行緒叫
pub fn check(context: &Context) -> Outcome {
    for id in ["attention", PLUGIN] {
        plugins::require(context, id)?;
    }
    let repositories = worktree::all_repositories(context)?;
    let hosts =
        if context.enabled(plugins::host(Forge::GitLab)) { gitlab_hosts(&repositories) } else { BTreeSet::new() };
    let on_github = context.enabled(plugins::host(Forge::GitHub)).then(|| (Forge::GitHub, String::new()));
    let asked = on_github.into_iter().chain(hosts.into_iter().map(|host| (Forge::GitLab, host)));
    let (mut found, mut answered, mut failure) = (Vec::new(), Vec::new(), None);
    for (forge, host) in asked {
        match pull::requested(&context.local.home, forge, &host) {
            Ok(all) => {
                found.extend(all);
                answered.push((forge, host));
            }
            Err(problem) => failure = failure.or(Some(problem)),
        }
    }
    if answered.is_empty() {
        // 沒有一家可以問：匯入的 repo 都不在 GitLab，GitHub 又移除了
        return failure.map_or_else(
            || plugins::require(context, plugins::host(Forge::GitHub)),
            |reason| Err(Problem::Fatal(reason)),
        );
    }
    let known = found.into_iter().filter_map(|one| locate(&one, &repositories).map(|place| (one, place))).collect();
    let heard = |one: &Address| {
        answered.iter().any(|(forge, host)| *forge == one.forge && (*forge == Forge::GitHub || *host == one.host))
    };
    update(context, |saved| saved.merge(known, heard, Timestamp::now().as_second()))
}

/// 不必再 review 了：已經送出，或 MR 關閉了
pub fn settle(context: &Context, key: &str) -> Outcome {
    update(context, |saved| saved.settle(key, Timestamp::now().as_second()))
}

/// 送出了一張核可卡片；是 review、合併或關閉的話，那個 MR 不必再列。快取寫不了不影響已經送出的
pub fn sent(context: &Context, item: &Item) {
    let kinds = ["review", "submit-review", "approve", "request-changes", "merge", "pr-close", "mr-close"];
    let does = item.kind.split_once(':').is_some_and(|(_, kind)| kinds.contains(&kind));
    let Some(forge) = kind::forge(&item.kind).filter(|_| does) else {
        return;
    };
    let wording = &item.content;
    // 單獨一則行內留言不是 review
    if item.kind == "github:review" && wording.line.is_some() {
        return;
    }
    if !wording.repository.is_empty() {
        return drop(settle(context, &format!("{}{}{}", wording.repository, forge.sigil(), wording.target)));
    }
    // agent 提出的只有號碼，repo 看資料夾
    let here = |key: &str| {
        let Some((of, repository, number)) = address::split(key) else {
            return false;
        };
        of == forge
            && number == wording.target
            && remote_of(&item.directory, &format!("https://{repository}")).is_some()
    };
    let known = file::load::<Saved>(&path(context)).unwrap_or_default().requests;
    if let Some(key) = known.into_keys().find(|key| here(key)) {
        drop(settle(context, &key));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use am_forge::Forge;
    use am_forge::address::Address;
    use am_forge::pull::Requested;

    use super::Saved;

    fn asked(number: u64, updated: &str) -> (Requested, PathBuf) {
        let address = Address::parse(&format!("https://github.com/o/r/pull/{number}")).unwrap();
        let (url, title) = (address.to_string(), "Faster".to_owned());
        (Requested { address, url, title, updated: updated.to_owned() }, "/r".into())
    }

    fn listed(saved: &Saved) -> Vec<(&str, i64)> {
        saved.requests.iter().map(|(key, one)| (key.as_str(), one.since)).collect()
    }

    #[test]
    fn activity_is_not_a_new_request_but_coming_back_is() {
        let mut saved = Saved::default();
        saved.merge(vec![asked(7, "1970-01-01T00:01:00Z")], |_| true, 100);
        saved.merge(vec![asked(7, "1970-01-01T00:02:30Z")], |_| true, 200);
        assert_eq!(listed(&saved), [("github.com/o/r#7", 100)]);
        saved.merge(Vec::new(), |_| true, 300);
        assert_eq!(listed(&saved), []);
        saved.merge(vec![asked(7, "1970-01-01T00:05:30Z")], |_| true, 400);
        assert_eq!(listed(&saved), [("github.com/o/r#7", 400)]);
    }

    #[test]
    fn a_site_that_did_not_answer_keeps_what_was_known() {
        let mut saved = Saved::default();
        let mut other = asked(3, "1970-01-01T00:01:00Z");
        other.0.address = Address::parse("https://git.example.com/g/r/-/merge_requests/3").unwrap();
        saved.merge(vec![asked(7, "1970-01-01T00:01:00Z"), other], |_| true, 100);
        saved.merge(Vec::new(), |one| one.forge == Forge::GitHub, 200);
        assert_eq!(listed(&saved), [("git.example.com/g/r!3", 100)]);
    }

    #[test]
    fn a_reviewed_mr_stays_away_until_something_happens_on_it() {
        let mut saved = Saved::default();
        saved.merge(vec![asked(7, "1970-01-01T00:01:00Z"), asked(8, "1970-01-01T00:01:00Z")], |_| true, 100);
        saved.settle("github.com/o/r#7", 200);
        assert_eq!(listed(&saved), [("github.com/o/r#8", 100)]);
        // 網站的搜尋還沒更新
        saved.merge(vec![asked(7, "1970-01-01T00:01:00Z"), asked(8, "1970-01-01T00:01:00Z")], |_| true, 210);
        assert_eq!(listed(&saved), [("github.com/o/r#8", 100)]);
        // 還沒更新時剛好有人留言
        saved.merge(vec![asked(7, "1970-01-01T00:03:40Z")], |_| true, 240);
        assert_eq!(listed(&saved), []);
        // 又請了一次
        saved.merge(vec![asked(7, "1970-01-01T00:03:40Z")], |_| true, 400);
        assert_eq!(listed(&saved), [("github.com/o/r#7", 400)]);
    }
}
