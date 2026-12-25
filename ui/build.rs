//! 編譯 app.slint（cupertino 樣式最接近 macOS 原生外觀）。

use slint_build::{CompileError, CompilerConfiguration, DefaultTranslationContext, compile_with_config};

fn main() -> Result<(), CompileError> {
    // 版面測試（`src/gui/layout_tests/`）與除錯的點選標記（`src/gui/dialogs/pick.rs`）用元件的除錯資訊找元件，所以發行版也帶
    let config = CompilerConfiguration::new()
        .with_style("cupertino".into())
        .with_debug_info(true)
        // 語系檔照英文原文查，不分元件；同一句要有不同翻譯時自己寫 `@tr("情境" => "…")`
        .with_default_translation_context(DefaultTranslationContext::None);
    compile_with_config("app.slint", config)
}
