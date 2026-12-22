//! 移除與加回 plugin。移除只是停用：畫面與背景工作停掉，程式還在執行檔裡。

mod depends;
mod install;
mod market;
mod pool;
mod run;
mod store;

pub use depends::{active, languages, required, themes};
pub use install::{Consent, install, set_grant, uninstall};
pub use market::{OFFICIAL, Preview, add, listed, preview, refresh, remove};
pub use pool::Pool;
pub use run::ask;
pub use store::{Installed, by_name, changed_marker, installed, installed_size, marketplaces};

use super::Context;
use crate::model::plugins;
use crate::model::settings::{DISABLED, change};
use crate::system::config::{Config, apply};
use am_core::problem::{Outcome, Problem};
use am_forge::Hosts;
use am_market::external::Extension;

const GITHUB: &str = "github";
const GITLAB: &str = "gitlab";

/// 查 MR 與 issue 時要問哪幾家
pub fn hosts(config: &Config) -> Hosts {
    Hosts { github: config.enabled(GITHUB), gitlab: config.enabled(GITLAB) }
}

/// 設定裡 Plugins 底下的分頁；每個 plugin 歸其中一個
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Kind {
    /// 內建功能與一般的市集 plugin
    Core,
    /// 代管 git 倉庫的服務：GitHub、GitLab
    Hosting,
    /// 語法上色的語言
    Highlight,
    /// 主題
    Theme,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Core, Self::Hosting, Self::Highlight, Self::Theme];

    /// 分頁的代號
    pub const fn page(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Hosting => "hosting",
            Self::Highlight => "highlight",
            Self::Theme => "theme",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Core => "核心 plugin",
            Self::Hosting => "Git 倉庫",
            Self::Highlight => "語法上色",
            Self::Theme => "主題",
        }
    }

    /// 裝好的看它貢獻什麼
    pub const fn of(contributes: &[Extension]) -> Self {
        match contributes {
            [Extension::Language] => Self::Highlight,
            [Extension::Theme] => Self::Theme,
            _ => Self::Core,
        }
    }

    /// 還沒裝的看市集寫的分類
    pub fn of_category(category: &str) -> Self {
        match category {
            "language" => Self::Highlight,
            "theme" => Self::Theme,
            _ => Self::Core,
        }
    }

    /// 內建的
    pub fn of_builtin(id: &str) -> Self {
        if [GITHUB, GITLAB].contains(&id) { Self::Hosting } else { Self::Core }
    }

    /// 內建或裝好的
    pub fn of_id(context: &Context, id: &str) -> Self {
        by_name(context).get(id).map_or_else(|| Self::of_builtin(id), |one| Self::of(&one.manifest.contributes))
    }
}

/// 停用清單改幾項後寫回設定檔；有一個不認得就都不改
pub fn set_enabled(context: &Context, ids: &[String], enabled: bool) -> Outcome {
    let file = context.local.config_file();
    let mut disabled = context.config.plugins.disabled.clone();
    disabled.retain(|one| !ids.contains(one));
    if !enabled {
        disabled.extend_from_slice(ids);
    }
    let found = installed(context);
    let unknown = ids.iter().find(|id| !plugins::exists(id) && !found.iter().any(|one| one.manifest.name == **id));
    if let Some(id) = unknown {
        return Err(Problem::Refused(format!("沒有這個 plugin：{id}")));
    }
    let values = (!disabled.is_empty()).then_some(disabled);
    apply(&file, &[change(DISABLED, values).map_err(Problem::Refused)?])
}

/// 要用某個功能前確認沒被移除
pub fn require(context: &Context, id: &str) -> Outcome {
    let all = installed(context);
    let satisfied = all
        .iter()
        .find(|one| one.manifest.name == id)
        .map_or_else(|| context.config.enabled(id), |one| active(context, &all, one));
    if satisfied {
        return Ok(());
    }
    Err(Problem::Refused(format!("plugin {id} 或它需要的 plugin 已移除；`plugin enable {id}` 加回來")))
}
