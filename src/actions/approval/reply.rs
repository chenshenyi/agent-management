//! 提問的回答與驗收的結果：交給提出它的 session 接著做；它不在了可以新開一個，不然只留在卡片上。

use super::{Context, begin_with, get, is_acceptance, origin, refused, session};
use crate::model::approval::part::{Part, PartReply};
use crate::model::approval::reply::{CHECKLIST, Reply, is_question};
use crate::model::approval::{Content, Item};
use crate::model::session::Receiver;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::{trf, trn};

/// 提出它的 session 已經不在（或本來就沒有），結果沒有人接
pub fn orphaned(context: &Context, item: &Item) -> bool {
    !matches!(origin(context, item), Ok(Some(_)))
}

/// 記下回答並標成送出中；之後一定要接 [`super::finish`]。提問與驗收通過都走這裡
pub fn answer(context: &Context, id: &str, mut reply: Reply) -> Outcome<Item> {
    let Item { id, kind, content, reply: saved, .. } = get(context, id)?;
    reply = Reply { comment: reply.comment.trim().to_owned(), ..reply };
    // 先前逐項標好的
    if reply.parts.is_empty() {
        reply.parts = saved.map_or_default(|one| one.parts);
    }
    for part in &mut reply.parts {
        let trimmed = part.comment.trim().to_owned();
        part.comment = trimmed;
    }
    reply.picks.sort_unstable();
    reply.picks.dedup();
    if is_question(&kind) {
        if let Some(number) = reply.picks.iter().find(|one| !(1..=content.options.len()).contains(one)) {
            return refused(trf!("There is no option {number}", number));
        }
        if !content.multi && reply.picks.len() > 1 {
            return refused(tr("Only one option can be chosen"));
        }
        let unticked = content.options.len().saturating_sub(reply.picks.len());
        if kind == CHECKLIST && unticked > 0 && reply.comment.is_empty() {
            return refused(tr("Say what is wrong in the comment, or confirm every item"));
        }
        check_parts(&content.parts, &reply.parts)?;
        // 可以選好幾個時，一個都不選也是答案
        let nothing = reply.picks.is_empty() && !reply.parts.iter().any(PartReply::answered);
        if nothing && reply.comment.is_empty() && (!content.multi || content.options.is_empty()) {
            return refused(tr("Choose an option or write a comment"));
        }
    } else if !is_acceptance(&kind) || !reply.picks.is_empty() {
        return refused(tr("Only questions can be answered; approve this one or send it back"));
    } else if reply.via.is_none() {
        let left = (1..=content.parts.len()).filter(|number| reply.part(*number).verdict.is_none()).count();
        if left > 0 {
            return refused(trn!(left, "{left} check has no result yet" | "{left} checks have no result yet"));
        }
    }
    begin_with(context, &id, Some(reply))
}

/// 小題的回答對得上題目
fn check_parts(parts: &[Part], replies: &[PartReply]) -> Outcome {
    if replies.len() > parts.len() {
        return refused(trf!("There is no question {number}", number = replies.len()));
    }
    let picked = parts.iter().zip(replies).filter_map(|(part, reply)| Some((part, reply.pick?)));
    for (part, number) in picked {
        if !(1..=part.options.len()).contains(&number) {
            return refused(trf!("There is no option {number}", number));
        }
    }
    Ok(())
}

