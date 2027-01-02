//! 一個 repo 的 MR、issue、pipeline 要問哪一家。
//! 通常看 remote 就知道；自架的主機名稱看不出來時兩家都有可能，使用者選過的照主機記著。

pub mod imported;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::actions::Context;
use crate::actions::plugins::{self, host};
use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_git::remote;

/// 主機 → 使用者選的那一家
type Chosen = BTreeMap<String, Forge>;

fn record(context: &Context) -> PathBuf {
    context.local.state().join("hosting.json")
}

/// remote 的主機
fn server(top: &Path) -> Option<String> {
    let address = remote::web_url(top).ok().flatten()?;
    address.split('/').nth(2).map(str::to_owned)
}

/// 可能在哪幾家，移除了的不算。沒有的時候說明原因
///
/// # Errors
///
/// remote 不在這兩家，或那一家的 extension 移除了。
pub fn candidates(context: &Context, top: &Path) -> Outcome<Vec<Forge>> {
    am_forge::set_gitlab_hosts(&context.config.gitlab.hosts);
    let found = am_forge::hosts(top);
    let used: Vec<Forge> = found.iter().copied().filter(|one| context.enabled(host(*one))).collect();
    match (used.is_empty(), found.first()) {
        (false, _) => Ok(used),
        (true, Some(one)) => plugins::require(context, host(*one)).map(|()| used),
        (true, None) => Err(Problem::Refused(tr("This repo is not on GitHub or GitLab").to_owned())),
    }
}

/// 要問的那一家：只有一家可能就是它，不然照選過的，沒選過先問第一個
///
/// # Errors
///
/// 同 [`candidates`]。
pub fn forge(context: &Context, top: &Path) -> Outcome<Forge> {
    let found = candidates(context, top)?;
    let known: Chosen = if found.len() > 1 { file::load(&record(context)).unwrap_or_default() } else { Chosen::new() };
    let chosen = server(top).and_then(|one| known.get(&one).copied()).filter(|one| found.contains(one));
    chosen
        .or_else(|| found.first().copied())
        .ok_or_else(|| Problem::Refused(tr("This repo is not on GitHub or GitLab").to_owned()))
}

/// 要問的一台主機
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Server {
    pub forge: Forge,
    pub host: String,
    /// 主機名稱看不出是哪一家，使用者也沒選過：問不到不一定是錯
    pub guessed: bool,
}

/// `repositories` 在哪幾台主機上，一台一個；移除了的那一家不算。看不出來又沒選過的先當作第一家，跟 [`forge`] 一樣
pub fn servers(context: &Context, repositories: &[PathBuf]) -> Vec<Server> {
    am_forge::set_gitlab_hosts(&context.config.gitlab.hosts);
    let known: Chosen = file::load(&record(context)).unwrap_or_default();
    let server = |host: String| {
        let address = format!("https://{host}");
        let usable = |one: &Forge| one.serves(Some(&address)) && context.enabled(plugins::host(*one));
        let found: Vec<Forge> = [Forge::GitHub, Forge::GitLab].into_iter().filter(usable).collect();
        let chosen = known.get(&host).copied().filter(|one| found.contains(one));
        let forge = chosen.or_else(|| found.first().copied())?;
        Some(Server { forge, guessed: found.len() > 1 && chosen.is_none(), host })
    };
    imported::hosts(repositories).into_iter().filter_map(server).collect()
}

/// 記下這台主機是哪一家
///
/// # Errors
///
/// 沒有 remote，或寫不進去。
pub fn choose(context: &Context, top: &Path, forge: Forge) -> Outcome {
    let server = server(top).ok_or_else(|| Problem::Refused(tr("This folder has no known git remote").to_owned()))?;
    let path = record(context);
    let mut known: Chosen = file::load(&path).unwrap_or_default();
    known.insert(server, forge);
    file::write(&path, &known)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;
    use std::slice;

    use super::{Server, candidates, choose, forge, servers};
    use crate::actions::Context;
    use am_forge::Forge;

    fn git(top: &Path, arguments: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(top).args(arguments).status().unwrap().success(), "{arguments:?}");
    }

    #[test]
    fn a_server_that_could_be_either_is_asked_as_chosen() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let top = root.path().join("repo");
        fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "--quiet"]);
        assert!(forge(&context, &top).is_err(), "no remote");
        git(&top, &["remote", "add", "origin", "https://code.example.com/o/r.git"]);
        assert_eq!(candidates(&context, &top).unwrap(), [Forge::GitHub, Forge::GitLab]);
        assert_eq!(forge(&context, &top).unwrap(), Forge::GitHub);
        let server = |forge, guessed| [Server { forge, host: "code.example.com".to_owned(), guessed }];
        assert_eq!(servers(&context, slice::from_ref(&top)), server(Forge::GitHub, true));
        choose(&context, &top, Forge::GitLab).unwrap();
        assert_eq!(forge(&context, &top).unwrap(), Forge::GitLab);
        assert_eq!(servers(&context, slice::from_ref(&top)), server(Forge::GitLab, false));
        // 看得出是哪一家的不理會選過的
        git(&top, &["remote", "set-url", "origin", "https://github.com/o/r.git"]);
        assert_eq!(forge(&context, &top).unwrap(), Forge::GitHub);
    }
}
