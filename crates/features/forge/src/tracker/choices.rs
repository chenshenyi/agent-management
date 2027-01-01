//! 一個 repo 的 issue 可以掛哪些標籤、指派給誰、放進哪個里程碑。

use std::path::Path;

use serde::Serialize;

use super::{array, ask};
use crate::Forge;
use crate::api::Site;
use crate::board::{signed_in, text};

const PAGE: usize = 100;
/// 每一種最多讀幾頁
const PAGES: usize = 3;

/// 都是名稱；人是帳號
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Choices {
    pub labels: Vec<String>,
    pub people: Vec<String>,
    pub milestones: Vec<String>,
}

/// 清單裡每一個的 `key`，一頁滿了才問下一頁
fn named(site: &Site<'_>, endpoint: &str, key: &str) -> Result<Vec<String>, String> {
    let mut all: Vec<String> = Vec::new();
    for page in 1..=PAGES {
        let mark = if endpoint.contains('?') { '&' } else { '?' };
        let found = site.get(&format!("{endpoint}{mark}per_page={PAGE}&page={page}"))?;
        let found = array(&found)?;
        for name in found.iter().map(|one| text(one, key)) {
            if !name.is_empty() && !all.contains(&name) {
                all.push(name);
            }
        }
        if found.len() < PAGE {
            break;
        }
    }
    Ok(all)
}

/// 網站上有的標籤、可以指派的人與開啟中的里程碑
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入或連不上。
pub fn choices(directory: &Path, forge: Forge) -> Result<Choices, String> {
    ask(directory, forge, |site| read(site, forge))
}

/// 同 [`choices`]，不看資料夾的 remote：`repository` 是 `github.com/owner/repo`
///
/// # Errors
///
/// `gh`／`glab` 沒安裝、沒登入或連不上。
pub fn choices_in(directory: &Path, forge: Forge, repository: &str) -> Result<Choices, String> {
    read(&Site::named(directory, forge, repository), forge).map_err(|problem| signed_in(&problem, forge))
}

fn read(site: &Site<'_>, forge: Forge) -> Result<Choices, String> {
    let (people, person, milestones) = match forge {
        Forge::GitHub => ("assignees", "login", "milestones?state=open"),
        // 上層群組的成員與里程碑也能用
        Forge::GitLab => ("members/all", "username", "milestones?state=active&include_ancestors=true"),
    };
    Ok(Choices {
        labels: named(site, "labels", "name")?,
        people: named(site, people, person)?,
        milestones: named(site, milestones, "title")?,
    })
}
