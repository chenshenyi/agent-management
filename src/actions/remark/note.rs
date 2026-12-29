//! 改自己留在網站上的一則留言：新的內容放進核可，核可才送出。

use super::root;
use crate::actions::inspect::Target;
use crate::actions::{Context, approval, plugins};
use crate::model::approval::{Content, Item, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_forge::address;
use am_forge::board::feedback::{Note, revise};

/// `request` 是那個 MR 存檔用的名稱（`github.com/owner/repo#7`）；`note` 是開始編輯時的樣子
pub fn edit_note(context: &Context, target: &Target, request: &str, note: &Note, body: &str) -> Outcome<Item> {
    plugins::require(context, "approval")?;
    let refused = |reason: &str| Err(Problem::Refused(reason.to_owned()));
    let Some((forge, repository, number)) = address::split(request) else {
        return refused(tr("This comment cannot be edited from here"));
    };
    if !note.mine {
        return refused(tr("Only your own comments can be edited"));
    }
    if note.body.trim() == body.trim() {
        return refused(tr("Nothing changed"));
    }
    let kind = format!("{}:edit-comment", plugins::host(forge));
    let waiting = |one: &Item| {
        one.kind == kind
            && !one.state.handled()
            && one.content.repository == repository
            && one.content.target == number
            && one.content.comment == note.id
    };
    if context.approvals.load()?.items.iter().any(waiting) {
        return refused(tr("A change to this comment is already waiting in Approvals"));
    }
    let wording = Content {
        target: number.to_owned(),
        repository: repository.to_owned(),
        comment: note.id.clone(),
        before: note.body.clone(),
        body: body.to_owned(),
        ..Content::default()
    };
    approval::add(context, root(target), &kind, wording, None)
}

/// 改好了：開著的 MR 上記的留言跟著換，不必等下次重新整理
pub fn edited(context: &Context, item: &Item) -> Outcome {
    let Some(forge) = kind::forge(&item.kind).filter(|_| item.kind.ends_with(":edit-comment")) else {
        return Ok(());
    };
    let wording = &item.content;
    let key = format!("{}{}{}", wording.repository, forge.sigil(), wording.target);
    context.reviews.update(|all| {
        if let Some(request) = all.requests.get_mut(&key) {
            for one in &mut request.comments {
                revise(one, &wording.comment, &wording.body);
            }
        }
        Ok(())
    })
}