/// 一個部分的結果，一行；沒回答是空的
pub fn result(part: &Part, reply: &PartReply) -> String {
    let picked = reply.pick.and_then(|one| part.options.get(one.checked_sub(1)?)).cloned();
    let said = Some(reply.comment.clone()).filter(|one| !one.is_empty());
    let found = [reply.verdict.map(|one| one.label().to_owned()), picked, said];
    found.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// 每個部分一行：第幾個、標題與結果
fn parted(content: &Content, reply: &Reply) -> String {
    let line = |(number, part): (usize, &Part)| {
        let said = result(part, &reply.part(number));
        let said = if said.is_empty() { tr("(not answered)") } else { said.as_str() };
        format!("{number}. {}: {said}", part.title)
    };
    (1..).zip(&content.parts).map(line).collect::<Vec<_>>().join("\n")
}

/// 沒通過時交給 agent 的話
pub(super) fn not_passed(item: &Item, reason: &str) -> String {
    let results = item.reply.as_ref().map_or_default(|reply| parted(&item.content, reply));
    let reason = match (reason.is_empty(), results.is_empty()) {
        (true, true) => tr("(no reason given; ask the user what went wrong)").to_owned(),
        (true, false) => results,
        (false, true) => reason.to_owned(),
        (false, false) => format!("{reason}\n\n{results}"),
    };
    trf!(
        "The user tested “{title}” (id {id}) and it did not pass. Reason:\n\n{reason}\n\nFix it, then ask for acceptance again with `--replaces {id}`.",
        title = item.content.title,
        id = item.id,
        reason
    )
}

fn listed(options: &[(usize, &String)]) -> String {
    options.iter().map(|(_, text)| format!("- {text}")).collect::<Vec<_>>().join("\n")
}

/// 回答寫成看得懂的一段，不必回去看卡片
fn described(content: &Content, reply: &Reply) -> String {
    let numbered = (1..).zip(&content.options);
    let (chosen, left): (Vec<_>, Vec<_>) = numbered.partition(|(number, _)| reply.picks.contains(number));
    let mut parts = Vec::new();
    if !content.parts.is_empty() {
        parts.push(parted(content, reply));
    }
    if !chosen.is_empty() {
        parts.push(trf!("Chosen:\n{options}", options = listed(&chosen)));
    }
    if !left.is_empty() {
        parts.push(trf!("Not chosen:\n{options}", options = listed(&left)));
    }
    if !reply.comment.is_empty() {
        parts.push(trf!("Comment:\n{comment}", comment = reply.comment));
    }
    parts.join("\n\n")
}

/// 已經回答過的卡片，給想取代它的 agent 看
pub(super) fn summary(item: &Item) -> String {
    let reply = item.reply.clone().unwrap_or_default();
    [item.state.label().to_owned(), item.note.clone(), described(&item.content, &reply)]
        .into_iter()
        .filter(|one| !one.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 把 `text` 交給提出它的 session，回傳去了哪裡；`None` 是沒有人接
pub(super) fn hand(context: &Context, item: &Item, text: &str, new_session: bool) -> Outcome<Option<String>> {
    if let Some(origin) = origin(context, item)? {
        return session::deliver_to(context, &origin, text).map(Some);
    }
    if !new_session {
        return Ok(None);
    }
    // 新的 session 沒看過卡片，連內容一起給
    let Content { title, body, .. } = &item.content;
    let whole = format!("{text}\n\n---\n\n# {title}\n\n{body}");
    session::deliver(context, &item.directory, title, whole.trim(), &Receiver::New).map(Some)
}

/// 送出 [`answer`] 記下的回答
pub(super) fn tell(context: &Context, item: &Item) -> Outcome<String> {
    let reply = item.reply.clone().unwrap_or_default();
    let (title, id) = (&item.content.title, &item.id);
    if reply.failed() {
        let sent = hand(context, item, &not_passed(item, &reply.comment), reply.new_session)?;
        return Ok(sent.unwrap_or_else(|| tr("Did not pass").to_owned()));
    }
    let opening = match reply.via {
        Some(via) => trf!(
            "The user accepted “{title}” (id {id}) without testing it as the card describes: {via}. Do not say it was tested that way. Please continue with what comes next.",
            title,
            id,
            via = via.label()
        ),
        None if is_question(&item.kind) => {
            trf!("The user answered your question “{title}” (id {id}). Please continue based on the answer.", title, id)
        }
        None => {
            trf!("The user tested “{title}” (id {id}) and it passed. Please continue with what comes next.", title, id)
        }
    };
    let text = format!("{opening}\n\n{}", described(&item.content, &reply));
    let sent = hand(context, item, text.trim(), reply.new_session)?;
    Ok(sent.unwrap_or_else(|| {
        if is_question(&item.kind) {
            tr("Answered. No session is there to take it, so the answer is only kept here").to_owned()
        } else {
            tr("Accepted").to_owned()
        }
    }))
}
