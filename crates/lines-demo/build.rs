//! 編譯示範視窗；樣式與主程式相同。

use slint_build::{CompileError, CompilerConfiguration};

fn main() -> Result<(), CompileError> {
    slint_build::compile_with_config("ui/demo.slint", CompilerConfiguration::new().with_style("cupertino".into()))
}
