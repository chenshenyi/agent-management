//! 附截圖的驗收卡片，與移除 extension 之後。

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::tools::{Installed, Stage};

/// 1×1 的 PNG
const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\nIDATx\x9cc\0\x01\0\0\x05\0\x01\r\n-\xb4\0\0\0\0IEND\xaeB`\x82";

fn propose(stage: &Stage, kind: &str) -> Value {
    fs::write(stage.repository.join("shot.png"), PIXEL).unwrap();
    stage.json(&[
        "approval",
        "add",
        kind,
        "--title",
        "Try it",
        "--body",
        "open it",
        "--target",
        "com.example.app",
        "--attach",
        "shot.png",
    ])
}

#[test]
fn an_acceptance_card_keeps_its_screenshots_until_it_is_taken_off_the_list() {
    let stage = Stage::new(Installed::Both);
    for leave in ["approve-then-clear", "reject-then-remove", "remove"] {
        let card = propose(&stage, "acceptance:ios");
        let (id, image) = (card["id"].as_str().unwrap(), Path::new(card["images"][0].as_str().unwrap()));
        assert!(image.starts_with(stage.root.path().join("data")), "{card}");
        // 原檔刪掉也還在
        fs::remove_file(stage.repository.join("shot.png")).unwrap();
        assert_eq!(fs::read(image).unwrap(), PIXEL);
        assert_eq!(stage.json(&["approval", "image", id])["images"][0], card["images"][0]);
        match leave {
            "approve-then-clear" => {
                stage.json(&["approval", "approve", id]);
                assert!(image.exists(), "處理過的還看得到");
                stage.json(&["approval", "clear"]);
            }
            "reject-then-remove" => {
                stage.json(&["approval", "reject", id]);
                assert!(image.exists());
                assert!(stage.run(&["approval", "rm", id]).status.success());
            }
            _ => assert!(stage.run(&["approval", "rm", id]).status.success()),
        }
        assert!(!image.parent().unwrap().exists(), "{leave}");
    }
}

#[test]
fn only_real_images_go_on_device_acceptance_cards() {
    let stage = Stage::new(Installed::Both);
    fs::write(stage.repository.join("shot.png"), PIXEL).unwrap();
    fs::write(stage.repository.join("notes.png"), "secret").unwrap();
    let add = |kind: &str, file: &str, reason: &str| {
        stage.refuses(&["approval", "add", kind, "--title", "t", "--body", "b", "--attach", file], 3, reason);
    };
    add("proposal:feature", "shot.png", "acceptance:ios");
    add("acceptance:android", "notes.png", "Not a PNG");
    stage.refuses(
        &["approval", "add", "acceptance:ios", "--title", "t", "--body", "b", "--target", "a b"],
        3,
        "bundle id",
    );
}

#[test]
fn a_card_opens_its_app_on_the_device() {
    let stage = Stage::new(Installed::Both);
    let card = propose(&stage, "acceptance:android");
    let opened = stage.json(&["device", "open", "--card", card["id"].as_str().unwrap()]);
    assert_eq!(opened["id"], "Pixel_7");
    let log = stage.log();
    assert!(log.contains("monkey -p 'com.example.app'") && log.contains("osascript"), "{log}");
}

#[test]
fn removing_one_extension_leaves_the_other_and_removing_both_leaves_none() {
    let stage = Stage::new(Installed::Both);
    let card = propose(&stage, "acceptance:ios");
    let id = card["id"].as_str().unwrap();
    assert!(stage.run(&["extension", "disable", "ios-simulator"]).status.success());
    let listed = stage.json(&["device", "list"]);
    assert!(listed["devices"].as_array().unwrap().iter().all(|one| one["platform"] == "android"), "{listed}");
    for arguments in [&["device", "boot", "--platform", "ios"][..], &["device", "open", "--card", id]] {
        stage.refuses(arguments, 3, "extension enable");
    }
    // 沒指定平台時用留著的那個
    assert_eq!(stage.json(&["device", "boot"])["platform"], "android");
    assert_eq!(stage.json(&["approval", "show", id])["id"], id, "卡片還在");

    assert!(stage.run(&["extension", "disable", "android-emulator"]).status.success());
    for arguments in [&["device", "list"][..], &["device", "boot"], &["device", "screenshot"]] {
        stage.refuses(arguments, 3, "extension enable");
    }
}
