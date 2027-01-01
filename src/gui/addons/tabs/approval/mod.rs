//! 內建的核可分頁：agent 提出的事各一張卡片，核可、退回、改字都在上面；動作呼叫 `actions::approval`（命令列同一組）。

mod card;
mod filter;
mod form;
mod parts;
mod ready;

use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use jiff::Timestamp;

use crate::actions::worktree::device::{self, card_platform};
use crate::actions::{Context, approval, background, heavy, inspect};
use crate::gui::addons::tabs::directory;
use crate::gui::addons::tabs::tree::{Place, Tree};
use crate::model::approval::part::{Checked, Via};
use crate::model::approval::reply::{Reply, stays_here};
use crate::model::approval::{Content, Item, kind};
use crate::model::background::{End, State};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_plugin::{Action, Confirm, Method, Plugin, Query, Response, TabRow};
use card::{Extras, Ran, Runner};
use filter::{Filter, View};
use form::Form;
use ready::Ready;

/// 指令失敗時卡片上顯示輸出的最後幾行
const RUN_LINES: usize = 6;

pub struct Approvals {
    context: Context,
    filter: Filter,
    form: Option<Form>,
    /// 內容展開成全文的項目
    expanded: BTreeSet<String>,
    /// 收起來的資料夾、session 與卡片
    tree: Tree,
    /// 還沒送出的回答：項目的代號 → 選了什麼、寫了什麼
    drafts: BTreeMap<String, Reply>,
    /// 背景正在送出幾個
    sending: Arc<AtomicUsize>,
    /// 背景正在裝置上打開幾個，與最後一次失敗的原因
    opening: Arc<Mutex<(usize, String)>>,
    /// 合併的卡片符不符合條件
    ready: Ready,
}

