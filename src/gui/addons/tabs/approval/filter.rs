//! 核可分頁的篩選：待核可或處理過的、送到哪裡；選了才往下展開一層（GitHub → PR → 開 PR）。

use std::collections::BTreeSet;

use crate::model::approval::Item;
use crate::model::approval::kind::{Kind, SERVICES, covers, place};
use am_core::locale::tr;
use am_plugin::Action;

/// 標籤列不會自動換行，一行放幾個
const PER_LINE: usize = 3;

/// 看哪些
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum View {
    /// 等著核可與送出中的
    #[default]
    Pending,
    /// 使用者先放著的
    Paused,
    Handled,
}

impl View {
    const fn of(item: &Item) -> Self {
        match (item.state.handled(), item.paused.is_some()) {
            (true, _) => Self::Handled,
            (false, true) => Self::Paused,
            (false, false) => Self::Pending,
        }
    }
}

#[derive(Debug, Default)]
pub struct Filter {
    pub view: View,
    services: BTreeSet<String>,
    /// `github/pr`
    groups: BTreeSet<String>,
    /// `github:pr`
    kinds: BTreeSet<String>,
}

fn service_of(kind: &str) -> &str {
    kind.split_once(':').map_or(kind, |(service, _)| service)
}

/// 分類屬於哪一組，寫成 `github/pr`
fn group_of(kind: &str) -> Option<String> {
    place(kind).map(|(service, group, _)| format!("{}/{}", service.id, group.id))
}

fn option(id: String, title: String, section: String, checked: bool) -> Action {
    Action { id, title, section, checked, ..Action::default() }
}

/// 服務的標籤只留一行，多出來沒選到的拿出來（收進「⋯」，代號不變）
pub fn overflow(options: &mut Vec<Action>) -> Vec<Action> {
    let services = |one: &Action| one.section.starts_with("service");
    let chosen = options.iter().filter(|one| services(one) && one.checked).count();
    let mut room = PER_LINE.saturating_sub(chosen);
    let mut taken = Vec::new();
    options.retain_mut(|one| {
        if !services(one) {
            return true;
        }
        "service".clone_into(&mut one.section);
        if one.checked {
            return true;
        }
        let kept = room > 0;
        room = room.saturating_sub(1);
        if !kept {
            taken.push(one.clone());
        }
        kept
    });
    taken
}

fn counted(label: &str, count: usize) -> String {
    if count == 0 { label.to_owned() } else { format!("{label} {count}") }
}

impl Filter {
    /// 按了一個標籤；不認得的回傳 `false`
    pub fn toggle(&mut self, key: &str) -> bool {
        let flip = |set: &mut BTreeSet<String>, name: &str| {
            if !set.remove(name) {
                set.insert(name.to_owned());
            }
        };
        match key.split_once(':') {
            Some(("state", state)) => {
                self.view = match state {
                    "handled" => View::Handled,
                    "paused" => View::Paused,
                    _ => View::Pending,
                }
            }
            Some(("service", name)) => {
                flip(&mut self.services, name);
                // 收起來的細項不能還在篩
                self.groups.retain(|group| group.split_once('/').is_none_or(|(service, _)| service != name));
                self.kinds.retain(|kind| service_of(kind) != name);
            }
            Some(("group", name)) => {
                flip(&mut self.groups, name);
                self.kinds.retain(|kind| !covers(name, kind));
            }
            Some(("kind", name)) => flip(&mut self.kinds, name),
            _ => return false,
        }
        true
    }

    fn in_state(&self, item: &Item) -> bool {
        View::of(item) == self.view
    }

    /// 每一層各自看：同一個上層底下有選的，就要是選到的其中一個
    pub fn accepts(&self, item: &Item) -> bool {
        let service = service_of(&item.kind);
        let group = group_of(&item.kind);
        let beside = |other: &String| other.split_once('/').is_some_and(|(of, _)| of == service);
        self.in_state(item)
            && (self.services.is_empty() || self.services.contains(service))
            && (!self.groups.iter().any(beside) || group.as_ref().is_some_and(|one| self.groups.contains(one)))
            && (!self.kinds.iter().any(|kind| group_of(kind) == group) || self.kinds.contains(&item.kind))
    }

