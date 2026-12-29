//! 把一個 MR 抓到本機：查它是什麼、抓兩邊的 commit、合成一個可以看的 commit。不動使用者的分支與檔案。

use std::path::Path;
use std::thread;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_forge::board::feedback::Comment;
use am_forge::pull::{self, Pull};
use am_git::request::{self, Version};

#[derive(Debug)]
pub struct Fetched {
    pub pull: Pull,
    pub version: Version,
    /// 還沒解決的留言
    pub comments: Vec<Comment>,
    pub mine: bool,
}

/// 要合併進的那一邊：開著的用分支現在的樣子；分支刪掉了，或已經合併、關閉的，用網站記得的 commit
fn fetch_base(top: &Path, source: &str, key: &str, pull: &Pull) -> Result<(), String> {
    let mut wanted = [pull.base.as_str(), pull.base_commit.as_str()];
    if !pull.state.is_open() {
        wanted.reverse();
    }
    let mut failure = String::new();
    for one in wanted.into_iter().filter(|one| !one.is_empty()) {
        match am_forge::execute(request::fetch_base(top, source, key, one), None) {
            Ok(_) => return Ok(()),
            Err(reason) => failure = reason,
        }
    }
    Err(failure)
}

/// 查 `which`（號碼、網址或分支名稱）；網址看得出是哪一家，其他的在 `forges` 裡一家一家試
fn look(top: &Path, forges: &[Forge], which: &str) -> Result<Pull, String> {
    let named = Address::parse(which).map(|one| one.forge);
    let mut reason = tr("This repo is not on a site whose MRs can be reviewed here").to_owned();
    for &forge in forges.iter().filter(|&&forge| named.is_none_or(|named| named == forge)) {
        match pull::view(top, forge, which) {
            Ok(found) => return Ok(found),
            Err(problem) => reason = problem,
        }
    }
    Err(reason)
}

/// `forges` 是這個 repo 可能在的那幾家。要連網，在背景執行緒叫
pub fn fetch(top: &Path, forges: &[Forge], which: &str) -> Outcome<Fetched> {
    let failed = |reason: String| Problem::Fatal(trf!("Could not fetch the MR: {reason}", reason));
    let pull = look(top, forges, which).map_err(failed)?;
    let key = pull.address.to_string();
    let source = request::source(top, &pull.address.web());
    let (talk, fetched) = thread::scope(|scope| {
        let talk = scope.spawn(|| pull::talk(top, &pull));
        let head = request::fetch_head(top, &source, &key, &pull.address.head());
        let fetched = am_forge::execute(head, None).and_then(|_| fetch_base(top, &source, &key, &pull));
        (talk.join(), fetched)
    });
    fetched.map_err(failed)?;
    let (comments, mine) =
        talk.unwrap_or_else(|_panic| Err(tr("Could not read the comments").to_owned())).map_err(failed)?;
    let message = format!("{}\n\n{}", pull.title, pull.body.replace('\r', ""));
    let version = request::compose(top, &key, &pull.author, message.trim())?;
    Ok(Fetched { pull, version, comments, mine })
}
