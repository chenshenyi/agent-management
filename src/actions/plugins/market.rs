//! 市集：加入、更新、移除，與安裝前讀出要給使用者看的內容（只讀檔，不執行）。

use super::family;
use super::locales;
use super::store::Installed;
use super::store::Known;
use super::store::change_marketplaces;
use super::store::clones;
use super::store::marketplaces;
use super::store::read_source;
use super::store::remove_directory;
use crate::actions::Context;
use crate::model::plugins::exists;
use crate::model::plugins::removable;
use am_core::locale::{self, tr};
use am_core::problem::Outcome;
use am_core::problem::Problem;
use am_core::trf;
use am_highlight::Definition;
use am_market::external::DATA_RULES;
use am_market::external::Extension;
use am_market::external::HOOKS;
use am_market::external::HOST_ACTIONS;
use am_market::external::Level;
use am_market::external::Listed;
use am_market::external::MANIFEST_FILE;
use am_market::external::MARKETPLACE_FILE;
use am_market::external::Manifest;
use am_market::external::Marketplace;
use am_market::external::PERSISTENT;
use am_market::external::PROTOCOL;
use am_market::external::parse_spec;
use am_market::external::source_url;
use am_market::external::valid_name;
use am_market::external::valid_source;
use am_market::locale::{APP_BYTES, AppLocale, PluginLocale, valid_code};
use am_market::prebuilt::Artifacts;
use am_market::process;
use am_market::sandbox;
use am_market::version;
use am_theme::Theme;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

/// 本程式自己的市集：plugin 直接在各分頁安裝與更新，視窗的市集清單不列它
pub const OFFICIAL: &str = "am-plugins";

/// 安裝前給使用者看的內容
#[derive(Debug, Clone)]
pub struct Preview {
    pub installed: Installed,
    /// App 現在的語言有的話，拿它的名稱與說明給使用者看
    locale: PluginLocale,
    pub(super) source: PathBuf,
}

impl Preview {
    /// 現在的語言的名稱
    pub(super) fn title(&self) -> String {
        let mut manifest = self.installed.manifest.clone();
        locales::put(&mut manifest, &self.locale);
        manifest.title
    }

    /// 確認前要讓使用者看到的每一件事
    pub fn lines(&self) -> Vec<String> {
        let mut one = self.installed.clone();
        locales::put(&mut one.manifest, &self.locale);
        let one = &one;
        let mut lines = vec![
            trf!("{title} ({name}) {version}", title = one.manifest.title, name = one.manifest.name, version = one.manifest.version),
            one.manifest.description.clone(),
            trf!("Source: {url}", url = one.url),
            trf!("commit: {commit}", commit = one.commit),
            trf!("Safety level: {level}", level = one.manifest.level.label()),
            match one.manifest.level {
                Level::Data => tr("Installing only copies a definition file."),
                Level::Sandbox if one.manifest.prebuilt().is_some() => tr("It runs in the sandbox, with only the permissions you allow."),
                Level::Sandbox => tr("Installing builds it on this computer (sandboxed, offline). It also runs in the sandbox, with only the permissions you allow."),
                Level::Full => tr("It runs outside the sandbox: it can read all your files and credentials, use the network and run any program. Only install it if you have read its source."),
            }
            .to_owned(),
        ];
        if let Some(artifact) = one.manifest.prebuilt() {
            lines.push(trf!(
                "Installing downloads a prebuilt program instead of building the source: {url}",
                url = artifact.url
            ));
        }
        for command in &one.manifest.commands {
            lines.push(trf!("Adds the command: agent-management {command}", command));
        }
        for requirement in &one.manifest.requires {
            lines.push(trf!("Needs: {name} {version}", name = requirement.name, version = requirement.version));
        }
        if let Some(id) = &one.manifest.replaces {
            lines.push(trf!("Replaces the built-in {id} (it comes back when you uninstall this).", id));
        }
        if !one.manifest.locales.is_empty() {
            let codes: Vec<&str> = one.manifest.locales.keys().map(String::as_str).collect();
            lines.push(trf!("Languages besides English: {codes}", codes = codes.join(tr(", "))));
        }
        if one.manifest.restart {
            lines.push(tr("Takes effect after the window is restarted.").to_owned());
        }
        lines
    }
}

