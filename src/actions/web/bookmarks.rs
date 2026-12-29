//! 書籤：跟著資料夾存，裡面的資料夾都看得到。視窗與命令列都呼叫這裡。

use std::fs;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::{address, short};
use crate::actions::{Context, config};
use crate::model::web::bookmark::Bookmark;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))
}

/// 每一層資料夾與它的書籤，自己的在最前、越外層越後面（worktree 走主要 repo 的層級）；沒有書籤的不列
pub fn levels(context: &Context, directory: &Path) -> Outcome<Vec<(PathBuf, Vec<Bookmark>)>> {
    let all = context.bookmarks.load()?.bookmarks;
    let mut chain = config::chain(&key(directory)?);
    chain.reverse();
    let own = |place: PathBuf| {
        let found: Vec<Bookmark> = all.iter().filter(|one| one.directory == place).cloned().collect();
        (place, found)
    };
    Ok(chain.into_iter().map(own).filter(|(_, found)| !found.is_empty()).collect())
}

/// `directory` 與父層的；不給是全部
pub fn list(context: &Context, directory: Option<&Path>) -> Outcome<Vec<Bookmark>> {
    match directory {
        Some(directory) => Ok(levels(context, directory)?.into_iter().flat_map(|(_, found)| found).collect()),
        None => Ok(context.bookmarks.load()?.bookmarks),
    }
}

pub fn get(context: &Context, id: &str) -> Outcome<Bookmark> {
    context.bookmarks.load()?.find(id).cloned()
}

fn named(title: &str, address: &str) -> String {
    match title.trim() {
        "" => short(address).to_owned(),
        title => title.to_owned(),
    }
}

/// 同一個資料夾裡已經有這個網址（`except` 是正在改的那一個）
fn refuse_double(all: &[Bookmark], wanted: &Bookmark) -> Outcome {
    let same =
        |one: &&Bookmark| one.id != wanted.id && one.directory == wanted.directory && one.address == wanted.address;
    all.iter()
        .find(same)
        .map_or(Ok(()), |one| Err(Problem::Refused(trf!("This folder already has it as “{title}”", title = one.title))))
}

/// 新增；沒取名字的用網址
pub fn add(context: &Context, directory: &Path, title: &str, text: &str) -> Outcome<Bookmark> {
    let address = address(text)?;
    let made = Bookmark {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        title: named(title, &address),
        address,
        directory: key(directory)?,
    };
    context.bookmarks.update(|all| {
        refuse_double(&all.bookmarks, &made)?;
        all.bookmarks.push(made.clone());
        Ok(())
    })?;
    Ok(made)
}

fn change(context: &Context, id: &str, change: impl FnOnce(&mut Bookmark)) -> Outcome<Bookmark> {
    let mut changed = Bookmark::default();
    context.bookmarks.update(|all| {
        let mut wanted = all.find(id)?.clone();
        change(&mut wanted);
        refuse_double(&all.bookmarks, &wanted)?;
        all.find(&wanted.id)?.clone_from(&wanted);
        changed = wanted;
        Ok(())
    })?;
    Ok(changed)
}

/// 改名稱或網址；`None` 是不改，名稱是空的就用網址
pub fn edit(context: &Context, id: &str, title: Option<&str>, text: Option<&str>) -> Outcome<Bookmark> {
    let address = text.map(address).transpose()?;
    change(context, id, |one| {
        if let Some(address) = address {
            one.address = address;
        }
        if let Some(title) = title {
            one.title = named(title, &one.address);
        }
    })
}

/// 換到別的資料夾
pub fn relocate(context: &Context, id: &str, directory: &Path) -> Outcome<Bookmark> {
    let directory = key(directory)?;
    change(context, id, |one| one.directory = directory)
}

pub fn remove(context: &Context, id: &str) -> Outcome {
    context.bookmarks.update(|all| {
        let at = all.position(id)?;
        all.bookmarks.remove(at);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{add, edit, levels, list, relocate, remove};
    use crate::actions::Context;

    #[test]
    fn folders_inherit_the_bookmarks_above_them() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let [shop, web, other] = ["shop", "shop/web", "other"].map(|name| root.path().join(name));
        for directory in [&shop, &web, &other] {
            fs::create_dir_all(directory).unwrap();
        }
        let wiki = add(&context, &shop, "Wiki", "wiki.example.com").unwrap();
        let local = add(&context, &web, " ", "localhost:5173/app?x=1").unwrap();
        assert_eq!(
            (local.title.as_str(), local.address.as_str()),
            ("localhost:5173/app", "http://localhost:5173/app?x=1")
        );
        let titles = |directory: Option<&Path>| -> Vec<String> {
            list(&context, directory).unwrap().into_iter().map(|one| one.title).collect()
        };
        // 自己的在前，上層的在後；上層看不到裡面的
        assert_eq!(titles(Some(&web)), ["localhost:5173/app", "Wiki"]);
        assert_eq!(
            (titles(Some(&shop)), titles(Some(&other)), titles(None).len()),
            (vec!["Wiki".to_owned()], vec![], 2)
        );
        assert_eq!(levels(&context, &web).unwrap().len(), 2);

        assert!(add(&context, &shop, "", "https://wiki.example.com").unwrap_err().to_string().contains("Wiki"));
        add(&context, &web, "", "wiki.example.com").unwrap();
        assert!(relocate(&context, &wiki.id, &web).is_err(), "那裡已經有同一個網址");
        let moved = relocate(&context, &wiki.id, &other).unwrap();
        assert!(moved.directory.ends_with("other"));

        let changed = edit(&context, &wiki.id, Some(""), Some("docs.example.com/a")).unwrap();
        assert_eq!((changed.id.as_str(), changed.title.as_str()), (wiki.id.as_str(), "docs.example.com/a"));
        assert!(edit(&context, &wiki.id, None, Some("not an address")).is_err());
        assert!(edit(&context, "zz", None, None).unwrap_err().to_string().contains("No bookmark"));
        remove(&context, &wiki.id).unwrap();
        assert_eq!(titles(Some(&other)), Vec::<String>::new());
    }
}
