//! 內建的核可分頁：agent 提出的事各一張卡片，核可、退回、改字都在上面；動作呼叫 `actions::approval`（命令列同一組）。

mod card;
mod filter;

use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::actions::worktree::device::{self, card_platform};
use crate::actions::{Context, approval, inspect};
use crate::model::approval::{Item, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_plugin::{Action, Confirm, Field, Method, Plugin, Query, Response, TabRow};
use card::Extras;
use filter::Filter;

const INTERVAL: Duration = Duration::from_secs(5);
/// 開著的表單
enum Form {
    Edit { id: String, title: String, body: String },
    Reject { id: String, title: String, reason: String },
}

pub struct Approvals {
    context: Context,
    filter: Filter,
    form: Option<Form>,
    /// 內容展開成全文的項目
    expanded: BTreeSet<String>,
    /// 收起來的資料夾
    folded: BTreeSet<PathBuf>,
    /// 背景正在送出幾個
    sending: Arc<AtomicUsize>,
    /// 背景正在裝置上打開幾個，與最後一次失敗的原因
    opening: Arc<Mutex<(usize, String)>>,
}

fn button(id: &str, title: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), ..Action::default() }
}

/// 資料夾那一列的名稱：底下的寫相對路徑，別處的 worktree 前面加 repo 名稱
fn folder_name(directory: &Path, base: &Path, repository: Option<&Path>) -> String {
    let name = |path: &Path| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
    match directory.strip_prefix(base) {
        Ok(relative) if relative.as_os_str().is_empty() => name(base),
        Ok(relative) => relative.display().to_string(),
        Err(_) => repository.map_or_else(|| name(directory), |one| format!("{} · {}", name(one), name(directory))),
    }
}

