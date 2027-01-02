//! 對一個 MR 做的事：合併、review、改欄位、關閉、重開、更新分支。側欄的 MR 分頁與中間欄的 MR 頁都用它，查到的東西共用。
//! 會改到網站的一律先在確認框看過，同意後才走核可的 `send_now`；紀錄留在「核可」。

pub(super) mod panel;

use std::path::Path;
use std::time::Duration;

use super::super::Lookup;
use super::super::picking::{self, FILTER, Picked, Picking};
use super::super::send::{Done, Sender};
use crate::actions::Context;
use crate::actions::remote::tracker::{Act, Change};
use crate::model::approval::Verdict;
use crate::model::approval::edit::Edit;
use crate::model::approval::kind::MergeWay;
use am_core::locale::tr;
use am_core::trf;
use am_forge::address::Address;
use am_forge::board::{Board, Entry};
use am_forge::cache::{FRESH, RETRY};
use am_forge::pull::detail::{self, Detail};
use am_forge::pull::merge::{self, Merging};
use am_forge::tracker::choices::{Choices, choices_in};
use am_plugin::{Action, Confirm, Field, Query, Response, TabRow};
use clap::ValueEnum as _;
use panel::{Panel, What, reference};

pub(super) const OPEN_MERGE: &str = "merge-open";
pub(super) const OPEN_REVIEW: &str = "review-open";
pub(super) const ASK_APPROVE: &str = "approve-ask";
pub(super) const ASK_CLOSE: &str = "close-ask";
pub(super) const ASK_REOPEN: &str = "reopen-ask";
pub(super) const ASK_UPDATE: &str = "update-ask";
pub(super) const ASK_DRAFT: &str = "draft-ask";
pub(super) const ASK_READY: &str = "ready-ask";
pub(super) const ASK_CANCEL_AUTO: &str = "auto-off-ask";
/// 改標籤、人與里程碑
pub(super) const EDIT: &str = "edit-open";
const SAVE: &str = "edit-save";
const CANCEL: &str = "edit-cancel";
/// 確認框同意了
const SEND: &str = "send";

/// 檢查還在跑時多久重查一次
pub(super) const RUNNING: Duration = Duration::from_secs(15);

/// 連網查到的；兩個地方看的是同一份，一邊改了另一邊馬上知道
#[derive(Debug, Clone, Default)]
pub struct Shelf {
    pub(in super::super) boards: Lookup<Board>,
    /// 照狀態與文字找到的
    pub(super) lists: Lookup<Vec<Entry>>,
    pub(in super::super) details: Lookup<Detail, Address>,
    pub(in super::super) merging: Lookup<Merging, Address>,
    /// 照 repo 記：可以選的標籤、人與里程碑
    choices: Lookup<Choices, String>,
}

impl Shelf {
    /// 該查就在背景查這個 MR 的全部；`place` 只是在哪裡執行
    pub(super) fn look(&self, place: &Path, address: &Address, force: bool) {
        let age = if self.running(address) { RUNNING } else { FRESH };
        self.look_within(place, address, age, force);
    }

    /// 有檢查在跑
    pub(super) fn running(&self, address: &Address) -> bool {
        self.details.found(address).is_some_and(|one| one.running())
    }

    /// 要對它動手了：放著看沒關係的，這時嫌舊
    fn look_closely(&self, place: &Path, address: &Address) {
        self.look_within(place, address, RETRY, false);
    }

    pub(super) fn look_within(&self, place: &Path, address: &Address, age: Duration, force: bool) {
        let (top, asked) = (place.to_path_buf(), address.clone());
        self.details.refresh_within(address, age, force, move || detail::detail(&top, &asked));
    }

    fn look_merging(&self, place: &Path, address: &Address, force: bool) {
        let (top, asked) = (place.to_path_buf(), address.clone());
        self.merging.refresh_live(address, force, move || merge::merging(&top, &asked));
    }

    /// 哪裡列著哪些 MR 可能都變了
    pub(super) fn relist(&self) {
        self.boards.all_outdated();
        self.lists.all_outdated();
    }

    /// 改過這個 MR 了：清單與它的全部重查；合併要看的那個 commit 不能是舊的
    fn changed(&self, address: &Address) {
        self.relist();
        self.details.outdated(address);
        self.merging.forget(address);
    }
}

