//! 掃描匯入的資料夾用到哪些語言：檔案有但沒裝的、檔案有但市集也沒有的、裝了但沒有檔案的。

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_highlight::Definition;
use am_highlight::files::{self, FileType, Found};
use am_market::external::{Extension, Level};

use super::depends::LANGUAGE_FILE;
use super::family::official;
use super::install::{Consent, install};
use super::market::{Preview, definition, listed, preview};
use super::store::{Installed, home, installed, marketplaces};
use super::{Kind, uninstall};
use crate::actions::Context;

/// 一個語言 plugin
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    pub name: String,
    pub title: String,
    /// `名稱@市集`
    pub spec: String,
    /// 有它認得的哪些檔案；沒有檔案的是空的
    pub types: Vec<FileType>,
}

/// 要裝的東西來自哪裡：安裝前給使用者看，只裝看到的那個 commit
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub commit: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// 檔案有、市集也有，但沒裝的
    pub missing: Vec<Language>,
    /// 檔案有，但沒有 plugin 認得
    pub unsupported: Vec<FileType>,
    /// 裝了，但沒有它認得的檔案
    pub unused: Vec<Language>,
    /// 檔案有、也裝了，但停用中
    pub disabled: Vec<String>,
    /// 市集 → `missing` 的來源
    pub sources: BTreeMap<String, Source>,
    /// 沒看完的資料夾；有的話 `unused` 不一定真的沒用到
    pub incomplete: Vec<PathBuf>,
}

/// 走訪匯入的資料夾；檔案多時要一段時間
pub fn scan(context: &Context) -> Outcome<Found> {
    let roots = context.workspace.load()?.roots;
    if roots.is_empty() {
        return Err(Problem::Refused(tr("Add a folder to the sidebar first; there is nothing to scan").to_owned()));
    }
    Ok(files::scan(&roots))
}

/// 各市集還沒裝的語言 plugin，本程式自己的市集在前；讀不了的略過。同名的只取第一個
fn offers(context: &Context, all: &[Installed]) -> Outcome<Vec<(Preview, Definition)>> {
    let mut markets = marketplaces(context)?;
    markets.sort_by_key(|one| !official(one));
    let mut seen: BTreeSet<String> = all.iter().map(|one| one.manifest.name.clone()).collect();
    let mut found = Vec::new();
    for market in markets {
        let languages = listed(context, &market.name).unwrap_or_default().into_iter();
        for one in languages.filter(|one| Kind::of_category(&one.category) == Kind::Highlight) {
            if seen.contains(&one.name) {
                continue;
            }
            let Ok(preview) = preview(context, &format!("{}@{}", one.name, market.name)) else {
                continue;
            };
            let manifest = &preview.installed.manifest;
            if manifest.level != Level::Data || manifest.contributes != [Extension::Language] {
                continue;
            }
            let text = definition(&preview.source, manifest).unwrap_or_default();
            if !text.is_empty()
                && let Ok(language) = Definition::parse(&text)
            {
                seen.insert(one.name);
                found.push((preview, language));
            }
        }
    }
    Ok(found)
}

