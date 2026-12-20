//! 編譯 ui/app.slint（cupertino 樣式最接近 macOS 原生外觀），並算出每個 plugin 的行數。

use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

include!("src/model/plugins/catalog.rs");

const UI_ENTRY: &str = "ui/app.slint";
const STYLE: &str = "cupertino";

/// 不含空行與整行註解
fn count(source: &str) -> Result<usize, Box<dyn Error>> {
    println!("cargo::rerun-if-changed={source}");
    let text = fs::read_to_string(source).map_err(|error| format!("plugin 目錄裡的 {source} 讀不到：{error}"))?;
    Ok(text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("//")).count())
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=src/model/plugins/catalog.rs");
    let mut lines = Vec::with_capacity(PLUGINS.len());
    for plugin in PLUGINS {
        let mut total = 0;
        for source in plugin.sources {
            total += count(source)?;
        }
        lines.push(total.to_string());
    }
    let generated = format!("const LINES: [u32; {}] = [{}];\n", lines.len(), lines.join(", "));
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("沒有 OUT_DIR")?);
    fs::write(out.join("plugin_lines.rs"), generated)?;
    slint_build::compile_with_config(UI_ENTRY, slint_build::CompilerConfiguration::new().with_style(STYLE.into()))?;
    Ok(())
}
