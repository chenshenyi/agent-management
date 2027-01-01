//! 一個 MR 的資料列：誰 review、標籤、指派給誰、里程碑與每一個檢查。側欄的 MR 分頁與中間欄的頁共用。

use super::super::pipeline::rows::icon;
use super::desk::{
    ASK_APPROVE, ASK_CANCEL_AUTO, ASK_CLOSE, ASK_DRAFT, ASK_READY, ASK_REOPEN, ASK_UPDATE, EDIT, OPEN_MERGE,
    OPEN_REVIEW,
};
use am_core::locale::tr;
use am_forge::MrState;
use am_forge::pull::detail::Detail;
use am_forge::runs::{Job, Status, took};
use am_plugin::{Action, TabRow};

/// 一個檢查的代號開頭，後面是它的網址
pub(super) const CHECK: &str = "check:";
/// 一種資料（標籤、指派…），點了就改
pub(super) const FIELD: &str = "field:";

/// 最常用的放在上面直接按；`busy` 是正在送
pub(super) fn main_actions(one: &Detail, busy: bool) -> Vec<Action> {
    // 已經設定自動合併的不必再按什麼：取消在「會自己合併」那一列與「⋯」，現在就合併也在「⋯」
    let merge = || (!one.auto_merge).then(|| Action::new(OPEN_MERGE, tr("Merge…")));
    let found = match one.state {
        MrState::Merged => Vec::new(),
        MrState::Closed => vec![Action::new(ASK_REOPEN, tr("Reopen MR…"))],
        MrState::Draft if one.mine => vec![Action::new(ASK_READY, tr("Ready for review…"))],
        MrState::Open if one.mine => merge().into_iter().collect(),
        MrState::Open | MrState::Draft => {
            let request = Action::new(OPEN_REVIEW, tr("Request changes…"));
            [Action::new(ASK_APPROVE, tr("Approve…")), request].into_iter().chain(merge()).collect()
        }
    };
    found.into_iter().map(|action| action.disabled(busy)).collect()
}

/// 不常用的，收在「⋯」
pub(super) fn other_actions(one: &Detail) -> Vec<Action> {
    if !one.state.is_open() {
        return Vec::new();
    }
    let update = one.behind.then(|| Action::new(ASK_UPDATE, tr("Update branch…")));
    let draft = (one.state == MrState::Open).then(|| Action::new(ASK_DRAFT, tr("Convert to draft…")));
    let waiting = [(ASK_CANCEL_AUTO, tr("Cancel auto-merge…")), (OPEN_MERGE, tr("Merge…"))];
    let waiting = waiting.into_iter().filter(|_| one.auto_merge).map(|(id, title)| Action::new(id, title));
    waiting.chain(update).chain(draft).chain([Action::new(ASK_CLOSE, tr("Close MR…"))]).collect()
}

fn names(all: &[String]) -> String {
    if all.is_empty() { tr("None").to_owned() } else { all.join(tr(", ")) }
}

/// 離合併還差什麼；落後目標分支那一列帶著更新的按鈕
pub(super) fn standing(one: &Detail) -> Vec<TabRow> {
    let facts = one.facts.iter().map(|fact| (fact.text.clone(), fact.tone, Vec::new()));
    let update = || vec![Action::new(ASK_UPDATE, tr("Update branch…")).icon("refresh")];
    let lag = one.lag().map(|text| (text.to_owned(), "warning", update()));
    let cancel = || vec![Action::new(ASK_CANCEL_AUTO, tr("Cancel auto-merge…")).icon("close")];
    let waiting = one.waiting().map(|text| (text.to_owned(), "success", cancel()));
    let problems = one.problems.iter().map(|problem| (problem.clone(), "danger", Vec::new()));
    waiting
        .into_iter()
        .chain(facts)
        .chain(lag)
        .chain(problems)
        .map(|(text, tone, buttons)| TabRow { text, tone: tone.to_owned(), buttons, ..TabRow::default() })
        .collect()
}

