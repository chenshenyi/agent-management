//! 叫裝好的 plugin 做事：組出它的沙箱，只開使用者同意過的權限。

use super::install::private_paths;
use super::locales::ENGLISH;
use super::pool::Pool;
use super::store::Installed;
use super::store::data;
use super::store::home;
use crate::actions::Context;
use am_core::trf;
use am_market::external::Level;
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
    plugin: &Installed,
    folder: &Path,
    method: &str,
    query: &Query,
    id: Option<u64>,
) -> Result<Vec<u8>, String> {
    let protocol = if plugin.manifest.protocol == PERSISTENT { PERSISTENT } else { PROTOCOL };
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
    let bytes = request_bytes(plugin, &made.folder, method, query, None)?;
    let text =
        process::call(&made.program, made.rules.as_ref(), &made.folder, &made.search_path, &bytes, &scratch(context))?;
    response(&manifest.name, &text)
}

pub(super) fn response(name: &str, text: &str) -> Result<Response, String> {
    serde_json::from_str(text)
        .map_err(|error| trf!("Could not understand the answer from {name}: {error}", name, error))
}
