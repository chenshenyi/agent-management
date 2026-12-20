//! 市集與外部 plugin：加入市集、安裝、解除安裝、叫 plugin 做事。視窗與 `plugin` 命令共用。
//!
//! 位置：市集清單與裝好的 plugin 在 data，市集 repo 的複本與建置暫存在 cache。

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::Context;
use super::plugins::set_enabled;
use crate::model::plugins::external::{
    Listed, MANIFEST_FILE, MARKETPLACE_FILE, Manifest, Marketplace, PROTOCOL, Request, Response, Target, parse_spec,
    source_url, valid_name, valid_source,
};
use crate::model::plugins::{exists, removable};
use crate::system::plugins as process;
use crate::system::problem::{Outcome, Problem};

/// 加入的市集
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Known {
    pub name: String,
    pub url: String,
}

/// 裝好的 plugin
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Installed {
    pub manifest: Manifest,
    pub marketplace: String,
    pub url: String,
    pub commit: String,
    /// 原始碼行數
    pub lines: u32,
    /// 安裝時它取代的內建功能原本在用，解除安裝要加回（使用者本來就移除的不動）
    #[serde(default)]
    pub restore: bool,
}

/// 安裝前給使用者看的內容
#[derive(Debug, Clone)]
pub struct Preview {
    pub installed: Installed,
    source: PathBuf,
}

impl Preview {
    /// 確認前要讓使用者看到的每一件事
    pub fn lines(&self) -> Vec<String> {
        let one = &self.installed;
        let mut lines = vec![
            format!("{}（{}）{}", one.manifest.title, one.manifest.name, one.manifest.version),
            one.manifest.description.clone(),
            format!("來源：{}", one.url),
            format!("commit：{}", one.commit),
            format!("原始碼 {} 行。安裝會在這台電腦建置並執行它，權限跟你一樣。", one.lines),
        ];
        if let Some(id) = &one.manifest.replaces {
            lines.push(format!("會取代內建的 {id}（解除安裝時加回）。"));
        }
        lines
    }
}

fn root(context: &Context) -> PathBuf {
    context.local.data().join("plugins")
}

fn clones(context: &Context) -> PathBuf {
    context.local.cache().join("marketplaces")
}

/// 安裝、解除安裝後碰一下；開著的視窗看它的修改時間決定要不要重讀清單
pub fn changed_marker(context: &Context) -> PathBuf {
    root(context).join("changed")
}

fn mark_changed(context: &Context) -> Outcome {
    let file = changed_marker(context);
    fs::write(&file, "").map_err(|error| Problem::io("寫入", &file, &error))
}

fn known_file(context: &Context) -> PathBuf {
    root(context).join("marketplaces.json")
}

fn home(context: &Context, name: &str) -> PathBuf {
    root(context).join("installed").join(name)
}

fn read<T: DeserializeOwned>(path: &Path) -> Outcome<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| Problem::io("解析", path, &error)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Problem::io("讀取", path, &error)),
    }
}

fn write(path: &Path, value: &impl Serialize) -> Outcome {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| Problem::io("序列化", path, &error))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io("建立", parent, &error))?;
    }
    fs::write(path, bytes).map_err(|error| Problem::io("寫入", path, &error))
}

fn remove_directory(path: &Path) -> Outcome {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io("刪除", path, &error)),
        _ => Ok(()),
    }
}

pub fn marketplaces(context: &Context) -> Outcome<Vec<Known>> {
    Ok(read(&known_file(context))?.unwrap_or_default())
}

fn catalog(clone: &Path) -> Outcome<Marketplace> {
    let file = clone.join(MARKETPLACE_FILE);
    let found: Marketplace = read(&file)?.ok_or_else(|| Problem::Refused(format!("repo 裡沒有 {MARKETPLACE_FILE}")))?;
    if !valid_name(&found.name) {
        return Err(Problem::Refused(format!("市集名稱只能是小寫英數字與 -：{}", found.name)));
    }
    Ok(found)
}

