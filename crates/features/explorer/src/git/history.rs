//! 解析 `git log` 與 commit 動到的檔案。

use super::changes::Status;
use crate::files::Entry;
use am_core::trf;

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

/// 資料夾底下只有一個子項目就跟它併成一列（`a/b/c.md`），不一層一層往下展開；
/// 有兩個以上子項目的資料夾照常列出
pub fn compact(entries: Vec<Entry>) -> Vec<Entry> {
    struct Node {
        entry: Entry,
        children: Vec<Self>,
    }
    fn squash(mut node: Node) -> Node {
        while node.entry.directory && node.children.len() == 1 {
            let Some(child) = node.children.pop() else {
                break;
            };
            node = Node {
                entry: Entry { name: format!("{}/{}", node.entry.name, child.entry.name), ..child.entry },
                children: child.children,
            };
        }
        node.children = node.children.into_iter().map(squash).collect();
        node
    }
    fn flatten(nodes: Vec<Node>, depth: usize, out: &mut Vec<Entry>) {
        for node in nodes {
            out.push(Entry { depth, ..node.entry });
            flatten(node.children, depth.saturating_add(1), out);
        }
    }
    // 攤平的 DFS 順序還原成樹：父節點一定是上一層最後放進去的那個
    fn place(level: &mut Vec<Node>, depth: usize, entry: Entry) {
        match level.last_mut() {
            Some(last) if depth > 0 => place(&mut last.children, depth - 1, entry),
            Some(_) | None => level.push(Node { entry, children: Vec::new() }),
        }
    }
    let mut roots: Vec<Node> = Vec::new();
    for entry in entries {
        place(&mut roots, entry.depth, entry);
    }
    let mut out = Vec::new();
    flatten(roots.into_iter().map(squash).collect(), 0, &mut out);
    out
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
                when: fields.next()?,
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
    use super::{compact, is_hash, parse, parse_info};
    use crate::files::Entry;

    #[test]
    fn single_child_folders_merge_into_one_row() {
        let entry = |path: &str, name: &str, depth: usize, directory: bool| Entry {
            path: path.to_owned(),
            name: name.to_owned(),
            depth,
            directory,
            expanded: false,
            status: None,
        };
        let tree = vec![
            entry("a", "a", 0, true),
            entry("a/b", "b", 1, true),
            entry("a/b/c.md", "c.md", 2, false),
            entry("docs", "docs", 0, true),
            entry("docs/x", "x", 1, true),
            entry("docs/x/one.md", "one.md", 2, false),
            entry("docs/x/two.md", "two.md", 2, false),
            entry("docs/y.md", "y.md", 1, false),
        ];
        let shown: Vec<(String, usize, String)> =
            compact(tree).into_iter().map(|one| (one.name, one.depth, one.path)).collect();
        let row = |name: &str, depth: usize, path: &str| (name.to_owned(), depth, path.to_owned());
        assert_eq!(
            shown,
            [
                row("a/b/c.md", 0, "a/b/c.md"),
                row("docs", 0, "docs"),
                row("x", 1, "docs/x"),
                row("one.md", 2, "docs/x/one.md"),
                row("two.md", 2, "docs/x/two.md"),
                row("y.md", 1, "docs/y.md"),
            ]
        );
    }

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
