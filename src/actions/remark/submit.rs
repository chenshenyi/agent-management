//! 把意見當成一份 review 放進核可：整份一張卡片，核可才送出，對方只收到一次通知。
//! 看 MR 時送的是看過的那一版；在自己的分支上時，先抓目前分支的 MR 再對照。

use std::path::Path;

use super::{Origin, chosen, list, mark_sent, numbered, original, refused, root};
use crate::actions::inspect::Target;
use crate::actions::remote::{request, review as reviews};
use crate::actions::{Context, approval, plugins};
use crate::model::approval::{Content, Inline, Item, Verdict};
use crate::model::remark::{self, Remark, State};
use crate::model::review::Version;
use am_chat::quote::fenced;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_diff::{Kind, Line};
use am_forge::{Forge, address};
use am_git::{changes, request as refs};

/// 一整份 review 的分類
fn kind(forge: Forge) -> String {
    format!("{}:submit-review", plugins::host(forge))
}

/// 一份 review 的結論與總評
#[derive(Debug, Clone, Default)]
pub struct Order {
    pub verdict: Verdict,
    pub summary: String,
}

/// 還沒送出去的那張 review 卡片
fn waiting(item: &Item) -> bool {
    item.kind.ends_with(":submit-review") && !item.state.handled()
}

/// 已經放進一張等核可的卡片：改了也不會改到卡片上的，再送還會送兩次
pub fn check_waiting(context: &Context, origin: &Origin, id: &str) -> Outcome {
    let mut all = list(context, origin)?;
    let Some(card) = remark::find(&mut all, id)?.card.clone() else {
        return Ok(());
    };
    if context.approvals.load()?.items.iter().any(|one| one.id == card && waiting(one)) {
        return refused(tr("This comment is in a review waiting in Approvals; send that back first"));
    }
    Ok(())
}

/// 那張卡片沒有送出去：裡面的意見變回還沒送
pub fn reopen(context: &Context, card: &str) -> Outcome {
    let inside = |one: &Remark| one.card.as_deref() == Some(card);
    if !context.remarks.load()?.all_mut().any(|one| inside(one)) {
        return Ok(());
    }
    context.remarks.update(|all| {
        for one in all.all_mut().filter(|one| inside(one)) {
            one.card = None;
            if one.state == State::Sent {
                one.state = State::Open;
            }
        }
        Ok(())
    })
}

/// 同一段 diff（`@@` 之間）裡有 `first` 到 `last` 的每一行時，最後那一行：網站只收這種位置
fn together(lines: &[Line], removed: bool, first: usize, last: usize) -> Option<&Line> {
    let number = |line: &Line| if removed { line.old.filter(|_| line.kind == Kind::Removed) } else { line.new };
    lines
        .split(|line| line.kind == Kind::Note && line.text.starts_with("@@"))
        .find(|hunk| (first..=last).all(|wanted| hunk.iter().any(|line| number(line) == Some(wanted))))?
        .iter()
        .find(|line| number(line) == Some(last))
}

/// 意見在 `version` 的哪裡；內容改掉了、分不出是哪一處，或不在 diff 裡是 `None`
fn locate(target: &Target, version: &Version, one: &Remark) -> Option<Inline> {
    let (top, place) = (root(target), &one.place);
    let before = original(target, &version.commit, &place.path);
    let text = if place.removed {
        am_git::file_at(top, &version.start, &before)?
    } else {
        am_git::file_at(top, &version.head, &place.path)?
    };
    let lines = numbered(&text);
    // 就是寫在這一版上的：行號是準的，不怕別處有一樣的程式碼
    let there = lines.iter().skip(place.line.saturating_sub(1)).map(|(_, content)| *content).take(place.code.len());
    let same = one.head.as_ref() == Some(&version.head) && there.eq(place.code.iter().map(String::as_str));
    let first = if same { place.line } else { place.find(&lines).filter(|found| found.sure)?.line };
    let last = first.saturating_add(place.code.len().saturating_sub(1));
    let paths = [before.clone(), place.path.clone()];
    let patch = refs::patch(top, &version.start, &version.head, &paths).ok()?;
    let changed = am_diff::parse(&patch);
    let end = together(&changed, place.removed, first, last)?;
    Some(Inline {
        path: place.path.clone(),
        line: u32::try_from(last).ok()?,
        start: if first < last { Some(u32::try_from(first).ok()?) } else { None },
        removed: place.removed,
        other: end.old.filter(|_| !place.removed).and_then(|line| u32::try_from(line).ok()),
        old_path: if before == place.path { String::new() } else { before },
        body: one.body.clone(),
    })
}

/// 沒有行可以放的意見：引用程式碼
fn quoted(one: &Remark) -> String {
    format!("`{}`\n\n{}\n\n{}", one.place.label(), fenced(&one.place.code.join("\n")), one.body)
}

