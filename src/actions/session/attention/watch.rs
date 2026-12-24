//! 找出要跳通知的事。

use std::collections::HashSet;

use super::Entry;

/// 找出要通知的：上次以來才出現的
#[derive(Debug, Default)]
pub struct Watch {
    /// 知道的事（`Entry::event`）；`None` 是還沒看過第一次
    known: Option<HashSet<String>>,
    /// 上一次才第一次看到的：再看到一次才算數，結束後馬上又接著跑的不通知
    fresh: HashSet<String>,
}

impl Watch {
    /// `present` 是使用者正看著視窗：不必通知，但記成知道了
    pub fn news(&mut self, entries: &[Entry], present: bool) -> Vec<Entry> {
        let counted = entries.iter().filter(|one| one.counts());
        let Some(known) = self.known.as_mut() else {
            // 開視窗時就在的不通知
            self.known = Some(counted.map(|one| one.event.clone()).collect());
            return Vec::new();
        };
        if present {
            known.extend(counted.map(|one| one.event.clone()));
            self.fresh.clear();
            return Vec::new();
        }
        let unknown = counted.filter(|one| !known.contains(&one.event));
        let (settled, fresh): (Vec<&Entry>, Vec<&Entry>) = unknown.partition(|one| self.fresh.contains(&one.event));
        known.extend(settled.iter().map(|one| one.event.clone()));
        self.fresh = fresh.into_iter().map(|one| one.event.clone()).collect();
        settled.into_iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::slice;

    use super::super::{Kind, Open};
    use super::{Entry, Watch};

    fn entry(event: &str) -> Entry {
        Entry {
            event: event.to_owned(),
            kind: Kind::Done,
            id: event.to_owned(),
            title: String::new(),
            directory: "/".into(),
            at: None,
            seen: false,
            quiet: false,
            open: Open::Session,
        }
    }

    #[test]
    fn only_things_that_appear_while_away_and_stay_are_news() {
        let mut watch = Watch::default();
        let news = |state: &mut Watch, all: &[Entry], present| {
            state.news(all, present).into_iter().map(|one| one.event).collect::<Vec<_>>()
        };
        let [old, blink, stays, muted] = ["old", "blink", "stays", "muted"].map(entry);
        let muted = Entry { quiet: true, ..muted };
        assert_eq!(news(&mut watch, slice::from_ref(&old), false).len(), 0);
        assert_eq!(news(&mut watch, &[old.clone(), blink], false).len(), 0);
        assert_eq!(news(&mut watch, &[old.clone(), stays.clone(), muted.clone()], false).len(), 0);
        let all = [old, stays, muted, entry("seen on screen")];
        assert_eq!(news(&mut watch, &all[..3], false), ["stays"]);
        assert_eq!(news(&mut watch, &all[..3], false).len(), 0);
        // 看著視窗時出現的，切走之後也不再通知
        assert_eq!(news(&mut watch, &all, true).len(), 0);
        assert_eq!(news(&mut watch, &all, false).len(), 0);
        assert_eq!(news(&mut watch, &all, false).len(), 0);
    }
}