/// 側欄用的：一種一列，點了就改
pub(super) fn fields(one: &Detail) -> Vec<TabRow> {
    let reviewers: Vec<String> = one.reviewers.iter().map(|one| one.name.clone()).collect();
    let milestone: Vec<String> = Some(one.milestone.clone()).filter(|name| !name.is_empty()).into_iter().collect();
    let all = [
        ("reviewers", tr("Reviewers"), &reviewers),
        ("assignees", tr("Assignees"), &one.assignees),
        ("labels", tr("Labels"), &one.labels),
        ("milestone", tr("Milestone"), &milestone),
    ];
    all.into_iter()
        .map(|(id, title, names_of)| TabRow {
            id: format!("{FIELD}{id}"),
            text: title.to_owned(),
            detail: names(names_of),
            depth: 1,
            buttons: vec![Action::new(EDIT, tr("Edit labels, people and milestone")).icon("note")],
            ..TabRow::default()
        })
        .collect()
}

/// 最要緊的結果有幾個、全部幾個，與它的語意色；每一個的結果在底下各自的列
pub(super) fn checks_summary(checks: &[Job]) -> (String, &'static str) {
    let order = [
        Status::Failed,
        Status::Running,
        Status::Waiting,
        Status::Manual,
        Status::Passed,
        Status::Cancelled,
        Status::Skipped,
    ];
    let Some(worst) = order.into_iter().find(|kind| checks.iter().any(|one| one.status == *kind)) else {
        return (String::new(), "muted");
    };
    let count = checks.iter().filter(|one| one.status == worst).count();
    (format!("{} {count}/{}", worst.label(""), checks.len()), worst.tone())
}

pub(super) fn check(one: &Job, depth: u32) -> TabRow {
    let allowed = one.allow_failure && one.status == Status::Failed;
    TabRow {
        id: format!("{CHECK}{}", one.url),
        text: one.name.clone(),
        detail: one.seconds.map_or_else(|| one.state.clone(), took),
        detail_tone: if allowed { "warning" } else { one.status.tone() }.to_owned(),
        icon: icon(one.status).to_owned(),
        spin: one.status == Status::Running,
        depth,
        menu: vec![Action::new("web", tr("Open on the web"))],
        ..TabRow::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{checks_summary, fields, main_actions, other_actions, standing};
    use crate::gui::addons::tabs::forge::mr::page::tests::example;
    use am_forge::MrState;
    use am_forge::pull::detail::Detail;
    use am_forge::runs::{Job, Status};

    #[test]
    fn my_own_mr_cannot_be_approved_and_a_closed_one_can_only_be_reopened() {
        let ids = |one: &Detail| main_actions(one, false).into_iter().map(|one| one.id).collect::<Vec<_>>();
        let theirs = example();
        assert_eq!(ids(&theirs), ["approve-ask", "review-open", "merge-open"]);
        assert_eq!(ids(&Detail { mine: true, ..example() }), ["merge-open"]);
        assert_eq!(ids(&Detail { mine: true, state: MrState::Draft, ..example() }), ["ready-ask"]);
        let closed = Detail { state: MrState::Closed, ..example() };
        assert_eq!(ids(&closed), ["reopen-ask"]);
        assert_eq!(other_actions(&closed), []);
        assert!(main_actions(&theirs, true).iter().all(|one| one.disabled));
    }

    #[test]
    fn a_merge_that_is_waiting_can_be_called_off_right_there() {
        let waiting = Detail { mine: true, auto_merge: true, ..example() };
        let ids = |all: Vec<am_plugin::Action>| all.into_iter().map(|one| one.id).collect::<Vec<_>>();
        assert_eq!(ids(main_actions(&waiting, false)), [""; 0], "nothing is left to press");
        let others = ids(other_actions(&waiting));
        assert_eq!(others[..2], ["auto-off-ask", "merge-open"], "merging now is still possible");
        let first = standing(&waiting).remove(0);
        assert_eq!((first.tone.as_str(), first.buttons[0].id.as_str()), ("success", "auto-off-ask"));
        assert!(standing(&example()).iter().all(|row| row.buttons.iter().all(|one| one.id != "auto-off-ask")));
    }

    #[test]
    fn the_worst_result_comes_first() {
        let job = |status| Job { status, ..Job::default() };
        let checks = [job(Status::Passed), job(Status::Failed), job(Status::Passed)];
        assert_eq!(checks_summary(&checks), ("Failed 1/3".to_owned(), "danger"));
        assert_eq!(checks_summary(&[]), (String::new(), "muted"));
        assert_eq!(fields(&example()).iter().filter(|one| one.detail == "None").count(), 1);
    }
}
