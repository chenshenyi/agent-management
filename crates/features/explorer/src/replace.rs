//! 取代。跟搜尋走同一批檔案、同一套逐行比對，預覽到的就是會改的。

use std::fs;
use std::path::Path;

use super::search::{self, Query};
use am_core::locale::tr;
use am_core::trf;

/// 一個檔案裡會換幾處
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub path: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replacement {
    pub files: Vec<Replaced>,
    /// 不是 UTF-8、不敢改寫的檔案
    pub skipped: Vec<String>,
}

impl Replacement {
    #[must_use]
    pub fn total(&self) -> usize {
        self.files.iter().map(|file| file.count).sum()
    }
}

/// 換哪些
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scope<'a> {
    /// 只處理這個檔案（相對搜尋的資料夾）
    pub only: Option<&'a str>,
    /// 只換第一處（照搜尋列出的順序）
    pub first: bool,
}

/// 換掉一行裡的每一處，最多 `limit` 處；行尾的換行原樣保留
fn rewrite(expression: &regex::Regex, query: &Query, text: &str, limit: usize) -> (String, usize) {
    let mut output = String::with_capacity(text.len());
    let mut count = 0_usize;
    for line in text.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let mut copied = 0;
        let left = limit.saturating_sub(count);
        for (start, end, replaced) in search::matches_in(expression, query, content).into_iter().take(left) {
            output.push_str(line.get(copied..start).unwrap_or_default());
            output.push_str(&replaced.unwrap_or_default());
            copied = end;
            count = count.saturating_add(1);
        }
        output.push_str(line.get(copied..).unwrap_or_default());
    }
    (output, count)
}

enum Content {
    Text(String),
    /// 搜尋會列，但改寫會弄壞它
    NotUtf8,
    /// 二進位或讀不到，搜尋也不列
    Hidden,
}

fn read(path: &Path) -> Content {
    match fs::read(path) {
        Ok(bytes) if !bytes.iter().take(8192).any(|&byte| byte == 0) => {
            String::from_utf8(bytes).map_or(Content::NotUtf8, Content::Text)
        }
        Ok(_) | Err(_) => Content::Hidden,
    }
}

/// 搜尋列出來的檔案不一定都能取代：不是 UTF-8 的不敢改寫
#[must_use]
pub fn rewritable(path: &Path) -> bool {
    matches!(read(path), Content::Text(_))
}

/// 先寫旁邊的暫存檔再 rename，權限照原檔
fn write(path: &Path, content: &str) -> Result<(), String> {
    let failed = |error| trf!("Could not rewrite {path}: {error}", path = path.display(), error);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.agent-management-replace"));
    let permissions = fs::metadata(path).map_err(failed)?.permissions();
    fs::write(&temporary, content).map_err(failed)?;
    fs::set_permissions(&temporary, permissions).map_err(failed)?;
    fs::rename(&temporary, path).map_err(failed)
}

/// `write_files` 為假時只算會換幾處
///
/// # Errors
///
/// 沒有要找的字或取代成什麼、regex 或路徑 pattern 寫錯、讀寫檔案失敗。
pub fn replace(root: &Path, query: &Query, scope: Scope<'_>, write_files: bool) -> Result<Replacement, String> {
    if query.pattern.is_empty() || query.replacement.is_none() {
        return Err(tr("Both the text to find and its replacement are needed").to_owned());
    }
    let expression = search::expression(query)?;
    let mut done = Replacement::default();
    for entry in search::walk(root, query)?.filter_map(Result::ok) {
        if !entry.file_type().is_some_and(|kind| !kind.is_dir() && !kind.is_symlink()) {
            continue;
        }
        let relative = entry.path().strip_prefix(root).unwrap_or_else(|_| entry.path()).to_string_lossy().into_owned();
        if scope.only.is_some_and(|wanted| wanted != relative) {
            continue;
        }
        let text = match read(entry.path()) {
            Content::Text(text) => text,
            Content::NotUtf8 => {
                done.skipped.push(relative);
                continue;
            }
            Content::Hidden => continue,
        };
        let limit = if scope.first { 1 } else { usize::MAX };
        let (changed, count) = rewrite(&expression, query, &text, limit);
        if count == 0 {
            continue;
        }
        if write_files {
            write(entry.path(), &changed)?;
        }
        done.files.push(Replaced { path: relative, count });
        if scope.first {
            break;
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;

    use super::{Scope, replace};
    use crate::search::Query;

    #[test]
    fn rewrites_only_what_the_preview_counted() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::write(root.join("a"), "Fn one\r\nfn two fn three").unwrap();
        fs::write(root.join("latin"), b"fn \xff\n").unwrap();
        fs::set_permissions(root.join("a"), fs::Permissions::from_mode(0o755)).unwrap();
        let query = Query {
            pattern: r"^fn (\w+)|fn (\w+)$".to_owned(),
            regex: true,
            replacement: Some("def $1$2".to_owned()),
            ..Query::default()
        };
        let preview = replace(root, &query, Scope::default(), false).unwrap();
        assert_eq!((preview.total(), preview.skipped.clone()), (3, vec!["latin".to_owned()]));
        assert_eq!(replace(root, &query, Scope::default(), true).unwrap(), preview);
        assert_eq!(fs::read(root.join("a")).unwrap(), b"def one\r\ndef two def three");
        assert_eq!(fs::read(root.join("latin")).unwrap(), b"fn \xff\n");
        assert_eq!(fs::metadata(root.join("a")).unwrap().permissions().mode() & 0o777, 0o755);
    }

    #[test]
    fn captured_text_is_kept_and_can_be_followed_by_letters() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("a"), "get_user(id)\nget_team(id)\n").unwrap();
        let query = Query {
            pattern: r"get_(\w+)\((\w+)\)".to_owned(),
            regex: true,
            replacement: Some(r"load$1s($2, $9)".to_owned()),
            ..Query::default()
        };
        replace(directory.path(), &query, Scope::default(), true).unwrap();
        let text = fs::read_to_string(directory.path().join("a")).unwrap();
        assert_eq!(text, "loadusers(id, $9)\nloadteams(id, $9)\n");
    }

    #[test]
    fn literal_mode_keeps_dollar_signs() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("a"), "x.y xzy\n").unwrap();
        let query = Query { pattern: "x.y".to_owned(), replacement: Some("$0".to_owned()), ..Query::default() };
        replace(directory.path(), &query, Scope::default(), true).unwrap();
        assert_eq!(fs::read_to_string(directory.path().join("a")).unwrap(), "$0 xzy\n");
    }

    #[test]
    fn first_changes_a_single_match() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a", "b"] {
            fs::write(directory.path().join(name), "x x\nx\n").unwrap();
        }
        let query = Query { pattern: "x".to_owned(), replacement: Some("y".to_owned()), ..Query::default() };
        let first = Scope { first: true, ..Scope::default() };
        assert_eq!(replace(directory.path(), &query, first, true).unwrap().total(), 1);
        assert_eq!(fs::read_to_string(directory.path().join("a")).unwrap(), "y x\nx\n");
        assert_eq!(fs::read_to_string(directory.path().join("b")).unwrap(), "x x\nx\n");
    }
}
