//! 從內建搬到市集的功能：更新之後第一次開視窗時說一次，不替使用者安裝（會執行程式的要自己看過、同意權限）。

use std::fs;
use std::path::Path;

use super::market::OFFICIAL;
use super::store::{Installed, data, installed, marketplaces};
use crate::actions::Context;
use crate::model::plugins::MOVED;
use am_core::file::{read, write};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 說過的 id
const TOLD: &str = "moved-extensions.json";

/// 要告訴使用者的話：原本在用、還沒從市集裝回來的，一個只說一次。
/// 移除過的不提；側欄還沒有資料夾的是剛開始用的人，本來就沒有這些
///
/// # Errors
///
/// 讀寫不了工作區或記著說過哪些的檔案。
pub fn announce(context: &Context) -> Outcome<Option<String>> {
    let file = context.local.state().join(TOLD);
    let told: Vec<String> = read(&file)?.unwrap_or_default();
    if MOVED.iter().all(|(id, _)| told.iter().any(|one| one == id)) {
        return Ok(None);
    }
    let have = installed(context);
    let missing = MOVED.iter().filter(|(id, _)| {
        !told.iter().any(|one| one == id) && context.config.kept(id) && !have.iter().any(|one| one.manifest.name == *id)
    });
    let names: Vec<&str> = missing.map(|(_, title)| title.tr()).collect();
    let started = !context.workspace.load()?.roots.is_empty();
    write(&file, &MOVED.map(|(id, _)| id))?;
    Ok((started && !names.is_empty()).then(|| {
        trf!(
            "No longer built in: {names}. To keep using them, install them in Settings → Core extensions → Available.",
            names = names.join(tr(", "))
        )
    }))
}

/// 問過要不要裝書籤 extension 了
const OFFERED: &str = "bookmarks-offered.json";

/// 書籤搬到市集了，要怎麼請使用者裝回來
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// 本程式的市集加過了：可以直接開安裝的預覽
    Install,
    /// 還沒加市集：只能告訴使用者
    AddMarketplace,
}

/// 原本啟用書籤、還沒裝回來的人問一次；剛開始用的人不問
///
/// # Errors
///
/// 讀寫不了工作區、市集清單或記著問過沒的檔案。
pub fn offer(context: &Context) -> Outcome<Option<Offer>> {
    let file = context.local.state().join(OFFERED);
    if read::<bool>(&file)?.unwrap_or_default() {
        return Ok(None);
    }
    let have = installed(context).iter().any(|one| one.manifest.name == "bookmarks");
    let wanted = !have && context.config.kept("bookmarks") && !context.workspace.load()?.roots.is_empty();
    write(&file, &true)?;
    if !wanted {
        return Ok(None);
    }
    let added = marketplaces(context)?.iter().any(|one| one.name == OFFICIAL);
    Ok(Some(if added { Offer::Install } else { Offer::AddMarketplace }))
}

/// 問了卻開不了安裝預覽（離線、市集裡還沒有）：下次再問
///
/// # Errors
///
/// 刪不掉記著問過沒的檔案。
pub fn offer_again(context: &Context) -> Outcome {
    let file = context.local.state().join(OFFERED);
    fs::remove_file(&file).map_err(|error| Problem::io(tr("write"), &file, &error))
}

/// 命令列與引用用到還沒裝的書籤時說的話
pub fn moved_hint() -> &'static str {
    tr(
        "Bookmarks is now an extension, and your bookmarks are kept. Install it with `agent-management extension install bookmarks@am-plugins`",
    )
}

