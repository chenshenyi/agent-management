//! 移除與加回 plugin。移除只是停用：畫面與背景工作停掉，程式還在執行檔裡。

mod depends;
mod family;
mod install;
mod locales;
mod market;
mod moved;
mod pool;
mod restart;
mod run;
pub mod scan;
mod store;

pub use depends::{active, languages, locales, required, themes};
pub use family::official;
pub use install::{Consent, install, set_grant, uninstall};
pub use locales::{ENGLISH, change_language, discard, download, downloaded, languages_of, missing, set_language};
pub use market::{OFFICIAL, Preview, add, gone, listed, preview, refresh, relocate, remove};
pub use moved::{Offer, announce, moved_hint, offer, offer_again};
pub use pool::Pool;
pub use restart::{hold, waiting};
pub use run::{ask, declaring, perform, refer_kinds};
pub use store::{Installed, by_name, changed_marker, installed, installed_size, marketplaces};

use super::{Context, config};
use crate::model::plugins;
use crate::model::settings::{DISABLED, change};
use crate::system::config::Config;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_market::external::Extension;

/// 代管 git 倉庫的內建 plugin，各自查自己那一家的 MR 與 issue
pub const HOSTS: [&str; 2] = [host(Forge::GitHub), host(Forge::GitLab)];

/// 這一家的 plugin，也是它的分頁
pub const fn host(forge: Forge) -> &'static str {
    match forge {
        Forge::GitHub => "github",
        Forge::GitLab => "gitlab",
    }
}

/// 設定裡 Plugins 底下的分頁；每個 plugin 歸其中一個
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Kind {
    #[value(help = tr("Built-in features and ordinary marketplace extensions"))]
    Core,
    #[value(help = tr("Services that host git repos: GitHub, GitLab"))]
    Hosting,
    #[value(help = tr("Languages for syntax highlighting"))]
    Highlight,
    #[value(help = tr("Themes"))]
    Theme,
    #[value(help = tr("Languages of the interface"))]
    Locale,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::Core, Self::Hosting, Self::Highlight, Self::Theme, Self::Locale];

    /// 分頁的代號
    pub const fn page(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Hosting => "hosting",
            Self::Highlight => "highlight",
            Self::Theme => "theme",
            Self::Locale => "locale",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Core => tr("Core extensions"),
            Self::Hosting => tr("Git hosting"),
            Self::Highlight => tr("Syntax highlighting"),
            Self::Theme => tr("Themes"),
            Self::Locale => tr("Languages"),
        }
    }

    /// 裝好的看它貢獻什麼
    pub const fn of(contributes: &[Extension]) -> Self {
        match contributes {
            [Extension::Language] => Self::Highlight,
            [Extension::Theme] => Self::Theme,
            [Extension::Locale] => Self::Locale,
            _ => Self::Core,
        }
    }

    /// 還沒裝的看市集寫的分類
    pub fn of_category(category: &str) -> Self {
        match category {
            "language" => Self::Highlight,
            "theme" => Self::Theme,
            "locale" => Self::Locale,
            _ => Self::Core,
        }
    }

    /// 內建的
    pub fn of_builtin(id: &str) -> Self {
        if HOSTS.contains(&id) { Self::Hosting } else { Self::Core }
    }

    /// 內建或裝好的
    pub fn of_id(context: &Context, id: &str) -> Self {
        by_name(context).get(id).map_or_else(|| Self::of_builtin(id), |one| Self::of(&one.manifest.contributes))
    }
}

/// 停用清單改幾項後寫回設定檔；有一個不認得就都不改
pub fn set_enabled(context: &Context, ids: &[String], enabled: bool) -> Outcome {
    let found = installed(context);
    let unknown = ids.iter().find(|id| !plugins::exists(id) && !found.iter().any(|one| one.manifest.name == **id));
    if let Some(id) = unknown {
        return Err(Problem::Refused(trf!("No such extension: {id}", id)));
    }
    config::change_global(context, |text| {
        // 手上的設定可能是舊的：別的行程剛停用的要留著
        let mut disabled = Config::parse(text).map_err(Problem::Refused)?.plugins.disabled;
        disabled.retain(|one| !ids.contains(one));
        if !enabled {
            disabled.extend_from_slice(ids);
        }
        let values = (!disabled.is_empty()).then_some(disabled);
        Ok(vec![change(DISABLED, values).map_err(Problem::Refused)?])
    })
}

/// 要用某個功能前確認沒被移除
pub fn require(context: &Context, id: &str) -> Outcome {
    let all = installed(context);
    let satisfied = all
        .iter()
        .find(|one| one.manifest.name == id)
        .map_or_else(|| context.enabled(id), |one| active(context, &all, one));
    if satisfied {
        return Ok(());
    }
    Err(Problem::Refused(trf!(
        "Extension {id} or one it needs was removed; bring it back with `extension enable {id}`",
        id
    )))
}
