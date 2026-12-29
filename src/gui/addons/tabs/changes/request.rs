//! 「改動」分頁裡的一個 MR：動到的檔案（勾起來是看過了）、別人的留言，與送出 review 的表單。

use super::listing::{Shape, folder_of, list, within};
use super::{OPEN, SUBMIT};
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::remark::{self, Order, Origin};
use crate::actions::remote::review::{self, Reviewed};
use crate::gui::addons::tabs::progress::Shared;
use crate::gui::addons::tabs::review::{Next, Reviewer, button};
use crate::gui::addons::tabs::{THREAD, said, status_tone, thread};
use crate::model::approval::Verdict;
use crate::model::remark::{Remark, State};
use crate::model::review::{Request, Version};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::{trf, trn};
use am_forge::board::feedback::Comment;
use am_forge::{Forge, address};
use am_plugin::{Action, Choose, Field, Jump, Query, Response, Show, TabRow};

const FILE: &str = "file:";
const VERDICT: &str = "verdict:";
/// 整個 MR 的那一列
const WHOLE: &str = "whole";

/// 正在寫的 review；寫到一半可以去看別的
struct Form {
    key: String,
    order: Order,
    open: bool,
}

pub(super) struct Requests {
    context: Context,
    forms: Vec<Form>,
    /// 正在看的列
    selected: String,
    /// 中間欄上次打開的是哪個 MR、哪個 commit
    shown: (String, String),
    refreshing: Shared,
    reviewer: Reviewer,
}

/// 一次動作的結果
#[derive(Default)]
struct Done {
    show: Option<Show>,
    jump: Option<Jump>,
    choose: Option<Choose>,
}

fn show(version: &Version, path: &str) -> Show {
    Show { commit: version.commit.clone(), path: path.to_owned(), version: Some(version.clone()), ..Show::default() }
}

/// 沒有在檔案畫面裡顯示的留言：不是留在程式碼上的，或那幾行已經不在這一版
fn loose<'all>(one: &'all Request, files: &[Reviewed]) -> Vec<&'all Comment> {
    let shown = |said: &&Comment| said.line.is_none() || !files.iter().any(|file| file.change.path == said.path);
    one.comments.iter().filter(shown).collect()
}

impl Requests {
    pub(super) fn new(context: Context) -> Self {
        Self {
            reviewer: Reviewer::new(false),
            context,
            forms: Vec::new(),
            selected: String::new(),
            shown: Default::default(),
            refreshing: Shared::default(),
        }
    }

    fn form(&mut self, key: &str) -> Option<&mut Form> {
        self.forms.iter_mut().find(|one| one.key == key)
    }

    fn start(&mut self, key: &str) {
        match self.form(key) {
            Some(form) => form.open = true,
            None => self.forms.push(Form { key: key.to_owned(), order: Order::default(), open: true }),
        }
    }

    fn unsent(&self, origin: &Origin) -> Vec<Remark> {
        let mut all = if self.context.enabled("comments") {
            remark::list(&self.context, origin).unwrap_or_default()
        } else {
            Vec::new()
        };
        all.retain(|one| one.state == State::Open);
        all
    }

    fn submit(&mut self, origin: &Origin, key: &str) -> Outcome<Done> {
        let order = self.form(key).map_or_default(|form| form.order.clone());
        remark::submit(&self.context, origin, &order, &[])?;
        self.forms.retain(|one| one.key != key);
        // 接下來要使用者核可：直接帶過去
        Ok(Done { jump: Some(Jump { tab: "approval".to_owned(), action: String::new() }), ..Done::default() })
    }