/// 在一個地方（一個資料夾的分頁，或一個 MR 的頁）打開著的表單
#[derive(Debug, Default)]
pub(super) struct Hand {
    pub panel: Option<Panel>,
    pub editing: Option<(Address, Picking)>,
}

/// 要使用者同意的一件事
#[derive(Debug)]
pub(super) struct Question {
    pub act: Act,
    pub title: String,
    pub text: String,
    pub warning: &'static str,
    pub label: &'static str,
}

#[derive(Debug)]
pub(super) struct Desk {
    pub context: Context,
    pub shelf: Shelf,
    pub sender: Sender,
}

fn still_loading() -> String {
    tr("Still loading this MR; try again in a moment").to_owned()
}

fn way_named(name: &str) -> Option<MergeWay> {
    MergeWay::value_variants().iter().copied().find(|one| one.name() == name)
}

impl Desk {
    pub(super) fn new(context: Context, shelf: Shelf) -> Self {
        Self { context, shelf, sender: Sender::default() }
    }

    /// 確認框：同意後送的就是這一份，寄到 `address`，不看那時正在看哪個 MR
    pub(super) fn ask(&mut self, place: &Path, address: &Address, question: Question) -> Confirm {
        let Question { act, title, text, warning, label } = question;
        let found = self.shelf.details.found(address).map(|one| one.title);
        let named = found.or_else(|| self.shelf.merging.found(address).map(|one| one.title));
        let change = Change::Request { address: address.clone(), title: named.unwrap_or_default(), act };
        let asked = self.sender.ask((place, address.forge), change, (title, text, label));
        Confirm { warning: warning.to_owned(), ..asked }
    }

    /// 是這裡的動作就做掉；`about` 是對哪個 MR，已經打開的表單對它自己的。回傳接走了沒有
    pub(super) fn act(
        &mut self,
        hand: &mut Hand,
        (place, about): (&Path, Option<Address>),
        query: &Query,
        response: &mut Response,
    ) -> bool {
        let item = query.item.as_deref().unwrap_or_default();
        let Some(action) = query.action.as_deref().filter(|one| *one != "toggle") else {
            let picked = hand.editing.as_mut().filter(|_| picking::is(item));
            return picked.map(|(_, picking)| picking.toggle(item)).is_some();
        };
        match action {
            SEND => self.send(item, response),
            SAVE => response.confirm = self.save(hand, place, response),
            CANCEL => hand.editing = None,
            _ if action.strip_prefix("set:") == Some(FILTER) => {
                if let Some((_, picking)) = &mut hand.editing {
                    picking.filter = query.input.clone().unwrap_or_default();
                }
            }
            _ if self.on_panel(hand, place, (action, query), response) => {}
            _ => {
                let Some(address) = about else {
                    return false;
                };
                return self.start(hand, (place, &address), action, response);
            }
        }
        true
    }

    /// 剛按下：打開表單或直接問
    fn start(
        &mut self,
        hand: &mut Hand,
        (place, address): (&Path, &Address),
        action: &str,
        response: &mut Response,
    ) -> bool {
        match action {
            OPEN_MERGE | OPEN_REVIEW => {
                let what = if action == OPEN_MERGE { What::Merge } else { What::Review };
                hand.panel = Some(Panel::new(what, address.clone()));
                hand.editing = None;
                self.shelf.look_merging(place, address, true);
                self.shelf.look_closely(place, address);
            }
            EDIT => {
                hand.editing = Some((address.clone(), Picking::default()));
                hand.panel = None;
                self.shelf.look_closely(place, address);
            }
            ASK_CLOSE => response.confirm = Some(self.ask(place, address, close_question(address, ""))),
            ASK_APPROVE | ASK_REOPEN | ASK_UPDATE | ASK_DRAFT | ASK_READY | ASK_CANCEL_AUTO => {
                self.shelf.look_closely(place, address);
                let Some(detail) = self.shelf.details.found(address) else {
                    response.message = still_loading();
                    return true;
                };
                // 卡片上寫到一半的話跟著核准一起送，不丟掉
                let card = hand.panel.as_ref().filter(|one| one.what == What::Review && one.address == *address);
                let said = card.map_or("", |one| one.body.as_str());
                response.confirm = Some(self.ask(place, address, question(&detail, action, said)));
            }
            _ => return false,
        }
        true
    }

