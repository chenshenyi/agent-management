//! 只暫存或取消暫存一個檔案裡的幾段改動。視窗的區塊按鈕與 `git stage --hunk` 走同一條路。

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::changes::hunks;

use crate::actions::inspect::{self, Target};

/// `numbers` 是第幾段（從 1 起），`staged` 時看的是已暫存的 diff、做的是取消暫存。
/// `seen` 是使用者看到的那幾段（跟 `numbers` 一一對應）；檔案在那之後改過就拒絕
///
/// # Errors
///
/// 沒有那一段、跟看到的不一樣、不能分段（衝突中、二進位檔），或 git 套不上。
pub fn apply(target: &Target, path: &str, staged: bool, numbers: &[usize], seen: Option<&[Vec<u8>]>) -> Outcome {
    let top = target.repository()?;
    let changed = || Problem::Refused(tr("The file changed since you looked at it; look at the diff again").to_owned());
    let Some(file) = hunks::split(&inspect::diff_bytes(target, path, staged)?) else {
        return Err(if seen.is_some() {
            changed()
        } else {
            Problem::Refused(trf!("{path} cannot be staged one hunk at a time", path))
        });
    };
    let mut picked = Vec::with_capacity(numbers.len());
    for (at, &number) in numbers.iter().enumerate() {
        let found = number.checked_sub(1).and_then(|index| Some((index, file.hunks.get(index)?)));
        if seen.is_some_and(|seen| found.map(|one| one.1) != seen.get(at)) {
            return Err(changed());
        }
        let Some((index, _)) = found else {
            let count = file.hunks.len();
            return Err(Problem::Refused(trf!("There is no hunk {number}; {path} has {count}", number, path, count)));
        };
        picked.push(index);
    }
    // 新增與刪除的檔案只有一段：整個檔案一起處理，index 裡的項目才會跟著出現或消失
    if file.whole() {
        let paths = [path.to_owned()];
        return if staged { inspect::unstage(target, &paths) } else { inspect::stage(target, &paths) };
    }
    let patch = hunks::patch(&file, &picked, staged)
        .ok_or_else(|| Problem::Refused(trf!("{path} cannot be staged one hunk at a time", path)))?;
    hunks::apply(top, &patch, staged)
}

#[cfg(test)]
mod tests;