pub(super) fn catalog(clone: &Path) -> Outcome<Marketplace> {
    let file = clone.join(MARKETPLACE_FILE);
    let found: Marketplace = read_source(clone, &file)?.ok_or_else(|| {
        Problem::Refused(trf!("The repo has no {marketplace_file}", marketplace_file = MARKETPLACE_FILE))
    })?;
    if !valid_name(&found.name) {
        return Err(Problem::Refused(trf!(
            "A marketplace name can only use lowercase letters, digits and -: {name}",
            name = found.name
        )));
    }
    Ok(found)
}

/// 市集裡列的 plugin（名稱或路徑不合格的不列）
pub fn listed(context: &Context, market: &str) -> Outcome<Vec<Listed>> {
    let mut plugins = catalog(&clones(context).join(market))?.plugins;
    plugins.retain(|one| valid_name(&one.name) && valid_source(&one.source));
    for one in &mut plugins {
        if let Some(text) = one.locales.get(locale::code()) {
            one.description.clone_from(text);
        }
    }
    Ok(plugins)
}

/// 語言定義檔的上限
pub(super) const DEFINITION_BYTES: u64 = 64 * 1024;

/// 把來源抓到暫存的位置看清單；只讀檔，不執行 repo 裡的任何東西。回傳（網址、市集名稱）
pub(super) fn fetch(context: &Context, source: &str) -> Outcome<(String, String)> {
    let url = source_url(source).map_err(Problem::Refused)?;
    let staging = staging(context);
    remove_directory(&staging)?;
    fs::create_dir_all(clones(context)).map_err(|error| Problem::io(tr("create"), &clones(context), &error))?;
    process::clone(&url, &staging)?;
    let name = catalog(&staging)?.name;
    Ok((url, name))
}

fn staging(context: &Context) -> PathBuf {
    clones(context).join(".adding")
}

/// 用剛抓下來的取代這個市集的複本
pub(super) fn adopt(context: &Context, name: &str) -> Outcome {
    let (staging, destination) = (staging(context), clones(context).join(name));
    remove_directory(&destination)?;
    fs::rename(&staging, &destination).map_err(|error| Problem::io(tr("move"), &staging, &error))
}

/// 加入市集。回傳它的名稱
pub fn add(context: &Context, source: &str) -> Outcome<String> {
    let (url, name) = fetch(context, source)?;
    change_marketplaces(context, |known| {
        if known.iter().any(|one| one.name == name && one.url != url) {
            return Err(Problem::Refused(trf!(
                "There is already a marketplace called {name} from another place. If it moved, change its location; otherwise remove it first",
                name
            )));
        }
        adopt(context, &name)?;
        // 跟著別的市集來的，再加一次還是跟著它
        let from = known.iter().find(|one| one.name == name).map_or_else(String::new, |one| one.from.clone());
        known.retain(|one| one.name != name);
        known.push(Known { name: name.clone(), url, from });
        Ok(())
    })?;
    family::sync(context, &name)?;
    Ok(name)
}

/// 市集換了位置：改抓新的來源。名稱要一樣，裝好的 plugin 不動。回傳新的網址
pub fn relocate(context: &Context, market: &str, source: &str) -> Outcome<String> {
    let missing = || Problem::Refused(trf!("No marketplace {market}", market));
    family::refuse_member(marketplaces(context)?.iter().find(|one| one.name == market).ok_or_else(missing)?)?;
    let (url, name) = fetch(context, source)?;
    if name != market {
        return Err(Problem::Refused(trf!("That is another marketplace, {name}, not {market}", name, market)));
    }
    change_marketplaces(context, |known| {
        known.iter_mut().find(|one| one.name == market).ok_or_else(missing)?.url.clone_from(&url);
        adopt(context, market)
    })?;
    family::sync(context, market)?;
    Ok(url)
}

/// 來源是這台電腦上的資料夾，但已經不在了（搬走或刪掉）。遠端的不連網就看不出來
pub fn gone(known: &Known) -> bool {
    let path = Path::new(known.url.strip_prefix("file://").unwrap_or(&known.url));
    path.is_absolute() && !path.exists()
}

