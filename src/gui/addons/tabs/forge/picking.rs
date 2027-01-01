//! 勾選框改標籤、指派的人、里程碑，MR 另有 reviewer：網站上有的都列出來。issue 與 MR 共用。
//! 儲存時只送跟打開時不同的那幾個，別人同時加上的其他標籤不會被拿掉。

use std::iter;

use crate::model::approval::edit::Edit;
use am_core::locale::tr;
use am_forge::pull::detail::{Detail, Reviewer};
use am_forge::tracker::choices::Choices;
use am_forge::tracker::issue::Ticket;
use am_plugin::TabRow;

/// 列的代號開頭，後面是名稱
const LABEL: &str = "label:";
const PERSON: &str = "person:";
const REVIEWER: &str = "reviewer:";
const MILESTONE: &str = "milestone:";
/// 篩選框的代號
pub(super) const FILTER: &str = "pick";

/// 網站上的，或現在勾的
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Picked {
    labels: Vec<String>,
    people: Vec<String>,
    /// 空的是沒有
    milestone: String,
    /// 請了誰 review；issue 是 `None`
    reviewers: Option<Vec<String>>,
    /// 列著但拿不掉的 reviewer（已經看過的）
    fixed: Vec<String>,
    /// MR 的作者：不能請自己看
    author: String,
}

impl Picked {
    pub(super) fn of_issue(one: &Ticket) -> Self {
        Self {
            labels: one.labels.clone(),
            people: one.assignees.clone(),
            milestone: one.milestone.clone(),
            ..Self::default()
        }
    }

    pub(super) fn of_request(one: &Detail) -> Self {
        let (free, fixed): (Vec<_>, Vec<_>) = one.reviewers.iter().partition(|reviewer| reviewer.removable);
        let names = |all: Vec<&Reviewer>| all.into_iter().map(|reviewer| reviewer.name.clone()).collect();
        Self {
            labels: one.labels.clone(),
            people: one.assignees.clone(),
            milestone: one.milestone.clone(),
            reviewers: Some(names(free)),
            fixed: names(fixed),
            author: one.author.clone(),
        }
    }
}

/// 打開時網站上的，與現在勾的
#[derive(Debug, Clone, Default)]
pub(super) struct Picking {
    before: Picked,
    now: Picked,
    pub filter: String,
}

fn flip(names: &mut Vec<String>, name: &str) {
    if let Some(at) = names.iter().position(|one| one == name) {
        names.remove(at);
    } else {
        names.push(name.to_owned());
    }
}

/// 這一列是不是表單裡可以勾的
pub(super) fn is(item: &str) -> bool {
    [LABEL, PERSON, REVIEWER, MILESTONE].iter().any(|kind| item.starts_with(kind))
}

/// 在 `names` 裡、不在 `others` 裡的
fn beyond(names: &[String], others: &[String]) -> Vec<String> {
    names.iter().filter(|one| !others.contains(one)).cloned().collect()
}

impl Picking {
    pub(super) fn new(before: Picked) -> Self {
        Self { now: before.clone(), before, filter: String::new() }
    }

    /// 還沒動過時，網站上的新樣子讀好了就照它；動過之後不換，勾到一半的不會跑掉
    pub(super) fn follow(&mut self, latest: Picked) {
        if self.now == self.before {
            self.now = latest.clone();
            self.before = latest;
        }
    }

    pub(super) fn toggle(&mut self, item: &str) {
        if let Some(name) = item.strip_prefix(LABEL) {
            flip(&mut self.now.labels, name);
        } else if let Some(name) = item.strip_prefix(PERSON) {
            flip(&mut self.now.people, name);
        } else if let Some(name) = item.strip_prefix(REVIEWER) {
            flip(self.now.reviewers.get_or_insert_default(), name);
        } else if let Some(name) = item.strip_prefix(MILESTONE) {
            // 只能在一個里程碑裡：再點一次就是拿掉
            self.now.milestone = if self.now.milestone == name { String::new() } else { name.to_owned() };
        }
    }

    pub(super) fn change(&self) -> Edit {
        let (before, now) = (&self.before, &self.now);
        let (asked, asking) =
            (before.reviewers.as_deref().unwrap_or_default(), now.reviewers.as_deref().unwrap_or_default());
        Edit {
            add_labels: beyond(&now.labels, &before.labels),
            remove_labels: beyond(&before.labels, &now.labels),
            assign: beyond(&now.people, &before.people),
            unassign: beyond(&before.people, &now.people),
            milestone: (now.milestone != before.milestone).then(|| now.milestone.clone()),
            add_reviewers: beyond(asking, asked),
            remove_reviewers: beyond(asked, asking),
            ..Edit::default()
        }
    }

    /// 一段：打開時就有的在前面（不在網站的清單上也列，例如已關閉的里程碑），接著網站上其他的
    fn section(&self, title: &str, prefix: &str, [before, now, offered]: [&[String]; 3]) -> Vec<TabRow> {
        let wanted = self.filter.trim().to_lowercase();
        let all = before.iter().cloned().chain(beyond(offered, before));
        let names: Vec<String> = all.filter(|name| name.to_lowercase().contains(&wanted)).collect();
        if names.is_empty() && !wanted.is_empty() {
            return Vec::new();
        }
        let heading = TabRow { text: title.to_owned(), strong: true, ..TabRow::default() };
        let none = names.is_empty().then(|| TabRow::note(tr("None")));
        let one = |name: String| {
            // 命令列工具用逗號分開標籤，帶逗號的送不了
            let fixed = prefix == LABEL && name.contains(',');
            TabRow {
                id: if fixed { String::new() } else { format!("{prefix}{name}") },
                checked: (!fixed).then(|| now.contains(&name)),
                detail: if fixed { tr("Change it on the website").to_owned() } else { String::new() },
                text: name,
                depth: 1,
                ..TabRow::default()
            }
        };
        iter::once(heading).chain(none).chain(names.into_iter().map(one)).collect()
    }

    pub(super) fn rows(&self, offered: &Choices) -> Vec<TabRow> {
        let (before, now) = (&self.before, &self.now);
        let single = |name: &str| (!name.is_empty()).then(|| name.to_owned()).into_iter().collect::<Vec<_>>();
        let [was, is] = [&before.milestone, &now.milestone].map(|name| single(name));
        let reviewers = before.reviewers.as_deref().zip(now.reviewers.as_deref()).map(|(asked, asking)| {
            let skipped: Vec<String> = before.fixed.iter().chain([&before.author]).cloned().collect();
            let free = beyond(&offered.people, &skipped);
            self.section(tr("Reviewers"), REVIEWER, [asked, asking, &free])
        });
        [
            reviewers.unwrap_or_default(),
            self.section(tr("Labels"), LABEL, [&before.labels, &now.labels, &offered.labels]),
            self.section(tr("Assignees"), PERSON, [&before.people, &now.people, &offered.people]),
            self.section(tr("Milestone"), MILESTONE, [&was, &is, &offered.milestones]),
        ]
        .concat()
    }
}
