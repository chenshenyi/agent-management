//! 畫面與命令列文字的語系。程式裡寫的是英文原文，語系檔把原文對到翻譯；沒有語系檔、
//! 沒有那一句、或翻譯的佔位跟原文對不上時，都顯示英文。
//!
//! - 一句固定的文字：[`tr`]，帶資料的：[`crate::trf!`]，數量有單複數的：[`crate::trn!`]。
//! - `const`／`static` 表格裡的文字用 [`msg`] 包成 [`Msg`]，顯示時才 `.tr()`，忘了就編不過。
//! - 同一句英文在兩個地方該有不同翻譯時帶情境（[`tr_in`]、[`msg_in`]），語系檔的鍵是 `原文##情境`。

use std::collections::HashMap;
use std::fmt;
use std::iter;
use std::sync::{Mutex, PoisonError, RwLock};

/// 語系檔的鍵裡，原文與情境之間的分隔
const CONTEXT: &str = "##";

/// 一個語系的翻譯表
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// 例：`zh-Hant`
    code: String,
    messages: HashMap<String, String>,
}

/// 現在用的語系。放在整個行程而不是執行緒裡：畫面的字有一部分是在背景執行緒算的
static ACTIVE: RwLock<Option<&'static Catalog>> = RwLock::new(None);
/// 用過的翻譯表都留著（翻出來的字是 `&'static str`），換回來時重用，不重複佔記憶體
static LOADED: Mutex<Vec<&'static Catalog>> = Mutex::new(Vec::new());

impl Catalog {
    #[must_use]
    pub fn new(code: &str, messages: impl IntoIterator<Item = (String, String)>) -> Self {
        // 佔位對不上的翻譯會漏掉資料，當作沒有
        let kept = messages.into_iter().filter(|(source, text)| {
            let source = source.split(CONTEXT).next().unwrap_or(source);
            placeholders(source) == placeholders(text)
        });
        Self { code: code.to_owned(), messages: kept.collect() }
    }

    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    #[must_use]
    pub fn get(&self, context: &str, source: &str) -> Option<&str> {
        let own = || self.messages.get(&format!("{source}{CONTEXT}{context}"));
        let found = if context.is_empty() { None } else { own() };
        found.or_else(|| self.messages.get(source)).map(String::as_str)
    }
}

/// 換語系；`None` 是英文。回傳是不是真的換了
pub fn activate(catalog: Option<Catalog>) -> bool {
    let wanted = catalog.map(|one| {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = loaded.iter().find(|known| ***known == one) {
            return *known;
        }
        let kept: &'static Catalog = Box::leak(Box::new(one));
        loaded.push(kept);
        kept
    });
    let mut active = ACTIVE.write().unwrap_or_else(PoisonError::into_inner);
    let changed = *active != wanted;
    *active = wanted;
    changed
}

fn active() -> Option<&'static Catalog> {
    *ACTIVE.read().unwrap_or_else(PoisonError::into_inner)
}

/// 現在的語系代號；英文是 `en`
#[must_use]
pub fn code() -> &'static str {
    active().map_or("en", Catalog::code)
}

/// 這一句在現在的語系的翻譯；沒有是 `None`
#[must_use]
pub fn lookup(context: &str, source: &str) -> Option<&'static str> {
    active()?.get(context, source)
}

/// 一句固定的文字
#[must_use]
pub fn tr(source: &'static str) -> &'static str {
    lookup("", source).unwrap_or(source)
}

/// 同一句英文在這個情境有自己的翻譯
#[must_use]
pub fn tr_in(context: &str, source: &'static str) -> &'static str {
    lookup(context, source).unwrap_or(source)
}

/// 表格裡的一句文字：顯示時才翻，所以換語系不必重建表格
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Msg {
    context: &'static str,
    source: &'static str,
    /// 每個語系都照原文（產品名、保留英文的詞）
    fixed: bool,
}

#[must_use]
pub const fn msg(source: &'static str) -> Msg {
    Msg { context: "", source, fixed: false }
}

#[must_use]
pub const fn msg_in(context: &'static str, source: &'static str) -> Msg {
    Msg { context, source, fixed: false }
}

/// 不翻的名稱（產品名、每個語系都用英文的詞），跟要翻的放在同一張表裡
#[must_use]
pub const fn fixed(source: &'static str) -> Msg {
    Msg { context: "", source, fixed: true }
}

impl Msg {
    #[must_use]
    pub fn tr(self) -> &'static str {
        if self.fixed { self.source } else { tr_in(self.context, self.source) }
    }

    /// 英文原文：當代號、比對時用，不受語系影響
    #[must_use]
    pub const fn source(self) -> &'static str {
        self.source
    }
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.tr())
    }
}

