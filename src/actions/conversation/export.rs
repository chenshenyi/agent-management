//! 把整段對話存成 markdown。只存到使用者選的位置。

use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::actions::{Context, conversation};
use crate::model::session::Session;
use am_chat::export::markdown;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

/// 整段對話的 markdown；還沒有對話時拒絕
pub fn text(context: &Context, session: &Session) -> Outcome<String> {
    let log = conversation::log(context, &session.id);
    if log.turns().is_empty() {
        return Err(Problem::Refused(tr("This session has no conversation yet").to_owned()));
    }
    Ok(markdown(&session.title, log.turns()))
}

/// 存檔對話框先填的檔名：標題裡不能當檔名的字換掉
pub fn file_name(session: &Session) -> String {
    let safe = |one: char| if one.is_control() || matches!(one, '/' | ':' | '\\') { '-' } else { one };
    let title: String = session.title.chars().map(safe).collect();
    format!("{}.md", title.trim().trim_start_matches('.'))
}

/// 存到 `path`；`replace` 為假時不蓋掉已經有的檔案
pub fn save(context: &Context, session: &Session, path: &Path, replace: bool) -> Outcome<PathBuf> {
    let text = text(context, session)?;
    let failed = |error| Problem::io(tr("write"), path, &error);
    if replace {
        fs::write(path, text).map_err(failed)?;
    } else {
        File::create_new(path).and_then(|mut file| file.write_all(text.as_bytes())).map_err(failed)?;
    }
    fs::canonicalize(path).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::file_name;
    use crate::actions::{Context, session};

    #[test]
    fn the_suggested_name_is_a_plain_file_name() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let made = session::create(&context, root.path(), "../a/b: c", "").unwrap();
        assert_eq!(file_name(&made), "-a-b- c.md");
    }
}
