//! 建置或下載、安裝、解除安裝與權限。建置腳本是別人的程式，只在沙箱裡跑。

use super::depends::{LANGUAGE_FILE, LOCALE_FILE, THEME_FILE, dependents, required};
use super::locales;
use super::market::{Preview, data_file, definition};
use super::moved::carry;
use std::slice;

use super::set_enabled;
use super::store::Installed;
use super::store::claim_data;
use super::store::clones;
use super::store::home;
use super::store::installed;
use super::store::keep_data;
use super::store::mark_changed;
use super::store::record;
use super::store::remove_directory;
use super::store::write;
use crate::actions::Context;
use crate::actions::only_user;
use crate::model::plugins::exists;
use am_core::locale::{self, tr};
use am_core::problem::Outcome;
use am_core::problem::Problem;
use am_core::trf;
use am_market::external::{Extension, Level};
use am_market::prebuilt::{self, Artifact};
use am_market::process;
use am_market::sandbox;
use std::fs;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::path::PathBuf;

/// 使用者在安裝前同意的事
#[derive(Debug, Default, Clone)]
pub struct Consent {
    /// 沙箱裡給哪些權限
    pub granted: Vec<String>,
    /// 同意讓 `full` 級不受沙箱限制
    pub trust: bool,
}

impl Consent {
    /// agent 在背景也能跑命令列，不受沙箱的 plugin 只能由人同意
    fn trust_allowed(&self) -> Outcome {
        if !self.trust {
            return Err(Problem::Refused(
                tr("This extension is not sandboxed; install it only if you are sure you trust it (`--trust`)")
                    .to_owned(),
            ));
        }
        only_user(tr(
            "Full trust cannot be given from inside Claude Code; install it yourself in a terminal or in the window",
        ))
    }
}

/// 只能同意 plugin 有申請的權限
fn requested(one: &Installed, granted: &[String]) -> Outcome {
    let extra = granted.iter().find(|permission| !one.manifest.permissions.contains(permission));
    extra.map_or(Ok(()), |extra| {
        Err(Problem::Refused(trf!("{name} did not ask for {extra}", name = one.manifest.name, extra)))
    })
}

/// 開或關一個已安裝 plugin 的權限
pub fn set_grant(context: &Context, name: &str, permission: &str, on: bool) -> Outcome {
    let mut one = record(context, name)?.ok_or_else(|| Problem::Refused(trf!("{name} is not installed", name)))?;
    one.granted.retain(|held| held != permission);
    if on {
        one.granted.push(permission.to_owned());
        requested(&one, &one.granted)?;
    }
    write(&home(context, name).join("install.json"), &one)?;
    mark_changed(context)
}

/// 建置（有預建執行檔就下載）並安裝使用者確認過的那一版，只給 `granted` 的權限。要跑幾分鐘
pub fn install(context: &Context, preview: &Preview, consent: &Consent) -> Outcome {
    let one = &preview.installed;
    let granted = &consent.granted;
    if one.manifest.level == Level::Full {
        consent.trust_allowed()?;
    }
    requested(one, granted)?;
    for dependency in required(context, preview)? {
        place(context, &dependency, &[])?;
    }
    place(context, preview, granted)
}

/// 放進安裝位置（相依的已經處理過）
fn place(context: &Context, preview: &Preview, granted: &[String]) -> Outcome {
    let one = &preview.installed;
    if process::head(&clones(context).join(&one.marketplace))? != one.commit {
        return Err(Problem::Refused(
            tr("The marketplace changed after you confirmed; please look at it again").to_owned(),
        ));
    }
    let destination = home(context, &one.manifest.name);
    let before = record(context, &one.manifest.name)?;
    let fresh = before.is_none();
    let mut record = one.clone();
    // 重新安裝時內建功能早就停了，沿用第一次記下的
    record.restore = before.as_ref().map_or_else(
        || one.manifest.replaces.as_deref().is_some_and(|id| context.config.kept(id)),
        |before| before.restore,
    );
    granted.clone_into(&mut record.granted);
    // 原本下載的語言與 App 現在的語言；這一版沒有的就不帶
    let mut codes = locales::downloaded(context, &one.manifest.name);
    codes.push(locale::code().to_owned());
    codes.sort();
    codes.dedup();
    codes.retain(|code| one.manifest.locales.contains_key(code));
    let top = clones(context).join(&one.marketplace);
    let texts = codes
        .into_iter()
        .map(|code| locales::from_source(&top, &preview.source, &one.manifest, &code).map(|text| (code, text)));
    let texts: Vec<(String, String)> = texts.collect::<Outcome<_>>()?;
    if one.manifest.level == Level::Data {
        let text = definition(&preview.source, &one.manifest)?;
        remove_directory(&destination)?;
        fs::create_dir_all(&destination).map_err(|error| Problem::io(tr("create"), &destination, &error))?;
        let kind = data_file(&one.manifest).map(|(kind, _)| kind);
        let file = destination.join(match kind {
            Some(Extension::Theme) => THEME_FILE,
            Some(Extension::Locale) => LOCALE_FILE,
            _ => LANGUAGE_FILE,
        });
        fs::write(&file, text).map_err(|error| Problem::io(tr("write"), &file, &error))?;
    } else if let Some(artifact) = one.manifest.prebuilt() {
        fetch(context, artifact, &one.manifest.name, &one.manifest.bin)?;
    } else {
        build(context, &preview.source, &one.manifest.name, &one.manifest.bin, &one.marketplace)?;
    }
    claim_data(context, one, before.as_ref())?;
    carry(context, one)?;
    locales::store(context, &one.manifest.name, &texts)?;
    write(&destination.join("install.json"), &record)?;
    mark_changed(context)?;
    if fresh && !context.config.kept(&one.manifest.name) {
        // 它還內建時被移除過：現在是使用者自己裝的，要能用
        set_enabled(context, slice::from_ref(&one.manifest.name), true)?;
    }
    if let Some(id) = &one.manifest.replaces {
        set_enabled(context, slice::from_ref(id), false)?;
    }
    Ok(())
}