/// 文字裡的佔位（`{}`、`{0}`、`{name}`），排好序；`{{` 與 `}}` 是大括號本身。
/// 沒帶編號的照出現順序編號，跟 `{0}`、`{1}` 算同一種
#[must_use]
pub fn placeholders(text: &str) -> Vec<String> {
    let mut next = 0;
    let mut found: Vec<String> = pieces(text)
        .filter_map(|piece| match piece {
            Piece::Text(_) => None,
            Piece::Slot("") => {
                next += 1;
                Some((next - 1).to_string())
            }
            Piece::Slot(name) => Some(name.to_owned()),
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

enum Piece<'text> {
    Text(&'text str),
    Slot(&'text str),
}

fn pieces(text: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut rest = text;
    iter::from_fn(move || {
        let at = rest.find(['{', '}']);
        let (before, tail) = rest.split_at(at.unwrap_or(rest.len()));
        if !before.is_empty() {
            rest = tail;
            return Some(Piece::Text(before));
        }
        for (double, single) in [("{{", "{"), ("}}", "}")] {
            if let Some(after) = tail.strip_prefix(double) {
                rest = after;
                return Some(Piece::Text(single));
            }
        }
        if let Some((name, after)) = tail.strip_prefix('{').and_then(|inside| inside.split_once('}')) {
            rest = after;
            return Some(Piece::Slot(name));
        }
        rest = "";
        (!tail.is_empty()).then_some(Piece::Text(tail))
    })
}

/// 把翻譯裡的 `{name}` 換成資料；少了哪一項就是 `None`。給 [`crate::trf!`] 用
#[must_use]
pub fn fill(template: &str, values: &[(&str, &dyn fmt::Display)]) -> Option<String> {
    let mut out = String::with_capacity(template.len());
    for piece in pieces(template) {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Slot(name) => {
                let (_, value) = values.iter().find(|(known, _)| *known == name)?;
                out.push_str(&value.to_string());
            }
        }
    }
    Some(out)
}

/// 帶資料的一句：`trf!("Removed {name}", name = one.name)`，變數同名時寫 `trf!("Removed {name}", name)`。
/// 每個佔位都要列在後面（翻譯靠名稱找資料）；格式（`{n:>3}`）要先排好再傳進來
///
/// 原文外面包 `concat!` 是為了不讓 clippy 把查表用的鍵當成忘了寫 `format!`。
#[macro_export]
macro_rules! trf {
    ($source:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {
        match ($(&$crate::trf!(@value $name $(= $value)?),)*) {
            ($($name,)*) => $crate::locale::lookup("", concat!($source))
                .and_then(|found| $crate::locale::fill(found, &[$((stringify!($name), $name)),*]))
                .unwrap_or_else(|| format!($source, $($name = $name),*)),
        }
    };
    (@value $name:ident) => { $name };
    (@value $name:ident = $value:expr) => { $value };
}

/// 有單複數的一句：`trn!(count, "{count} file" | "{count} files")`，後面可以接其他資料。
/// 語系檔的鍵是複數那一句
#[macro_export]
macro_rules! trn {
    ($count:ident $(= $number:expr)?, $one:literal | $many:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {
        match (&$crate::trf!(@value $count $(= $number)?), $(&$crate::trf!(@value $name $(= $value)?),)*) {
            ($count, $($name,)*) => $crate::locale::lookup("", concat!($many))
                .and_then(|found| $crate::locale::fill(found, &[(stringify!($count), $count), $((stringify!($name), $name)),*]))
                .unwrap_or_else(|| if *$count == 1 {
                    format!($one, $count = $count, $($name = $name),*)
                } else {
                    format!($many, $count = $count, $($name = $name),*)
                }),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::{Catalog, fill, placeholders};

    fn catalog(pairs: &[(&str, &str)]) -> Catalog {
        Catalog::new("xx", pairs.iter().map(|(from, to)| ((*from).to_owned(), (*to).to_owned())))
    }

    #[test]
    fn a_context_wins_over_the_plain_entry() {
        let found = catalog(&[("Open", "打開"), ("Open##state", "開著")]);
        assert_eq!(found.get("state", "Open"), Some("開著"));
        assert_eq!(found.get("menu", "Open"), Some("打開"));
        assert_eq!(found.get("", "Close"), None);
    }

    #[test]
    fn a_translation_that_loses_or_adds_data_is_ignored() {
        let found = catalog(&[
            ("Removed {name}", "已移除"),
            ("{a} of {b}", "{b} 之 {a}"),
            ("Done", "{x}"),
            ("{} {}", "{1}{0}"),
        ]);
        assert_eq!(found.get("", "Removed {name}"), None);
        assert_eq!(found.get("", "{a} of {b}"), Some("{b} 之 {a}"));
        assert_eq!(found.get("", "Done"), None);
        assert_eq!(found.get("", "{} {}"), Some("{1}{0}"));
    }

    #[test]
    fn filling_keeps_braces_and_reports_missing_data() {
        assert_eq!(fill("{{x}} {n} 個", &[("n", &3)]).as_deref(), Some("{x} 3 個"));
        assert_eq!(fill("{other}", &[("n", &3)]), None);
        // 沒關的大括號照字面留著
        assert_eq!(fill("a { b", &[]).as_deref(), Some("a { b"));
        assert_eq!(placeholders("{{n}} {b} {a} {b}"), ["a", "b"]);
    }

    #[test]
    fn without_a_locale_the_source_text_is_shown() {
        let (name, count) = ("x", 1);
        assert_eq!(trf!("Removed {name} ({n})", name, n = 1 + 1), "Removed x (2)");
        assert_eq!(trn!(count, "{count} file in {name}" | "{count} files in {name}", name), "1 file in x");
        assert_eq!(trn!(count = 2, "{count} file" | "{count} files"), "2 files");
    }
}
