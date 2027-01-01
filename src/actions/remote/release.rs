//! 寫 release 時先填好的東西：下一個要發哪個標籤、從上一個到它有哪些 commit。

use std::path::Path;

use am_core::problem::Outcome;
use am_forge::tracker::release::Release;
use am_git::tags;

/// 最新的標籤還沒發過就是它，不然空著讓使用者填
pub fn next(top: &Path, made: &[Release]) -> Outcome<String> {
    let newest = tags::list(top)?.into_iter().next().map_or_default(|one| one.name);
    Ok(if made.iter().any(|one| one.tag == newest) { String::new() } else { newest })
}

/// 這個 release 有什麼：上一個標籤之後的每個 commit 一行（不含合併的）。標籤還沒建立就算到目前的 commit。
/// 回傳上一個標籤（沒有就是從頭）與寫好的清單
pub fn notes(top: &Path, tag: &str) -> Outcome<(Option<String>, String)> {
    let (since, subjects) = tags::since_previous(top, tag.trim())?;
    Ok((since, subjects.iter().map(|one| format!("- {one}")).collect::<Vec<_>>().join("\n")))
}