    /// 同意了；一次只送一件，按了沒反應會以為送出去了
    fn send(&mut self, token: &str, response: &mut Response) {
        if self.sender.busy().is_some() {
            tr("Still working on the last one; try again in a moment").clone_into(&mut response.message);
            return;
        }
        let known = self.shelf.clone();
        self.sender.agree(&self.context, token, move |change| {
            if let Change::Request { address, .. } = change {
                known.changed(address);
            }
        });
    }

    fn save(&mut self, hand: &Hand, place: &Path, response: &mut Response) -> Option<Confirm> {
        let (address, picking) = hand.editing.as_ref()?;
        let edit = picking.change();
        if edit.is_empty() {
            tr("Nothing has been changed yet").clone_into(&mut response.message);
            return None;
        }
        Some(self.ask(place, address, edit_question(address, edit)))
    }

    /// 卡片上的勾選、輸入與按鈕；回傳是不是卡片的動作
    fn on_panel(
        &mut self,
        hand: &mut Hand,
        place: &Path,
        (action, query): (&str, &Query),
        response: &mut Response,
    ) -> bool {
        let named = [panel::HIDE, panel::DELETE, panel::ASK_MERGE, panel::ASK_LATER].contains(&action)
            || action.starts_with(panel::WAY)
            || action.starts_with(panel::ASK_VERDICT)
            || action.strip_prefix("set:") == Some(panel::BODY);
        if !named {
            return false;
        }
        if action == panel::HIDE {
            hand.panel = None;
        }
        let Some(shown) = &mut hand.panel else {
            return true;
        };
        let now = self.shelf.merging.found(&shown.address);
        if let Some(way) = action.strip_prefix(panel::WAY) {
            shown.way = way_named(way);
        } else if action == panel::DELETE {
            shown.delete = now.as_ref().map(|now| !shown.chosen(now).1);
        } else if action == panel::ASK_MERGE {
            let asked = now.map(|now| panel::merge_question(shown, &now));
            response.confirm = asked.map(|one| self.ask(place, &shown.address, one));
        } else if action == panel::ASK_LATER {
            let asked = now.map(|now| panel::later_question(shown, &now));
            response.confirm = asked.map(|one| self.ask(place, &shown.address, one));
        } else if let Some(verdict) = action.strip_prefix(panel::ASK_VERDICT).and_then(panel::verdict) {
            if verdict != Verdict::Approve && shown.body.trim().is_empty() {
                tr("Write what you want to say first").clone_into(&mut response.message);
            } else if let Some(now) = now {
                let asked = panel::review_question(&shown.address, (&now.title, &now.head), &shown.body, verdict);
                response.confirm = Some(self.ask(place, &shown.address, asked));
            }
        } else if action.starts_with("set:") {
            shown.body = query.input.clone().unwrap_or_default();
        }
        true
    }

    /// 送成了就收起它的表單，沒送成的留著可以再試；回傳失敗的原因
    pub(super) fn settle(hand: &mut Hand, done: &Done) -> String {
        if let Some(problem) = &done.problem {
            return problem.clone();
        }
        if let Some(Change::Request { address, act, .. }) = &done.sent {
            match act {
                Act::Merge { .. } | Act::AutoMerge { .. } | Act::Review { .. } => {
                    drop(hand.panel.take_if(|one| one.address == *address));
                }
                Act::Edit { .. } => drop(hand.editing.take_if(|one| one.0 == *address)),
                Act::Comment { .. }
                | Act::Reply { .. }
                | Act::Resolve { .. }
                | Act::Revise { .. }
                | Act::CancelAutoMerge
                | Act::Update { .. }
                | Act::Close { .. }
                | Act::Reopen => {}
            }
        }
        String::new()
    }

