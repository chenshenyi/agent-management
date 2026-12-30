//! 內建的快速指令分頁：清單（執行、停止、最近一次的輸出）與新增、編輯的表單；動作呼叫 `actions::quick`（命令列同一組）。

mod form;
mod rows;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::Path;

use super::places;
use crate::actions::quick::launch::{self, Standing};
use crate::actions::{Context, quick};
use crate::gui::addons::tabs::{directory, folder};
use crate::model::quick::Quick;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_plugin::{Action, Choice, Choose, Confirm, Jump, Method, Plugin, Query, Response};
use form::{Chosen, Form};

pub struct Commands {
    context: Context,
    /// 開著的表單；`None` 是看清單
    form: Option<Form>,
    expanded: BTreeSet<String>,
    /// 列出所有資料夾的，不只這裡用得到的
    all: bool,
}

/// 剛放了一張卡片：直接帶過去
fn approvals() -> Jump {
    Jump { tab: "approval".to_owned(), action: String::new() }
}

impl Commands {
    pub const fn new(context: Context) -> Self {
        Self { context, form: None, expanded: BTreeSet::new(), all: false }
    }

    /// 開一張表單；沒有核可這個功能時不問視窗關著時跑不跑
    fn open(&mut self, mut form: Form, launch: bool) {
        form.launch = self.context.enabled("approval").then_some(launch);
        self.form = Some(form);
    }

    /// 存起來；回傳有沒有放了一張要核可的卡片
    fn save(&mut self, directory: &Path) -> Outcome<bool> {
        let mut asked = false;
        if let Some(form) = &self.form {
            let definition = form.definition(directory).map_err(Problem::Refused)?;
            let adding = form.id().is_none();
            let launch = form.launch;
            let saved = quick::save(&self.context, form.id(), definition)?;
            // 已經存好了：記不住勾選時也要關掉表單，再按一次才不會多一個
            self.form = None;
            if adding {
                quick::remember_ticked(&self.context, &saved.definition.job)?;
            }
            if let Some(wanted) = launch {
                asked = self.settle(&saved, wanted && saved.definition.schedule.is_some())?;
            }
        }
        Ok(asked)
    }

    /// 照勾選的放卡片或拿掉；已經是那樣就不動
    fn settle(&self, one: &Quick, wanted: bool) -> Outcome<bool> {
        let now = launch::standing(&self.context, &launch::cards(&self.context)?, one);
        match (wanted, now) {
            (true, Standing::Off | Standing::Stale) => {
                launch::propose(&self.context, &one.id, None)?;
                return Ok(true);
            }
            (false, Standing::Waiting | Standing::On | Standing::Stale) => launch::stop(&self.context, &one.id)?,
            (true, Standing::Waiting | Standing::On) | (false, Standing::Off) => {}
        }
        Ok(false)
    }

    /// 挑要複製到哪裡
    fn places(&self, item: &str) -> Outcome<Choose> {
        let one = quick::get(&self.context, item)?;
        Ok(Choose {
            title: trf!("Copy “{name}” to", name = one.definition.name),
            options: places::list(&self.context, &one.definition.directory)?,
            folders: None,
            action: "copy-to".to_owned(),
            item: one.id,
        })
    }

    /// 複製到別的資料夾；回傳要顯示的字
    fn copy(&self, item: &str, target: &Path) -> Outcome<String> {
        let made = quick::copy(&self.context, item, target)?;
        let place = target.file_name().unwrap_or_default().to_string_lossy();
        Ok(if made.paused {
            trf!("Copied to {place}; its schedule is paused there", place)
        } else {
            trf!("Copied to {place}", place)
        })
    }

    /// session 的標題；不在了就只看得到代號
    fn title(&self, id: &str) -> String {
        self.context.store.get(id).ok().flatten().map_or_else(|| id.to_owned(), |one| one.title)
    }

    /// 挑固定送給哪個 session；已經挑過的改回不固定，不用問
    fn receivers(&mut self) -> Outcome<Option<Choose>> {
        if self.form.as_mut().is_none_or(|form| form.to.take().is_some()) {
            return Ok(None);
        }
        let option = |one: Session| Choice {
            id: one.id,
            text: one.title,
            detail: one.directory.display().to_string(),
            depth: 0,
        };
        Ok(Some(Choose {
            title: tr("Send it to which session?").to_owned(),
            options: self.context.store.list()?.into_iter().map(option).collect(),
            folders: None,
            action: "send-to".to_owned(),
            ..Choose::default()
        }))
    }

