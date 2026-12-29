//! 沒做完的項目在等什麼、誰才能做。

use serde::{Deserialize, Serialize};

use am_core::locale::{tr, tr_in};
use am_core::trf;

use crate::{Item, Kind};

/// 等誰；宣告的順序就是分頁上分區的順序
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waits {
    #[default]
    User,
    /// 其他人，例如 review
    Others,
    /// 建置、佇列、pipeline
    System,
}

impl Waits {
    pub const ALL: [Self; 3] = [Self::User, Self::Others, Self::System];

    /// 命令列與 `todos.json` 裡的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Others => "others",
            Self::System => "system",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::User => tr_in("to-do", "Waiting for you"),
            Self::Others => tr("Waiting for others"),
            Self::System => tr("Waiting for the system"),
        }
    }

    /// # Errors
    ///
    /// 沒有這個對象。
    pub fn parse(name: &str) -> Result<Self, String> {
        let known = Self::ALL.map(Self::name).join(tr(", "));
        Self::ALL
            .into_iter()
            .find(|one| one.name() == name)
            .ok_or_else(|| trf!("Nobody to wait for is called {name} (available: {known})", name, known))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wait {
    pub kind: Waits,
    /// 等什麼，一句話
    #[serde(skip_serializing_if = "String::is_empty")]
    pub what: String,
    /// 看進度的網址
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    /// `what` 寫到的核可卡片：全部回答後就不等了
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<String>,
}

/// 誰做這一項
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    #[default]
    Agent,
    /// 只有使用者能做
    User,
}

impl Owner {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::User => "user",
        }
    }

    #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde 的 skip_serializing_if 給的是參照")]
    pub(crate) const fn is_agent(&self) -> bool {
        matches!(self, Self::Agent)
    }

    /// # Errors
    ///
    /// 不是 `agent` 或 `user`。
    pub fn parse(name: &str) -> Result<Self, String> {
        let found = [Self::Agent, Self::User].into_iter().find(|one| one.name() == name);
        found.ok_or_else(|| trf!("A to-do is done by either agent or user, not {name}", name))
    }
}

/// 改一項的等待與誰做；沒給的照舊
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    pub wait: Step,
    pub what: Option<String>,
    pub link: Option<String>,
    pub owner: Option<Owner>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Keep,
    /// 不等了
    Clear,
    For(Waits),
}

impl Change {
    /// 改 `item`；`is_card` 認得出核可卡片的代號
    ///
    /// # Errors
    ///
    /// 沒有在等卻寫了等什麼，或網址不是網址。
    pub fn apply(self, item: &mut Item, is_card: impl Fn(&str) -> bool) -> Result<(), String> {
        let link = self.link.map(|one| one.trim().to_owned());
        if link.as_deref().is_some_and(|one| !one.is_empty() && !is_web(one)) {
            return Err(trf!("“{text}” is not a web address", text = link.unwrap_or_default()));
        }
        match self.wait {
            Step::Clear => item.wait = None,
            // 換一個對象等，原本寫的就不適用了
            Step::For(kind) if item.wait.as_ref().is_none_or(|one| one.kind != kind) => {
                item.wait = Some(Wait { kind, ..Wait::default() });
            }
            Step::Keep | Step::For(_) => {}
        }
        if self.what.is_some() || link.is_some() {
            let wait = item.wait.as_mut().ok_or_else(|| tr("Say who it is waiting for first (--wait)").to_owned())?;
            if let Some(what) = self.what {
                what.trim().clone_into(&mut wait.what);
                let words = wait.what.split(|one: char| !one.is_ascii_alphanumeric());
                wait.cards = words.filter(|one| is_card(one)).map(str::to_owned).collect();
            }
            wait.link = link.unwrap_or_else(|| wait.link.clone());
        }
        item.owner = self.owner.unwrap_or(item.owner);
        Ok(())
    }
}

/// 打得開的網址
#[must_use]
pub fn is_web(text: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| text.starts_with(scheme))
}

