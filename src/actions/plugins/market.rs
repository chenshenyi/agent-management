//! 市集：加入、更新、移除，與安裝前讀出要給使用者看的內容（只讀檔，不執行）。

use super::store::Installed;
use super::store::Known;
use super::store::clones;
use super::store::known_file;
use super::store::marketplaces;
use super::store::read;
use super::store::remove_directory;
use super::store::write;
use crate::actions::Context;
use crate::model::plugins::exists;
use crate::model::plugins::external::Listed;
use crate::model::plugins::external::MANIFEST_FILE;
use crate::model::plugins::external::MARKETPLACE_FILE;
use crate::model::plugins::external::Manifest;
use crate::model::plugins::external::Marketplace;
use crate::model::plugins::external::PROTOCOL;
use crate::model::plugins::external::parse_spec;
use crate::model::plugins::external::source_url;
use crate::model::plugins::external::valid_name;
use crate::model::plugins::external::valid_source;
use crate::model::plugins::removable;
use crate::model::plugins::sandbox;
use crate::system::plugins as process;
use crate::system::problem::Outcome;
use crate::system::problem::Problem;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// 安裝前給使用者看的內容
#[derive(Debug, Clone)]
pub struct Preview {
    pub installed: Installed,
    pub(super) source: PathBuf,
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
            "安裝會在這台電腦建置它（沙箱裡、不連網），執行時也在沙箱裡，只給你同意的權限。".to_owned(),
        ];
        if let Some(id) = &one.manifest.replaces {
            lines.push(format!("會取代內建的 {id}（解除安裝時加回）。"));
        }
        lines
    }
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

/// repo 裡不能有會改變 cargo 或工具鏈行為的檔案：抓依賴那一步不在沙箱裡
fn refuse_cargo_configuration(directory: &Path) -> Outcome {
    let Ok(entries) = fs::read_dir(directory) else {
        return Ok(());
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".cargo" || name.starts_with("rust-toolchain") {
            return Err(Problem::Refused(format!("repo 裡有 {name}，會改變建置工具的行為，不安裝")));
        }
        if name != ".git" && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            refuse_cargo_configuration(&entry.path())?;
        }
    }
    Ok(())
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
    if let Some(unknown) = manifest.permissions.iter().find(|one| sandbox::describe(one).is_none()) {
        return Err(format!("不認得的權限：{unknown}"));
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
    refuse_cargo_configuration(&clone)?;
    let file = source.join(MANIFEST_FILE);
    if fs::symlink_metadata(&file).is_ok_and(|one| one.file_type().is_symlink()) {
        return Err(Problem::Refused(format!("{MANIFEST_FILE} 是符號連結")));
    }
    let manifest: Manifest =
        read(&file)?.ok_or_else(|| Problem::Refused(format!("{} 裡沒有 {MANIFEST_FILE}", found.source)))?;
    check(&manifest, name).map_err(Problem::Refused)?;
    let commit = process::head(&clone)?;
    let installed = Installed {
        manifest,
        marketplace: market.to_owned(),
        url: known.url,
        commit,
        granted: Vec::new(),
        restore: false,
    };
    Ok(Preview { installed, source })
}
