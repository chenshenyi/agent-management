//! 叫裝好的 plugin 做事：組出它的沙箱，只開使用者同意過的權限。

use super::install::private_paths;
use super::locales::ENGLISH;
use super::pool::Pool;
use super::store::Installed;
use super::store::data;
use super::store::home;
use super::store::installed;
use crate::actions::session::open;
use crate::actions::{Context, config, web};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_market::external::HOOKS;
use am_market::external::HOST_ACTIONS;
use am_market::external::Level;
use am_market::external::Manifest;
use am_market::external::PERSISTENT;
use am_market::external::PROTOCOL;
use am_market::external::Request;
use am_market::process;
use am_market::sandbox;
use am_market::session::{self, Session};
use am_plugin::{Query, Response};
use std::fs;
use std::path::{Path, PathBuf};

/// 匯入的資料夾與放 worktree 的資料夾：`*:workspace` 權限給的範圍
pub(super) fn workspace(context: &Context) -> Vec<PathBuf> {
    let mut roots = context.workspace.load().map_or_default(|one| one.roots);
    roots.insert(context.local.data().join("worktrees"));
    roots.into_iter().filter_map(|one| fs::canonicalize(one).ok()).collect()
}

/// 要起一個 plugin 行程需要的東西：執行檔、它的沙箱（完全信任的沒有）、它能寫的資料夾
pub(super) struct Launch {
    pub program: PathBuf,
    pub rules: Option<process::Sandbox>,
    pub folder: PathBuf,
    pub search_path: String,
}

pub(super) fn launch(context: &Context, plugin: &Installed) -> Result<Launch, String> {
    let manifest = &plugin.manifest;
    let folder = data(context, &manifest.name);
    // plugin 能寫這裡面：換成指向別處的連結的話，不能照著開放那個位置
    if fs::symlink_metadata(&folder).is_ok_and(|one| !one.is_dir()) {
        fs::remove_file(&folder)
            .map_err(|error| trf!("Could not clear {folder}: {error}", folder = folder.display(), error))?;
    }
    fs::create_dir_all(&folder).map_err(|error| trf!("Could not create the extension's folder: {error}", error))?;
    let folder = fs::canonicalize(&folder).map_err(|error| error.to_string())?;
    let program = home(context, &manifest.name).join("bin").join(&manifest.bin);
    let program = fs::canonicalize(&program)
        .map_err(|error| trf!("Could not find the extension's executable: {error}", error))?;
    if manifest.level == Level::Full {
        return Ok(Launch { program, rules: None, folder, search_path: String::new() });
    }
    let roots = workspace(context);
    let private = private_paths(context);
    let real = |path: PathBuf| fs::canonicalize(&path).unwrap_or(path);
    let local = &context.local;
    let own = [local.data(), local.config_file(), local.state(), local.cache()].map(real);
    let mut parameters = vec![("BIN".to_owned(), program.clone()), ("DATA".to_owned(), folder.clone())];
    parameters.push(("TREES".to_owned(), real(local.data().join("worktrees"))));
    parameters.extend(roots.iter().enumerate().map(|(index, path)| (format!("R{index}"), path.clone())));
    parameters.extend(own.iter().enumerate().map(|(index, path)| (format!("O{index}"), path.clone())));
    // 包住整個家目錄的資料夾不給寫：裡面太多會被別的程式自動執行的檔案
    let home = real(local.home.clone());
    let writable: Vec<bool> = roots.iter().map(|root| !home.starts_with(root)).collect();
    let profile = sandbox::profile(&plugin.granted, &writable, own.len(), private.len());
    parameters.extend(private);
    Ok(Launch {
        program,
        rules: Some(process::Sandbox { profile, parameters }),
        folder,
        search_path: sandbox::search_path(),
    })
}

fn scratch(context: &Context) -> PathBuf {
    context.local.cache().join("plugin-run")
}