impl Item {
    /// 沒做完而停著等誰；類型是「等你決定」「等 review」的也算
    #[must_use]
    pub fn waiting(&self) -> Option<Waits> {
        if self.done {
            return None;
        }
        if self.asks_user() {
            return Some(Waits::User);
        }
        self.wait.as_ref().map(|one| one.kind).or(match self.kind {
            Kind::Decision => Some(Waits::User),
            Kind::Review => Some(Waits::Others),
            Kind::Todo | Kind::Running => None,
        })
    }

    /// 明確寫了要使用者做或等使用者的
    #[must_use]
    pub fn asks_user(&self) -> bool {
        !self.done && (self.owner == Owner::User || self.wait.as_ref().is_some_and(|one| one.kind == Waits::User))
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, Owner, Step, Waits};
    use crate::{Item, Kind, Todos, View, visible};

    fn item() -> Item {
        serde_json::from_str(r#"{"id":"x","text":"t","done":false,"created_at":""}"#).unwrap()
    }

    fn change(wait: Step, what: &str) -> Change {
        Change { wait, what: Some(what.to_owned()), ..Change::default() }
    }

    #[test]
    fn what_it_waits_for_belongs_to_who_it_waits_for() {
        let mut one = item();
        assert!(change(Step::Keep, "MR").apply(&mut one, |_| false).unwrap_err().contains("--wait"));
        let link = Change { link: Some("https://x.test/1".to_owned()), ..change(Step::For(Waits::Others), " MR ") };
        link.apply(&mut one, |_| false).unwrap();
        assert_eq!((one.waiting(), one.asks_user()), (Some(Waits::Others), false));
        let bad = Change { link: Some("file:///etc".to_owned()), ..Change::default() };
        assert!(bad.apply(&mut one, |_| false).is_err());
        change(Step::For(Waits::Others), "again").apply(&mut one, |_| false).unwrap();
        let written = |found: &Item| found.wait.clone().map(|wait| (wait.what, wait.link)).unwrap();
        assert_eq!(written(&one), ("again".to_owned(), "https://x.test/1".to_owned()));
        Change { wait: Step::For(Waits::System), ..Change::default() }.apply(&mut one, |_| false).unwrap();
        assert_eq!(written(&one), (String::new(), String::new()));
        Change { wait: Step::Clear, owner: Some(Owner::User), ..Change::default() }.apply(&mut one, |_| false).unwrap();
        assert_eq!((one.waiting(), one.wait.is_none()), (Some(Waits::User), true));
        one.done = true;
        assert_eq!((one.waiting(), one.asks_user()), (None, false));
    }

    #[test]
    fn it_stops_waiting_once_every_card_it_names_is_answered() {
        let mut one = item();
        change(Step::For(Waits::User), "回卡 aaaa1111、bbbb2222").apply(&mut one, |id| id.len() == 8).unwrap();
        assert_eq!(one.wait.as_ref().unwrap().cards, ["aaaa1111", "bbbb2222"]);
        let mut all = Todos::default();
        all.lists.insert("/a".into(), vec![one]);
        assert!(all.waits_for_cards());
        all.release(|id| id == "aaaa1111");
        assert!(all.waits_for_cards());
        all.release(|_| true);
        assert!(!all.waits_for_cards() && all.of("/a".as_ref())[0].wait.is_none());
    }

    #[test]
    fn the_kinds_that_mean_waiting_are_found_by_who_they_wait_for() {
        let of = |id: &str, kind| Item { id: id.to_owned(), kind, ..item() };
        let items = [of("a", Kind::Todo), of("b", Kind::Decision), of("c", Kind::Review), of("d", Kind::Running)];
        let ids =
            |key: &str| visible(&items, &View::parse([key]).unwrap()).into_iter().map(|one| one.id).collect::<Vec<_>>();
        assert_eq!((ids("waiting:user"), ids("waiting:others")), (vec!["b".to_owned()], vec!["c".to_owned()]));
        assert!(ids("waiting:system").is_empty() && !items[1].asks_user());
        assert!(View::parse(["waiting:nobody"]).is_err() && Owner::parse("them").is_err());
    }
}
