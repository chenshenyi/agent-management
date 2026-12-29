//! 要使用者回答的卡片（提問與驗收）：選項、連結與使用者的回答。

use serde::{Deserialize, Serialize};

use super::part::{Checked, PartReply, Via};

pub const QUESTION: &str = "question:ask";
/// 逐項打勾，全部確認或說哪裡有問題
pub const CHECKLIST: &str = "question:checklist";

pub fn is_question(kind: &str) -> bool {
    kind == QUESTION || kind == CHECKLIST
}

/// 結果留在這台電腦上、只交給 session 的分類；其他的核可後會送到外面
pub fn stays_here(kind: &str) -> bool {
    ["question:", "acceptance:", "proposal:"].iter().any(|service| kind.starts_with(service))
}

/// 卡片上可以打開的網頁
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub label: String,
    pub url: String,
}

impl Link {
    /// `文字=https://…`，或只有網址
    pub fn parse(text: &str) -> Self {
        let web = |url: &str| url.starts_with("https://") || url.starts_with("http://");
        match text.split_once('=') {
            Some((label, url)) if !web(text) && web(url.trim()) => {
                Self { label: label.trim().to_owned(), url: url.trim().to_owned() }
            }
            _ => Self { label: text.trim().to_owned(), url: text.trim().to_owned() },
        }
    }
}

/// 使用者的回答。送不出去時留在卡片上，再送一次用同一份
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    /// 選了第幾個選項，從 1 起算、由小到大
    pub picks: Vec<usize>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// 提出它的 session 不在時，新開一個來處理
    pub new_session: bool,
    /// 每個部分的回答，照卡片上的順序；後面沒回答的可以省略
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<PartReply>,
    /// 驗收不是照卡片試的，是怎麼確認的
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
}

impl Reply {
    /// 第 `number` 個部分的回答，從 1 起算
    pub fn part(&self, number: usize) -> PartReply {
        number.checked_sub(1).and_then(|at| self.parts.get(at)).cloned().unwrap_or_default()
    }

    /// 改第 `number` 個部分的回答；前面沒回答的補上空的
    pub fn revise_part(&mut self, number: usize, change: impl FnOnce(&mut PartReply)) {
        self.parts.resize_with(self.parts.len().max(number), PartReply::default);
        if let Some(part) = number.checked_sub(1).and_then(|at| self.parts.get_mut(at)) {
            change(part);
        }
    }

    pub fn failed(&self) -> bool {
        self.parts.iter().any(|one| one.verdict == Some(Checked::Fail))
    }

    /// 選或取消第 `number` 個；只能選一個時換成它
    pub fn toggle(&mut self, number: usize, multi: bool) {
        let had = self.picks.contains(&number);
        self.picks.retain(|one| multi && *one != number);
        if !had {
            self.picks.push(number);
            self.picks.sort_unstable();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Link, Reply};

    #[test]
    fn a_link_may_have_a_label_and_an_address_may_contain_equal_signs() {
        for (text, label, url) in [
            ("MR 1=https://a.b/1?x=2", "MR 1", "https://a.b/1?x=2"),
            ("https://a.b/?x=https://c", "https://a.b/?x=https://c", "https://a.b/?x=https://c"),
            ("a=file:///x", "a=file:///x", "a=file:///x"),
        ] {
            assert_eq!(Link::parse(text), Link { label: label.to_owned(), url: url.to_owned() }, "{text}");
        }
    }

    #[test]
    fn a_single_choice_replaces_and_several_add_up() {
        let mut reply = Reply::default();
        let mut after = |number, multi| {
            reply.toggle(number, multi);
            reply.picks.clone()
        };
        assert_eq!(after(2, false), [2]);
        assert_eq!(after(1, false), [1]);
        assert_eq!(after(1, false), Vec::<usize>::new());
        assert_eq!((after(3, true), after(1, true), after(3, true)), (vec![3], vec![1, 3], vec![1]));
    }
}