pub fn refresh(context: &Context, market: &str) -> Outcome {
    let known = marketplaces(context)?;
    let Some(one) = known.iter().find(|one| one.name == market) else {
        return Err(Problem::Refused(trf!("No marketplace {market}", market)));
    };
    if gone(one) {
        return Err(Problem::Refused(trf!(
            "Marketplace {market} is no longer at {url}. If it moved, give its new location (`extension marketplace move {market} <source>`)",
            market,
            url = one.url
        )));
    }
    process::update(&clones(context).join(market))?;
    family::sync(context, market)
}

/// 移除市集與它帶來的；裝好的 plugin 不動
pub fn remove(context: &Context, market: &str) -> Outcome {
    let mut leaving = Vec::new();
    change_marketplaces(context, |known| {
        let Some(one) = known.iter().find(|one| one.name == market) else {
            return Err(Problem::Refused(trf!("No marketplace {market}", market)));
        };
        family::refuse_member(one)?;
        leaving = family::members(known, market);
        known.retain(|left| !leaving.contains(&left.name));
        Ok(())
    })?;
    leaving.iter().try_for_each(|name| remove_directory(&clones(context).join(name)))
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
            return Err(Problem::Refused(trf!(
                "The repo contains {name}, which changes how the build tools behave; not installing it",
                name
            )));
        }
        if name != ".git" && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            refuse_cargo_configuration(&entry.path())?;
        }
    }
    Ok(())
}

fn check(manifest: &Manifest, name: &str) -> Result<(), String> {
    let data_rules = manifest.protocol == DATA_RULES && manifest.level == Level::Data;
    let running = [PROTOCOL, PERSISTENT, HOST_ACTIONS, HOOKS].contains(&manifest.protocol);
    if !running && !data_rules {
        return Err(trf!(
            "The extension uses protocol {protocol}; this app supports {supported}, {newer} and {newest} (one process per request) and {persistent} (persistent)",
            protocol = manifest.protocol,
            supported = PROTOCOL,
            persistent = PERSISTENT,
            newer = HOST_ACTIONS,
            newest = HOOKS
        ));
    }
    if manifest.name != name || manifest.contributes.is_empty() {
        return Err(trf!("The name or contributes in {manifest_file} is not valid", manifest_file = MANIFEST_FILE));
    }
    if exists(name) {
        return Err(trf!("{name} has the same name as a built-in extension", name));
    }
    level(manifest)?;
    if !manifest.hooks_valid() {
        return Err(trf!("Invalid commands, refers or web_actions in {manifest_file}", manifest_file = MANIFEST_FILE));
    }
    manifest.artifacts.as_ref().map_or(Ok(()), Artifacts::check)?;
    if let Some(code) = manifest.locales.iter().find(|(code, file)| !valid_code(code) || !valid_source(file)) {
        return Err(trf!("Invalid entry in locales: {code}", code = code.0));
    }
    if let Some(bad) = manifest
        .requires
        .iter()
        .find(|one| !valid_name(&one.name) || one.name == name || !version::valid_requirement(&one.version))
    {
        return Err(trf!("Invalid entry in requires: {name} {version}", name = bad.name, version = bad.version));
    }
    if let Some(unknown) = manifest.permissions.iter().find(|one| sandbox::describe(one).is_none()) {
        return Err(trf!("Unknown permission: {unknown}", unknown));
    }
    if let Some(id) = manifest.replaces.as_deref().filter(|id| !removable(id)) {
        return Err(trf!("Cannot replace {id}", id));
    }
    Ok(())
}

/// `data` 級的檔案：語言定義或主題。回傳（種類、位置）
pub(super) fn data_file(manifest: &Manifest) -> Option<(Extension, &str)> {
    match manifest.contributes.as_slice() {
        [Extension::Language] => Some((Extension::Language, &manifest.language)),
        [Extension::Theme] => Some((Extension::Theme, &manifest.theme)),
        [Extension::Locale] => Some((Extension::Locale, &manifest.locale)),
        _ => None,
    }
}

