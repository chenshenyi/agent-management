//! 還沒下結論之前做的事：子項目逐項標結果、暫緩與恢復、回答之前先追問，以及重開時帶過去的結果。

use super::reply::hand;
use super::{Context, get, is_acceptance, orphaned, refused, update};
use crate::model::approval::Item;
use crate::model::approval::part::{Checked, Part, Pause};
use crate::model::approval::reply::is_question;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;

/// 標第 `number` 個子項目的結果，從 1 起算；`comment` 不給就留著原本的。整張的結論另外送
pub fn check(context: &Context, id: &str, number: usize, verdict: Checked, comment: Option<&str>) -> Outcome<Item> {
    let item = get(context, id)?;
    if !is_acceptance(&item.kind) || !(1..=item.content.parts.len()).contains(&number) {
        return refused(trf!("This item has no check {number}", number));
    }
    // 不算換狀態，不然每標一項就再通知一次
    update(context, &item.id, |found, _| {
        found.reply.get_or_insert_default().revise_part(number, |part| {
            part.verdict = Some(verdict);
            if let Some(comment) = comment {
                comment.trim().clone_into(&mut part.comment);
            }
        });
        Ok(())
    })
}

/// 告訴提出它的 session；沒有人接或送不到都不影響已經記下的事
fn inform(context: &Context, item: &Item, done: &str, text: &str) -> String {
    match hand(context, item, text, false) {
        Ok(Some(told)) => format!("{done} · {told}"),
        Ok(None) => done.to_owned(),
        Err(problem) => trf!("{done}, but the session was not told: {problem}", done, problem),
    }
}

/// 現在還不能試：先不算等著使用者。回傳給使用者看的一句話
pub fn pause(context: &Context, id: &str, reason: &str) -> Outcome<String> {
    let reason = reason.trim();
    let item = update(context, id, |item, now| {
        if !is_acceptance(&item.kind) {
            return refused(tr("Only an acceptance can be put on hold"));
        }
        if item.paused.is_some() {
            return refused(tr("It is already on hold"));
        }
        item.paused = Some(Pause { reason: reason.to_owned(), at: now });
        item.changed = now;
        Ok(())
    })?;
    let text = trf!(
        "The user put the acceptance “{title}” (id {id}) on hold.\n\n{reason}\n\nIt stays on the list. There is nothing to do until you hear about it again, unless the reason is something you can solve.",
        title = item.content.title,
        id = item.id,
        reason
    );
    Ok(inform(context, &item, tr("On hold"), &text))
}

/// 可以試了
pub fn resume(context: &Context, id: &str) -> Outcome<String> {
    let item = update(context, id, |item, now| {
        if item.paused.take().is_none() {
            return refused(tr("It is not on hold"));
        }
        item.changed = now;
        Ok(())
    })?;
    let text = trf!(
        "The acceptance “{title}” (id {id}) is no longer on hold and the user is about to test it. If what they should test has changed since, ask again with `--replaces {id}`; otherwise wait for the result.",
        title = item.content.title,
        id = item.id
    );
    Ok(inform(context, &item, tr("Waiting to be tested again"), &text))
}

/// 回答之前先問提出它的 session；卡片照樣等著回答
pub fn ask(context: &Context, id: &str, text: &str) -> Outcome<String> {
    let (item, text) = (get(context, id)?, text.trim());
    if !is_question(&item.kind) || !item.state.waiting() {
        return refused(tr("Only a question that is waiting for an answer can be asked about"));
    }
    if text.is_empty() {
        return refused(tr("Write what you want to ask"));
    }
    if orphaned(context, &item) {
        return refused(tr("The session that asked is gone, so nobody can reply"));
    }
    let message = trf!(
        "Before answering your question “{title}” (id {id}), the user asks:\n\n{text}\n\nReply to them. The question is still waiting for an answer; if the question or its options should change, ask again with `--replaces {id}`.",
        title = item.content.title,
        id = item.id,
        text
    );
    let told = hand(context, &item, &message, false)?;
    update(context, &item.id, |found, _| {
        found.asked.push(text.to_owned());
        Ok(())
    })?;
    Ok(told.unwrap_or_default())
}