impl Approvals {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            filter: Filter::default(),
            form: None,
            expanded: BTreeSet::new(),
            tree: Tree::default(),
            drafts: BTreeMap::new(),
            sending: Arc::default(),
            opening: Arc::default(),
            ready: Ready::default(),
        }
    }

    /// 送出要好一陣子，在另一個執行緒做；結果寫在檔案裡
    fn approve(&mut self, id: &str) -> Outcome {
        let acceptance = approval::is_acceptance(&approval::get(&self.context, id)?.kind);
        let item = if acceptance { self.answer(id)? } else { approval::begin(&self.context, id)? };
        self.send(item);
        Ok(())
    }

    /// 記下卡片上的回答，等著送
    fn answer(&mut self, id: &str) -> Outcome<Item> {
        let item = approval::answer(&self.context, id, self.reply(id)?)?;
        // 沒送成的話，回答在項目裡
        self.drafts.remove(id);
        Ok(item)
    }

    fn send(&self, item: Item) {
        let (context, sending) = (self.context.clone(), Arc::clone(&self.sending));
        sending.fetch_add(1, Ordering::AcqRel);
        drop(thread::spawn(move || {
            // 記不下結果時這一項停在「送出中」，時間到了會改成不確定
            drop(approval::finish(&context, &item));
            sending.fetch_sub(1, Ordering::AcqRel);
        }));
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
    fn ask(&mut self, id: &str) -> Outcome<Option<Confirm>> {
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
            safe: true,
        }))
    }

    fn submit(&mut self) -> Outcome<String> {
        let Some(form) = &self.form else { return Ok(String::new()) };
        let message = form.submit(&self.context)?;
        self.form = None;
        Ok(message)
    }

    /// 卡片裡面的動作：選項、留言、連結與圖；不是這些的回傳 `false`
    fn on_card(&mut self, id: &str, action: &str, input: Option<&str>) -> Outcome<bool> {
        let number = |prefix: &str| action.strip_prefix(prefix).and_then(|one| one.parse::<usize>().ok());
        let (id, part) = parts::split(id);
        if let (Some(part), Some(verdict)) = (part, parts::verdict(action)) {
            self.judge(id, part, verdict)?;
        } else if let (Some(part), Some(chosen)) = (part, number(card::PICK)) {
            self.revise(id, |reply, _| reply.revise_part(part, |one| one.pick = Some(chosen)))?;
        } else if action == card::NEW_SESSION {
            self.revise(id, |reply, _| reply.new_session = !reply.new_session)?;
        } else if let Some(chosen) = number(card::PICK) {
            self.revise(id, |reply, content| reply.toggle(chosen, content.multi))?;
        } else if let Some(typed) = action.strip_prefix("set:").and_then(|one| one.strip_prefix(card::COMMENT)) {
            // 剛處理掉、拿掉的卡片才到的輸入沒有地方放，不是錯誤
            let (owner, inside) = parts::split(typed);
            let text = input.unwrap_or_default();
            drop(self.revise(owner, |reply, _| match inside {
                Some(at) => reply.revise_part(at, |one| text.clone_into(&mut one.comment)),
                None => text.clone_into(&mut reply.comment),
            }));
        } else if let Some(chosen) = number(card::LINK) {
            let links = approval::get(&self.context, id)?.content.links;
            let link = chosen.checked_sub(1).and_then(|at| links.get(at));
            link.map_or(Ok(()), |one| inspect::open_url(&one.url))?;
        } else if action.starts_with(card::IMAGE) {
            self.open_image(id, action)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// 標一個子項目的結果，馬上記下來；連同打到一半的留言
    fn judge(&mut self, id: &str, part: usize, verdict: Checked) -> Outcome {
        let comment = self.reply(id)?.part(part).comment;
        approval::check(&self.context, id, part, verdict, Some(&comment))?;
        if let Some(draft) = self.drafts.get_mut(id) {
            draft.revise_part(part, |one| one.verdict = Some(verdict));
        }
        Ok(())
    }

    /// 改好回答再送：全部勾起來，或記下是怎麼確認的
    fn answer_with(&mut self, id: &str, change: impl FnOnce(&mut Reply, &Content)) -> Outcome {
        self.revise(id, change)?;
        let started = self.answer(id)?;
        self.send(started);
        Ok(())
    }

    /// 用卡片上的留言做一件事（暫緩的原因、追問的話），做好了留言清掉
    fn with_comment(&mut self, id: &str, act: impl FnOnce(&Context, &str) -> Outcome<String>) -> Outcome<String> {
        let told = act(&self.context, &self.reply(id)?.comment)?;
        self.revise(id, |reply, _| reply.comment.clear())?;
        Ok(told)
    }

    /// 還不下結論的動作，與不是照卡片試的結論；不是這些的回傳 `None`
    fn aside(&mut self, id: &str, action: &str) -> Outcome<Option<String>> {
        let told = match action {
            "pause" => self.with_comment(id, |context, reason| approval::pause(context, id, reason))?,
            "resume" => approval::resume(&self.context, id)?,
            "ask" => self.with_comment(id, |context, text| approval::ask(context, id, text))?,
            "confirm-all" => {
                self.answer_with(id, |reply, content| reply.picks = (1..=content.options.len()).collect())?;
                String::new()
            }
            "wrong" if self.reply(id)?.comment.trim().is_empty() => {
                return Err(Problem::Refused(tr("Say what is wrong in the comment").to_owned()));
            }
            "wrong" => {
                self.answer_with(id, |_, _| {})?;
                String::new()
            }
            _ => {
                let via = action.strip_prefix(card::VIA);
                let Some(via) = via.and_then(|name| Via::ALL.into_iter().find(|one| one.name() == name)) else {
                    return Ok(None);
                };
                self.answer_with(id, |reply, _| reply.via = Some(via))?;
                String::new()
            }
        };
        Ok(Some(told))
    }

    /// 退回：驗收直接用卡片上的留言，其他的開表單寫原因
    fn send_back(&mut self, id: &str) -> Outcome<String> {
        let Item { id, kind, content, session, .. } = approval::get(&self.context, id)?;
        if approval::is_acceptance(&kind) {
            let Reply { comment, new_session, .. } = self.reply(&id)?;
            let told = approval::reject(&self.context, &id, &comment, new_session)?;
            self.drafts.remove(&id);
            return Ok(told);
        }
        let proposed = session.is_some();
        self.form = Some(Form::Reject { id, title: content.title, reason: String::new(), proposed });
        Ok(String::new())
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
                let Item { id, kind, content, .. } = approval::get(&self.context, item)?;
                let inward = stays_here(&kind);
                self.form = Some(Form::Edit { id, title: content.title, body: content.body, inward });
            }
            Some("fold") => self.tree.toggle(item),
            Some("answer") => {
                let started = self.answer(item)?;
                self.send(started);
            }
            Some("reject") => message = self.send_back(item)?,
            Some("queue") => {
                let (title, body, how) = Default::default();
                self.form = Some(Form::Queue { directory: directory.to_path_buf(), title, body, how });
            }
            Some("cancel") => self.form = None,
            Some("submit-form") => message = self.submit()?,
            Some("open") => inspect::open_url(&approval::get(&self.context, item)?.url)?,
            Some("device") => self.open_device(item),
            Some("run") => drop(approval::run(&self.context, item)?),
            Some("remove") => approval::remove(&self.context, item)?,
            Some("clear") => {
                message = trn!(
                    cleared = approval::clear(&self.context, directory)?,
                    "Cleared {cleared} item" | "Cleared {cleared} items"
                );
            }
            Some(other) if self.on_card(item, other, query.input.as_deref())? => {}
            Some(other) => {
                if let Some(told) = self.aside(item, other)? {
                    return Ok((told, None));
                }
                let typed = other.split_once(':').filter(|(verb, _)| matches!(*verb, "set" | "submit"));
                if let Some((_, field)) = typed {
                    // 表單關掉之後才到的輸入沒有地方放，不是錯誤
                    if let Some(form) = &mut self.form {
                        form.fill(field, query.input.clone().unwrap_or_default());
                    }
                } else if !self.filter.toggle(other) {
                    return Err(Problem::Refused(trf!("Unknown action: {other}", other)));
                }
            }
        }
        Ok((message, confirm))
    }

    /// 點了一列：資料夾與 session 收合，卡片展開全文
    fn pick(&mut self, id: &str) {
        if Tree::is_branch(id) {
            self.tree.toggle(id);
        } else if !self.expanded.remove(id) {
            self.expanded.insert(id.to_owned());
        }
    }

    /// 還沒送出的回答：打到一半的，再來是上次沒送成的。提出它的 session 已經不在時預設新開一個
    fn draft(&self, item: &Item, orphaned: bool) -> Reply {
        let fresh = || Reply { new_session: orphaned && item.session.is_some(), ..Reply::default() };
        self.drafts.get(&item.id).cloned().or_else(|| item.reply.clone()).unwrap_or_else(fresh)
    }

    fn reply(&self, id: &str) -> Outcome<Reply> {
        let item = approval::get(&self.context, id)?;
        Ok(self.draft(&item, approval::orphaned(&self.context, &item)))
    }

    /// 改還沒送出的回答；已經處理掉的卡片不理會
    fn revise(&mut self, id: &str, change: impl FnOnce(&mut Reply, &Content)) -> Outcome {
        let item = approval::get(&self.context, id)?;
        if item.state.waiting() {
            let mut reply = self.reply(id)?;
            change(&mut reply, &item.content);
            self.drafts.insert(item.id, reply);
        }
        Ok(())
    }

    fn rows(&self, directory: &Path, session: Option<&str>, shown: &[&Item]) -> Vec<TabRow> {
        let placed = shown.iter().map(|item| {
            let place = Place {
                directory: &item.directory,
                repository: item.repository.as_deref(),
                session: item.session.as_deref(),
            };
            (place, *item)
        });
        self.tree.rows(&self.context, directory, session, placed.collect(), |item, depth| {
            let orphaned = item.state.waiting() && approval::orphaned(&self.context, item);
            let extras = Extras {
                images: self.context.approvals.images(item).iter().map(|one| approval::thumbnail(one)).collect(),
                device: card_platform(&item.kind).is_some_and(|one| self.context.enabled(one.plugin())),
                folded: !self.tree.open(&item.id),
                draft: self.draft(item, orphaned),
                blocked: self.ready.blocked(&self.context, item),
                orphaned,
                command: self.command(item),
            };
            let mut found = vec![card::card(item, self.expanded.contains(&item.id), depth, &extras)];
            if !extras.folded {
                found.extend(parts::cards(item, &extras.draft, depth, |id| self.tree.open(id)));
            }
            found
        })
    }

    /// 卡片上指令現在的樣子
    fn command(&self, item: &Item) -> Runner {
        let available = self.context.enabled(heavy::PLUGIN);
        let Some(run) = approval::last_run(&self.context, item) else {
            return if available { Runner::Ready } else { Runner::Unavailable };
        };
        let failed = matches!(run.state, State::Ended(end) if !end.succeeded() && end != End::Stopped);
        let output = if failed { background::tail(&run.log, RUN_LINES) } else { Vec::new() };
        Runner::Ran(Ran { state: run.state, label: run.label(Timestamp::now().as_second()), output }, available)
    }

    fn show(&self, directory: &Path, session: Option<&str>, message: String) -> Outcome<Response> {
        if let Some(form) = &self.form {
            return Ok(form.response(message));
        }
        let all = approval::list(&self.context, Some(directory))?;
        let shown: Vec<&Item> = all.iter().filter(|one| self.filter.accepts(one)).collect();
        let empty = match (all.is_empty(), shown.is_empty(), self.filter.view == View::Handled) {
            (true, ..) => tr(
                "Nothing is waiting for you. When an agent wants to push, open an MR, ask a question or have you test something, it is listed here.",
            ),
            (false, true, false) => tr("No matching items are waiting for your approval."),
            (false, true, true) => tr("No matching items."),
            (false, false, _) => "",
        };
        let clearable = self.filter.view == View::Handled && all.iter().any(|one| one.state.handled());
        let (opening, failed) = {
            let mut found = self.opening.lock().unwrap_or_else(PoisonError::into_inner);
            (found.0, mem::take(&mut found.1))
        };
        // 指令還在跑的要接著重讀
        let running =
            shown.iter().filter_map(|one| approval::last_run(&self.context, one)).any(|one| one.state.active());
        let mut footer = Vec::new();
        if self.context.enabled(approval::ACCEPTANCE) {
            footer.push(Action::new("queue", tr("Queue a real-device test…")));
        }
        footer.extend(clearable.then(|| Action::new("clear", tr("Clear handled"))));
        let mut filters = self.filter.options(&all);
        let more = filter::overflow(&mut filters);
        // 有卡片時按鈕收進「⋯」，第一張卡片才不會被往下推；沒有時一句話加下一步
        let (lines, footer, more) = if empty.is_empty() {
            (Vec::new(), Vec::new(), [more, footer].concat())
        } else {
            (vec![empty.to_owned()], footer, more)
        };
        Ok(Response {
            filters,
            more,
            rows: self.rows(directory, session, &shown),
            lines,
            footer,
            pending: self.sending.load(Ordering::Acquire) > 0 || opening > 0 || running || self.ready.asking(),
            message: if failed.is_empty() { message } else { failed },
            ..Response::default()
        })
    }
}

impl Plugin for Approvals {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
        // 存的是正規化過的路徑，要跟它比
        let directory = directory.canonicalize().unwrap_or(directory);
        let (message, confirm) = self.act(&directory, query).unwrap_or_else(|problem| (problem.to_string(), None));
        let shown = self.show(&directory, query.session.as_deref(), message).map_err(|problem| problem.to_string())?;
        Ok(Response { confirm, ..shown })
    }
}

#[cfg(test)]
mod tests;