fn build(context: &Context, origin: &Origin, version: &Version, order: &Order, found: &[Remark]) -> Outcome<Item> {
    let Some((forge, repository, number)) = address::split(&version.request) else {
        return refused(tr("Open an MR first"));
    };
    let same = |one: &Item| waiting(one) && one.content.repository == repository && one.content.target == number;
    if context.approvals.load()?.items.iter().any(same) {
        return Err(Problem::Refused(trf!(
            "A review of {request} is already waiting in Approvals",
            request = format!("{}{number}", forge.sigil())
        )));
    }
    let mut comments = Vec::new();
    let mut body = vec![order.summary.trim().to_owned()];
    for one in found {
        match locate(&origin.target, version, one) {
            // GitLab 的留言只掛在一行上：一段的寫明從哪裡到哪裡
            Some(inline) if forge == Forge::GitLab && inline.start.is_some() => {
                comments.push(Inline { body: format!("`{}`\n\n{}", inline.label(), inline.body), ..inline });
            }
            Some(inline) => comments.push(inline),
            None => body.push(quoted(one)),
        }
    }
    body.retain(|text| !text.is_empty());
    if body.is_empty() && order.verdict != Verdict::Approve {
        if comments.is_empty() {
            return refused(tr("Write a summary or comment on a line first"));
        }
        // GitHub 規定要有總評；卡片上看得到，也可以改
        body.push(trn!(count = comments.len(), "{count} comment on the code." | "{count} comments on the code."));
    }
    let wording = Content {
        target: number.to_owned(),
        commit: version.head.clone(),
        body: body.join("\n\n"),
        verdict: Some(order.verdict),
        comments,
        repository: repository.to_owned(),
        ..Content::default()
    };
    let item = approval::add(context, root(&origin.target), &kind(forge), wording, None)?;
    mark_sent(context, origin, found, Some(&item.id))?;
    Ok(item)
}

/// 正在看的 MR：還沒送的意見（`only` 不空時只有這幾則）加上結論與總評，放一張卡片進核可
pub fn submit(context: &Context, origin: &Origin, order: &Order, only: &[String]) -> Outcome<Item> {
    for id in ["approval", reviews::PLUGIN] {
        plugins::require(context, id)?;
    }
    let Some(version) = &origin.version else {
        return refused(tr("Open an MR first"));
    };
    let known = context.reviews.load()?.requests.remove(&version.request);
    let Some(request) = known else {
        return refused(tr("This MR was closed here; open it again first"));
    };
    if !request.state.is_open() {
        return refused(tr("This MR is no longer open"));
    }
    if am_git::commit_of(root(&origin.target), &request.commit).is_none() {
        return refused(tr("This version is not in this copy of the repo yet; refresh to fetch it"));
    }
    let on_github = address::split(&version.request).is_some_and(|(forge, _, _)| forge == Forge::GitHub);
    if on_github && request.mine && order.verdict != Verdict::Comment {
        return refused(tr("GitHub does not let you approve or request changes on your own MR"));
    }
    // 移除逐行意見之後，寫過的不送
    let none = only.is_empty() && !list(context, origin)?.iter().any(|one| one.state == State::Open);
    let found = if none || !context.enabled("comments") { Vec::new() } else { chosen(context, origin, only)? };
    // 送的是抓下來的那一版，不是畫面上還開著的舊的那一版
    build(context, origin, &request.version(&version.request), order, &found)
}

/// 目前分支的 MR：整份一張卡片。要連網；回傳放了幾則
pub fn review(context: &Context, target: &Target, only: &[String]) -> Outcome<usize> {
    plugins::require(context, "approval")?;
    let origin = &Origin::from(target.clone());
    let found = chosen(context, origin, only)?;
    let top = origin.target.repository()?;
    let branch = changes::branch(top);
    let hosts = am_forge::hosts(top).into_iter().filter(|forge| context.enabled(plugins::host(*forge)));
    let open =
        hosts.into_iter().find_map(|forge| am_forge::lookup(top, &branch, forge).filter(|one| one.state.is_open()));
    let Some(open) = open else {
        return Err(Problem::Refused(trf!("{branch} has no open MR to comment on", branch)));
    };
    against(context, origin, top, (open.forge, &open.url), &found)?;
    Ok(found.len())
}

/// 在工作目錄寫的意見，對照網站上那個 MR 現在的樣子
fn against(context: &Context, origin: &Origin, top: &Path, (forge, url): (Forge, &str), found: &[Remark]) -> Outcome {
    let fetched = request::fetch(top, &[forge], url)?;
    let key = fetched.pull.address.to_string();
    let refs::Version { head, start, commit } = fetched.version;
    let version = Version { request: key.clone(), head, start, commit };
    let made = build(context, origin, &version, &Order::default(), found);
    // 沒有正在 review 它：抓下來的用完就刪
    if !context.reviews.load()?.requests.contains_key(&key) {
        refs::forget(top, &key)?;
    }
    made.map(drop)
}
