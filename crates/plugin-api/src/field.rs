//! 分頁上的欄位：要填哪一種內容（[`Kind`]）、上面的標題、可以選的與範圍。畫成什麼由主程式決定。

use serde::{Deserialize, Serialize};

use super::{Action, Choice};

/// 欄位要填哪一種內容。值一律是字串，送出的方式也都一樣（`set:<id>`＋`input`）；沒寫或不認得的當成文字
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// 篩選或搜尋：有字時框裡多一顆清除
    Search,
    /// 整數，用加減的按鈕改；範圍是 `min`、`max`
    Number,
    /// `YYYY-MM-DD`，可以打字也可以從月曆挑；空的是沒有
    Date,
    /// `options` 裡的一個，值是它的 `id`；還沒有選項時是文字
    Choice,
    /// `options` 裡的好幾個，值是用逗號隔開的 `id`；還沒有選項時是文字
    Choices,
    #[default]
    #[serde(other)]
    Text,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
#[expect(clippy::struct_excessive_bools, reason = "各自獨立的開關，欄位名就是線上格式")]
pub struct Field {
    pub id: String,
    pub kind: Kind,
    /// 寫在欄位上面的標題（數字的寫在左邊）；空的不佔位置
    pub label: String,
    /// 可以不填，標題旁邊會寫
    pub optional: bool,
    /// 沒填時框裡的淡色字；有標題時用來舉例
    pub placeholder: String,
    /// plugin 記的目前內容（只在第一次打開分頁時放進輸入框，之後輸入框以使用者打的為準）
    pub value: String,
    /// `Kind::Choice`、`Kind::Choices` 可以選的；`detail` 是旁邊的小字
    pub options: Vec<Choice>,
    /// `Kind::Number` 的範圍
    pub min: Option<i32>,
    pub max: Option<i32>,
    /// 多行的輸入框
    pub multiline: bool,
    /// 多行時高一點，給長內容用
    pub tall: bool,
    /// 這一次的 `value` 要真的換掉輸入框裡的字（例如 AI 產生的訊息、commit 之後清空）
    pub replace: bool,
    /// 單行輸入框裡面靠右的圖示開關
    pub inner: Vec<Action>,
    /// 單行輸入框後面的文字按鈕
    pub buttons: Vec<Action>,
    /// 有值就畫成勾選框（值是勾了沒有），`placeholder` 是旁邊的字；按了送 `<id>`
    pub checked: Option<bool>,
    /// 不是輸入框，只是一段說明（`placeholder`）
    pub note: bool,
    /// 並排的幾個小輸入框，`placeholder` 是各自上面的標題；打字送 `set:<那一個的 id>`
    pub columns: Vec<Self>,
}

impl Field {
    /// 單行輸入框，沒有標題
    #[must_use]
    pub fn text(id: &str, placeholder: &str, value: &str) -> Self {
        Self { id: id.to_owned(), placeholder: placeholder.to_owned(), value: value.to_owned(), ..Self::default() }
    }

    /// 篩選清單或搜尋的那一格
    #[must_use]
    pub fn search(id: &str, placeholder: &str, value: &str) -> Self {
        Self { kind: Kind::Search, ..Self::text(id, placeholder, value) }
    }

    /// 勾選框
    #[must_use]
    pub fn check(id: &str, text: &str, checked: bool) -> Self {
        Self { checked: Some(checked), ..Self::text(id, text, "") }
    }

    /// 表單裡的一格：標題在上面
    #[must_use]
    pub fn named(kind: Kind, id: &str, label: &str, value: &str) -> Self {
        Self { kind, label: label.to_owned(), ..Self::text(id, "", value) }
    }

    #[must_use]
    pub fn optional(self) -> Self {
        Self { optional: true, ..self }
    }

    /// 框裡的淡色字
    #[must_use]
    pub fn example(self, text: &str) -> Self {
        Self { placeholder: text.to_owned(), ..self }
    }

    /// 多行；`tall` 給長內容
    #[must_use]
    pub fn lines(self, tall: bool) -> Self {
        Self { multiline: true, tall, ..self }
    }

    #[must_use]
    pub fn options(self, options: Vec<Choice>) -> Self {
        Self { options, ..self }
    }
}

impl Choice {
    /// 名稱就是代號的選項
    #[must_use]
    pub fn named(name: &str) -> Self {
        Self { id: name.to_owned(), text: name.to_owned(), ..Self::default() }
    }
}

/// 逗號隔開的幾個（[`Kind::Choices`] 的值，或還沒有選項時自己打的）
pub fn several(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(str::trim).filter(|one| !one.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{Field, Kind, several};

    #[test]
    fn an_unknown_kind_is_text_and_known_ones_are_read() {
        let read = |kind: &str| serde_json::from_str::<Field>(&format!(r#"{{"id":"one","kind":"{kind}"}}"#)).unwrap();
        for (name, kind) in
            [("date", Kind::Date), ("choices", Kind::Choices), ("text", Kind::Text), ("colour", Kind::Text)]
        {
            assert_eq!(read(name).kind, kind, "{name}");
        }
        assert_eq!(serde_json::from_str::<Field>("{}").unwrap().kind, Kind::Text, "舊的沒寫");
    }

    #[test]
    fn several_values_are_split_on_commas() {
        assert_eq!(several(" bug, help wanted,,").collect::<Vec<_>>(), ["bug", "help wanted"]);
        assert_eq!(several("").count(), 0);
    }
}
