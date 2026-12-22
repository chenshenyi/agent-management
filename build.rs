//! 編譯 ui/app.slint（cupertino 樣式最接近 macOS 原生外觀），並算出每個 plugin 的原始碼大小。

use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

include!("src/model/plugins/catalog.rs");

const UI_ENTRY: &str = "ui/app.slint";
const STYLE: &str = "cupertino";

fn size(source: &str) -> Result<u64, Box<dyn Error>> {
    println!("cargo::rerun-if-changed={source}");
    let found = fs::metadata(source).map_err(|error| format!("plugin 目錄裡的 {source} 讀不到：{error}"))?;
    Ok(found.len())
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=src/model/plugins/catalog.rs");
    println!("cargo::rerun-if-changed=src/model/plugins/tabs.rs");
    let mut sizes = Vec::with_capacity(PLUGINS.len());
    for plugin in PLUGINS {
        let mut total = 0;
        for source in plugin.sources {
            total += size(source)?;
        }
        // 加底線分位：clippy 不收一長串數字
        let mut digits = total.to_string();
        if digits.len() > 3 {
            digits.insert(digits.len() - 3, '_');
        }
        sizes.push(digits);
    }
    let generated = format!("const BYTES: [u64; {}] = [{}];\n", sizes.len(), sizes.join(", "));
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("沒有 OUT_DIR")?);
    fs::write(out.join("plugin_sizes.rs"), generated)?;
    // 版面測試（`src/gui/layout_tests.rs`）與除錯的點選標記（`src/gui/dialogs/pick.rs`）用元件的除錯資訊找元件，所以發行版也帶
    let config = slint_build::CompilerConfiguration::new().with_style(STYLE.into()).with_debug_info(true)
        // 語系檔照英文原文查，不分元件；同一句要有不同翻譯時自己寫 `@tr("情境" => "…")`
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config(UI_ENTRY, config)?;
    Ok(())
}
