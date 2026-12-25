//! 檔名看起來是哪一類檔案；畫面照這個挑圖示與顏色（`ui/controls/files/kind.slint`）。

/// 認不出來的
pub const OTHER: &str = "file";

/// 整個檔名就決定類別的（小寫比對）
const NAMES: [(&str, &[&str]); 6] = [
    ("file-lock", &["package-lock.json", "pnpm-lock.yaml", "go.sum"]),
    ("file-data", &["go.mod", ".env.example", ".env.sample", ".env.template"]),
    ("file-shell", &["dockerfile", "containerfile", "makefile", "justfile", "rakefile", "procfile"]),
    ("file-ruby", &["gemfile"]),
    ("file-license", &["copying", "notice"]),
    ("file-config", &["codeowners"]),
];

/// 副檔名（小寫）
const EXTENSIONS: [(&str, &[&str]); 22] = [
    ("file-rust", &["rs"]),
    ("file-javascript", &["js", "jsx", "mjs", "cjs"]),
    ("file-typescript", &["ts", "tsx", "mts", "cts"]),
    ("file-python", &["py", "pyi", "ipynb"]),
    ("file-go", &["go"]),
    ("file-c", &["c", "h", "cc", "cpp", "cxx", "hh", "hpp", "m", "mm", "cs", "zig"]),
    ("file-jvm", &["java", "kt", "kts", "scala", "swift", "dart", "gradle"]),
    ("file-ruby", &["rb", "php", "erb"]),
    ("file-component", &["vue", "svelte", "astro"]),
    ("file-markup", &["html", "htm", "xml", "xhtml", "plist"]),
    ("file-style", &["css", "scss", "sass", "less", "slint"]),
    ("file-data", &["json", "jsonc", "json5", "yaml", "yml", "toml", "proto", "graphql"]),
    ("file-config", &["ini", "conf", "cfg", "properties"]),
    ("file-markdown", &["md", "markdown", "mdx"]),
    ("file-text", &["txt", "rst", "adoc", "rtf", "log", "doc", "docx"]),
    ("file-pdf", &["pdf"]),
    ("file-image", &["png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "icns", "bmp", "tif", "tiff", "heic", "avif"]),
    ("file-media", &["mp3", "wav", "m4a", "flac", "ogg", "mp4", "mov", "webm", "mkv"]),
    ("file-archive", &["zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "jar", "dmg"]),
    ("file-table", &["csv", "tsv", "xls", "xlsx", "sql", "db", "sqlite", "sqlite3"]),
    ("file-shell", &["sh", "bash", "zsh", "fish", "ps1", "bat", "cmd", "mk"]),
    ("file-secret", &["pem", "key", "crt", "cer", "p12", "pfx"]),
];

/// `name` 是不含資料夾的檔名
#[must_use]
pub fn of(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    let found = |table: &[(&'static str, &[&str])], wanted: &str| {
        table.iter().find(|(_, list)| list.contains(&wanted)).map(|&(kind, _)| kind)
    };
    if let Some(kind) = found(&NAMES, &name) {
        return kind;
    }
    let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, ""));
    // 放密鑰的環境變數檔；上面列的範本不算
    if stem == ".env" || name == ".env" || name.starts_with(".env.") || extension == "env" {
        return "file-secret";
    }
    // `Dockerfile.dev`、`api.Dockerfile`、`Makefile.am`
    if stem == "dockerfile" || stem == "makefile" || extension == "dockerfile" {
        return "file-shell";
    }
    // `LICENSE-APACHE-2.0` 的 `.0` 是版本號，不是副檔名
    let (stem, extension) =
        if extension.chars().all(|one| one.is_ascii_digit()) { (name.as_str(), "") } else { (stem, extension) };
    // `LICENSE.md`、`LICENSE-MIT` 這類；`license.ts` 這種程式照副檔名分
    let licensed = ["license", "licence"]
        .iter()
        .any(|word| stem.strip_prefix(word).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')));
    if licensed
        && (extension.is_empty() || matches!(found(&EXTENSIONS, extension), Some("file-markdown" | "file-text")))
    {
        return "file-license";
    }
    if extension.is_empty() {
        return OTHER;
    }
    if extension == "lock" || extension == "lockb" {
        return "file-lock";
    }
    // `.gitignore`、`.prettierrc` 這類：點開頭、後面沒有副檔名
    if stem.is_empty() {
        return "file-config";
    }
    found(&EXTENSIONS, extension).unwrap_or(OTHER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_extensions() {
        for (name, kind) in [
            ("main.rs", "file-rust"),
            ("App.TSX", "file-typescript"),
            ("Cargo.lock", "file-lock"),
            ("package-lock.json", "file-lock"),
            ("package.json", "file-data"),
            ("Dockerfile", "file-shell"),
            (".gitignore", "file-config"),
            (".prettierrc.json", "file-data"),
            (".env.local", "file-secret"),
            ("LICENSE", "file-license"),
            ("LICENSE.md", "file-license"),
            ("license.rs", "file-rust"),
            ("LICENSE-MIT", "file-license"),
            ("LICENSE-APACHE-2.0", "file-license"),
            ("Dockerfile.dev", "file-shell"),
            ("api.Dockerfile", "file-shell"),
            ("Makefile.am", "file-shell"),
            ("go.mod", "file-data"),
            (".env.example", "file-data"),
            (".env", "file-secret"),
            ("prod.env", "file-secret"),
            ("LICENSE-APACHE", "file-license"),
            ("LICENSE-MIT.txt", "file-license"),
            ("license.ts", "file-typescript"),
            ("license_checker.py", "file-python"),
            ("licenses.json", "file-data"),
            ("README.md", "file-markdown"),
            ("noextension", OTHER),
            ("strange.zzz", OTHER),
            ("", OTHER),
        ] {
            assert_eq!(of(name), kind, "{name}");
        }
    }

    #[test]
    fn every_kind_is_drawn() {
        let screen = include_str!("../../../../ui/controls/files/kind.slint");
        let (pictures, colors) = screen.split_once("function tint").unwrap_or_default();
        for (kind, _) in NAMES.iter().chain(&EXTENSIONS) {
            let quoted = format!("\"{kind}\"");
            assert!(pictures.contains(&quoted) && colors.contains(&quoted), "{kind}: needs a picture and a color");
        }
    }
}
