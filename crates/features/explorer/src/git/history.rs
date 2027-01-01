//! 解析 `git log` 與 commit 動到的檔案。

use super::changes::Status;
use am_core::trf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    /// 作者的時間（Unix 秒）
    pub at: i64,
    /// 指到這裡的分支與 tag
    pub refs: String,
    pub subject: String,
    /// 完整的訊息（滑過去看）
    pub message: String,
}

/// 一個 commit 的作者、時間與完整訊息
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub hash: String,
    pub author: String,
    pub email: String,
    pub date: String,
    pub message: String,
}

impl Info {
    /// 給命令列與純文字用的幾行
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            self.hash.clone(),
            trf!("{author} <{email}>  {date}", author = self.author, email = self.email, date = self.date),
            String::new(),
        ];
        lines.extend(self.message.lines().map(str::to_owned));
        lines
    }
}

/// 解析 `git show --no-patch --format=%H%x1f%an%x1f%ae%x1f%ad%x1f%B`
#[must_use]
pub fn parse_info(output: &str) -> Option<Info> {
    let mut fields = output.splitn(5, '\u{1f}');
    Some(Info {
        hash: fields.next()?.trim().to_owned(),
        author: fields.next()?.to_owned(),
        email: fields.next()?.to_owned(),
        date: fields.next()?.to_owned(),
        message: fields.next()?.trim().to_owned(),
    })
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
#[must_use]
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
#[must_use]
pub fn is_hash(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.chars().all(|one| one.is_ascii_hexdigit())
}

#[must_use]
pub fn parse(log: &str) -> Vec<Commit> {
    log.split('\u{1e}')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split('\u{1f}').map(str::to_owned);
            let mut commit = Commit {
                hash: fields.next().filter(|hash| !hash.is_empty())?,
                short: fields.next()?,
                author: fields.next()?,
                at: fields.next()?.parse().ok()?,
                refs: fields.next()?,
                subject: fields.next()?,
                message: String::new(),
            };
            commit.message = fields.next().map_or_else(|| commit.subject.clone(), |full| full.trim().to_owned());
            Some(commit)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{is_hash, parse, parse_info};
    
    #[test]
    fn info_keeps_the_whole_message() {
        let output = "abc\u{1f}王小明\u{1f}a@b.c\u{1f}2026-01-02 03:04:05 +0800\u{1f}標題\n\n內文一行\n內文二行\n";
        let info = parse_info(output).unwrap();
        assert_eq!((info.author.as_str(), info.date.as_str()), ("王小明", "2026-01-02 03:04:05 +0800"));
        assert_eq!(info.message, "標題\n\n內文一行\n內文二行");
        assert!(parse_info("abc").is_none());
    }

    #[test]
    fn reads_records_and_rejects_non_hashes() {
        let log = "aaaa\u{1f}aa\u{1f}Me\u{1f}1\u{1f}HEAD -> main\u{1f}修正 a | b\u{1e}\nbbbb\u{1f}bb\u{1f}Me\u{1f}2\u{1f}\u{1f}init\u{1e}\n";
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