    /// 點了一列或按了按鈕
    fn act(&mut self, origin: &Origin, (key, one): (&str, &Request), query: &Query) -> Outcome<Done> {
        let item = query.item.as_deref().unwrap_or_default();
        let version = one.version(key);
        let mut done = Done::default();
        if let Some(outcome) = self.reviewer.act(&self.context, origin, query, None) {
            let Next { choose, open } = outcome?;
            if let Some(first) = open {
                self.selected = format!("{FILE}{}", first.path);
                done.show = Some(show(&version, &first.path));
            }
            return Ok(Done { choose, ..done });
        }
        match (query.action.as_deref(), item.strip_prefix(FILE)) {
            (None, Some(path)) => done.show = Some(show(&version, path)),
            (None, None) if item == WHOLE => done.show = Some(show(&version, "")),
            (Some("toggle"), Some(path)) => {
                let viewed =
                    review::files(&origin.target, one)?.iter().any(|file| file.change.path == path && file.viewed);
                review::mark(&self.context, &origin.target, key, path, !viewed)?;
            }
            (Some("toggle"), None) => {
                // 資料夾：還有沒看過的就全部勾起來，不然全部拿掉
                if let Some(folder) = folder_of(item, key) {
                    let files = review::files(&origin.target, one)?;
                    let viewed = files.iter().filter(|file| within(&file.change.path, folder)).all(|file| file.viewed);
                    review::mark(&self.context, &origin.target, key, folder, !viewed)?;
                }
            }
            (Some("web"), _) => inspect::open_url(item.strip_prefix(THREAD).unwrap_or(&one.url))?,
            (Some("close"), _) => review::close(&self.context, &origin.target, key)?,
            (Some("refresh"), _) => {
                let (context, target, url) = (self.context.clone(), origin.target.clone(), one.url.clone());
                self.refreshing.start(tr("Looking for new commits…"), move || review::open(&context, &target, &url));
            }
            (Some("submit"), _) => self.start(key),
            (Some("cancel"), _) => {
                if let Some(form) = self.form(key) {
                    form.open = false;
                }
            }
            (Some("send"), _) => return self.submit(origin, key),
            (Some(other), _) => {
                let chosen =
                    Verdict::ALL.into_iter().find(|verdict| other.strip_prefix(VERDICT) == Some(verdict.name()));
                if let Some(form) = self.form(key) {
                    form.order.verdict = chosen.unwrap_or(form.order.verdict);
                    if other == "set:summary" {
                        form.order.summary = query.input.clone().unwrap_or_default();
                    }
                }
            }
            (None, None) => {}
        }
        if query.action.is_none() && (item.starts_with(FILE) || item == WHOLE) {
            item.clone_into(&mut self.selected);
        }
        Ok(done)
    }

    fn drawn(form: &Form, one: &Request, unsent: usize) -> Response {
        // GitHub 上自己的 MR 不能核准，也不能要求修改
        let own = one.mine && address::split(&form.key).is_none_or(|(forge, _, _)| forge == Forge::GitHub);
        let verdicts = Verdict::ALL.into_iter().filter(|_| !own).map(|verdict| Action {
            checked: form.order.verdict == verdict,
            section: tr("Verdict").to_owned(),
            ..Action::new(format!("{VERDICT}{}", verdict.name()), verdict.label())
        });
        Response {
            lines: vec![trn!(
                count = unsent,
                "Goes out as one review with {count} comment on the code, after you approve it."
                    | "Goes out as one review with {count} comments on the code, after you approve it."
            )],
            filters: verdicts.collect(),
            fields: vec![Field {
                multiline: true,
                tall: true,
                ..Field::text("summary", tr("Summary for the author"), &form.order.summary)
            }],
            commands: vec![Action::new("send", tr("Put in Approvals"))],
            footer: vec![Action::new("cancel", tr("Cancel"))],
            ..Response::default()
        }
    }

