//! 里程碑分頁：開啟中與已關閉的里程碑、到期日與進度，底下的 issue 與 MR；新增、關閉、重開。改網站的先問使用者。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use jiff::ZonedDateTime;

use super::send::{Done, Sender};
use super::{Lookup, issue, mr, place, sites};
use crate::actions::Context;
use crate::actions::inspect;
use crate::actions::remote::{review as reviews, tracker::Change};
use am_core::locale::{tr, tr_in};
use am_core::trf;
use am_forge::Forge;
use am_forge::tracker::milestone::{self, Item, Milestone};
use am_plugin::{Action, Field, Jump, Method, Plugin, Query, Response, TabRow};

/// 列的代號開頭：里程碑後面是號碼，issue 是 `號碼:網址`，MR 是網址
const MILESTONE: &str = "milestone:";
const ISSUE: &str = "item:";
const REQUEST: &str = "request:";

/// 正在寫的新里程碑
#[derive(Debug, Default, Clone)]
struct Draft {
    title: String,
    due: String,
    description: String,
}

#[derive(Debug)]
pub struct Milestones {
    context: Context,
    lists: Lookup<Vec<Milestone>>,
    items: Lookup<Vec<Item>>,
    sender: Sender,
    directory: PathBuf,
    closed: bool,
    open: BTreeSet<u64>,
    draft: Option<Draft>,
}

fn listing_key(top: &Path, forge: Forge, closed: bool) -> (PathBuf, Forge, String) {
    (top.to_path_buf(), forge, if closed { "closed" } else { "open" }.to_owned())
}

/// 開啟中而且到期日已經過了
fn overdue(one: &Milestone, today: &str) -> bool {
    // 兩邊都是 `YYYY-MM-DD`，照字比就是照日期比
    one.open && !one.due.is_empty() && one.due.as_str() < today
}

fn heading(one: &Milestone, today: &str, expanded: bool) -> TabRow {
    let progress = one.progress.map(|(closed, total)| trf!("{closed}/{total} closed", closed, total));
    let turn = if one.open {
        Action::new("close", tr("Close milestone"))
    } else {
        Action::new("reopen", tr("Reopen milestone"))
    };
    let facts = [Some(one.due.clone()).filter(|due| !due.is_empty()), progress];
    TabRow {
        id: format!("{MILESTONE}{}", one.number),
        text: one.title.clone(),
        detail: facts.into_iter().flatten().collect::<Vec<_>>().join(" · "),
        detail_tone: if overdue(one, today) { "danger" } else { "" }.to_owned(),
        expanded: Some(expanded),
        menu: vec![Action::new("web", tr("Open on the web")), turn],
        ..TabRow::default()
    }
}

fn child(one: &Item) -> TabRow {
    let (id, kind, mark) = if one.request {
        (format!("{REQUEST}{}", one.url), "mr", "MR")
    } else {
        (format!("{ISSUE}{}:{}", one.number, one.url), "issue", "")
    };
    let sigil = if one.request && one.url.contains("/merge_requests/") { "!" } else { "#" };
    let state = if one.open { "" } else { tr("Closed") };
    TabRow {
        id,
        text: format!("{sigil}{} {}", one.number, one.title),
        detail: [mark, state].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
        depth: 1,
        leaf: true,
        menu: vec![Action::new("web", tr("Open on the web"))],
        refer: format!("{kind}:{}", one.url),
        ..TabRow::default()
    }
}

/// 子列代號裡的網址
fn url_of(row: &str) -> Option<&str> {
    row.strip_prefix(REQUEST).or_else(|| row.strip_prefix(ISSUE)?.split_once(':').map(|(_, url)| url))
}