/// 市集裡列的 plugin（名稱或路徑不合格的不列）
pub fn listed(context: &Context, market: &str) -> Outcome<Vec<Listed>> {
    let mut plugins = catalog(&clones(context).join(market))?.plugins;
    plugins.retain(|one| valid_name(&one.name) && valid_source(&one.source));
    Ok(plugins)
}

/// 抓下來看清單；只讀檔，不執行 repo 裡的任何東西。回傳市集名稱
pub fn add(context: &Context, source: &str) -> Outcome<String> {
    let url = source_url(source).map_err(Problem::Refused)?;
    let staging = clones(context).join(".adding");
    remove_directory(&staging)?;
    fs::create_dir_all(clones(context)).map_err(|error| Problem::io("建立", &clones(context), &error))?;
    process::clone(&url, &staging)?;
    let name = catalog(&staging)?.name;
    let mut known = marketplaces(context)?;
    if known.iter().any(|one| one.name == name && one.url != url) {
        return Err(Problem::Refused(format!("已經有另一個叫 {name} 的市集，先移除它")));
    }
    let destination = clones(context).join(&name);
    remove_directory(&destination)?;
    fs::rename(&staging, &destination).map_err(|error| Problem::io("搬移", &staging, &error))?;
    known.retain(|one| one.name != name);
    known.push(Known { name: name.clone(), url });
    write(&known_file(context), &known)?;
    Ok(name)
}

pub fn refresh(context: &Context, market: &str) -> Outcome {
    if !marketplaces(context)?.iter().any(|one| one.name == market) {
        return Err(Problem::Refused(format!("沒有市集 {market}")));
    }
    process::update(&clones(context).join(market))
}

/// 移除市集；裝好的 plugin 不動
pub fn remove(context: &Context, market: &str) -> Outcome {
    let mut known = marketplaces(context)?;
    let before = known.len();
    known.retain(|one| one.name != market);
    if known.len() == before {
        return Err(Problem::Refused(format!("沒有市集 {market}")));
    }
    write(&known_file(context), &known)?;
    remove_directory(&clones(context).join(market))
}

pub fn installed(context: &Context) -> Vec<Installed> {
    let Ok(entries) = fs::read_dir(root(context).join("installed")) else {
        return Vec::new();
    };
    let mut found: Vec<Installed> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| read::<Installed>(&entry.path().join("install.json")).ok().flatten())
        .filter(|one| valid_name(&one.manifest.name) && valid_name(&one.manifest.bin))
        .collect();
    found.sort_by(|left, right| left.manifest.name.cmp(&right.manifest.name));
    found
}

fn count_lines(directory: &Path) -> u32 {
    let Ok(entries) = fs::read_dir(directory) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| {
            let path = entry.path();
            // file_type 不跟隨符號連結
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                return count_lines(&path);
            }
            let source = path.extension().is_some_and(|extension| extension == "rs");
            let text = if source { fs::read_to_string(&path).unwrap_or_default() } else { String::new() };
            let lines = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("//"));
            u32::try_from(lines.count()).unwrap_or(u32::MAX)
        })
        .fold(0, u32::saturating_add)
}

fn check(manifest: &Manifest, name: &str) -> Result<(), String> {
    if manifest.protocol != PROTOCOL {
        return Err(format!("plugin 用協定 {}，本程式支援 {PROTOCOL}", manifest.protocol));
    }
    if manifest.name != name || !valid_name(&manifest.bin) || manifest.contributes.is_empty() {
        return Err(format!("{MANIFEST_FILE} 的 name、bin 或 contributes 不對"));
    }
    if exists(name) {
        return Err(format!("{name} 跟內建的 plugin 同名"));
    }
    if let Some(id) = manifest.replaces.as_deref().filter(|id| !removable(id)) {
        return Err(format!("不能取代 {id}"));
    }
    Ok(())
}

