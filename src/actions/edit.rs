//! 在原位置改一個文字檔：檔案畫面的編輯、`file write` 與 `memory write` 共用。寫之前比對有沒有被別人改過。

use std::fs;
use std::path::{Path, PathBuf};

use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

/// 功能目錄裡的代號
pub const PLUGIN: &str = "text-edit";
/// 改得了的大小：輸入框每打一個字都整份重排，256 KB 時約 0.1 秒，500 KB 時超過半秒
pub const LIMIT: u64 = 256 * 1024;

fn refused<T>(message: &str) -> Outcome<T> {
    Err(Problem::Refused(message.to_owned()))
}

/// 檔案的全文；太大、不是文字的拒絕
pub fn read(path: &Path) -> Outcome<String> {
    let failed = |error| Problem::io(tr("read"), path, &error);
    let found = fs::metadata(path).map_err(failed)?;
    if !found.is_file() {
        return refused(tr("Only text files can be edited here"));
    }
    if found.len() > LIMIT {
        return refused(tr("This file is too large to edit here; open it in an editor"));
    }
    match String::from_utf8(fs::read(path).map_err(failed)?) {
        Ok(text) if !text.contains('\0') => Ok(text),
        _ => refused(tr("Only text files can be edited here")),
    }
}

/// 換成新的內容。`seen` 是開始改時看到的：期間被別人改過就不蓋掉。是連結時換它指的檔案，連結留著
pub fn write(path: &Path, seen: &str, text: &str) -> Outcome {
    if u64::try_from(text.len()).is_ok_and(|size| size > LIMIT) {
        return refused(tr("This file is too large to edit here; open it in an editor"));
    }
    if read(path)? != seen {
        return refused(tr("The file was changed by something else in the meantime; open it again before editing"));
    }
    file::replace(path, text.as_bytes())
}

/// 正在改的一個檔案
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub path: PathBuf,
    /// 上次讀到或寫進去的
    seen: String,
    /// 每一行都用 CRLF 結尾；畫面上只用 LF，存的時候換回去
    crlf: bool,
}

impl Draft {
    /// 開始改 `path`，連同要放進輸入框的內容。換行混用的拒絕：存回去會動到沒改的行
    pub fn open(path: &Path) -> Outcome<(Self, String)> {
        let seen = read(path)?;
        let draft = Self { path: path.to_path_buf(), crlf: seen.contains("\r\n"), seen };
        let shown = draft.shown();
        if shown.contains('\r') || draft.stored(&shown) != draft.seen {
            return refused(tr("This file mixes different line endings; open it in an editor"));
        }
        Ok((draft, shown))
    }

    fn stored(&self, text: &str) -> String {
        if self.crlf { text.replace('\n', "\r\n") } else { text.to_owned() }
    }

    /// 檔案裡的內容，換行跟畫面上一樣
    pub fn shown(&self) -> String {
        self.seen.replace("\r\n", "\n")
    }

    /// 寫進檔案，回傳接下來要用的（之後拿新的內容比對）
    pub fn save(mut self, text: &str) -> Outcome<Self> {
        let stored = self.stored(text);
        write(&self.path, &self.seen, &stored)?;
        self.seen = stored;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::{Draft, LIMIT};

    #[test]
    fn saving_without_a_change_keeps_every_byte() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        for text in ["", "one", "one\n", "one\r\ntwo\r\n", "\u{feff}中文\n\n"] {
            fs::write(&file, text).unwrap();
            let (draft, shown) = Draft::open(&file).unwrap();
            assert!(!shown.contains('\r'), "{text:?}");
            draft.save(&shown).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), text, "{text:?}");
        }
        let (draft, shown) = Draft::open(&file).unwrap();
        let next = draft.save(&format!("{shown}more")).unwrap();
        next.save("again").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "again");
    }

    #[test]
    fn what_cannot_be_written_back_safely_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        let large = vec![b'x'; usize::try_from(LIMIT).unwrap() + 1];
        for (bytes, reason) in [
            (&b"one\r\ntwo\n"[..], "line endings"),
            (b"one\rtwo", "line endings"),
            (b"a\0b", "Only text"),
            (b"\xff\xfe", "Only text"),
            (&large, "too large"),
        ] {
            fs::write(&file, bytes).unwrap();
            assert!(Draft::open(&file).unwrap_err().to_string().contains(reason), "{reason}");
        }
        assert!(Draft::open(root.path()).is_err());
    }

    #[test]
    fn a_link_stays_and_a_newer_file_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let (file, link) = (root.path().join("AGENTS.md"), root.path().join("CLAUDE.md"));
        fs::write(&file, "one").unwrap();
        symlink(&file, &link).unwrap();
        let (draft, _) = Draft::open(&link).unwrap();
        let draft = draft.save("two").unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        fs::write(&file, "theirs").unwrap();
        assert!(draft.save("mine").unwrap_err().to_string().contains("changed"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "theirs");
    }
}