/// 請求的 JSON；常駐連線的帶編號
pub(super) fn request_bytes(
    context: &Context,
    plugin: &Installed,
    folder: &Path,
    method: &str,
    query: &Query,
    id: Option<u64>,
) -> Result<Vec<u8>, String> {
    let declared = plugin.manifest.protocol;
    let protocol = if [PERSISTENT, HOST_ACTIONS, HOOKS].contains(&declared) { declared } else { PROTOCOL };
    let newer = plugin.manifest.host_actions();
    let levels = query.directory.as_deref().filter(|_| newer).map_or_else(Vec::new, config::chain);
    let request = Request {
        protocol,
        id,
        method,
        data: folder,
        action: query.action.as_deref(),
        targets: &query.targets,
        directory: query.directory.as_deref(),
        input: query.input.as_deref(),
        item: query.item.as_deref(),
        session: query.session.as_deref(),
        args: &query.args,
        levels: &levels,
        webview: newer.then(|| context.enabled(web::PLUGIN)),
        locale: if plugin.locale.is_empty() { ENGLISH } else { &plugin.locale },
        messages: &plugin.messages,
    };
    serde_json::to_vec(&request).map_err(|error| error.to_string())
}

/// 開一個常駐的行程
pub(super) fn open_session(context: &Context, plugin: &Installed) -> Result<(Session, PathBuf), String> {
    let made = launch(context, plugin)?;
    let opened =
        session::start(&made.program, made.rules.as_ref(), &made.folder, &made.search_path, &scratch(context))?;
    Ok((opened, made.folder))
}

/// 問裝好的 plugin 一件事；跑在只有同意過的權限的沙箱裡。常駐的（協定 3）在這裡只開一次就收掉，
/// 要一直開著用 [`Pool`]
pub fn ask(context: &Context, plugin: &Installed, method: &str, query: &Query) -> Result<Response, String> {
    let manifest = &plugin.manifest;
    if manifest.protocol == PERSISTENT {
        return Pool::default().ask(context, plugin, method, query);
    }
    let made = launch(context, plugin)?;
    let bytes = request_bytes(context, plugin, &made.folder, method, query, None)?;
    let text =
        process::call(&made.program, made.rules.as_ref(), &made.folder, &made.search_path, &bytes, &scratch(context))?;
    response(plugin, &text)
}

/// 回答請主程式代做的事。呼叫的人要確定是使用者（或下命令的人）剛做的動作：定時重讀帶回來的不能自己開網頁、改剪貼簿
pub fn perform(context: &Context, found: &mut Response) -> Outcome {
    let opened =
        found.browse.take().map_or(Ok(()), |one| web::open(context, &one.address, one.external, PathBuf::new()));
    let copied = found.copy.take().map_or(Ok(()), |text| open::copy(&text));
    opened.and(copied)
}

/// 在用的 extension 宣告的引用種類
pub fn refer_kinds(context: &Context) -> Vec<String> {
    let enabled = installed(context).into_iter().filter(|one| context.enabled(&one.manifest.name));
    enabled.flat_map(|one| one.manifest.refers).collect()
}

/// 裝好、在用、宣告了要找的東西的第一個 extension
pub fn declaring(context: &Context, wanted: impl Fn(&Manifest) -> bool) -> Option<Installed> {
    installed(context).into_iter().find(|one| wanted(&one.manifest) && context.enabled(&one.manifest.name))
}

pub(super) fn parse(name: &str, text: &str) -> Result<Response, String> {
    serde_json::from_str(text)
        .map_err(|error| trf!("Could not understand the answer from {name}: {error}", name, error))
}