/// 照現在裝的與市集裡有的，把掃到的檔案類型分類
pub fn report(context: &Context, found: &Found) -> Outcome<Report> {
    let all = installed(context);
    let needed: BTreeSet<&str> =
        all.iter().flat_map(|one| &one.manifest.requires).map(|one| one.name.as_str()).collect();
    let mut covered = vec![false; found.types.len()];
    // 這個語言認得、而且還沒有別的語言管的檔案類型
    let mut claim = |language: &Definition, only_new: bool| -> Vec<FileType> {
        let types =
            found.types.iter().zip(&mut covered).filter(|(one, taken)| one.matches(language) && !(only_new && **taken));
        types
            .map(|(one, taken)| {
                *taken = true;
                one.clone()
            })
            .collect()
    };
    let mut report = Report { incomplete: found.incomplete.clone(), ..Report::default() };
    for one in all.iter().filter(|one| Kind::of(&one.manifest.contributes) == Kind::Highlight) {
        let name = &one.manifest.name;
        let text = fs::read_to_string(home(context, name).join(LANGUAGE_FILE)).unwrap_or_default();
        // 檔案壞了：不知道它認得什麼，不建議移除
        let Ok(language) = Definition::parse(&text) else {
            continue;
        };
        if claim(&language, false).is_empty() {
            // 別的 plugin 還依賴它的不能解除安裝
            if !needed.contains(name.as_str()) {
                let spec = format!("{name}@{}", one.marketplace);
                let title = one.manifest.title.clone();
                report.unused.push(Language { name: name.clone(), title, spec, types: Vec::new() });
            }
        } else if !context.config.kept(name) {
            report.disabled.push(one.manifest.title.clone());
        }
    }
    for (preview, language) in offers(context, &all)? {
        let one = &preview.installed;
        let types = claim(&language, true);
        if types.is_empty() {
            continue;
        }
        let source = Source { url: one.url.clone(), commit: one.commit.clone() };
        report.sources.insert(one.marketplace.clone(), source);
        let spec = format!("{}@{}", one.manifest.name, one.marketplace);
        report.missing.push(Language { name: one.manifest.name.clone(), title: preview.title(), spec, types });
    }
    let files = |one: &Language| one.types.iter().map(|kind| kind.files).fold(0_usize, usize::saturating_add);
    report.missing.sort_by_key(|one| Reverse(files(one)));
    let left = found.types.iter().zip(covered).filter(|(_, taken)| !taken);
    report.unsupported = left.map(|(one, _)| one.clone()).collect();
    Ok(report)
}

/// 安裝 `missing` 裡挑的幾個。市集在使用者看過之後變了就都不裝
pub fn install_missing(context: &Context, report: &Report, names: &[String]) -> Outcome {
    let chosen = report.missing.iter().filter(|one| names.contains(&one.name));
    let previews: Vec<Preview> = chosen.map(|one| preview(context, &one.spec)).collect::<Outcome<_>>()?;
    for one in &previews {
        let seen = report.sources.get(&one.installed.marketplace);
        // 只裝不執行任何東西的：其他的要使用者自己看過權限
        if one.installed.manifest.level != Level::Data || seen.is_none_or(|seen| seen.commit != one.installed.commit) {
            return Err(Problem::Refused(tr("The marketplace changed after the scan; scan again").to_owned()));
        }
    }
    for one in &previews {
        install(context, one, &Consent::default()).map_err(|problem| {
            Problem::Fatal(trf!("Could not install {name}: {problem}", name = one.installed.manifest.name, problem))
        })?;
    }
    Ok(())
}

/// 解除安裝 `unused` 裡挑的幾個
pub fn uninstall_unused(context: &Context, report: &Report, names: &[String]) -> Outcome {
    let chosen: Vec<String> =
        report.unused.iter().map(|one| one.name.clone()).filter(|one| names.contains(one)).collect();
    uninstall(context, &chosen)
}

/// 掃到的一批檔案在哪裡；`more` 是沒列出來的有幾個
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    pub paths: Vec<PathBuf>,
    pub more: usize,
}

/// 這些類型的檔案在哪裡
pub fn places(types: &[FileType]) -> Places {
    let paths: Vec<PathBuf> = types.iter().flat_map(|one| one.paths.iter().cloned()).collect();
    let files = types.iter().map(|one| one.files).fold(0_usize, usize::saturating_add);
    Places { more: files.saturating_sub(paths.len()), paths }
}

/// 一個語言有哪些檔案：`.ts (12), .tsx (3)`
pub fn summary(types: &[FileType]) -> String {
    let each: Vec<String> = types.iter().map(|one| format!("{} ({})", one.label, one.files)).collect();
    each.join(tr(", "))
}

/// 沒看完的時候要說的話
pub fn warning(report: &Report) -> Option<String> {
    let folders: Vec<String> = report.incomplete.iter().map(|one| one.display().to_string()).collect();
    (!folders.is_empty()).then(|| {
        trf!(
            "Not everything could be read, so languages listed as not in your files may still be used. Incomplete: {folders}",
            folders = folders.join(tr(", "))
        )
    })
}
