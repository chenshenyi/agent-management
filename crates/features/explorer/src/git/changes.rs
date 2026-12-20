//! 解析 `git status --porcelain=v2 -z`。

/// 一個檔案的改動種類。排序越後面越要緊，資料夾取裡面最要緊的
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Ignored,
    Untracked,
    Added,
    Renamed,
    Modified,
    Deleted,
    Conflict,
}

impl Status {
    /// `--json` 裡的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ignored => "ignored",
            Self::Untracked => "untracked",
            Self::Added => "added",
            Self::Renamed => "renamed",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Conflict => "conflict",
        }
    }

    #[must_use]
    pub const fn letter(self) -> &'static str {
        match self {
            Self::Ignored => "",
            Self::Untracked => "U",
            Self::Added => "A",
            Self::Renamed => "R",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Conflict => "!",
        }
    }

    const fn from_code(code: char) -> Option<Self> {
        match code {
            'M' | 'T' => Some(Self::Modified),
            'A' | 'C' => Some(Self::Added),
            'D' => Some(Self::Deleted),
            'R' => Some(Self::Renamed),
            'U' => Some(Self::Conflict),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// 相對 repo 根目錄
    pub path: String,
    /// 改名前的路徑
    pub original: Option<String>,
    pub staged: Option<Status>,
    pub unstaged: Option<Status>,
}

impl Change {
    /// 檔案樹上顯示的種類
    #[must_use]
    pub fn overall(&self) -> Status {
        self.staged.max(self.unstaged).unwrap_or(Status::Modified)
    }

    #[must_use]
    pub fn conflicted(&self) -> bool {
        self.unstaged == Some(Status::Conflict)
    }
}

/// `fields` 個空格分隔的欄位之後是路徑（路徑本身可以有空格）
fn after(record: &str, fields: usize) -> Option<&str> {
    record.splitn(fields.saturating_add(1), ' ').nth(fields)
}

fn states(record: &str) -> (Option<Status>, Option<Status>) {
    let mut codes = record.chars().skip(2);
    let staged = codes.next().and_then(Status::from_code);
    let unstaged = codes.next().and_then(Status::from_code);
    (staged, unstaged)
}

pub fn parse(porcelain: &str) -> Vec<Change> {
    let mut records = porcelain.split('\0');
    let mut changes = Vec::new();
    while let Some(record) = records.next() {
        let parsed = match record.chars().next() {
            Some('1') => after(record, 8).map(|path| (path, None, states(record))),
            // 改名的下一筆是原路徑
            Some('2') => after(record, 9).map(|path| (path, records.next(), states(record))),
            Some('u') => after(record, 10).map(|path| (path, None, (None, Some(Status::Conflict)))),
            Some('?') => after(record, 1).map(|path| (path, None, (None, Some(Status::Untracked)))),
            _ => None,
        };
        if let Some((path, original, (staged, unstaged))) = parsed {
            let original = original.map(str::to_owned);
            changes.push(Change { path: path.to_owned(), original, staged, unstaged });
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::{Status, parse};

    #[test]
    fn reads_every_record_kind() {
        let porcelain = concat!(
            "1 MM N... 100644 100644 100644 a b 中 文.txt\0",
            "2 R. N... 100644 100644 100644 a b R100 new name\0old name\0",
            "u UU N... 100644 100644 100644 100644 a b c clash\0",
            "? dir/new\0",
            "1 .D N... 100644 100644 000000 a b gone\0",
        );
        let found: Vec<_> =
            parse(porcelain).into_iter().map(|one| (one.path, one.original, one.staged, one.unstaged)).collect();
        let text = str::to_owned;
        assert_eq!(
            found,
            [
                (text("中 文.txt"), None, Some(Status::Modified), Some(Status::Modified)),
                (text("new name"), Some(text("old name")), Some(Status::Renamed), None),
                (text("clash"), None, None, Some(Status::Conflict)),
                (text("dir/new"), None, None, Some(Status::Untracked)),
                (text("gone"), None, None, Some(Status::Deleted)),
            ]
        );
    }
}
