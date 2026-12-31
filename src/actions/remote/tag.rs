//! 標籤：建立、刪除與推送。推送跟推分支一樣用使用者自己的 git 登入，連網的在背景執行緒叫。

use crate::actions::inspect::Target;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::tags;

/// `commit` 省略是目前的；`push` 是順便推上 remote
pub fn create(target: &Target, name: &str, commit: Option<&str>, message: &str, push: bool) -> Outcome<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Problem::Refused(tr("Give the tag a name first").to_owned()));
    }
    tags::create(target.repository()?, name, commit, message)?;
    if !push {
        return Ok(trf!("Created the tag {name}", name));
    }
    // 建好了但推不上去：說清楚做到哪裡
    self::push(target, name).map(|_said| trf!("Created the tag {name} and pushed it", name)).map_err(|problem| {
        Problem::Fatal(trf!("Created the tag {name} here, but it was not pushed: {problem}", name, problem))
    })
}

pub fn push(target: &Target, name: &str) -> Outcome<String> {
    am_forge::execute(tags::push(target.repository()?, name)?, None)
        .map_err(|reason| Problem::Fatal(trf!("Could not push: {reason}", reason)))?;
    Ok(trf!("Pushed {branch}", branch = name))
}

/// 只刪本機的
pub fn delete(target: &Target, name: &str) -> Outcome<String> {
    let was = tags::delete(target.repository()?, name)?;
    Ok(trf!("Deleted the tag {name}; it was {short}", name, short = was.get(..10).unwrap_or(&was)))
}

/// 只刪 remote 上的
pub fn delete_remote(target: &Target, name: &str) -> Outcome<String> {
    am_forge::execute(tags::delete_remote(target.repository()?, name)?, None)
        .map_err(|reason| Problem::Fatal(trf!("Could not delete it on the remote: {reason}", reason)))?;
    Ok(trf!("Deleted the tag {name} on the remote", name))
}

/// remote 上的標籤
pub fn remote(target: &Target) -> Outcome<Vec<String>> {
    let said = am_forge::execute(tags::ask_remote(target.repository()?)?, None).map_err(Problem::Fatal)?;
    Ok(tags::remote_names(&said))
}
