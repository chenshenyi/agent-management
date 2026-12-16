//! 編譯 ui/app.slint；cupertino 樣式最接近 macOS 原生外觀。

use slint_build::{CompileError, CompilerConfiguration};

const UI_ENTRY: &str = "ui/app.slint";
const STYLE: &str = "cupertino";

fn main() -> Result<(), CompileError> {
    slint_build::compile_with_config(UI_ENTRY, CompilerConfiguration::new().with_style(STYLE.into()))
}