    fn listed(&self, origin: &Origin, (key, one): (&str, &Request), files: &[Reviewed], shape: Shape<'_>) -> Response {
        let unsent = self.unsent(origin);
        let version = one.version(key);
        let count = |inside: &dyn Fn(&str) -> bool| {
            let others = one.comments.iter().filter(|said| said.line.is_some() && inside(&said.path)).count();
            let comments = unsent.iter().filter(|mine| inside(&mine.place.path)).count().saturating_add(others);
            if comments == 0 { String::new() } else { trn!(comments, "{comments} comment" | "{comments} comments") }
        };
        let mut rows = vec![TabRow {
            id: WHOLE.to_owned(),
            text: format!("{} {}", version.reference(), one.title),
            strong: true,
            selected: self.selected == WHOLE,
            ..TabRow::default()
        }];
        let paths: Vec<(String, &Reviewed)> = files.iter().map(|file| (file.change.path.clone(), file)).collect();
        let drawn = |path: &str, file: &&Reviewed| TabRow {
            id: format!("{FILE}{path}"),
            detail: count(&|other| other == path),
            checked: Some(file.viewed),
            tone: if file.viewed { "muted" } else { status_tone(file.change.status) }.to_owned(),
            selected: self.selected.strip_prefix(FILE) == Some(path),
            ..TabRow::default()
        };
        let folder = |folder: &str| {
            let viewed = files.iter().filter(|file| within(&file.change.path, folder)).all(|file| file.viewed);
            // 展開時數字在各個檔案上
            let open = !shape.closed.iter().any(|item| folder_of(item, key) == Some(folder));
            TabRow {
                detail: if open { String::new() } else { count(&|other| within(other, folder)) },
                checked: Some(viewed),
                tone: if viewed { "muted".to_owned() } else { String::new() },
                ..TabRow::default()
            }
        };
        rows.extend(list(shape, key, &paths, drawn, folder));
        let loose = loose(one, files);
        if !loose.is_empty() {
            rows.push(TabRow {
                text: trf!("Other comments ({count})", count = loose.len()),
                strong: true,
                ..TabRow::default()
            });
            rows.extend(loose.into_iter().map(said));
        }
        let viewed = files.iter().filter(|file| file.viewed).count();
        let about = trf!(
            "{author} → {base} · {viewed} of {total} files viewed",
            author = one.author,
            base = one.base,
            viewed,
            total = files.len()
        );
        let state = if one.state.is_open() { String::new() } else { format!("{} · ", one.state.label()) };
        let submittable = one.state.is_open() && self.context.enabled("approval");
        Response {
            lines: vec![format!("{state}{about}")],
            rows,
            commands: if submittable { vec![Action::new("submit", tr("Submit review…"))] } else { Vec::new() },
            ..Response::default()
        }
    }

    pub(super) fn answer(
        &mut self,
        target: &Target,
        (key, one): (&str, &Request),
        query: &Query,
        (asked, shape): (Option<&str>, Shape<'_>),
    ) -> Response {
        self.context.refresh();
        let version = one.version(key);
        let origin = Origin { target: target.clone(), version: Some(version.clone()) };
        if asked == Some(SUBMIT) {
            self.start(key);
        }
        let (mut done, mut message) = match self.act(&origin, (key, one), query) {
            Ok(done) => (done, String::new()),
            Err(problem) => (Done::default(), problem.to_string()),
        };
        if asked == Some(OPEN) {
            WHOLE.clone_into(&mut self.selected);
            done.show = Some(show(&version, ""));
        }
        let refreshed = match self.refreshing.take() {
            Some(Err(problem)) => {
                message = problem;
                false
            }
            finished => finished.is_some(),
        };
        // 動作可能改了它（勾選、關掉）；背景也可能剛抓好
        let fresh = review::find(&self.context, target, key).map(|(_, found)| found);
        if let Ok(now) = &fresh
            && refreshed
            && self.shown.0 == key
            && self.shown.1 != now.commit
        {
            // 有新的 commit：正在看的換成新的那一版
            done.show = Some(show(&now.version(key), self.selected.strip_prefix(FILE).unwrap_or_default()));
        }
        if let Some(wanted) = &done.show {
            self.shown = (key.to_owned(), wanted.commit.clone());
        }
        let form = self.forms.iter().find(|form| form.key == key && form.open);
        let mut found = match (fresh, form) {
            // 關掉了：下一次問就換成別的
            (Err(_), _) => Response { pending: true, ..Response::default() },
            (Ok(now), Some(form)) => Self::drawn(form, &now, self.unsent(&origin).len()),
            (Ok(now), None) => {
                let files = review::files(target, &now).unwrap_or_else(|problem| {
                    if message.is_empty() {
                        message = problem.to_string();
                    }
                    Vec::new()
                });
                let mut listed = self.listed(&origin, (key, &now), &files, shape);
                listed.rows.splice(0..0, self.reviewer.rows(&self.context, &origin));
                listed.corner = vec![Action::new("refresh", tr("Look for new commits and comments")).icon("refresh")];
                listed.corner.extend(button(&self.context, &origin));
                listed.more =
                    vec![Action::new("web", tr("Open on the web")), Action::new("close", tr("Close this MR"))];
                listed
            }
        };
        if let Some(busy) = self.refreshing.busy() {
            found.lines.push(busy.to_owned());
            found.pending = true;
        }
        let thread = thread(key, &one.comments, query);
        Response { message, thread, show: done.show, jump: done.jump, choose: done.choose, ..found }
    }
}
