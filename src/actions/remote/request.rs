//! 把一個 GitHub 的 MR 抓到本機：查它是什麼、抓兩邊的 commit、合成一個可以看的 commit。不動使用者的分支與檔案。

use std::path::Path;
use std::thread;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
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

/// `which` 是號碼、網址或分支名稱。要連網，在背景執行緒叫
pub fn fetch(top: &Path, which: &str) -> Outcome<Fetched> {
    let failed = |reason: String| Problem::Fatal(trf!("Could not fetch the MR: {reason}", reason));
    let pull = pull::view(top, which).map_err(failed)?;
    let key = pull.address.to_string();
    let source = request::source(top, &pull.address.web());
    let (talk, fetched) = thread::scope(|scope| {
        let talk = scope.spawn(|| pull::talk(top, &pull.address));
        let head = request::fetch_head(top, &source, &key, pull.address.number);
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