/// 重開的驗收：同名、上次通過的子項目不必再試
pub(super) fn carry(old: &Item, new: &mut Item) {
    let Some(before) = &old.reply else {
        return;
    };
    let passed = |part: &Part| {
        let matching = (1..).zip(&old.content.parts).filter(|(_, one)| one.title == part.title);
        matching.map(|(number, _)| before.part(number)).find(|one| one.verdict == Some(Checked::Pass))
    };
    let kept: Vec<_> = (1..).zip(&new.content.parts).filter_map(|(at, part)| Some((at, passed(part)?))).collect();
    for (number, reply) in kept {
        new.reply.get_or_insert_default().revise_part(number, |part| *part = reply);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::{ask, check, pause, resume};
    use crate::actions::approval::{add, add_replacing, answer, begin, finish, get};
    use crate::actions::{Context, session};
    use crate::model::approval::part::{Checked, Part, Via};
    use crate::model::approval::reply::{Link, Reply};
    use crate::model::approval::{Content, Item, State};

    fn place() -> (TempDir, Context, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("work");
        fs::create_dir_all(&directory).unwrap();
        let context = Context::at(root.path());
        (root, context, directory)
    }

    fn card(title: &str, parts: &[(&str, &[&str])]) -> Content {
        let part = |(name, options): &(&str, &[&str])| Part {
            title: (*name).to_owned(),
            options: options.iter().map(|one| (*one).to_owned()).collect(),
            ..Part::default()
        };
        let (title, body) = (title.to_owned(), "b".to_owned());
        Content { title, body, parts: parts.iter().map(part).collect(), ..Content::default() }
    }

    fn verdicts(item: &Item) -> Vec<Option<Checked>> {
        let reply = item.reply.clone().unwrap_or_default();
        (1..=item.content.parts.len()).map(|number| reply.part(number).verdict).collect()
    }

    #[test]
    fn an_acceptance_is_concluded_once_every_part_has_a_result() {
        let (_root, context, directory) = place();
        let wanted = card("登入", &[("預設", &[]), ("關閉", &[])]);
        let first = add(&context, &directory, "acceptance:ios", wanted, None).unwrap();
        check(&context, &first.id, 1, Checked::Pass, Some(" 順 ")).unwrap();
        assert!(check(&context, &first.id, 3, Checked::Pass, None).is_err());
        let refused = begin(&context, &first.id).unwrap_err().to_string();
        assert!(refused.contains("1 check has no result"), "{refused}");
        let before = get(&context, &first.id).unwrap();
        assert_eq!((before.state, before.changed, before.answered()), (State::Pending, first.changed, 1));
        check(&context, &first.id, 2, Checked::Fail, Some("閃退")).unwrap();
        let done = finish(&context, &begin(&context, &first.id).unwrap()).unwrap();
        assert_eq!(done.state, State::Rejected);
        let told = super::super::reply::not_passed(&done, "");
        assert!(told.contains("1. 預設: Passed · 順\n2. 關閉: Did not pass · 閃退"), "{told}");

        // 重開：同名又通過的不必再試，沒過的與新的要
        let again = card("登入", &[("新的", &[]), ("預設", &[]), ("關閉", &[])]);
        let next = add_replacing(&context, &directory, "acceptance:ios", again, None, Some(&first.id)).unwrap();
        assert_eq!(verdicts(&next), [None, Some(Checked::Pass), None]);
        let old = get(&context, &first.id).unwrap();
        assert_eq!((old.state, old.replaced_by), (State::Rejected, Some(next.id.clone())));
        let twice = add_replacing(&context, &directory, "acceptance:ios", card("x", &[]), None, Some(&first.id));
        assert!(twice.is_err(), "一張只能重開一次");
        // 用別的方式確認時不必逐項標
        let via = Reply { via: Some(Via::Review), ..Reply::default() };
        let confirmed = finish(&context, &answer(&context, &next.id, via).unwrap()).unwrap();
        assert_eq!((confirmed.state, verdicts(&confirmed)[1]), (State::Done, Some(Checked::Pass)));
    }

    #[test]
    fn a_card_on_hold_does_not_wait_for_the_user() {
        let (_root, context, directory) = place();
        let id = add(&context, &directory, "acceptance:web", card("a", &[]), None).unwrap().id;
        assert!(resume(&context, &id).is_err());
        assert_eq!(pause(&context, &id, " 等後端 ").unwrap(), "On hold");
        let held = get(&context, &id).unwrap();
        assert!(!held.waiting() && !held.state.handled() && held.paused.unwrap().reason == "等後端");
        assert!(pause(&context, &id, "").is_err());
        resume(&context, &id).unwrap();
        assert!(get(&context, &id).unwrap().waiting());
        // 暫緩時照樣可以直接下結論
        pause(&context, &id, "").unwrap();
        let done = finish(&context, &begin(&context, &id).unwrap()).unwrap();
        assert_eq!((done.state, done.paused), (State::Done, None));
        let question = add(&context, &directory, "question", card("q", &[]), None).unwrap().id;
        assert!(pause(&context, &question, "").is_err());
    }

    #[test]
    fn small_questions_may_be_left_open_and_a_checklist_needs_a_reason() {
        let (_root, context, directory) = place();
        let five =
            card("週報", &[("送審了嗎", &["送了", "還沒"]), ("誰請假", &[]), ("c", &[]), ("d", &[]), ("e", &[])]);
        let id = add(&context, &directory, "question", five, None).unwrap().id;
        assert!(answer(&context, &id, Reply::default()).is_err(), "什麼都沒回答");
        let mut reply = Reply::default();
        reply.revise_part(1, |one| one.pick = Some(3));
        assert!(answer(&context, &id, reply.clone()).unwrap_err().to_string().contains("no option 3"));
        reply.revise_part(1, |one| one.pick = Some(1));
        reply.revise_part(2, |one| one.comment = "小明".to_owned());
        reply.revise_part(5, |one| one.comment = "好".to_owned());
        let done = finish(&context, &answer(&context, &id, reply).unwrap()).unwrap();
        let text = super::super::reply::summary(&done);
        assert!(text.contains("1. 送審了嗎: 送了\n2. 誰請假: 小明\n3. c: (not answered)\n4. d: (not"), "{text}");

        let list = |options: &[&str]| Content {
            options: options.iter().map(|one| (*one).to_owned()).collect(),
            ..card("上線前", &[])
        };
        assert!(add(&context, &directory, "checklist", list(&[]), None).is_err());
        let item = add(&context, &directory, "checklist", list(&["a", "b"]), None).unwrap();
        assert_eq!((item.kind.as_str(), item.content.multi), ("question:checklist", true));
        let picks = |picks: &[usize], comment: &str| Reply {
            picks: picks.to_vec(),
            comment: comment.to_owned(),
            ..Reply::default()
        };
        assert!(answer(&context, &item.id, picks(&[1], "")).unwrap_err().to_string().contains("what is wrong"));
        assert!(answer(&context, &item.id, picks(&[1, 2], "")).is_ok());
        // 選項與小題只能用一種；別的分類用不到
        let both = Content { options: vec!["x".to_owned()], ..card("t", &[("p", &[])]) };
        assert!(add(&context, &directory, "question", both.clone(), None).is_err());
        let plan = add(&context, &directory, "proposal:plan", both, None).unwrap();
        assert!(plan.content.parts.is_empty() && plan.content.options.is_empty());
    }

    #[test]
    fn asking_first_needs_someone_to_reply() {
        let (_root, context, directory) = place();
        let wanted = || Content { links: vec![Link::parse("https://a.b")], ..card("q", &[]) };
        let alone = add(&context, &directory, "question", wanted(), None).unwrap().id;
        assert!(ask(&context, &alone, "風險？").unwrap_err().to_string().contains("gone"));
        assert!(ask(&context, &alone, " ").is_err());
        let origin = session::create(&context, &directory, "t", "").unwrap().id;
        let test = add(&context, &directory, "acceptance:web", wanted(), Some(&origin)).unwrap().id;
        assert!(ask(&context, &test, "x").is_err(), "只有提問可以追問");
    }
}
