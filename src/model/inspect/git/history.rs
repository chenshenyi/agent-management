//! 解析 `git log` 與 commit 動到的檔案。

use super::changes::Status;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    /// 相對時間（例：3 days ago）
    pub when: String,
    /// 指到這裡的分支與 tag
    pub refs: String,
    pub subject: String,
}

/// 一個 commit 動到的檔案
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// 改名前的路徑
    pub original: Option<String>,
    pub status: Status,
}

/// 解析 `git show --name-status -M`：每行 `狀態<TAB>路徑`，改名與複製是 `R100<TAB>舊<TAB>新`
pub fn parse_files(output: &str) -> Vec<FileChange> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let code = fields.next()?;
            let first = fields.next()?;
            let second = fields.next();
            let status = match code.chars().next()? {
                'A' | 'C' => Status::Added,
                'D' => Status::Deleted,
                'R' => Status::Renamed,
                'U' => Status::Conflict,
                _ => Status::Modified,
            };
            Some(second.map_or_else(
                || FileChange { path: first.to_owned(), original: None, status },
                |new| FileChange { path: new.to_owned(), original: Some(first.to_owned()), status },
            ))
        })
        .collect()
}

/// 只收十六進位，免得被 git 當成參數
pub fn is_hash(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.chars().all(|one| one.is_ascii_hexdigit())
}

pub fn parse(log: &str) -> Vec<Commit> {
    log.split('\u{1e}')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split('\u{1f}').map(str::to_owned);
            Some(Commit {
                hash: fields.next().filter(|hash| !hash.is_empty())?,
                short: fields.next()?,
                author: fields.next()?,
                when: fields.next()?,
                refs: fields.next()?,
                subject: fields.next()?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{is_hash, parse};

    #[test]
    fn reads_records_and_rejects_non_hashes() {
        let log = "aaaa\u{1f}aa\u{1f}Me\u{1f}now\u{1f}HEAD -> main\u{1f}修正 a | b\u{1e}\nbbbb\u{1f}bb\u{1f}Me\u{1f}then\u{1f}\u{1f}init\u{1e}\n";
        let found: Vec<_> = parse(log).into_iter().map(|one| (one.hash, one.refs, one.subject)).collect();
        let text = str::to_owned;
        assert_eq!(
            found,
            [(text("aaaa"), text("HEAD -> main"), text("修正 a | b")), (text("bbbb"), text(""), text("init"))]
        );
        assert_eq!(parse(""), []);
        assert!(is_hash("0d1d2fb") && !is_hash("--all") && !is_hash("HEAD"));
    }

    #[test]
    fn reads_name_status_with_renames() {
        use super::{FileChange, Status, parse_files};
        let found = parse_files("M\tsrc/a.rs\nA\tnew file.txt\nR100\told.rs\tsrc/new.rs\nD\tgone\n");
        let new = |path: &str, original: Option<&str>, status| FileChange {
            path: path.to_owned(),
            original: original.map(str::to_owned),
            status,
        };
        assert_eq!(
            found,
            [
                new("src/a.rs", None, Status::Modified),
                new("new file.txt", None, Status::Added),
                new("src/new.rs", Some("old.rs"), Status::Renamed),
                new("gone", None, Status::Deleted),
            ]
        );
    }
}