pub(super) fn private_paths(context: &Context) -> Vec<(String, PathBuf)> {
    sandbox::PRIVATE
        .iter()
        .enumerate()
        .map(|(index, path)| (format!("P{index}"), context.local.home.join(path)))
        .collect()
}

/// 在只屬於這次安裝的全新資料夾裡建置，再把執行檔搬過去。建置腳本能寫的東西不會留到下一次，
/// 也碰不到裝好的 plugin
fn build(context: &Context, source: &Path, name: &str, bin: &str, market: &str) -> Outcome {
    let work = context.local.cache().join("plugin-build").join(name);
    remove_directory(&work)?;
    let folders = ["root", "target", "cargo", "tmp"].map(|folder| work.join(folder));
    for folder in &folders {
        fs::create_dir_all(folder).map_err(|error| Problem::io(tr("create"), folder, &error))?;
    }
    // 沙箱比對的是解析過連結的路徑
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let writable = folders.map(|folder| real(&folder));
    let [installed_to, built_in, cargo, scratch] = &writable;
    let tools = process::toolchain(scratch)?;
    let source = real(source);
    // cargo 會往上找工作區的 Cargo.toml 與 Cargo.lock，所以整個市集 repo 都要讀得到（寫不行）
    let readable = [real(&tools), real(&clones(context).join(market))];
    let mut parameters = vec![("HOME".to_owned(), real(&context.local.home))];
    parameters.extend(writable.iter().enumerate().map(|(index, path)| (format!("W{index}"), path.clone())));
    parameters.extend(readable.iter().enumerate().map(|(index, path)| (format!("A{index}"), path.clone())));
    let rules = process::Sandbox { profile: sandbox::build_profile(writable.len(), readable.len()), parameters };
    let plan = process::Build {
        source: &source,
        destination: installed_to,
        target: built_in,
        cargo_home: cargo,
        temporary: scratch,
    };
    process::build(&plan, &tools, &rules)?;
    let built = installed_to.join("bin").join(bin);
    if !fs::symlink_metadata(&built).is_ok_and(|one| one.is_file()) {
        return Err(Problem::Fatal(trf!("The build did not produce the executable {bin}", bin)));
    }
    adopt(context, &built, name, bin)?;
    remove_directory(&work)
}

/// 下載預建執行檔；核對過才取代原本裝的
fn fetch(context: &Context, artifact: &Artifact, name: &str, bin: &str) -> Outcome {
    let work = context.local.cache().join("plugin-build").join(name);
    remove_directory(&work)?;
    fs::create_dir_all(&work).map_err(|error| Problem::io(tr("create"), &work, &error))?;
    let file = work.join(bin);
    prebuilt::download(artifact, &file)?;
    fs::set_permissions(&file, Permissions::from_mode(0o755))
        .map_err(|error| Problem::io(tr("install"), &file, &error))?;
    adopt(context, &file, name, bin)?;
    remove_directory(&work)
}

/// 用準備好的執行檔取代原本裝的
fn adopt(context: &Context, file: &Path, name: &str, bin: &str) -> Outcome {
    let destination = home(context, name);
    remove_directory(&destination)?;
    let folder = destination.join("bin");
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
    fs::copy(file, folder.join(bin)).map_err(|error| Problem::io(tr("install"), file, &error))?;
    Ok(())
}

/// 解除安裝幾個：有一個裝不掉（沒裝、清單外的還依賴它）就都不動
pub fn uninstall(context: &Context, names: &[String]) -> Outcome {
    let all = installed(context);
    let mut enable = names.to_vec();
    for name in names {
        let using: Vec<String> = dependents(context, name).into_iter().filter(|one| !names.contains(one)).collect();
        if !using.is_empty() {
            return Err(Problem::Refused(trf!(
                "{using} depend on {name}; uninstall them first",
                using = using.join(tr(", ")),
                name
            )));
        }
        let one = all
            .iter()
            .find(|one| one.manifest.name == *name)
            .ok_or_else(|| Problem::Refused(trf!("{name} is not installed", name)))?;
        // 取代的內建功能後來搬去市集的話，沒有東西可以加回
        enable.extend(one.manifest.replaces.clone().filter(|id| one.restore && exists(id)));
    }
    // 停用清單裡的名字一起拿掉（不然裝回來還是停用的）；解除安裝後就不認得它了，所以先寫
    set_enabled(context, &enable, true)?;
    // extension 寫的資料留著，同一個市集裝回來接得上
    for one in all.iter().filter(|one| names.contains(&one.manifest.name)) {
        keep_data(context, one)?;
        remove_directory(&home(context, &one.manifest.name))?;
    }
    mark_changed(context)
}
