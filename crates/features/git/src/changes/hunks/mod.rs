//! 只暫存（或取消暫存）一個檔案裡的幾段改動：從 git 的 diff 輸出取出那幾段，組成 patch 交給 `git apply --cached`。
//!
//! 全程處理原始位元組：CRLF、沒有換行結尾、不是 UTF-8 的內容照原樣送回給 git。

use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 一個檔案的 diff 切開後的樣子
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    /// 第一段之前的那幾行
    header: Vec<u8>,
    /// 每一段：`@@` 那一行到下一段之前
    pub hunks: Vec<Vec<u8>>,
}

impl FileDiff {
    /// 整個檔案是新增或刪除的：只有一段，要連檔案本身一起處理
    #[must_use]
    pub fn whole(&self) -> bool {
        self.header
            .split(|&byte| byte == b'\n')
            .any(|line| line.starts_with(b"new file mode ") || line.starts_with(b"deleted file mode "))
    }
}

/// `git diff` 的輸出裡只有一個檔案時切成一段一段；沒有檔案、不只一個、衝突中（合併格式）是 `None`
#[must_use]
pub fn split(diff: &[u8]) -> Option<FileDiff> {
    let mut found = FileDiff::default();
    let mut files = 0_usize;
    for line in diff.split_inclusive(|&byte| byte == b'\n') {
        if line.starts_with(b"diff --") {
            if !line.starts_with(b"diff --git ") {
                return None;
            }
            files = files.saturating_add(1);
        }
        if line.starts_with(b"@@ ") {
            found.hunks.push(line.to_vec());
        } else if let Some(hunk) = found.hunks.last_mut() {
            hunk.extend_from_slice(line);
        } else {
            found.header.extend_from_slice(line);
        }
    }
    (files == 1).then_some(found)
}

/// `@@ -a,b +c,d @@ 後面的字`
struct Range {
    old: usize,
    old_count: usize,
    new: usize,
    new_count: usize,
}

fn pair(text: &str) -> Option<(usize, usize)> {
    match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// 一段切成範圍與其餘的部分（`@@` 後面的字與內容）
fn parse(hunk: &[u8]) -> Option<(Range, &[u8])> {
    let inside = hunk.strip_prefix(b"@@ -")?;
    let end = inside.windows(3).position(|window| window == b" @@")?;
    let (ranges, rest) = inside.split_at_checked(end)?;
    let (old, new) = str::from_utf8(ranges).ok()?.split_once(" +")?;
    let ((old, old_count), (new, new_count)) = (pair(old)?, pair(new)?);
    Some((Range { old, old_count, new, new_count }, rest))
}

/// 範圍是空的時候，git 寫的是「在哪一行之後」
const fn first(start: usize, count: usize) -> usize {
    if count == 0 { start.saturating_add(1) } else { start }
}

const fn written(first: usize, count: usize) -> usize {
    if count == 0 { first.saturating_sub(1) } else { first }
}

/// 只留 `picked`（從 0 起）那幾段的 patch。沒選的段不算進行號：暫存時 index 是舊的那一側，
/// 取消暫存（`reverse`）時是新的那一側，另一側只累加選到的段，git 才不會套到內容一樣的別處
#[must_use]
pub fn patch(file: &FileDiff, picked: &[usize], reverse: bool) -> Option<Vec<u8>> {
    // 改名、改權限的標頭不帶：只動內容
    let target = file.header.split(|&byte| byte == b'\n').find(|line| line.starts_with(b"+++ "))?;
    let (quote, path) = match target.strip_prefix(b"+++ \"b/") {
        Some(path) => (&b"\""[..], path),
        None => (&b""[..], target.strip_prefix(b"+++ b/")?),
    };
    let mut text = Vec::new();
    for side in [&b"--- "[..], b"+++ "] {
        text.extend_from_slice(side);
        text.extend_from_slice(quote);
        text.extend_from_slice(if side == b"--- " { b"a/" } else { b"b/" });
        text.extend_from_slice(path);
        text.push(b'\n');
    }
    // 選到的段讓前面多了幾行、少了幾行
    let (mut added, mut removed) = (0_usize, 0_usize);
    for (index, hunk) in file.hunks.iter().enumerate() {
        if !picked.contains(&index) {
            continue;
        }
        let (mut range, rest) = parse(hunk)?;
        if reverse {
            let old = first(range.new, range.new_count).checked_add(removed)?.checked_sub(added)?;
            range.old = written(old, range.old_count);
        } else {
            let new = first(range.old, range.old_count).checked_add(added)?.checked_sub(removed)?;
            range.new = written(new, range.new_count);
        }
        added = added.checked_add(range.new_count)?;
        removed = removed.checked_add(range.old_count)?;
        let line = format!("@@ -{},{} +{},{}", range.old, range.old_count, range.new, range.new_count);
        text.extend_from_slice(line.as_bytes());
        text.extend_from_slice(rest);
    }
    Some(text)
}

/// 把 `patch` 套到 index；`reverse` 是從 index 拿掉。套不上時什麼都不改
///
/// # Errors
///
/// git 執行不了，或套不上。
pub fn apply(top: &Path, patch: &[u8], reverse: bool) -> Outcome {
    let failed = |error| Problem::io(tr("run git in"), top, &error);
    let mut command = paths::command("git");
    command.arg("-C").arg(top).args(["--no-optional-locks", "-c", "apply.ignorewhitespace=no"]);
    command.args(["apply", "--cached", "--whitespace=nowarn"]);
    if reverse {
        command.arg("--reverse");
    }
    command.arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(failed)?;
    // `apply` 讀完才開始印，先寫完不會互等
    let written = child.stdin.take().map_or(Ok(()), |mut input| input.write_all(patch));
    let output = child.wait_with_output().map_err(failed)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(Problem::Refused(trf!(
            "git could not apply this hunk; look at the diff again: {detail}",
            detail = detail.trim()
        )));
    }
    written.map_err(failed)
}

#[cfg(test)]
mod tests;