    /// 打開著的合併或 review 卡片
    pub(super) fn card(&self, hand: &Hand, place: &Path, response: &mut Response) -> Option<TabRow> {
        let shown = hand.panel.as_ref()?;
        self.shelf.look_merging(place, &shown.address, false);
        let (loading, found) = self.shelf.merging.known(&shown.address);
        // 查著的時候稍後再畫一次：看到的 commit 要跟得上
        response.pending |= loading;
        let mine = self.shelf.details.found(&shown.address).is_some_and(|one| one.mine);
        match found {
            Some(Ok(now)) => Some(panel::row(shown, &now, mine)),
            Some(Err(problem)) => Some(panel::failed(&problem)),
            None => {
                response.lines.push(tr("Loading…").to_owned());
                None
            }
        }
    }

    /// 正在改的勾選表單與它的篩選框；沒有在改是 `None`
    pub(super) fn form(&self, hand: &mut Hand, place: &Path, response: &mut Response) -> Option<Vec<TabRow>> {
        let (address, picking) = hand.editing.as_mut()?;
        self.shelf.look(place, address, false);
        let repository = address.repository();
        let (top, forge, name) = (place.to_path_buf(), address.forge, repository.clone());
        self.shelf.choices.refresh(&repository, false, move || choices_in(&top, forge, &name));
        let (reading, found) = self.shelf.details.known(address);
        let (loading, offered) = self.shelf.choices.known(&repository);
        response.pending |= reading || loading;
        let mut failed = |problem: String| response.lines.push(problem);
        let offered = offered.and_then(|one| one.map_err(&mut failed).ok()).unwrap_or_default();
        // 還不知道現在有什麼就不列：勾到一半的會被當成「本來沒有」
        let detail = found.and_then(|one| one.map_err(&mut failed).ok())?;
        picking.follow(Picked::of_request(&detail));
        Some(picking.rows(&offered))
    }
}

/// 改到一半時的篩選框與兩顆按鈕
pub(super) fn filter(hand: &Hand) -> Option<Field> {
    let (_, picking) = hand.editing.as_ref()?;
    Some(Field::search(FILTER, tr("Filter labels, people and milestones"), &picking.filter))
}

pub(super) fn save_buttons() -> Vec<Action> {
    vec![Action::new(SAVE, tr("Save changes")), Action::new(CANCEL, tr("Cancel"))]
}

/// `comment` 是關閉時一起留的話，可以是空的
pub(super) fn close_question(address: &Address, comment: &str) -> Question {
    let reference = reference(address);
    let asked = trf!("Close {reference} without merging it?", reference);
    Question {
        act: Act::Close { comment: comment.to_owned() },
        title: trf!("Close {reference}", reference),
        text: if comment.is_empty() { asked } else { format!("{asked}\n\n{comment}") },
        warning: "",
        label: tr("Close MR"),
    }
}

/// 改標題、標籤、人、里程碑或草稿
pub(super) fn edit_question(address: &Address, edit: Edit) -> Question {
    Question {
        title: trf!("Save the changes to {reference}?", reference = reference(address)),
        text: edit.lines().join("\n"),
        act: Act::Edit { edit, body: String::new(), before: String::new() },
        warning: "",
        label: tr("Save changes"),
    }
}

/// `said` 只有核准用
fn question(detail: &Detail, action: &str, said: &str) -> Question {
    let (address, reference) = (&detail.address, detail.reference());
    match action {
        ASK_APPROVE => panel::review_question(address, (&detail.title, &detail.head), said, Verdict::Approve),
        ASK_REOPEN => Question {
            act: Act::Reopen,
            title: trf!("Reopen {reference}", reference),
            text: detail.title.clone(),
            warning: "",
            label: tr("Reopen MR"),
        },
        ASK_CANCEL_AUTO => Question {
            act: Act::CancelAutoMerge,
            title: trf!("Cancel the auto-merge of {reference}?", reference),
            text: trf!("“{title}” stays open until someone merges it.", title = detail.title),
            warning: "",
            label: tr("Cancel auto-merge"),
        },
        ASK_UPDATE => Question {
            act: Act::Update { commit: detail.head.clone() },
            title: trf!("Update the branch of {reference}", reference),
            text: trf!(
                "Bring the new commits of {base} into {branch} on the website?",
                base = detail.base,
                branch = detail.branch
            ),
            warning: "",
            label: tr("Update branch"),
        },
        _ => edit_question(address, Edit { draft: Some(action == ASK_DRAFT), ..Edit::default() }),
    }
}
