//! 通知匣：匯入的 repo 用到的每一台主機上，等使用者看的通知，不分 repo。視窗的通知匣分頁與命令列 `inbox` 共用。
//! 都要連網，在背景執行緒叫。

use std::path::{Path, PathBuf};

use super::hosting::{self, Server, imported};
use crate::actions::{Context, plugins, worktree};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::inbox::{self, Kind, Notice};
use am_git::request::remote_of;

/// 有通知的是哪幾台主機，與在本機找 repo 用的清單
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub servers: Vec<Server>,
    pub repositories: Vec<PathBuf>,
}

/// 掃描匯入的資料夾看有哪幾台，不連網
///
/// # Errors
///
/// 讀不到工作區；一台都沒有時說明原因。
pub fn sources(context: &Context) -> Outcome<Sources> {
    let repositories = worktree::all_repositories(context)?;
    let servers = hosting::servers(context, &repositories);
    if servers.is_empty() {
        // 有 repo 在那一家，只是它的 extension 移除了
        let addresses = imported::hosts(&repositories).into_iter().map(|host| format!("https://{host}"));
        for address in addresses {
            let served = [Forge::GitHub, Forge::GitLab].into_iter().find(|one| one.serves(Some(&address)));
            served.map_or(Ok(()), |one| plugins::require(context, plugins::host(one)))?;
        }
        return Err(Problem::Refused(tr("None of your repos is on GitHub or GitLab").to_owned()));
    }
    Ok(Sources { servers, repositories })
}

/// 一台主機上的
pub fn list(context: &Context, server: &Server) -> Result<Vec<Notice>, String> {
    inbox::list(&context.local.home, server.forge, &server.host)
}

/// 問不到的原因，寫明是哪一台；只是猜的那一台、別台又答了就不說
pub fn unanswered(problems: Vec<(Server, String)>, answered: bool) -> Vec<String> {
    let told = problems.into_iter().filter(|(server, _)| !server.guessed || !answered);
    told.map(|(server, problem)| format!("{}: {problem}", server.host)).collect()
}

/// 全部主機的放在一起，最近的在前；另外給問不到的原因
pub fn everything(context: &Context) -> Outcome<(Vec<Notice>, Vec<String>)> {
    let (mut found, mut problems, mut answered) = (Vec::new(), Vec::new(), false);
    for server in sources(context)?.servers {
        match list(context, &server) {
            Ok(all) => {
                found.extend(all);
                answered = true;
            }
            Err(problem) => problems.push((server, problem)),
        }
    }
    found.sort_by(|one: &Notice, other| other.at.cmp(&one.at));
    Ok((found, unanswered(problems, answered)))
}

/// 照代號（`github.com:123`）標成已讀；有一個不對就全部不送
pub fn read(context: &Context, codes: &[String]) -> Outcome {
    let servers = sources(context)?.servers;
    let find = |code: &String| {
        let (host, id) = code.rsplit_once(':')?;
        servers.iter().find(|one| one.host == host).map(|server| (server, id.to_owned()))
    };
    let wanted = codes.iter().map(|code| {
        let numbered = |(_, id): &(&Server, String)| !id.is_empty() && id.bytes().all(|one| one.is_ascii_digit());
        find(code).filter(numbered).ok_or_else(|| Problem::Refused(trf!("There is no notification {code}", code)))
    });
    for (server, id) in wanted.collect::<Outcome<Vec<_>>>()? {
        inbox::read(&context.local.home, server.forge, &server.host, &id).map_err(Problem::Fatal)?;
    }
    Ok(())
}

/// 標一則已讀
pub fn read_one(context: &Context, one: &Notice) -> Result<(), String> {
    inbox::read(&context.local.home, one.forge, &one.host, &one.id)
}

/// 在哪個資料夾看得到它：已經在那個 repo 裡（`here`）就不換。匯入的 repo 裡沒有是 `None`
pub fn place(sources: &Sources, one: &Notice, here: &Path) -> Option<PathBuf> {
    let web = one.web();
    if web.is_empty() {
        return None;
    }
    // MR 的頁認得完整的網址，fork 也看得到原本那個 repo 的；issue、release 的頁只看資料夾自己的 repo
    if one.kind == Kind::Request {
        let stays = remote_of(here, &web).map(|_| here.to_path_buf());
        return stays.or_else(|| imported::locate(&web, &sources.repositories));
    }
    if imported::is_home(&web, here) { Some(here.to_path_buf()) } else { imported::home(&web, &sources.repositories) }
}

/// release 的標籤，要多問網站一次
pub fn release_tag(context: &Context, one: &Notice) -> Result<String, String> {
    inbox::release_tag(&context.local.home, one)
}

#[cfg(test)]
mod tests {
    use super::{Forge, Server, unanswered};

    #[test]
    fn a_guessed_server_only_complains_when_nobody_answered() {
        let server = |host: &str, guessed| Server { forge: Forge::GitHub, host: host.to_owned(), guessed };
        let problems =
            || vec![(server("a.example", true), "x".to_owned()), (server("github.com", false), "y".to_owned())];
        assert_eq!(unanswered(problems(), true), ["github.com: y"]);
        assert_eq!(unanswered(problems(), false), ["a.example: x", "github.com: y"]);
    }
}