    /// 標籤；數字是目前狀態底下的
    pub fn options(&self, items: &[Item]) -> Vec<Action> {
        let of = |view| items.iter().filter(|one| View::of(one) == view).count();
        let state = |id: &str, title, view| option(format!("state:{id}"), title, "state".into(), self.view == view);
        let mut found = vec![state("pending", counted(tr("Pending"), of(View::Pending)), View::Pending)];
        // 平常沒有；看著它時最後一個恢復了，標籤要留著
        if of(View::Paused) > 0 || self.view == View::Paused {
            found.push(state("paused", counted(tr("On hold"), of(View::Paused)), View::Paused));
        }
        found.push(state("handled", tr("Handled").to_owned(), View::Handled));
        // 沒有項目的不列；篩著的要留著才關得掉
        let listed: Vec<_> =
            SERVICES.iter().filter(|one| self.services.contains(one.id) || self.count(items, one.id) > 0).collect();
        found.extend(listed.iter().map(|service| {
            let title = counted(service.label.tr(), self.count(items, service.id));
            let on = self.services.contains(service.id);
            option(format!("service:{}", service.id), title, "service".into(), on)
        }));
        // 同時展開好幾個服務時，寫出是哪一個的
        let several = self.services.len() > 1;
        for service in SERVICES.iter().filter(|one| self.services.contains(one.id)) {
            let prefix = if several { format!("{} ", service.label) } else { String::new() };
            // 沒有分組的直接列細項
            if let [only] = service.groups {
                found.extend(self.kinds(items, service.id, &prefix, service.id, only.kinds));
                continue;
            }
            for (line, groups) in service.groups.chunks(PER_LINE).enumerate() {
                found.extend(groups.iter().map(|group| {
                    let name = format!("{}/{}", service.id, group.id);
                    let title = format!("{prefix}{}", counted(group.label.tr(), self.count(items, &name)));
                    let on = self.groups.contains(&name);
                    option(format!("group:{name}"), title, format!("{}{line}", service.id), on)
                }));
            }
            for group in service.groups {
                let name = format!("{}/{}", service.id, group.id);
                if self.groups.contains(&name) {
                    // 緊接在寫了服務名稱的那一組下面，不再重複，窄的側欄才放得下
                    found.extend(self.kinds(items, service.id, "", &name, group.kinds));
                }
            }
        }
        found
    }

    fn count(&self, items: &[Item], wanted: &str) -> usize {
        items.iter().filter(|one| self.in_state(one) && covers(wanted, &one.kind)).count()
    }

    /// 一組底下的細項；只有一種的不必再展開
    fn kinds(&self, items: &[Item], service: &str, prefix: &str, section: &str, kinds: &[Kind]) -> Vec<Action> {
        if kinds.len() < 2 {
            return Vec::new();
        }
        let shown = kinds.chunks(PER_LINE).enumerate().flat_map(|(line, some)| {
            some.iter().map(move |kind| {
                let name = format!("{service}:{}", kind.id);
                let title = format!("{prefix}{}", counted(kind.label.tr(), self.count(items, &name)));
                let on = self.kinds.contains(&name);
                option(format!("kind:{name}"), title, format!("{section}{line}"), on)
            })
        });
        shown.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Filter;
    use crate::model::approval::{Item, State};

    #[test]
    fn a_service_opens_its_kinds_and_closing_it_forgets_them() {
        let item = |kind: &str, state| Item { kind: kind.to_owned(), state, ..Item::default() };
        let all = [
            item("github:pr", State::Pending),
            item("github:merge", State::Pending),
            item("github:issue", State::Failed),
            item("jira:issue", State::Sending),
            item("git:push", State::Done),
        ];
        let mut filter = Filter::default();
        let shown = |chosen: &Filter| {
            all.iter().filter(|one| chosen.accepts(one)).map(|one| one.kind.as_str()).collect::<Vec<_>>()
        };
        let titles = |chosen: &Filter| chosen.options(&all).into_iter().map(|one| one.title).collect::<Vec<_>>();
        assert_eq!(shown(&filter), ["github:pr", "github:merge", "github:issue", "jira:issue"]);
        assert_eq!(titles(&filter), ["Pending 4", "Handled", "GitHub 3", "Jira 1"]);

        // 一次只長出一層
        filter.toggle("service:github");
        assert_eq!(titles(&filter)[4..], ["PR 2", "Issue 1", "Milestone", "Pipeline", "Release"]);
        filter.toggle("group:github/pr");
        assert_eq!(shown(&filter), ["github:pr", "github:merge"]);
        assert_eq!(titles(&filter)[9..11], ["Open PR 1", "PR comment"]);
        filter.toggle("kind:github:merge");
        assert_eq!(shown(&filter), ["github:merge"]);
        // 選了 PR 的細項，不影響同時選的另一組
        filter.toggle("group:github/issue");
        assert_eq!(shown(&filter), ["github:merge", "github:issue"]);
        // 收起一組，它的細項不能還在篩
        filter.toggle("group:github/pr");
        filter.toggle("group:github/pr");
        assert_eq!(shown(&filter), ["github:pr", "github:merge", "github:issue"]);

        filter.toggle("service:jira");
        assert_eq!(shown(&filter).len(), 4);
        assert!(titles(&filter).contains(&"Jira Create issue 1".to_owned()));
        assert!(titles(&filter).contains(&"GitHub PR 2".to_owned()));
        assert!(titles(&filter).contains(&"Open PR 1".to_owned()));
        filter.toggle("service:github");
        filter.toggle("service:jira");
        assert_eq!(shown(&filter).len(), 4);
        // 只有一種的不展開
        filter.toggle("service:git");
        assert_eq!(titles(&filter), ["Pending 4", "Handled", "GitHub 3", "Jira 1", "Git"]);
        filter.toggle("service:git");
        assert_eq!(titles(&filter).len(), 4);
        filter.toggle("state:handled");
        assert_eq!(shown(&filter), ["git:push"]);
        assert!(!filter.toggle("nonsense"));
    }
}