impl Approvals {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            filter: Filter::default(),
            form: None,
            expanded: BTreeSet::new(),
            folded: BTreeSet::new(),
            sending: Arc::default(),
            opening: Arc::default(),
        }
    }

    /// 送出要好一陣子，在另一個執行緒做；結果寫在檔案裡
    fn approve(&self, id: &str) -> Outcome {
        let item = approval::begin(&self.context, id)?;
        let (context, sending) = (self.context.clone(), Arc::clone(&self.sending));
        sending.fetch_add(1, Ordering::AcqRel);
        drop(thread::spawn(move || {
            // 記不下結果時這一項停在「送出中」，時間到了會改成不確定
            drop(approval::finish(&context, &item));
            sending.fetch_sub(1, Ordering::AcqRel);
        }));
        Ok(())
    }

    /// 開機要好一陣子，在另一個執行緒做
    fn open_device(&self, id: &str) {
        let (context, shared, id) = (self.context.clone(), Arc::clone(&self.opening), id.to_owned());
        shared.lock().unwrap_or_else(PoisonError::into_inner).0 += 1;
        drop(thread::spawn(move || {
            let failed = device::open_card(&context, &id).err().map(|problem| problem.to_string());
            let mut opening = shared.lock().unwrap_or_else(PoisonError::into_inner);
            opening.0 = opening.0.saturating_sub(1);
            opening.1 = failed.unwrap_or_default();
        }));
    }

    /// 打開附圖的原圖；`action` 是 `image:<第幾張，從 0 起>`
    fn open_image(&self, id: &str, action: &str) -> Outcome {
        let images = self.context.approvals.images(&approval::get(&self.context, id)?);
        let number = action.strip_prefix(card::IMAGE).and_then(|one| one.parse::<usize>().ok());
        number.and_then(|one| images.get(one)).map_or(Ok(()), |file| inspect::open_file(&self.context, file))
    }

    /// 難以收回的再問一次；其他的直接送出
    fn ask(&self, id: &str) -> Outcome<Option<Confirm>> {
        let item = approval::get(&self.context, id)?;
        if !kind::find(&item.kind).is_some_and(|(_, kind)| kind.grave) {
            self.approve(id)?;
            return Ok(None);
        }
        Ok(Some(Confirm {
            title: approval::label(&item.kind),
            text: format!("{}\n{}", item.content.title, approval::facts(&item)).trim().to_owned(),
            warning: tr("It is hard to take back once sent.").to_owned(),
            label: tr("Approve and send").to_owned(),
            action: "confirm-approve".to_owned(),
            item: item.id,
        }))
    }

    fn submit(&mut self) -> Outcome<String> {
        let message = match &self.form {
            None => return Ok(String::new()),
            Some(Form::Edit { id, title, body }) => {
                approval::edit(&self.context, id, Some(title), Some(body))?;
                String::new()
            }
            Some(Form::Reject { id, reason, .. }) => approval::reject(&self.context, id, reason)?,
        };
        self.form = None;
        Ok(message)
    }

    /// 做一個動作；回傳要顯示的字與要問使用者的事
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<(String, Option<Confirm>)> {
        let item = query.item.as_deref().unwrap_or_default();
        let mut message = String::new();
        let mut confirm = None;
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None => self.pick(item),
            Some("approve") => confirm = self.ask(item)?,
            Some("confirm-approve") => self.approve(item)?,
            Some("edit") => {
                let Item { id, content, .. } = approval::get(&self.context, item)?;
                self.form = Some(Form::Edit { id, title: content.title, body: content.body });
            }
            Some("reject") => {
                let Item { id, content, .. } = approval::get(&self.context, item)?;
                self.form = Some(Form::Reject { id, title: content.title, reason: String::new() });
            }
            Some("cancel") => self.form = None,
            Some("submit-form") => message = self.submit()?,
            Some("open") => inspect::open_url(&approval::get(&self.context, item)?.url)?,
            Some("device") => self.open_device(item),
            Some("remove") => approval::remove(&self.context, item)?,
            Some("clear") => {
                message = trn!(
                    cleared = approval::clear(&self.context, directory)?,
                    "Cleared {cleared} item" | "Cleared {cleared} items"
                );
            }
            Some(other) if other.starts_with(card::IMAGE) => self.open_image(item, other)?,
            Some(other) => {
                let typed = other.split_once(':').filter(|(verb, _)| matches!(*verb, "set" | "submit"));
                if let Some((_, field)) = typed {
                    self.fill(field, query.input.clone().unwrap_or_default());
                } else if !self.filter.toggle(other) {
                    return Err(Problem::Refused(trf!("Unknown action: {other}", other)));
                }
            }
        }
        Ok((message, confirm))
    }

    /// 點了一列：資料夾收合，卡片展開全文
    fn pick(&mut self, id: &str) {
        if let Some(path) = id.strip_prefix("folder:").map(PathBuf::from) {
            if !self.folded.remove(&path) {
                self.folded.insert(path);
            }
        } else if !self.expanded.remove(id) {
            self.expanded.insert(id.to_owned());
        }
    }

    /// 表單關掉之後才到的輸入沒有地方放，不是錯誤
    fn fill(&mut self, field: &str, input: String) {
        match (&mut self.form, field) {
            (Some(Form::Edit { title, .. }), "title") => *title = input,
            (Some(Form::Edit { body, .. }), "body") => *body = input,
            (Some(Form::Reject { reason, .. }), "reason") => *reason = input,
            _ => {}
        }
    }

    fn form(form: &Form, message: String) -> Response {
        let field = |id: &str, placeholder: &str, value: &str, tall| Field {
            id: id.to_owned(),
            placeholder: placeholder.to_owned(),
            value: value.to_owned(),
            multiline: tall,
            tall,
            ..Field::default()
        };
        let (heading, submit, fields) = match form {
            Form::Edit { title, body, .. } => (
                tr("Edit the text before approving; after saving, it is still sent only when you press Approve.")
                    .to_owned(),
                tr("Save"),
                vec![field("title", tr("Title"), title, false), field("body", tr("Content"), body, true)],
            ),
            Form::Reject { title, reason, .. } => (
                trf!(
                    "Send back “{title}”. If you give a reason, it goes to the session that proposed this, which then revises it; leave it empty to just drop the item.",
                    title
                ),
                tr("Send back"),
                vec![field("reason", tr("Reason (optional)"), reason, true)],
            ),
        };
        Response {
            lines: vec![heading],
            fields,
            commands: vec![button("submit-form", submit)],
            footer: vec![button("cancel", tr("Cancel"))],
            message,
            ..Response::default()
        }
    }

    /// 只有這個資料夾自己的就直接列卡片；不然先列資料夾
    fn rows(&self, directory: &Path, shown: &[&Item]) -> Vec<TabRow> {
        let mut folders: BTreeMap<&Path, Vec<&Item>> = BTreeMap::new();
        for item in shown {
            folders.entry(item.directory.as_path()).or_default().push(item);
        }
        let draw = |item: &Item, depth| {
            let extras = Extras {
                images: self.context.approvals.images(item).iter().map(|one| approval::thumbnail(one)).collect(),
                device: card_platform(&item.kind).is_some_and(|one| self.context.enabled(one.plugin())),
            };
            card::card(item, self.expanded.contains(&item.id), depth, &extras)
        };
        if folders.keys().all(|one| *one == directory) {
            return shown.iter().map(|item| draw(item, 0)).collect();
        }
        let mut found = Vec::new();
        for (folder, items) in folders {
            let open = !self.folded.contains(folder);
            let repository = items.first().and_then(|one| one.repository.as_deref());
            found.push(TabRow {
                id: format!("folder:{}", folder.display()),
                text: folder_name(folder, directory, repository),
                detail: items.len().to_string(),
                icon: "folder".to_owned(),
                expanded: Some(open),
                strong: true,
                ..TabRow::default()
            });
            if open {
                found.extend(items.into_iter().map(|item| draw(item, 1)));
            }
        }
        found
    }

    fn show(&self, directory: &Path, message: String) -> Outcome<Response> {
        if let Some(form) = &self.form {
            return Ok(Self::form(form, message));
        }
        let all = approval::list(&self.context, Some(directory))?;
        let shown: Vec<&Item> = all.iter().filter(|one| self.filter.accepts(one)).collect();
        let empty = match (all.is_empty(), shown.is_empty(), self.filter.handled) {
            (true, ..) => tr(
                "Nothing is waiting for approval. When an agent wants to push, open an MR, comment or ask you to test something, it is listed here.",
            ),
            (false, true, false) => tr("No matching items are waiting for your approval."),
            (false, true, true) => tr("No matching items."),
            (false, false, _) => "",
        };
        let clearable = self.filter.handled && all.iter().any(|one| one.state.handled());
        let (opening, failed) = {
            let mut found = self.opening.lock().unwrap_or_else(PoisonError::into_inner);
            (found.0, mem::take(&mut found.1))
        };
        Ok(Response {
            filters: self.filter.options(&all),
            rows: self.rows(directory, &shown),
            lines: if empty.is_empty() { Vec::new() } else { vec![empty.to_owned()] },
            footer: if clearable { vec![button("clear", tr("Clear handled"))] } else { Vec::new() },
            pending: self.sending.load(Ordering::Acquire) > 0 || opening > 0,
            message: if failed.is_empty() { message } else { failed },
            ..Response::default()
        })
    }
}

impl Plugin for Approvals {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        // 存的是正規化過的路徑，要跟它比
        let directory = directory.canonicalize().unwrap_or(directory);
        let (message, confirm) = self.act(&directory, query).unwrap_or_else(|problem| (problem.to_string(), None));
        let shown = self.show(&directory, message).map_err(|problem| problem.to_string())?;
        Ok(Response { confirm, ..shown })
    }
}

#[cfg(test)]
mod tests;
