//! 待處理裡「請你 review」的 MR：網站怎麼回答就怎麼列，連不上時照舊；移除相關的 extension 只少這一種。

use std::fs;

use serde_json::{Value, json};

use super::super::review::Hub;

const MR: &str = "https://github.com/o/.github/pull/7";
const EARLIER: &str = "2020-01-01T00:00:00Z";
/// 處理過之後才有的動靜
const LATER: &str = "2999-01-01T00:00:00Z";

/// 匯入了 `Hub::work` 的
fn imported() -> Hub {
    let hub = Hub::new();
    hub.json(&["root", "add", hub.work.to_str().unwrap()]);
    hub
}

fn listed(hub: &Hub) -> Vec<String> {
    let all = hub.json(&["waiting"]);
    let requests = all.as_array().unwrap().iter().filter(|one| one["kind"] == "review_requested");
    requests.map(|one| one["id"].as_str().unwrap().to_owned()).collect()
}

fn refresh(hub: &Hub) -> Vec<String> {
    hub.json(&["waiting", "--refresh"]);
    listed(hub)
}

#[test]
fn only_an_answer_from_github_changes_the_list() {
    let hub = imported();
    assert!(hub.refused(&["waiting", "--refresh"]).contains("not signed in"));
    assert_eq!(hub.json(&["waiting"]), json!([]));

    // 沒匯入的 repo 不列；名稱大小寫不同還是同一個
    let others = [("https://github.com/O/.GitHub/pull/7", EARLIER), ("https://github.com/o/elsewhere/pull/1", EARLIER)];
    hub.requested(Some(&others));
    assert_eq!(refresh(&hub), [others[0].0]);
    hub.requested(Some(&[(MR, EARLIER)]));
    assert_eq!(refresh(&hub), [MR]);
    let asked = hub.calls();
    let found = hub.json(&["waiting"]);
    assert_eq!((&found[0]["title"], &found[0]["seen"]), (&"#7 Faster".into(), &false.into()));
    let directory = fs::canonicalize(found[0]["directory"].as_str().unwrap()).unwrap();
    assert_eq!(directory, fs::canonicalize(&hub.work).unwrap());
    assert_eq!(hub.calls(), asked, "listing needs no network");

    // 沒登入、連不上：不知道有沒有，不是沒有
    hub.requested(None);
    hub.refused(&["waiting", "--refresh"]);
    assert_eq!(listed(&hub), [MR]);

    // 從 fork clone 的：origin 是自己的，MR 在 upstream
    hub.git(&["remote", "rename", "origin", "upstream"]);
    hub.git(&["remote", "add", "origin", "git@github.com:me/.github.git"]);
    hub.requested(Some(&[(MR, EARLIER)]));
    assert_eq!(refresh(&hub), [MR]);

    hub.json(&["root", "rm", hub.work.to_str().unwrap()]);
    assert_eq!(listed(&hub), Vec::<String>::new());
    hub.json(&["root", "add", hub.work.to_str().unwrap()]);
    hub.requested(Some(&[]));
    assert_eq!(refresh(&hub), Vec::<String>::new());
}

#[test]
fn a_reviewed_or_closed_mr_leaves_and_a_new_request_comes_back() {
    let hub = imported();
    let head = hub.others();
    hub.answer(7, &head, &json!({}), &json!({}));
    hub.requested(Some(&[(MR, EARLIER)]));
    refresh(&hub);
    // `id` 直接拿去打開
    hub.json(&["review", "open", &listed(&hub)[0]]);
    assert_eq!(listed(&hub), [MR]);
    let card = hub.json(&["review", "submit", "7", "--verdict", "approve"]);
    assert_eq!(listed(&hub), [MR], "not sent yet");
    hub.json(&["approval", "approve", card["id"].as_str().unwrap()]);
    assert_eq!(listed(&hub), Vec::<String>::new());
    // 網站的搜尋還沒更新
    assert_eq!(refresh(&hub), Vec::<String>::new());
    hub.requested(Some(&[(MR, LATER)]));
    assert_eq!(refresh(&hub), Vec::<String>::new(), "someone commented right after");
    hub.long_ago();
    assert_eq!(refresh(&hub), [MR]);

    // 打開才發現已經關閉
    hub.answer(7, &head, &json!({ "state": "CLOSED" }), &json!({}));
    hub.json(&["review", "open", "7"]);
    assert_eq!(listed(&hub), Vec::<String>::new());
}

#[test]
fn a_review_an_agent_proposed_counts_too() {
    let hub = imported();
    hub.requested(Some(&[(MR, EARLIER)]));
    refresh(&hub);
    let approve = |number: &str| {
        let card = hub.json(&["approval", "add", "github:approve", "--target", number]);
        hub.json(&["approval", "approve", card["id"].as_str().unwrap()]);
    };
    approve("8");
    assert_eq!(listed(&hub), [MR]);
    approve("7");
    assert_eq!(listed(&hub), Vec::<String>::new());
}

#[test]
fn removing_its_extensions_takes_only_these_away() {
    let hub = imported();
    hub.requested(Some(&[(MR, EARLIER)]));
    refresh(&hub);
    hub.json(&["approval", "add", "proposal:plan", "--title", "Plan", "--body", "x"]);
    let kinds = || {
        let all = hub.json(&["waiting"]);
        all.as_array().unwrap().iter().map(|one| one["kind"].clone()).collect::<Vec<Value>>()
    };
    assert_eq!(kinds(), ["approval", "review_requested"]);
    for id in ["review", "github"] {
        hub.json(&["extension", "disable", id]);
        assert_eq!(kinds(), ["approval"], "{id}");
        assert!(hub.refused(&["waiting", "--refresh"]).contains("Extension"));
        hub.json(&["extension", "enable", id]);
        assert_eq!(kinds(), ["approval", "review_requested"], "{id}");
    }
    hub.json(&["extension", "disable", "approval"]);
    assert_eq!(kinds(), ["review_requested"]);
}
