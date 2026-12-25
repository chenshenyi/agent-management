//! 解析 `git blame --porcelain`。

use std::collections::BTreeMap;

/// 一行最後是誰改的
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub hash: String,
    pub author: String,
    /// 作者時間（Unix 秒）與時區（`+0800`）
    pub time: i64,
    pub zone: String,
    /// commit 的標題
    pub summary: String,
    /// 這一行的內容
    pub text: String,
}

impl Line {
    /// 有沒有進 commit；還沒的行 git 給全是 0 的 hash
    #[must_use]
    pub fn committed(&self) -> bool {
        self.hash.chars().any(|one| one != '0')
    }

    /// hash 的前 8 碼
    #[must_use]
    pub fn short(&self) -> &str {
        self.hash.get(..8).unwrap_or(&self.hash)
    }
}

/// 照檔案的行序。每一行是一個標頭（`hash 原行號 現在行號 [行數]`）、幾個欄位、再一行 tab 開頭的內容；
/// 同一個 commit 的欄位只在第一次出現時給
#[must_use]
pub fn parse(output: &str) -> Vec<Line> {
    let mut commits: BTreeMap<&str, Line> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut current: Option<&str> = None;
    for raw in output.split('\n') {
        if let Some(text) = raw.strip_prefix('\t') {
            if let Some(commit) = current.take().and_then(|hash| commits.get(hash)) {
                lines.push(Line { text: text.to_owned(), ..commit.clone() });
            }
            continue;
        }
        let (key, value) = raw.split_once(' ').unwrap_or((raw, ""));
        let Some(hash) = current else {
            if !key.is_empty() {
                current = Some(key);
                commits.entry(key).or_insert_with(|| Line { hash: key.to_owned(), ..Line::default() });
            }
            continue;
        };
        let Some(commit) = commits.get_mut(hash) else {
            continue;
        };
        match key {
            "author" => value.clone_into(&mut commit.author),
            "author-time" => commit.time = value.parse().unwrap_or_default(),
            "author-tz" => value.clone_into(&mut commit.zone),
            "summary" => value.clone_into(&mut commit.summary),
            _ => {}
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn a_repeated_commit_keeps_its_fields_and_uncommitted_lines_are_told_apart() {
        let zero = "0".repeat(40);
        let output = format!(
            "aaaa 1 1 1\nauthor 王小明\nauthor-time 1700000000\nauthor-tz +0800\nsummary 第一版\nfilename a.txt\n\tone\n\
             {zero} 2 2 1\nauthor Not Committed Yet\nauthor-time 1800000000\nauthor-tz +0000\nsummary s\n\t\ttwo\n\
             aaaa 2 3 1\nfilename a.txt\n\tauthor nobody\n"
        );
        let found = parse(&output);
        let seen: Vec<_> =
            found.iter().map(|one| (one.author.as_str(), one.summary.as_str(), one.text.as_str())).collect();
        assert_eq!(
            seen,
            [("王小明", "第一版", "one"), ("Not Committed Yet", "s", "\ttwo"), ("王小明", "第一版", "author nobody")]
        );
        assert_eq!(found.iter().map(super::Line::committed).collect::<Vec<_>>(), [true, false, true]);
        assert_eq!(found.first().map(|one| (one.time, one.zone.as_str())), Some((1_700_000_000, "+0800")));
        assert_eq!(parse(""), []);
    }
}
