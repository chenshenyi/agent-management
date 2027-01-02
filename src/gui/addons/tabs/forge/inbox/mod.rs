//! 通知匣分頁：GitHub 的未讀通知與 GitLab 的待辦，不跟著選到的 repo 變。點一則在中間欄打開，匯入的 repo 裡沒有的用瀏覽器。
//! 標成已讀先從清單拿掉再在背景送：一則要將近一秒，整組的會更久。沒送成的放回來。

mod rows;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use super::{Lookup, issue, mr, release};
use crate::actions::remote::hosting::Server;
use crate::actions::remote::inbox::{self, Sources};
use crate::actions::{Context, inspect};
use crate::gui::addons::tabs::directory;
use am_core::locale::tr;
use am_core::time::ago;
use am_core::{trf, trn};
use am_forge::inbox::{Kind, MOST, Notice};
use am_plugin::{Action, Confirm, Field, Jump, Method, Plugin, Query, Response};
use rows::{GROUP, NOTICE, group, listed, matches};

/// 搜尋框的代號
const FIND: &str = "find";
/// 確認過的那幾則
const AGREED: &str = "read-agreed";

/// 標成已讀的，視窗與背景送出的執行緒共用
#[derive(Debug, Default)]
struct Hands {
    /// 通知的代號 → 那時最近一次動靜。網站晚一點才反映，之後又有動靜的才再列
    read: HashMap<String, String>,
    /// 還有幾批在送
    sending: usize,
    /// 沒送成的原因
    problem: Option<String>,
}

type Sender = fn(&Context, &Notice) -> Result<(), String>;

#[derive(Debug)]
pub struct Inbox {
    context: Context,
    sources: Lookup<Sources, ()>,
    notices: Lookup<Vec<Notice>, Server>,
    hands: Arc<Mutex<Hands>>,
    /// 怎麼送出；測試換成假的
    sender: Sender,
    folded: BTreeSet<String>,
    text: String,
    /// 不列只是關注 repo 才收到的
    directed: bool,
    /// 確認框問的是哪幾則：答應的就是看到的那些，等的時候新來的不算
    asked: Vec<Notice>,
}

fn hold(hands: &Mutex<Hands>) -> MutexGuard<'_, Hands> {
    hands.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 一則一則送，第一個沒送成就停：多半是沒登入或連不上，後面的也一樣
fn send(hands: &Mutex<Hands>, all: &[Notice], read: impl Fn(&Notice) -> Result<(), String>) {
    let failed = all.iter().enumerate().find_map(|(at, one)| Some((at, read(one).err()?)));
    let mut held = hold(hands);
    if let Some((at, problem)) = failed {
        for one in all.iter().skip(at) {
            held.read.remove(&one.code());
        }
        held.problem = Some(trf!("Could not mark it as read: {problem}", problem));
    }
    held.sending = held.sending.saturating_sub(1);
}

