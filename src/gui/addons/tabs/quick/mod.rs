//! 內建的快速指令分頁：清單（執行、停止、最近一次的輸出）與新增、編輯的表單；動作呼叫 `actions::quick`（命令列同一組）。

mod form;
mod rows;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::Path;

use super::places;
use crate::actions::{Context, quick};
use crate::gui::addons::tabs::directory;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Choice, Choose, Confirm, Method, Plugin, Query, Response};
use form::{Chosen, Form};

pub struct Commands {
    context: Context,
    /// 開著的表單；`None` 是看清單
    form: Option<Form>,
    expanded: BTreeSet<String>,
    /// 列出所有資料夾的，不只這裡用得到的
    all: bool,
}

impl Commands {
    pub const fn new(context: Context) -> Self {
        Self { context, form: None, expanded: BTreeSet::new(), all: false }
    }

    fn save(&mut self, directory: &Path) -> Outcome {
        if let Some(form) = &self.form {
            let definition = form.definition(directory).map_err(Problem::Refused)?;
            let adding = form.id().is_none();
            let saved = quick::save(&self.context, form.id(), definition)?;
            // 已經存好了：記不住勾選時也要關掉表單，再按一次才不會多一個
            self.form = None;
            if adding {
                quick::remember_ticked(&self.context, &saved.definition.job)?;
            }
        }
        Ok(())
    }

    /// 挑要複製到哪裡
    fn places(&self, item: &str) -> Outcome<Choose> {
        let one = quick::get(&self.context, item)?;
        Ok(Choose {
            title: trf!("Copy “{name}” to", name = one.definition.name),
            options: places::list(&self.context, &one.definition.directory)?,
            action: "copy-to".to_owned(),
            item: one.id,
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
            action: "send-to".to_owned(),
            ..Choose::default()
        }))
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
            Some("new") => self.form = Some(Form::add(quick::ticked(&self.context)?)),
            Some("edit") => self.form = Some(Form::edit(&quick::get(&self.context, item)?, |id| self.title(id))),
            Some("cancel") => self.form = None,
            Some("all") => self.all = !self.all,
            Some("save") => self.save(directory)?,
            Some("run") => out.message = quick::run(&self.context, item, Some(directory))?,
            Some("stop") => quick::stop(&self.context, item)?,
            Some("pause") => quick::set_paused(&self.context, item, true)?,
            Some("resume") => quick::set_paused(&self.context, item, false)?,
            Some("copy") => out.choose = Some(self.places(item)?),
            Some("copy-to") => {
                let target = input();
                let made = quick::copy(&self.context, item, Path::new(&target))?;
                let place = Path::new(&target).file_name().unwrap_or_default().to_string_lossy();
                out.message = if made.paused {
                    trf!("Copied to {place}; its schedule is paused there", place)
                } else {
                    trf!("Copied to {place}", place)
                };
            }
            Some("remove") => quick::remove(&self.context, item)?,
            Some("restore") => quick::restore(&self.context, item)?,
            Some("purge") => {
                out.confirm = Some(Confirm {
                    title: tr("Delete quick command").to_owned(),
                    text: tr("It and its run history will be deleted for good.").to_owned(),
                    label: tr("Delete").to_owned(),
                    action: "confirm-purge".to_owned(),
                    item: item.to_owned(),
                    ..Confirm::default()
                });
            }
            Some("confirm-purge") => quick::purge(&self.context, item)?,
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
        let rows = rows::list(&self.context, (!self.all).then_some(directory), &self.expanded)?;
        let lines = if rows.is_empty() {
            vec![tr("No quick commands yet. Press + above to add one.").to_owned()]
        } else {
            Vec::new()
        };
        Ok(Response {
            toggles: vec![
                Action::new("all", tr("All folders")).icon("folder").checked(self.all),
                Action::new("new", tr("New quick command")).icon("plus"),
            ],
            menu: vec![Action::new("new", tr("New quick command…"))],
            rows,
            lines,
            message,
            ..Response::default()
        })
    }
}

impl Plugin for Commands {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
        let failed = |problem: Problem| Response { message: problem.to_string(), ..Response::default() };
        let Response { message, confirm, choose, .. } = self.act(&directory, query).unwrap_or_else(failed);
        let shown = self.show(&directory, message).map_err(|problem| problem.to_string())?;
        Ok(Response { confirm, choose, ..shown })
    }
}