/// 書籤搬到市集：裝上時把 App 記的那一份複製過去；舊檔留著，舊版 App 還在用。
/// extension 已經有自己的檔案（就算是空的）就不動。
///
/// 複製不了要讓安裝失敗：吞掉的話，使用者新增第一個書籤之後就再也搬不過去了
pub(super) fn carry(context: &Context, one: &Installed) -> Outcome {
    let name = one.manifest.name.as_str();
    if name != "bookmarks" || one.marketplace != OFFICIAL {
        return Ok(());
    }
    let folder = data(context, name);
    let target = folder.join("bookmarks.json");
    let source = context.local.bookmarks_file();
    let exists = |path: &Path| path.try_exists().map_err(|error| Problem::io(tr("open"), path, &error));
    if exists(&target)? || !exists(&source)? {
        return Ok(());
    }
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
    let next = folder.join("bookmarks.json.new");
    fs::copy(&source, &next)
        .and_then(|_| fs::rename(&next, &target))
        .map_err(|error| Problem::io(tr("write"), &target, &error))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};
    use std::{env, fs, process, thread};

    use super::{Installed, Offer, carry, data, offer};

    use am_plugin::{Query, Response, Target};

    use super::announce;
    use crate::actions::Context;
    use crate::actions::plugins::{Consent, OFFICIAL, Pool, add, by_name, install, preview, uninstall};

    #[test]
    fn what_was_in_use_is_announced_once() {
        let root = tempfile::tempdir().unwrap();
        let mut context = Context::at(root.path());
        context.config.plugins.disabled = vec!["system".to_owned()];
        let folder = root.path().join("work");
        fs::create_dir_all(&folder).unwrap();
        context
            .workspace
            .update(|all| {
                all.roots.insert(folder);
                Ok(())
            })
            .unwrap();
        let text = announce(&context).unwrap().unwrap();
        assert!(text.contains("Keep awake") && text.contains("Ahead and behind"), "{text}");
        assert!(!text.contains("System performance"), "{text}");
        assert_eq!(announce(&context).unwrap(), None);
    }

    #[test]
    fn someone_new_is_not_told() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(announce(&Context::at(root.path())).unwrap(), None);
    }

    #[test]
    fn bookmarks_are_offered_once_to_those_who_used_them() {
        let used = |disabled: &[&str], imported: bool| {
            let root = tempfile::tempdir().unwrap();
            let mut context = Context::at(root.path());
            context.config.plugins.disabled = disabled.iter().map(|&one| one.to_owned()).collect();
            if imported {
                let folder = root.path().to_path_buf();
                context
                    .workspace
                    .update(|all| {
                        all.roots.insert(folder);
                        Ok(())
                    })
                    .unwrap();
            }
            (offer(&context).unwrap(), offer(&context).unwrap())
        };
        assert_eq!(used(&[], true), (Some(Offer::AddMarketplace), None));
        assert_eq!(used(&["bookmarks"], true), (None, None));
        assert_eq!(used(&[], false), (None, None));
    }

    fn marked(name: &str, marketplace: &str) -> Installed {
        let manifest = serde_json::json!({
            "protocol": 6, "name": name, "title": name, "description": "", "version": "1", "contributes": ["tab"],
        });
        Installed {
            manifest: serde_json::from_value(manifest).unwrap(),
            marketplace: marketplace.to_owned(),
            url: String::new(),
            commit: String::new(),
            granted: Vec::new(),
            restore: false,
            locale: String::new(),
            messages: BTreeMap::new(),
        }
    }

    #[test]
    fn bookmarks_are_copied_over_once_and_never_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let official = marked("bookmarks", OFFICIAL);
        let target = data(&context, "bookmarks").join("bookmarks.json");
        // 沒有舊檔：什麼都不做
        carry(&context, &official).unwrap();
        assert!(!target.exists());

        let source = context.local.bookmarks_file();
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "old").unwrap();
        // 別的市集、別的 extension 拿不到
        carry(&context, &marked("bookmarks", "other")).unwrap();
        carry(&context, &marked("jira", OFFICIAL)).unwrap();
        assert!(!target.exists() && !data(&context, "jira").exists());

        carry(&context, &official).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(fs::read_to_string(&source).unwrap(), "old");
        // 裝回來、更新：extension 裡比較新的留著
        fs::write(&target, "newer").unwrap();
        carry(&context, &official).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "newer");
    }

    #[test]
    fn a_copy_that_fails_fails_the_install() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        // 舊檔的位置是資料夾：讀不出來
        fs::create_dir_all(context.local.bookmarks_file()).unwrap();
        assert!(carry(&context, &marked("bookmarks", OFFICIAL)).is_err());
    }

    fn git(directory: &Path, arguments: &[&str]) {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let done = Command::new("git").arg("-C").arg(directory).args(identity).args(arguments).output().unwrap();
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    }

    /// 一個比上游多一個 commit 的 repo
    fn ahead(directory: &Path) {
        fs::create_dir_all(directory).unwrap();
        git(directory, &["init", "-q", "-b", "main"]);
        git(directory, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(directory, &["branch", "base"]);
        git(directory, &["branch", "-q", "--set-upstream-to=base"]);
        git(directory, &["commit", "-q", "--allow-empty", "-m", "two"]);
    }

    /// 這個行程開的 plugin 底下有沒有 `caffeinate`
    fn holding() -> bool {
        let children = |parent: &str| {
            let found = Command::new("/usr/bin/pgrep").args(["-P", parent]).output().unwrap();
            String::from_utf8(found.stdout).unwrap().lines().map(str::to_owned).collect::<Vec<_>>()
        };
        let named = |id: &String| {
            let found = Command::new("/bin/ps").args(["-o", "comm=", "-p", id]).output().unwrap();
            String::from_utf8(found.stdout).unwrap().contains("caffeinate")
        };
        let own = children(&process::id().to_string());
        own.iter().flat_map(|one| children(one)).any(|one| named(&one))
    }

    /// 從市集安裝、在真的沙箱裡執行；`AM_PLUGINS` 指到 extension 的 repo（要 commit 過）才跑。
    /// 說明檔的 `artifacts` 有這台的架構、版本也相符時，安裝是下載預建執行檔（要網路），否則才從原始碼建置
    #[test]
    fn the_moved_extensions_work_from_their_repository() {
        let Some(repository) = env::var_os("AM_PLUGINS").map(PathBuf::from) else {
            return;
        };
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let context = Context::at(&top);
        let (work, later) = (top.join("work"), top.join("later"));
        ahead(&work.join("api"));
        fs::create_dir_all(&later).unwrap();
        let import = |folder: &Path| {
            context
                .workspace
                .update(|all| {
                    all.roots.insert(folder.to_path_buf());
                    Ok(())
                })
                .unwrap();
        };
        import(&work);
        // 旁邊沒有語系、主題那些 repo 也算加入了
        drop(add(&context, repository.to_str().unwrap()));
        for name in ["awake", "system", "tracking"] {
            let wanted = preview(&context, &format!("{name}@{OFFICIAL}")).unwrap();
            let granted = wanted.installed.manifest.permissions.clone();
            install(&context, &wanted, &Consent { granted, trust: false }).unwrap();
        }
        let all = by_name(&context);
        let pool = Pool::default();
        let ask = |name: &str, method: &str, query: &Query| -> Response {
            pool.ask(&context, &all[name], method, query).unwrap()
        };

        let shown = ask("system", "statusbar", &Query::default());
        assert!(shown.text.starts_with("CPU ") && !shown.text.contains('–'), "{shown:?}");
        assert!(shown.lines.iter().all(|line| !line.contains('–') && !line.contains(" 0 bytes free")), "{shown:?}");

        let branch = "main".to_owned();
        let targets = vec![Target { path: work.join("api").display().to_string(), branch }];
        let card = ask("tracking", "card", &Query { targets, ..Query::default() });
        assert_eq!(card.chips.iter().map(|one| one.text.as_str()).collect::<Vec<_>>(), ["↑1"]);

        let press = |id: &str| Query { action: Some(id.to_owned()), ..Query::default() };
        assert!(!ask("awake", "statusbar", &Query::default()).active);
        assert_eq!(ask("awake", "action", &press("system")).message, "");
        assert!(ask("awake", "statusbar", &Query::default()).active && holding());
        // 匯入資料夾會讓行程重開：不能悄悄恢復休眠
        import(&later);
        assert!(ask("awake", "statusbar", &Query::default()).active && holding());
        ask("awake", "action", &press("off"));
        assert!(!ask("awake", "statusbar", &Query::default()).active && !holding());
        ask("awake", "action", &press("display"));
        assert!(holding());

        // 收掉行程就放開；常駐的會自己推更新
        thread::sleep(Duration::from_millis(2500));
        pool.finish("system");
        assert!(pool.updates().iter().any(|(name, ..)| name == "system"));
        pool.keep_only(&[]);
        let started = Instant::now();
        while holding() {
            assert!(started.elapsed() < Duration::from_secs(5), "caffeinate 還在");
            thread::sleep(Duration::from_millis(50));
        }
        uninstall(&context, &["awake", "system", "tracking"].map(str::to_owned)).unwrap();
    }

    /// 市集平常都有預建執行檔，建置用的沙箱要拿掉 `artifacts` 才走得到。挑依賴最少的一個；
    /// `AM_PLUGINS` 有設才跑，抓依賴要網路
    #[test]
    fn an_extension_without_prebuilt_files_builds_in_the_sandbox() {
        let Some(repository) = env::var_os("AM_PLUGINS") else {
            return;
        };
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap();
        let context = Context::at(&top);
        let copy = top.join("market");
        git(&top, &["clone", "-q", repository.to_str().unwrap(), "market"]);
        let file = copy.join("plugins/awake/plugin.json");
        let mut manifest: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        manifest.as_object_mut().unwrap().remove("artifacts");
        fs::write(&file, manifest.to_string()).unwrap();
        git(&copy, &["commit", "-q", "--allow-empty", "-am", "no artifacts"]);
        drop(add(&context, copy.to_str().unwrap()));
        let wanted = preview(&context, &format!("awake@{OFFICIAL}")).unwrap();
        assert!(wanted.installed.manifest.prebuilt().is_none());
        let granted = wanted.installed.manifest.permissions.clone();
        install(&context, &wanted, &Consent { granted, trust: false }).unwrap();
        let shown = Pool::default().ask(&context, &by_name(&context)["awake"], "statusbar", &Query::default()).unwrap();
        assert!(shown.error.is_empty() && !shown.active, "{shown:?}");
    }
}