/// 讀出要裝的東西；不建置、不執行
pub fn preview(context: &Context, spec: &str) -> Outcome<Preview> {
    let (name, market) = parse_spec(spec).map_err(Problem::Refused)?;
    let known = marketplaces(context)?
        .into_iter()
        .find(|one| one.name == market)
        .ok_or_else(|| Problem::Refused(format!("沒有市集 {market}（先 `plugin marketplace add`）")))?;
    let clone = clones(context).join(market);
    let found = listed(context, market)?
        .into_iter()
        .find(|one| one.name == name)
        .ok_or_else(|| Problem::Refused(format!("市集 {market} 沒有 {name}")))?;
    let source = clone.join(&found.source);
    let inside =
        source.canonicalize().ok().zip(clone.canonicalize().ok()).is_some_and(|(one, top)| one.starts_with(top));
    if !inside {
        return Err(Problem::Refused(format!("{} 不在 repo 裡", found.source)));
    }
    let manifest: Manifest = read(&source.join(MANIFEST_FILE))?
        .ok_or_else(|| Problem::Refused(format!("{} 裡沒有 {MANIFEST_FILE}", found.source)))?;
    check(&manifest, name).map_err(Problem::Refused)?;
    let commit = process::head(&clone)?;
    let lines = count_lines(&source);
    let installed =
        Installed { manifest, marketplace: market.to_owned(), url: known.url, commit, lines, restore: false };
    Ok(Preview { installed, source })
}

/// 建置並安裝使用者確認過的那一版。要跑幾分鐘
pub fn install(context: &Context, preview: &Preview) -> Outcome {
    let one = &preview.installed;
    if process::head(&clones(context).join(&one.marketplace))? != one.commit {
        return Err(Problem::Refused("確認之後市集內容變了，請重新看一次".to_owned()));
    }
    let destination = home(context, &one.manifest.name);
    let target = context.local.cache().join("plugin-build");
    let mut record = one.clone();
    // 重新安裝時內建功能早就停了，沿用第一次記下的
    record.restore = read::<Installed>(&destination.join("install.json"))?.map_or_else(
        || one.manifest.replaces.as_deref().is_some_and(|id| context.config.enabled(id)),
        |before| before.restore,
    );
    process::build(&preview.source, &destination, &target)?;
    write(&destination.join("install.json"), &record)?;
    mark_changed(context)?;
    if let Some(id) = &one.manifest.replaces {
        set_enabled(context, id, false)?;
    }
    Ok(())
}

pub fn uninstall(context: &Context, name: &str) -> Outcome {
    let one = installed(context)
        .into_iter()
        .find(|one| one.manifest.name == name)
        .ok_or_else(|| Problem::Refused(format!("沒有裝 {name}")))?;
    remove_directory(&home(context, name))?;
    remove_directory(&root(context).join("data").join(name))?;
    mark_changed(context)?;
    if let Some(id) = one.manifest.replaces.as_ref().filter(|_| one.restore) {
        set_enabled(context, id, true)?;
    }
    Ok(())
}

/// 問裝好的 plugin 一件事
pub fn ask(
    context: &Context,
    plugin: &Installed,
    method: &str,
    action: Option<&str>,
    targets: &[Target],
) -> Result<Response, String> {
    let manifest = &plugin.manifest;
    let data = root(context).join("data").join(&manifest.name);
    fs::create_dir_all(&data).map_err(|error| format!("建立不了 plugin 的資料夾：{error}"))?;
    let request = Request { protocol: PROTOCOL, method, data: &data, action, targets };
    let bytes = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    let program = home(context, &manifest.name).join("bin").join(&manifest.bin);
    let text = process::call(&program, &bytes, &context.local.cache().join("plugin-run"))?;
    serde_json::from_str(&text).map_err(|error| format!("{} 的回答看不懂：{error}", manifest.name))
}

/// 名稱 → 裝好的 plugin
pub fn by_name(context: &Context) -> BTreeMap<String, Installed> {
    installed(context).into_iter().map(|one| (one.manifest.name.clone(), one)).collect()
}