impl Milestones {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            lists: Lookup::default(),
            items: Lookup::default(),
            sender: Sender::default(),
            directory: PathBuf::new(),
            closed: false,
            open: BTreeSet::new(),
            draft: None,
        }
    }

    fn found(&self, top: &Path, forge: Forge, number: u64) -> Option<Milestone> {
        let lists = [false, true].into_iter().filter_map(|closed| self.lists.found(&listing_key(top, forge, closed)));
        lists.flatten().find(|one| one.number == number)
    }

    /// 要送的先寫進確認框
    fn confirm(&mut self, (top, forge): (&Path, Forge), action: &str, number: Option<u64>, response: &mut Response) {
        if action == "create" {
            let Some(Draft { title, due, description }) = self.draft.clone() else {
                return;
            };
            let due = due.trim().to_owned();
            if title.trim().is_empty() {
                tr("A milestone needs a title").clone_into(&mut response.message);
                return;
            }
            let mut lines = vec![title.clone()];
            lines.extend((!due.is_empty()).then(|| trf!("due {date}", date = due)));
            lines.extend((!description.is_empty()).then(|| format!("\n{description}")));
            let asked = trf!("Create a milestone on {name}?", name = forge.name());
            let change = Change::NewMilestone { title, description, due };
            let wording = (asked, lines.join("\n"), tr("Create milestone"));
            response.confirm = Some(self.sender.ask((top, forge), change, wording));
            return;
        }
        let Some(one) = number.and_then(|number| self.found(top, forge, number)) else {
            return;
        };
        let (id, title) = (one.number, one.title.clone());
        let (change, asked, label) = if action == "close" {
            let asked = trf!("Close milestone “{title}”?", title);
            (Change::CloseMilestone { number: id, title: title.clone() }, asked, tr("Close milestone"))
        } else {
            let asked = trf!("Reopen milestone “{title}”?", title);
            (Change::ReopenMilestone { number: id, title: title.clone() }, asked, tr("Reopen milestone"))
        };
        response.confirm = Some(self.sender.ask((top, forge), change, (asked, format!("{title}\n{}", one.url), label)));
    }

    /// 打開一個 issue 或 MR：它的分頁在的話交給它看，不然用瀏覽器
    fn view(&self, row: &str, response: &mut Response) {
        let number = row.strip_prefix(ISSUE).and_then(|one| one.split_once(':')).map(|(number, _)| number);
        let request =
            row.strip_prefix(REQUEST).filter(|_| ["mr", reviews::PLUGIN].iter().all(|one| self.context.enabled(one)));
        if let Some(url) = request {
            response.jump = Some(Jump { tab: "mr".to_owned(), action: format!("{}{url}", mr::SHOW) });
            return;
        }
        match number {
            Some(number) if self.context.enabled("issue") => {
                response.jump = Some(Jump { tab: "issue".to_owned(), action: format!("{}{number}", issue::SHOW) });
            }
            _ => browse(url_of(row), response),
        }
    }

    fn set(&mut self, field: &str, text: String) {
        if let Some(draft) = &mut self.draft {
            match field {
                "title" => draft.title = text,
                "due" => draft.due = text,
                "description" => draft.description = text,
                _ => {}
            }
        }
    }

    fn act(&mut self, (top, forge): (&Path, Forge), query: &Query, response: &mut Response) {
        let item = query.item.as_deref().unwrap_or_default();
        let number: Option<u64> = item.strip_prefix(MILESTONE).and_then(|one| one.parse().ok());
        let input = query.input.clone().unwrap_or_default();
        match query.action.as_deref() {
            None => match number {
                Some(number) if !self.open.remove(&number) => {
                    self.open.insert(number);
                    self.look_up(top, forge, number, true);
                }
                None if !item.is_empty() => self.view(item, response),
                Some(_) | None => {}
            },
            Some("web") => {
                let url = number.and_then(|number| self.found(top, forge, number)).map(|one| one.url);
                browse(url.as_deref().or_else(|| url_of(item)), response);
            }
            Some("filter:open") => self.closed = false,
            Some("filter:closed") => self.closed = true,
            Some("new") => self.draft = Some(Draft::default()),
            Some("cancel") => self.draft = None,
            Some(action @ ("close" | "reopen" | "create")) => self.confirm((top, forge), action, number, response),
            Some("send") => {
                let lists = self.lists.clone();
                let keys = [false, true].map(|closed| listing_key(top, forge, closed));
                self.sender.agree(&self.context, item, move || {
                    for key in &keys {
                        lists.outdated(key);
                    }
                });
            }
            Some(other) => {
                if let Some(field) = other.strip_prefix("set:") {
                    self.set(field, input);
                } else if let Some(field) = other.strip_prefix("submit:") {
                    self.set(field, input);
                    self.confirm((top, forge), "create", None, response);
                }
            }
        }
    }

    fn look_up(&self, top: &Path, forge: Forge, number: u64, again: bool) {
        let place = top.to_path_buf();
        let key = (top.to_path_buf(), forge, number.to_string());
        self.items.refresh(&key, again, move || milestone::items(&place, forge, number));
    }

    /// 各個里程碑與展開的底下那些；回傳還有沒有在查的
    fn rows(&self, (top, forge): (&Path, Forge), all: &[Milestone], again: bool, today: &str) -> (Vec<TabRow>, bool) {
        let mut rows = Vec::new();
        let mut pending = false;
        for one in all {
            let expanded = self.open.contains(&one.number);
            rows.push(heading(one, today, expanded));
            if !expanded {
                continue;
            }
            self.look_up(top, forge, one.number, again);
            let (loading, found) = self.items.known(&(top.to_path_buf(), forge, one.number.to_string()));
            pending |= loading;
            match found {
                Some(Ok(items)) if items.is_empty() => rows.push(TabRow::note(tr("Nothing in this milestone"))),
                Some(Ok(items)) => rows.extend(items.iter().map(child)),
                Some(Err(problem)) => rows.push(TabRow::note(problem)),
                None => rows.push(TabRow::note(tr("Loading…"))),
            }
        }
        (rows, pending)
    }

    fn form(&self, response: &mut Response) {
        let Some(draft) = &self.draft else {
            return;
        };
        let description = Field::text("description", tr("Description (optional)"), &draft.description);
        response.fields = vec![
            Field::text("title", tr("Title"), &draft.title),
            Field::text("due", tr("Due date as YYYY-MM-DD (optional)"), &draft.due),
            Field { multiline: true, ..description },
        ];
        response.commands = vec![Action::new("create", tr("Create milestone")), Action::new("cancel", tr("Cancel"))];
    }

    /// 送出去做完了：成功就收掉表單
    fn settle(&mut self, top: &Path, done: Done) -> String {
        if done.problem.is_none() && done.directory == top && matches!(done.sent, Some(Change::NewMilestone { .. })) {
            self.draft = None;
        }
        done.problem.unwrap_or_default()
    }
}