/// 各級能宣告的東西
fn level(manifest: &Manifest) -> Result<(), String> {
    if manifest.level == Level::Data {
        let nothing_to_run = manifest.bin.is_empty() && manifest.permissions.is_empty() && manifest.replaces.is_none();
        if !nothing_to_run
            || manifest.artifacts.is_some()
            || !data_file(manifest).is_some_and(|(_, file)| valid_source(file))
        {
            return Err(
                tr("A data-level extension contributes exactly one language, theme or locale (naming its file) and has no bin, permissions or replaces").to_owned()
            );
        }
        return Ok(());
    }
    let data_only = manifest
        .contributes
        .iter()
        .any(|one| matches!(one, Extension::Language | Extension::Theme | Extension::Locale));
    if data_only || !valid_name(&manifest.bin) {
        return Err(trf!(
            "The bin in {manifest_file} is not valid, or an extension that is not data-level declares language/theme/locale",
            manifest_file = MANIFEST_FILE
        ));
    }
    if manifest.level == Level::Full && !manifest.permissions.is_empty() {
        return Err(tr("A full-level extension is not sandboxed, so it must not list permissions").to_owned());
    }
    Ok(())
}

/// 讀 `data` 級的檔案並檢查
pub(super) fn definition(source: &Path, manifest: &Manifest) -> Outcome<String> {
    let (kind, name) = data_file(manifest).ok_or_else(|| {
        Problem::Refused(tr("A data-level extension needs a language, a theme or a locale").to_owned())
    })?;
    let file = source.join(name);
    let found = fs::symlink_metadata(&file).map_err(|error| Problem::io(tr("read"), &file, &error))?;
    // 整個 App 的翻譯比語言定義與主題大得多
    let limit = if kind == Extension::Locale { APP_BYTES } else { DEFINITION_BYTES };
    if !found.is_file() || found.len() > limit {
        let size = limit.checked_div(1024).unwrap_or_default();
        return Err(Problem::Refused(trf!("{name} has to be a regular file of at most {size} KiB", name, size)));
    }
    let text = fs::read_to_string(&file).map_err(|error| Problem::io(tr("read"), &file, &error))?;
    let checked = match kind {
        Extension::Theme => Theme::parse(&text).map(drop),
        Extension::Locale => AppLocale::parse(&text).map(drop),
        Extension::Language | Extension::Statusbar | Extension::Card | Extension::Tab | Extension::Filter => {
            Definition::parse(&text).map(drop)
        }
    };
    checked.map_err(Problem::Refused)?;
    Ok(text)
}

/// 讀出要裝的東西；不建置、不執行
pub fn preview(context: &Context, spec: &str) -> Outcome<Preview> {
    let (name, market) = parse_spec(spec).map_err(Problem::Refused)?;
    let known = marketplaces(context)?.into_iter().find(|one| one.name == market).ok_or_else(|| {
        Problem::Refused(trf!("No marketplace {market} (run `extension marketplace add` first)", market))
    })?;
    let clone = clones(context).join(market);
    let found = listed(context, market)?
        .into_iter()
        .find(|one| one.name == name)
        .ok_or_else(|| Problem::Refused(trf!("Marketplace {market} has no {name}", market, name)))?;
    let source = clone.join(&found.source);
    let inside =
        source.canonicalize().ok().zip(clone.canonicalize().ok()).is_some_and(|(one, top)| one.starts_with(top));
    if !inside {
        return Err(Problem::Refused(trf!("{source} is not inside the repo", source = found.source)));
    }
    refuse_cargo_configuration(&clone)?;
    let file = source.join(MANIFEST_FILE);
    let manifest: Manifest = read_source(&clone, &file)?.ok_or_else(|| {
        Problem::Refused(trf!("{source} has no {manifest_file}", source = found.source, manifest_file = MANIFEST_FILE))
    })?;
    check(&manifest, name).map_err(Problem::Refused)?;
    if manifest.level == Level::Data {
        definition(&source, &manifest)?;
    }
    let commit = process::head(&clone)?;
    let installed = Installed {
        manifest,
        marketplace: market.to_owned(),
        url: known.url,
        commit,
        granted: Vec::new(),
        restore: false,
        locale: String::new(),
        messages: BTreeMap::new(),
    };
    let own = locales::from_source(&clone, &source, &installed.manifest, locale::code());
    let locale = own.ok().and_then(|text| PluginLocale::parse(&text).ok()).unwrap_or_default();
    Ok(Preview { installed, locale, source })
}
