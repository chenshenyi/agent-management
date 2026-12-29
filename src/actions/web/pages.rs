//! 側欄上開著的網頁：每一頁屬於一個資料夾。視窗與命令列都呼叫這裡；載入與顯示在 `gui/web`。

use std::fs;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::PLUGIN;
use crate::actions::Context;
use crate::model::web::page::Page;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

/// 全部開著的；移除了「網頁」就一個都不列（檔案留著，加回來還在）
pub fn list(context: &Context) -> Outcome<Vec<Page>> {
    if context.enabled(PLUGIN) { Ok(context.pages.load()?.pages) } else { Ok(Vec::new()) }
}

pub fn get(context: &Context, id: &str) -> Outcome<Page> {
    let mut all = context.pages.load()?;
    let at = all.position(id)?;
    Ok(all.pages.swap_remove(at))
}

/// 命令列在 repo 的子資料夾裡開的，列在那個 repo 或 worktree 的卡片裡
pub fn place(directory: &Path) -> Outcome<PathBuf> {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    Ok(am_git::toplevel(&directory).unwrap_or(directory))
}

/// 網頁元件會在網域後面補 `/`，差在這裡的是同一個
fn same_address(one: &str, other: &str) -> bool {
    one.trim_end_matches('/') == other.trim_end_matches('/')
}

/// 在 `directory` 開一頁；空的網址是空白頁。那裡已經開著同一個網址就用那一頁
pub fn open(context: &Context, directory: &Path, address: &str) -> Outcome<Page> {
    let made = Page {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        title: String::new(),
        address: address.to_owned(),
        directory: directory.to_path_buf(),
    };
    let mut opened = made.clone();
    context.pages.update(|all| {
        match all.pages.iter().find(|one| one.directory == made.directory && same_address(&one.address, &made.address))
        {
            Some(same) => opened = same.clone(),
            None => all.pages.push(made),
        }
        Ok(())
    })?;
    Ok(opened)
}

/// 記下現在的網址與標題；已經關掉的不管
pub fn record(context: &Context, id: &str, address: &str, title: &str) -> Outcome {
    context.pages.update(|all| {
        if let Some(one) = all.pages.iter_mut().find(|one| one.id == id) {
            address.clone_into(&mut one.address);
            title.clone_into(&mut one.title);
        }
        Ok(())
    })
}

pub fn close(context: &Context, id: &str) -> Outcome {
    context.pages.update(|all| {
        let at = all.position(id)?;
        all.pages.remove(at);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{close, get, list, open, record};
    use crate::actions::Context;

    #[test]
    fn a_folder_has_each_address_once() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let (shop, other) = (Path::new("/shop"), Path::new("/other"));
        let first = open(&context, shop, "http://localhost:5173/").unwrap();
        assert_eq!(first.label(), "http://localhost:5173/");
        assert_eq!(open(&context, shop, "http://localhost:5173").unwrap(), first);
        let blank = open(&context, shop, "").unwrap();
        assert_eq!((blank.label().as_str(), open(&context, shop, "").unwrap().id), ("New page", blank.id.clone()));
        open(&context, other, "http://localhost:5173/").unwrap();
        assert_eq!(list(&context).unwrap().len(), 3);

        record(&context, &blank.id, "https://example.com/", "Example").unwrap();
        assert_eq!(get(&context, blank.id.get(..6).unwrap()).unwrap().label(), "Example");
        close(&context, &first.id).unwrap();
        assert!(get(&context, &first.id).is_err() && close(&context, &first.id).is_err());
        // 關掉之後才寫回來的標題不會讓它復活
        record(&context, &first.id, "https://late.example.com/", "Late").unwrap();
        assert_eq!(list(&context).unwrap().len(), 2);
    }
}
