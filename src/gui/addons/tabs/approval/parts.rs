//! 卡片底下的部分：驗收的子項目、提問的小題，一個一張小卡片，各自回答、各自收合。

use super::card::{COMMENT, PICK};
use crate::actions::approval;
use crate::model::approval::Item;
use crate::model::approval::part::{Checked, Part, PartReply};
use crate::model::approval::reply::Reply;
use am_core::locale::tr;
use am_plugin::{Action, Field, TabRow};

/// 標了什麼結果，後面接 `pass`、`fail`、`skip`
pub(super) const RESULT: &str = "result:";
/// 代號裡項目與第幾個部分之間的分隔
const NUMBER: char = '#';

/// 卡片的代號與第幾個部分（從 1 起算）；不是部分的沒有
pub(super) fn split(id: &str) -> (&str, Option<usize>) {
    id.split_once(NUMBER).map_or((id, None), |(item, number)| (item, number.parse().ok()))
}

const fn name(verdict: Checked) -> &'static str {
    match verdict {
        Checked::Pass => "pass",
        Checked::Fail => "fail",
        Checked::Skip => "skip",
    }
}

pub(super) fn verdict(action: &str) -> Option<Checked> {
    let wanted = action.strip_prefix(RESULT)?;
    Checked::ALL.into_iter().find(|one| name(*one) == wanted)
}

fn choices(part: &Part, reply: &PartReply, acceptance: bool) -> Vec<Action> {
    let choice = |id: String, title: &str, on: bool| Action { switch: true, ..Action::new(id, title).checked(on) };
    if acceptance {
        let one = |one: Checked| choice(format!("{RESULT}{}", name(one)), one.label(), reply.verdict == Some(one));
        return Checked::ALL.into_iter().map(one).collect();
    }
    let options = (1..).zip(&part.options);
    options.map(|(number, option)| choice(format!("{PICK}{number}"), option, reply.pick == Some(number))).collect()
}

const fn tone(reply: &PartReply) -> &'static str {
    match reply.verdict {
        Some(Checked::Pass) => "success",
        Some(Checked::Fail) => "danger",
        Some(Checked::Skip) | None => "",
    }
}

/// `depth` 是上面那張卡片的縮排
pub(super) fn cards(item: &Item, draft: &Reply, depth: u32, open: impl Fn(&str) -> bool) -> Vec<TabRow> {
    let acceptance = approval::is_acceptance(&item.kind);
    let waiting = item.state.waiting();
    let card = |(number, part): (usize, &Part)| {
        let (id, reply) = (format!("{}{NUMBER}{number}", item.id), draft.part(number));
        let unfolded = open(&id);
        let shown = TabRow {
            text: part.title.clone(),
            label: format!("{number}/{}", item.content.parts.len()),
            depth: depth.saturating_add(1),
            card: true,
            expanded: Some(unfolded),
            // 收起來時也看得到結果；打開時選項上就看得到
            status: if unfolded && waiting { String::new() } else { approval::result(part, &reply) },
            tone: tone(&reply).to_owned(),
            id,
            ..TabRow::default()
        };
        if !unfolded || !waiting {
            return TabRow { body: if unfolded { part.body.clone() } else { String::new() }, ..shown };
        }
        let hint = match (acceptance, part.options.is_empty()) {
            (true, _) => tr("Comment (optional)"),
            (false, true) => tr("Your answer"),
            (false, false) => tr("Something else (optional)"),
        };
        TabRow {
            body: part.body.clone(),
            choices: choices(part, &reply, acceptance),
            field: Some(Field::text(&format!("{COMMENT}{}", shown.id), hint, &reply.comment)),
            ..shown
        }
    };
    (1..).zip(&item.content.parts).map(card).collect()
}