/// 回答裡要主程式代做、但這個 plugin 沒有資格的拿掉：協定不到 5，或沒有同意那一項權限（不受沙箱限制的本來就做得到）
pub(super) fn response(plugin: &Installed, text: &str) -> Result<Response, String> {
    let name = plugin.manifest.name.as_str();
    let mut found = parse(name, text)?;
    let newer = plugin.manifest.host_actions();
    let may = |permission: &str| {
        newer && (plugin.manifest.level == Level::Full || plugin.granted.iter().any(|one| one == permission))
    };
    let mut refused = Vec::new();
    if found.browse.is_some() && !may("open:url") {
        found.browse = None;
        refused.push("open:url");
    }
    if found.copy.is_some() && !may("clipboard") {
        found.copy = None;
        refused.push("clipboard");
    }
    if let Some(choose) = &mut found.choose
        && !newer
    {
        choose.folders = None;
    }
    // 舊協定的沒辦法在設定裡允許，不叫使用者去找
    if newer && !refused.is_empty() && found.message.is_empty() {
        // 視窗裡說的跟設定頁的勾選框同一句話；命令列靠 `error` 失敗結束，說的是 `extension grant` 要的代號
        let wanted: Vec<String> = refused.iter().filter_map(|one| sandbox::describe(one)).collect();
        found.message = trf!(
            "Not allowed yet. In Settings → Extensions → {title}, turn on: {permissions}",
            title = plugin.manifest.title,
            permissions = wanted.join(tr(", "))
        );
        let permissions = refused.join(", ");
        found.error = trf!("Allow {name} to use {permissions} in Settings, then try again", name, permissions);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs::canonicalize;

    use serde_json::json;

    use am_market::sandbox;
    use am_plugin::Query;
    use serde_json::Value;

    use super::{request_bytes, response};
    use crate::actions::Context;
    use crate::actions::plugins::Installed;

    fn plugin(protocol: u32, granted: &[&str]) -> Installed {
        let manifest =
            json!({"protocol": protocol, "name": "tool", "title": "x", "bin": "tool", "contributes": ["tab"]});
        Installed {
            manifest: serde_json::from_value(manifest).unwrap(),
            marketplace: String::new(),
            url: String::new(),
            commit: String::new(),
            granted: granted.iter().map(|one| (*one).to_owned()).collect(),
            restore: false,
            locale: String::new(),
            messages: BTreeMap::new(),
        }
    }

    /// 沒同意的權限、舊協定：打開網址與複製都不照做
    #[test]
    fn the_host_only_acts_for_what_was_allowed() {
        let asked = r#"{"browse":{"address":"https://example.com"},"copy":"text","choose":{"folders":"/a"}}"#;
        let allowed = response(&plugin(5, &["open:url", "clipboard"]), asked).unwrap();
        assert!(allowed.browse.is_some() && allowed.copy.is_some() && allowed.message.is_empty());
        let partly = response(&plugin(5, &["clipboard"]), asked).unwrap();
        assert!(partly.browse.is_none() && partly.copy.is_some() && partly.error.contains("open:url"));
        // 設定頁只有說明、沒有代號
        let told = sandbox::describe("open:url").unwrap();
        assert!(partly.message.contains(&told) && !partly.message.contains("open:url"), "{}", partly.message);
        assert!(partly.choose.unwrap().folders.is_some());
        let old = response(&plugin(2, &["open:url", "clipboard"]), asked).unwrap();
        assert!(old.browse.is_none() && old.copy.is_none() && old.choose.unwrap().folders.is_none());
    }

    #[test]
    fn only_the_newer_protocol_is_told_the_folder_levels() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let query = Query { directory: Some(root.path().to_path_buf()), ..Query::default() };
        let sent = |protocol| -> Value {
            let bytes = request_bytes(&context, &plugin(protocol, &[]), root.path(), "tab", &query, None).unwrap();
            serde_json::from_slice(&bytes).unwrap()
        };
        let newer = sent(5);
        let here = canonicalize(root.path()).unwrap();
        assert_eq!(newer["protocol"], 5);
        assert_eq!(newer["levels"].as_array().unwrap().last().unwrap().as_str(), here.to_str());
        assert!(newer["webview"].is_boolean());
        let old = sent(2);
        assert!(old.get("levels").is_none() && old.get("webview").is_none(), "{old}");
    }
}
