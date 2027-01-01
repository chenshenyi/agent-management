//! 右邊的資料：離合併還差什麼、誰 review 了、指派給誰、標籤、里程碑、每一個檢查與會關掉的 issue。

use super::super::desk::EDIT;
use super::super::facts::{check, checks_summary, standing};
use crate::gui::addons::tabs::forge::{entry, heading, referred};
use am_core::locale::tr;
use am_forge::pull::detail::Detail;
use am_plugin::{Action, TabRow};

fn title(text: &str) -> TabRow {
    let edit = Action::new(EDIT, tr("Edit labels, people and milestone")).icon("note");
    TabRow { text: text.to_owned(), strong: true, buttons: vec![edit], ..TabRow::default() }
}

fn listed(names: &[String]) -> Vec<TabRow> {
    if names.is_empty() {
        return vec![TabRow::note(tr("None"))];
    }
    names.iter().map(|name| TabRow { text: name.clone(), depth: 1, ..TabRow::default() }).collect()
}

pub(super) fn rows(one: &Detail) -> Vec<TabRow> {
    let mut all = standing(one);
    all.push(title(tr("Reviewers")));
    if one.reviewers.is_empty() {
        all.push(TabRow::note(tr("None")));
    }
    all.extend(one.reviewers.iter().map(|reviewer| TabRow {
        text: reviewer.name.clone(),
        detail: reviewer.opinion.label().to_owned(),
        detail_tone: reviewer.opinion.tone().to_owned(),
        depth: 1,
        ..TabRow::default()
    }));
    let milestone: Vec<String> = Some(one.milestone.clone()).filter(|name| !name.is_empty()).into_iter().collect();
    for (text, names) in [(tr("Assignees"), &one.assignees), (tr("Labels"), &one.labels), (tr("Milestone"), &milestone)]
    {
        all.push(title(text));
        all.extend(listed(names));
    }
    if !one.checks.is_empty() {
        let (detail, tone) = checks_summary(&one.checks);
        let text = tr("Checks").to_owned();
        all.push(TabRow { text, detail, detail_tone: tone.to_owned(), strong: true, ..TabRow::default() });
        all.extend(one.checks.iter().map(|job| check(job, 1)));
    }
    if !one.closes.is_empty() {
        all.push(heading(tr("Closed by merging"), one.closes.len()));
        all.extend(one.closes.iter().map(|issue| referred("issue", issue, entry(issue, 1))));
    }
    all
}
