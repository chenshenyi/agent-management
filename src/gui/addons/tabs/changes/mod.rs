//! 內建的「改動」分頁：session 的每一回合，與在這個資料夾打開著的 MR，各自交內容，同時有好幾個時上面一排切換。
//! 哪一邊的 plugin 移除了，另一邊照常。

pub(super) mod listing;
mod request;
mod turns;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::remote::review;
use crate::gui::addons::tabs::directory;
use crate::gui::addons::tabs::stored::Stored;
use am_core::locale::tr;
use am_plugin::{Action, Method, Plugin, Query, Response};
use listing::{Shape, fold};
use request::Requests;
use serde::{Deserialize, Serialize};
use turns::Turns;

/// 換成看哪一個；空的是每一回合，其他是 MR 的名稱
const SOURCE: &str = "source:";
/// 換過去並在中間欄打開整個 MR 的改動
pub const OPEN: &str = "open:";
/// 換過去並打開送出 review 的表單
pub const SUBMIT: &str = "review:";

const FILE: &str = "changes-tab.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// 檔案照資料夾列成樹
    tree: bool,
}

pub struct Changes {
    context: Context,
    turns: Turns,
    requests: Requests,
    /// 每個 checkout 上次看的是哪一個
    chosen: HashMap<PathBuf, String>,
    saved: Stored<Saved>,
    /// 收合中的資料夾列（不存）
    closed: BTreeSet<String>,
}

impl Changes {
    pub fn new(context: Context) -> Self {
        Self {
            turns: Turns::new(context.clone()),
            requests: Requests::new(context.clone()),
            saved: Stored::open(context.local.state().join(FILE)),
            context,
            chosen: HashMap::new(),
            closed: BTreeSet::new(),
        }
    }

    /// 怎麼列檔案：平行或樹狀、收合資料夾。回合與 MR 共用；是這裡的事就回傳 `true`
    fn arrange(&mut self, query: &Query) -> bool {
        match query.action.as_deref() {
            None => return fold(&mut self.closed, query.item.as_deref().unwrap_or_default()),
            Some("tree") => self.saved.tree = !self.saved.tree,
            Some("view:tree") => self.saved.tree = true,
            Some("view:list") => self.saved.tree = false,
            Some(_) => return false,
        }
        self.saved.save();
        true
    }
}

impl Plugin for Changes {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        self.context.refresh();
        let directory = directory(query)?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        let place = target.top.clone().unwrap_or(directory);
        let mut query = query.clone();
        let action = query.action.clone().unwrap_or_default();
        let switched = [SOURCE, OPEN, SUBMIT].into_iter().find_map(|verb| Some((verb, action.strip_prefix(verb)?)));
        if let Some((_, wanted)) = switched {
            self.chosen.insert(place.clone(), wanted.to_owned());
        }
        if self.arrange(&query) || switched.is_some() {
            query.action = None;
            query.item = None;
        }
        let opened = if self.context.enabled(review::PLUGIN) {
            review::list(&self.context, &target).map_err(|problem| problem.to_string())?
        } else {
            Vec::new()
        };
        let turns = self.context.enabled("snapshots") && query.session.is_some();
        let chosen = self.chosen.get(&place).map(String::as_str);
        let known = opened.iter().find(|(key, _)| Some(key.as_str()) == chosen);
        // 沒選過、選的已經關掉：有 session 看回合，不然看第一個 MR
        let current = known.or_else(|| opened.first().filter(|_| !turns));
        let shape = Shape { tree: self.saved.tree, closed: &self.closed, depth: 0 };
        let mut found = match current {
            Some((key, one)) => {
                self.requests.answer(&target, (key, one), &query, (switched.map(|(verb, _)| verb), shape))
            }
            None if turns => self.turns.answer(&query, shape)?,
            None => Response {
                lines: vec![tr("Select a session to see its snapshots, or open an MR from the GitHub tab.").to_owned()],
                ..Response::default()
            },
        };
        if opened.len() + usize::from(turns) > 1 {
            let shown = current.map_or("", |(key, _)| key.as_str());
            let entry = |key: &str, title: &str| Action::new(format!("{SOURCE}{key}"), title).checked(key == shown);
            let requests = opened.iter().map(|(key, one)| entry(key, one.version(key).reference()));
            found.toggles = turns.then(|| entry("", tr("Session"))).into_iter().chain(requests).collect();
        }
        if current.is_some() || turns {
            let title = if self.saved.tree { tr("Show as list") } else { tr("Show as tree") };
            found.more.insert(0, Action::new("tree", title));
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests;
