//! 重跑、取消、啟動 pipeline 與它的工作：兩家都是一個沒有內容的 POST。

use serde_json::Value;

use super::failed;
use crate::model::approval::{Item, kind};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::api::Site;

/// repo 底下要 POST 的位置
fn endpoint(name: &str, target: &str) -> Option<String> {
    Some(match name {
        "github:run-rerun" => format!("actions/runs/{target}/rerun"),
        "github:run-rerun-failed" => format!("actions/runs/{target}/rerun-failed-jobs"),
        "github:run-cancel" => format!("actions/runs/{target}/cancel"),
        "github:job-rerun" => format!("actions/jobs/{target}/rerun"),
        "gitlab:run-retry" => format!("pipelines/{target}/retry"),
        "gitlab:run-cancel" => format!("pipelines/{target}/cancel"),
        "gitlab:job-retry" => format!("jobs/{target}/retry"),
        "gitlab:job-play" => format!("jobs/{target}/play"),
        _ => return None,
    })
}

/// 回傳給使用者看的一句話，與網站有給的網址
pub fn send(item: &Item) -> Outcome<String> {
    let unknown = || Problem::Refused(trf!("This version does not send “{kind}”", kind = item.kind));
    let forge: Forge = kind::forge(&item.kind).ok_or_else(unknown)?;
    let endpoint = endpoint(&item.kind, &item.content.target).ok_or_else(unknown)?;
    let answer = Site::here(&item.directory, forge).send("POST", &endpoint, None).map_err(failed)?;
    let url = answer.get("web_url").and_then(Value::as_str).unwrap_or_default();
    Ok(format!("{}\n{url}", tr("Sent")))
}

#[cfg(test)]
mod tests {
    use super::endpoint;
    use crate::model::approval::kind::{SERVICES, is_pipeline};

    #[test]
    fn every_pipeline_kind_has_somewhere_to_go() {
        for service in &SERVICES {
            for (_, kind) in service.kinds() {
                let name = format!("{}:{}", service.id, kind.id);
                assert_eq!(endpoint(&name, "1").is_some(), is_pipeline(&name), "{name}");
            }
        }
    }
}