impl Inbox {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            sources: Lookup::default(),
            notices: Lookup::default(),
            hands: Arc::default(),
            sender: inbox::read_one,
            folded: BTreeSet::new(),
            text: String::new(),
            directed: false,
            asked: Vec::new(),
        }
    }

    /// 該查的在背景查；正在送的時候不查，送完會自己重查
    fn look(&self, again: bool) {
        let scanned = self.context.clone();
        self.sources.refresh_live(&(), again, move || inbox::sources(&scanned).map_err(|problem| problem.to_string()));
        if hold(&self.hands).sending > 0 {
            return;
        }
        for server in self.sources.found(&()).unwrap_or_default().servers {
            let (context, asked) = (self.context.clone(), server.clone());
            self.notices.refresh(&server, again, move || inbox::list(&context, &asked));
        }
    }

    /// 還沒標成已讀的全部，最近的在前
    fn unread(&self) -> Vec<Notice> {
        let servers = self.sources.found(&()).unwrap_or_default().servers;
        let mut all: Vec<Notice> = servers.iter().filter_map(|one| self.notices.found(one)).flatten().collect();
        let hands = hold(&self.hands);
        all.retain(|one| hands.read.get(&one.code()) != Some(&one.at));
        all.sort_by(|one, other| other.at.cmp(&one.at));
        all
    }

    fn shown(&self, one: &Notice) -> bool {
        !(self.directed && one.only_watching()) && matches(one, &self.text)
    }

    fn mark(&self, all: Vec<Notice>) {
        if all.is_empty() {
            return;
        }
        {
            let mut hands = hold(&self.hands);
            hands.read.extend(all.iter().map(|one| (one.code(), one.at.clone())));
            hands.sending += 1;
            hands.problem = None;
        }
        let (hands, context, sender) = (Arc::clone(&self.hands), self.context.clone(), self.sender);
        drop(thread::spawn(move || send(&hands, &all, |one| sender(&context, one))));
    }

    /// 問要不要把 `all` 都標成已讀
    fn ask(&mut self, all: Vec<Notice>) -> Option<Confirm> {
        let count = all.len();
        self.asked = all;
        (count > 0).then(|| Confirm {
            title: tr("Mark as read").to_owned(),
            text: trn!(
                count,
                "{count} notification listed here is marked as read on the website. To-dos on GitLab are marked as done." |
                    "{count} notifications listed here are marked as read on the website. To-dos on GitLab are marked as done."
            ),
            label: tr("Mark as read").to_owned(),
            action: AGREED.to_owned(),
            safe: true,
            ..Confirm::default()
        })
    }

    fn act(&mut self, query: &Query, response: &mut Response) {
        let item = query.item.as_deref().unwrap_or_default();
        let all: Vec<Notice> = self.unread().into_iter().filter(|one| self.shown(one)).collect();
        let picked = || all.iter().find(|one| item.strip_prefix(NOTICE) == Some(one.code().as_str()));
        let grouped = item.strip_prefix(GROUP);
        match query.action.as_deref() {
            None => {
                if let Some(name) = grouped {
                    if !self.folded.remove(name) {
                        self.folded.insert(name.to_owned());
                    }
                } else if let Some(one) = picked() {
                    self.open(one, query, response);
                }
            }
            Some("web") => {
                let group = || all.iter().find(|one| grouped == Some(group(one).as_str())).map(Notice::web);
                if let Some(url) = picked().map(|one| one.url.clone()).or_else(group) {
                    browse(&url, response);
                }
            }
            Some("read") => match grouped {
                Some(name) => {
                    response.confirm = self.ask(all.into_iter().filter(|one| group(one) == name).collect());
                }
                None => self.mark(picked().cloned().into_iter().collect()),
            },
            Some("read-all") => response.confirm = self.ask(all),
            Some(AGREED) => {
                let agreed = mem::take(&mut self.asked);
                self.mark(agreed);
            }
            Some("everyone") => self.directed = false,
            Some("directed") => self.directed = true,
            Some("refresh") => hold(&self.hands).problem = None,
            Some(other) if other.ends_with(FIND) => self.text = query.input.clone().unwrap_or_default(),
            Some(_) => {}
        }
    }

    /// 在中間欄看：哪個資料夾的哪一頁。管它的 extension 關著、repo 沒有匯入的是 `None`
    fn page(&self, one: &Notice, here: &Path) -> Option<(PathBuf, Jump)> {
        let extension = match one.kind {
            Kind::Request => "mr",
            Kind::Issue => "issue",
            Kind::Release => "release",
            Kind::Commit | Kind::Pipeline | Kind::Discussion | Kind::Other => return None,
        };
        let sources = self.sources.found(&()).filter(|_| self.context.enabled(extension))?;
        let place = inbox::place(&sources, one, here)?;
        let page = match one.number() {
            Some(_) if one.kind == Kind::Request => mr::opens(one.url.split('#').next()?),
            Some(number) => issue::opens(number),
            None if one.kind == Kind::Release => release::opens(&inbox::release_tag(&self.context, one).ok()?),
            None => return None,
        };
        Some((place, page))
    }

    fn open(&self, one: &Notice, query: &Query, response: &mut Response) {
        let here = directory(query).unwrap_or_default();
        match self.page(one, &here) {
            Some((place, page)) => {
                response.page = Some(page);
                response.place = Some(place).filter(|place| *place != here);
            }
            None => browse(&one.url, response),
        }
    }

    /// 標題列與上面的篩選
    fn controls(&self, all: &[Notice], response: &mut Response) {
        response.fields = vec![Field::search(FIND, tr("Search by repo, title or reason"), &self.text)];
        // 都是找使用者的就不必分
        if self.directed || all.iter().any(Notice::only_watching) {
            let directed = all.iter().filter(|one| !one.only_watching()).count();
            let option = |id: &str, label: &str, count: usize, on| {
                let title = trf!("{label} {count}", label, count);
                Action { section: "who".to_owned(), ..Action::new(id, title).checked(on) }
            };
            response.filters = vec![
                option("everyone", tr("All"), all.len(), !self.directed),
                option("directed", tr("For you"), directed, self.directed),
            ];
        }
        response.corner = vec![Action::new("refresh", tr("Refresh")).icon("refresh")];
        response.more = vec![Action::new("read-all", tr("Mark all of them as read…")).disabled(all.is_empty())];
    }
}

fn browse(url: &str, response: &mut Response) {
    if let Err(problem) = inspect::open_url(url) {
        response.message = problem.to_string();
    }
}

impl Plugin for Inbox {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let mut response = Response::default();
        self.act(query, &mut response);
        self.look(query.action.as_deref() == Some("refresh"));
        let (finding, sources) = self.sources.known(&());
        let servers = match sources {
            Some(Ok(sources)) => sources.servers,
            Some(Err(problem)) => {
                response.lines.push(problem);
                return Ok(response);
            }
            None => Vec::new(),
        };
        let all = self.unread();
        let (mut problems, mut loading, mut answered) = (Vec::new(), finding, false);
        for server in &servers {
            let (busy, found) = self.notices.known(server);
            loading |= busy;
            answered |= matches!(found, Some(Ok(_)));
            if found.as_ref().is_some_and(|found| found.as_ref().is_ok_and(|one| one.len() >= MOST)) {
                response.lines.push(trf!(
                    "Only the latest {count} on {host} are listed",
                    count = MOST,
                    host = server.host
                ));
            }
            let failed = found.and_then(Result::err).or_else(|| self.notices.problem(server));
            problems.extend(failed.map(|problem| (server.clone(), problem)));
        }
        let (sending, problem) = {
            let hands = hold(&self.hands);
            (hands.sending > 0, hands.problem.clone())
        };
        response.lines.extend(problem);
        response.lines.extend(inbox::unanswered(problems, answered));
        self.controls(&all, &mut response);
        let shown: Vec<&Notice> = all.iter().filter(|one| self.shown(one)).collect();
        if shown.is_empty() && answered {
            let nothing = if all.is_empty() { tr("Nothing unread") } else { tr("Nothing matches.") };
            response.lines.push(nothing.to_owned());
        }
        response.rows = listed(&shown, &self.folded, servers.len() > 1);
        response.summary = servers.iter().filter_map(|one| self.notices.seen(one)).min().map_or_default(ago);
        if loading && !answered {
            response.lines.push(tr("Loading…").to_owned());
        }
        response.pending = loading || sending;
        Ok(response)
    }
}
