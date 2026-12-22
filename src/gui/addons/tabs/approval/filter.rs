//! 核可分頁的篩選：待核可或處理過的、送到哪裡，選了一個服務再展開它的細項。

use std::collections::BTreeSet;

use crate::model::approval::Item;
use crate::model::approval::kind::SERVICES;
use am_core::locale::tr;
use am_plugin::Action;

/// 標籤列不會自動換行，一行放幾個
const PER_LINE: usize = 3;

#[derive(Debug, Default)]
pub struct Filter {
    /// 看處理過的；不然是等著核可與送出中的
    pub handled: bool,
    services: BTreeSet<String>,
    kinds: BTreeSet<String>,
}

fn service_of(kind: &str) -> &str {
    kind.split_once(':').map_or(kind, |(service, _)| service)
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
            Some(("state", state)) => self.handled = state == "handled",
            Some(("service", name)) => {
                flip(&mut self.services, name);
                // 收起來的細項不能還在篩
                self.kinds.retain(|kind| service_of(kind) != name);
            }
            Some(("kind", name)) => flip(&mut self.kinds, name),
            _ => return false,
        }
        true
    }

    const fn in_state(&self, item: &Item) -> bool {
        item.state.handled() == self.handled
    }

    pub fn accepts(&self, item: &Item) -> bool {
        let service = service_of(&item.kind);
        let narrowed = self.kinds.iter().any(|kind| service_of(kind) == service);
        self.in_state(item)
            && (self.services.is_empty() || self.services.contains(service))
            && (!narrowed || self.kinds.contains(&item.kind))
    }

    /// 標籤；數字是目前狀態底下的
    pub fn options(&self, items: &[Item]) -> Vec<Action> {
        let option = |id: String, title: String, section: String, checked: bool| Action {
            id,
            title,
            section,
            checked,
            ..Action::default()
        };
        let pending = items.iter().filter(|one| !one.state.handled()).count();
        let mut found = vec![
            option("state:pending".into(), counted(tr("Pending"), pending), "state".into(), !self.handled),
            option("state:handled".into(), tr("Handled").into(), "state".into(), self.handled),
        ];
        let count =
            |wanted: &dyn Fn(&str) -> bool| items.iter().filter(|one| self.in_state(one) && wanted(&one.kind)).count();
        for (line, services) in SERVICES.chunks(PER_LINE).enumerate() {
            found.extend(services.iter().map(|service| {
                let title = counted(service.label.tr(), count(&|kind| service_of(kind) == service.id));
                let on = self.services.contains(service.id);
                option(format!("service:{}", service.id), title, format!("service{line}"), on)
            }));
        }
        for service in SERVICES.iter().filter(|one| self.services.contains(one.id)) {
            for (line, kinds) in service.kinds.chunks(PER_LINE).enumerate() {
                found.extend(kinds.iter().map(|kind| {
                    let name = format!("{}:{}", service.id, kind.id);
                    let mut title = counted(kind.label.tr(), count(&|one| one == name));
                    if self.services.len() > 1 {
                        title = format!("{} {title}", service.label);
                    }
                    let on = self.kinds.contains(&name);
                    option(format!("kind:{name}"), title, format!("{}{line}", service.id), on)
                }));
            }
        }
        found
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
            item("github:issue", State::Failed),
            item("jira:issue", State::Sending),
            item("git:push", State::Done),
        ];
        let mut filter = Filter::default();
        let shown = |chosen: &Filter| {
            all.iter().filter(|one| chosen.accepts(one)).map(|one| one.kind.as_str()).collect::<Vec<_>>()
        };
        let titles = |chosen: &Filter| chosen.options(&all).into_iter().map(|one| one.title).collect::<Vec<_>>();
        assert_eq!(shown(&filter), ["github:pr", "github:issue", "jira:issue"]);
        assert_eq!(
            titles(&filter),
            ["Pending 3", "Handled", "GitHub 2", "GitLab", "Jira 1", "Git", "Acceptance", "Proposal"]
        );

        assert!(filter.toggle("service:github") && filter.toggle("kind:github:pr"));
        assert_eq!(shown(&filter), ["github:pr"]);
        assert!(titles(&filter).contains(&"Open PR 1".to_owned()));
        filter.toggle("service:jira");
        assert_eq!(shown(&filter), ["github:pr", "jira:issue"]);
        assert!(titles(&filter).contains(&"Jira Create issue 1".to_owned()));
        filter.toggle("service:github");
        filter.toggle("service:jira");
        assert_eq!(shown(&filter).len(), 3);
        filter.toggle("state:handled");
        assert_eq!(shown(&filter), ["git:push"]);
        assert!(!filter.toggle("nonsense"));
    }
}
