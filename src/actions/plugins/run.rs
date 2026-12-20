//! 叫裝好的 plugin 做事：組出它的沙箱，只開使用者同意過的權限。

use super::install::private_paths;
use super::store::Installed;
use super::store::data;
use super::store::home;
use crate::actions::Context;
use crate::model::plugins::external::PROTOCOL;
use crate::model::plugins::external::Request;
use crate::model::plugins::external::Response;
use crate::model::plugins::external::Target;
use crate::model::plugins::sandbox;
use crate::system::plugins as process;
use std::fs;
use std::path::PathBuf;

/// 一次請求除了方法之外要帶的東西
#[derive(Debug, Default, Clone)]
pub struct Query {
    pub action: Option<String>,
    pub targets: Vec<Target>,
    /// 分頁：目前看的資料夾、輸入框的字、點的那一列
    pub directory: Option<PathBuf>,
    pub input: Option<String>,
    pub item: Option<String>,
}

/// 匯入的資料夾與放 worktree 的資料夾：`*:workspace` 權限給的範圍
fn workspace(context: &Context) -> Vec<PathBuf> {
    let mut roots = context.workspace.load().map_or_default(|one| one.roots);
    roots.insert(context.local.data().join("worktrees"));
    roots.into_iter().filter_map(|one| fs::canonicalize(one).ok()).collect()
}

/// 問裝好的 plugin 一件事；跑在只有同意過的權限的沙箱裡
pub fn ask(context: &Context, plugin: &Installed, method: &str, query: &Query) -> Result<Response, String> {
    let manifest = &plugin.manifest;
    let folder = data(context, &manifest.name);
    // plugin 能寫這裡面：換成指向別處的連結的話，不能照著開放那個位置
    if fs::symlink_metadata(&folder).is_ok_and(|one| !one.is_dir()) {
        fs::remove_file(&folder).map_err(|error| format!("清不掉 {}：{error}", folder.display()))?;
    }
    fs::create_dir_all(&folder).map_err(|error| format!("建立不了 plugin 的資料夾：{error}"))?;
    let folder = fs::canonicalize(&folder).map_err(|error| error.to_string())?;
    let request = Request {
        protocol: PROTOCOL,
        method,
        data: &folder,
        action: query.action.as_deref(),
        targets: &query.targets,
        directory: query.directory.as_deref(),
        input: query.input.as_deref(),
        item: query.item.as_deref(),
    };
    let bytes = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    let program = home(context, &manifest.name).join("bin").join(&manifest.bin);
    let program = fs::canonicalize(&program).map_err(|error| format!("找不到 plugin 的執行檔：{error}"))?;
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
    let rules = process::Sandbox { profile, parameters };
    let scratch = context.local.cache().join("plugin-run");
    let text = process::call(&program, &rules, &folder, &sandbox::search_path(), &bytes, &scratch)?;
    serde_json::from_str(&text).map_err(|error| format!("{} 的回答看不懂：{error}", manifest.name))
}
