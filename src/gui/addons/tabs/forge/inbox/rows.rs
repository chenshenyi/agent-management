//! 通知匣的列：一個 repo 一組，底下一則一列。

use std::collections::BTreeSet;

use super::super::cards::age;
use am_core::locale::tr;
use am_forge::inbox::{Kind, Notice};
use am_plugin::{Action, TabRow};

/// 一則與一組的代號開頭；後面是通知的代號、repo 的網頁
pub(super) const NOTICE: &str = "notice:";
pub(super) const GROUP: &str = "repo:";

const fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Request => "request",
        Kind::Issue => "issue",
        Kind::Release => "tag",
        Kind::Pipeline => "pipeline",
        Kind::Discussion => "session",
        Kind::Commit | Kind::Other => "file",
    }
}

/// 屬於哪一組：repo，或整台主機（帳號的待辦）
pub(super) fn group(one: &Notice) -> String {
    format!("{}/{}", one.host, one.place)
}

/// 符合搜尋的字
pub(super) fn matches(one: &Notice, text: &str) -> bool {
    let text = text.trim().to_lowercase();
    [&one.place, &one.reference, &one.title, one.why()].iter().any(|field| field.to_lowercase().contains(&text))
}

fn read() -> Action {
    Action::new("read", tr("Mark as read on the website"))
}

/// 不能拖進對話：引用照分頁的資料夾去查，這裡多半是別的 repo 的
fn notice(one: &Notice) -> TabRow {
    // 大多數是這一種，寫了反而看不到找使用者的；窄的時候也先擠掉時間
    let why = if one.only_watching() { "" } else { one.why() };
    let parts = [why.to_owned(), age(&one.at)];
    TabRow {
        id: format!("{NOTICE}{}", one.code()),
        text: format!("{} {}", one.reference, one.title).trim_start().to_owned(),
        detail: parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
        detail_tone: one.tone().to_owned(),
        icon: icon(one.kind).to_owned(),
        depth: 1,
        buttons: vec![read().icon("check")],
        menu: vec![Action::new("web", tr("Open on the web")), read()],
        ..TabRow::default()
    }
}

/// `all` 最近的在前；組的先後照各自最近的那一則。好幾台主機時標題才寫主機
pub(super) fn listed(all: &[&Notice], folded: &BTreeSet<String>, several: bool) -> Vec<TabRow> {
    let mut groups: Vec<(String, Vec<&Notice>)> = Vec::new();
    for one in all {
        let name = group(one);
        match groups.iter_mut().find(|(known, _)| *known == name) {
            Some((_, members)) => members.push(one),
            None => groups.push((name, vec![one])),
        }
    }
    let mut rows = Vec::new();
    for (name, members) in groups {
        let place = members.first().map_or("", |one| one.place.as_str());
        let open = !folded.contains(&name);
        let web = (!place.is_empty()).then(|| Action::new("web", tr("Open on the web")));
        let clear = Action::new("read", tr("Mark all of them as read…"));
        rows.push(TabRow {
            id: format!("{GROUP}{name}"),
            text: if several || place.is_empty() { name.trim_end_matches('/') } else { place }.to_owned(),
            detail: members.len().to_string(),
            strong: true,
            expanded: Some(open),
            buttons: vec![clear.clone().icon("check")],
            menu: web.into_iter().chain([clear]).collect(),
            ..TabRow::default()
        });
        rows.extend(members.into_iter().filter(|_| open).map(notice));
    }
    rows
}
