//! 內建的「改動」分頁：session 的每一回合，與在這個資料夾打開著的 MR，各自交內容，同時有好幾個時上面一排切換。
//! 哪一邊的 plugin 移除了，另一邊照常。

mod request;
mod turns;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::remote::review;
use am_core::locale::tr;
use am_plugin::{Action, Method, Plugin, Query, Response};
use request::Requests;
use turns::Turns;

const INTERVAL: Duration = Duration::from_secs(5);

/// 換成看哪一個；空的是每一回合，其他是 MR 的名稱
const SOURCE: &str = "source:";
/// 換過去並在中間欄打開整個 MR 的改動
pub const OPEN: &str = "open:";
/// 換過去並打開送出 review 的表單
pub const SUBMIT: &str = "review:";

pub struct Changes {
    context: Context,
    turns: Turns,
    requests: Requests,
    /// 每個 checkout 上次看的是哪一個
    chosen: HashMap<PathBuf, String>,
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

impl Changes {
    pub fn new(context: Context) -> Self {
        Self {
            turns: Turns::new(context.clone()),
            requests: Requests::new(context.clone()),
            context,
            chosen: HashMap::new(),
        }
    }
}

impl Plugin for Changes {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        self.context.refresh();
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        let place = target.top.clone().unwrap_or(directory);
        let mut query = query.clone();
        let action = query.action.clone().unwrap_or_default();
        let switched = [SOURCE, OPEN, SUBMIT].into_iter().find_map(|verb| Some((verb, action.strip_prefix(verb)?)));
        if let Some((_, wanted)) = switched {
            self.chosen.insert(place.clone(), wanted.to_owned());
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
        let mut found = match current {
            Some((key, one)) => self.requests.answer(&target, (key, one), &query, switched.map(|(verb, _)| verb)),
            None if turns => self.turns.call(method, &query)?,
            None => Response {
                lines: vec![tr("Select a session to see its snapshots, or open an MR from the GitHub tab.").to_owned()],
                ..Response::default()
            },
        };
        if opened.len() + usize::from(turns) > 1 {
            let shown = current.map_or("", |(key, _)| key.as_str());
            let entry = |key: &str, title: &str| Action {
                checked: key == shown,
                ..button(&format!("{SOURCE}{key}"), title, "")
            };
            let requests = opened.iter().map(|(key, one)| entry(key, one.version(key).reference()));
            found.toggles = turns.then(|| entry("", tr("Session"))).into_iter().chain(requests).collect();
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests;