    /// 列著哪裡的：這個資料夾與上層的，或全部
    fn place<'here>(&self, directory: &'here Path) -> Option<&'here Path> {
        (!self.all).then_some(directory)
    }

    /// 做一個動作；回傳要顯示的字與要問使用者的事
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<Response> {
        let item = query.item.as_deref().unwrap_or_default();
        let input = || query.input.clone().unwrap_or_default();
        let mut out = Response::default();
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None => {
                if !self.expanded.remove(item) {
                    self.expanded.insert(item.to_owned());
                }
            }
            Some("new") => self.open(Form::add(quick::ticked(&self.context)?), false),
            Some("edit") => {
                let one = quick::get(&self.context, item)?;
                let launch = launch::standing(&self.context, &launch::cards(&self.context)?, &one) != Standing::Off;
                self.open(Form::edit(&one, |id| self.title(id)), launch);
            }
            Some("cancel") => self.form = None,
            Some("all") => self.all = !self.all,
            Some("save") => out.jump = self.save(directory)?.then(approvals),
            Some("launch") => {
                launch::propose(&self.context, item, None)?;
                out.jump = Some(approvals());
            }
            Some("launch-off") => launch::stop(&self.context, item)?,
            Some("run") => out.message = quick::run(&self.context, item, Some(directory))?,
            Some("stop") => quick::stop(&self.context, item)?,
            Some("pause") => quick::set_paused(&self.context, item, true)?,
            Some("resume") => quick::set_paused(&self.context, item, false)?,
            Some("copy") => out.choose = Some(self.places(item)?),
            Some("copy-to") => out.message = self.copy(item, Path::new(&input()))?,
            Some("remove") => quick::remove(&self.context, item)?,
            Some("restore") => quick::restore(&self.context, item)?,
            Some("purge") => out.confirm = Some(purging(item)),
            Some("confirm-purge") => quick::purge(&self.context, item)?,
            Some("empty") => {
                out.confirm = Some(emptying(quick::deleted(&self.context, self.place(directory))?.len()));
            }
            Some("confirm-empty") => quick::empty(&self.context, self.place(directory))?,
            // 取消勾選不必問；勾了要挑是哪一個
            Some("form:to") => out.choose = self.receivers()?,
            Some("send-to") => {
                let id = input();
                let title = self.title(&id);
                if let Some(form) = &mut self.form {
                    form.to = Some(Chosen { id, title });
                }
            }
            Some(other) => self.fill(other, input())?,
        }
        Ok(out)
    }

    /// 表單裡的標籤與輸入框
    fn fill(&mut self, action: &str, input: String) -> Outcome {
        // 表單關掉之後才到的輸入沒有地方放，不是錯誤
        let Some(form) = &mut self.form else {
            return Ok(());
        };
        let known = if let Some(key) = action.strip_prefix("form:") {
            form.choose(key)
        } else {
            action.split_once(':').is_some_and(|(_, field)| form.set(field, input))
        };
        if known { Ok(()) } else { Err(Problem::Refused(trf!("Unknown action: {action}", action))) }
    }

    fn show(&self, directory: &Path, message: String) -> Outcome<Response> {
        if let Some(form) = &self.form {
            return Ok(form.show(message));
        }
        let rows = rows::list(&self.context, self.place(directory), &self.expanded)?;
        let footer = rows.is_empty().then(|| Action::new("new", tr("New quick command…")));
        let line = if rows.is_empty() {
            tr("No quick commands yet. Press + to add one.").to_owned()
        } else if self.all {
            tr("Commands in all folders").to_owned()
        } else {
            trf!("Commands for {folder}", folder = folder(directory))
        };
        Ok(Response {
            corner: vec![
                Action::new("all", tr("All folders")).icon("folder").checked(self.all),
                Action::new("new", tr("New quick command")).icon("plus"),
            ],
            menu: vec![Action::new("new", tr("New quick command…"))],
            rows,
            lines: vec![line],
            footer: footer.into_iter().collect(),
            message,
            ..Response::default()
        })
    }
}

/// 近期刪除的一個真的刪掉之前先問
fn purging(item: &str) -> Confirm {
    Confirm {
        title: tr("Delete quick command").to_owned(),
        text: tr("It and its run history will be deleted for good.").to_owned(),
        label: tr("Delete").to_owned(),
        action: "confirm-purge".to_owned(),
        item: item.to_owned(),
        ..Confirm::default()
    }
}

/// 清空近期刪除之前先問，說清楚有幾個
fn emptying(count: usize) -> Confirm {
    Confirm {
        title: tr("Empty recently deleted").to_owned(),
        text: trn!(
            count,
            "{count} quick command and its run history will be deleted for good."
                | "{count} quick commands and their run history will be deleted for good."
        ),
        label: tr("Delete").to_owned(),
        action: "confirm-empty".to_owned(),
        ..Confirm::default()
    }
}

impl Plugin for Commands {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
        let failed = |problem: Problem| Response { message: problem.to_string(), ..Response::default() };
        let Response { message, confirm, choose, jump, .. } = self.act(&directory, query).unwrap_or_else(failed);
        let shown = self.show(&directory, message).map_err(|problem| problem.to_string())?;
        Ok(Response { confirm, choose, jump, ..shown })
    }
}