fn browse(url: Option<&str>, response: &mut Response) {
    let web = url.filter(|url| url.starts_with("https://") || url.starts_with("http://"));
    if let Some(Err(problem)) = web.map(inspect::open_url) {
        response.message = problem.to_string();
    }
}

impl Plugin for Milestones {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let (top, forge) = place(&self.context, query)?;
        if self.directory != top {
            top.clone_into(&mut self.directory);
            self.open.clear();
            self.draft = None;
        }
        self.sender.follow(&top, query);
        let mut response = Response::default();
        self.act((&top, forge), query, &mut response);
        if let Some(problem) = self.sender.take().map(|done| self.settle(&top, done)).filter(|one| !one.is_empty()) {
            response.message = problem;
        }
        let refresh = query.action.as_deref() == Some("refresh");
        let key = listing_key(&top, forge, self.closed);
        let (place, open) = (top.clone(), !self.closed);
        self.lists.refresh(&key, refresh, move || milestone::list(&place, forge, open));
        let (mut pending, found) = self.lists.known(&key);
        match found {
            Some(Ok(all)) if all.is_empty() => response.lines.push(tr("No milestones").to_owned()),
            Some(Ok(all)) => {
                let today = ZonedDateTime::now().date().to_string();
                let (rows, loading) = self.rows((&top, forge), &all, refresh, &today);
                response.rows = rows;
                pending |= loading;
            }
            Some(Err(problem)) => response.lines.push(problem),
            None => {}
        }
        self.form(&mut response);
        let busy = self.sender.busy();
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(self.sender.said(&top));
        if pending {
            response.lines.push(tr("Loading…").to_owned());
        }
        response.pending = pending || busy.is_some();
        response.filters =
            [("filter:open", tr_in("state", "Open"), !self.closed), ("filter:closed", tr("Closed"), self.closed)]
                .map(|(id, title, on)| Action { section: "state".to_owned(), ..Action::new(id, title).checked(on) })
                .to_vec();
        response.toggles = sites(&self.context, &top, forge);
        response.corner = vec![Action::new("refresh", tr("Refresh")).icon("refresh")];
        response.more = vec![Action::new("new", tr("New milestone"))];
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use am_forge::tracker::milestone::{Item, Milestone};

    use super::{child, heading, url_of};

    #[test]
    fn only_an_open_milestone_past_its_date_is_red() {
        let one =
            |open, due: &str| Milestone { open, due: due.to_owned(), progress: Some((1, 3)), ..Milestone::default() };
        for (open, due, tone) in
            [(true, "2026-01-01", "danger"), (true, "2026-06-01", ""), (false, "2026-01-01", ""), (true, "", "")]
        {
            assert_eq!(heading(&one(open, due), "2026-06-01", false).detail_tone, tone, "{open} {due}");
        }
        assert_eq!(heading(&one(true, "2027-01-01"), "2026-06-01", true).detail, "2027-01-01 · 1/3 closed");
    }

    #[test]
    fn a_row_under_it_says_what_it_is_and_where_it_lives() {
        let item = |request, url: &str| Item { number: 4, title: "t".into(), url: url.into(), open: false, request };
        let issue = child(&item(false, "https://x/o/r/issues/4"));
        assert_eq!(
            (issue.refer.as_str(), url_of(&issue.id)),
            ("issue:https://x/o/r/issues/4", Some("https://x/o/r/issues/4"))
        );
        let merge = child(&item(true, "https://x/g/r/-/merge_requests/4"));
        assert_eq!((merge.text.as_str(), merge.detail.as_str()), ("!4 t", "MR · Closed"));
        assert_eq!(url_of(&merge.id), Some("https://x/g/r/-/merge_requests/4"));
    }
}
