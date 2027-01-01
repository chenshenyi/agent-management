//! 對一個現有的 issue 或 MR 改什麼：只記加了哪些、拿掉哪些，不記改完的樣子，別人同時改的不會被蓋掉。

use serde::{Deserialize, Serialize};

use am_core::locale::tr;
use am_core::trf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_labels: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_labels: Vec<String>,
    /// 帳號，不帶 `@`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assign: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unassign: Vec<String>,
    /// 換成哪一個里程碑（名稱）；空的是從里程碑拿掉，沒有值是不動它
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// 只有 MR 有：請誰 review、不再請誰；GitHub 的團隊是 `org/team`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_reviewers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_reviewers: Vec<String>,
    /// 換成這個標題
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// 內文換成卡片的內容；原本的寫在卡片上，送出時對不上就不送
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub describe: bool,
    /// 只有 MR 有：改成草稿，或可以 review 了
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
}

impl Edit {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// 會改到的每一件事，一件一行；卡片與確認框寫的是同一份
    pub fn lines(&self) -> Vec<String> {
        let all = |names: &[String]| names.join(tr(", "));
        let some = |names: &[String], line: fn(String) -> String| (!names.is_empty()).then(|| line(all(names)));
        let milestone = self.milestone.as_deref().map(|name| match name {
            "" => tr("remove from its milestone").to_owned(),
            name => trf!("milestone: {name}", name),
        });
        let draft = self.draft.map(|draft| {
            if draft { tr("turn it back into a draft") } else { tr("mark it as ready for review") }.to_owned()
        });
        [
            self.title.as_ref().map(|title| trf!("title: {title}", title)),
            self.describe.then(|| tr("new description").to_owned()),
            draft,
            some(&self.add_reviewers, |people| trf!("ask to review: {people}", people)),
            some(&self.remove_reviewers, |people| trf!("no longer ask to review: {people}", people)),
            some(&self.add_labels, |labels| trf!("add labels: {labels}", labels)),
            some(&self.remove_labels, |labels| trf!("remove labels: {labels}", labels)),
            some(&self.assign, |people| trf!("assign: {people}", people)),
            some(&self.unassign, |people| trf!("unassign: {people}", people)),
            milestone,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}
