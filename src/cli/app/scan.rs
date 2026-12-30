//! `plugin scan`：匯入的資料夾用到哪些語言，照結果安裝或解除安裝。

use std::slice;

use clap::Args;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::plugins::scan::{self, Language, Report};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_highlight::files::{FileType, Found};

#[derive(Debug, Args)]
pub struct Scan {
    /// Install every language the files need (data only; from the marketplace commit shown by the scan)
    #[arg(long)]
    install: bool,
    /// Uninstall every language without files
    #[arg(long)]
    uninstall: bool,
    /// Leave this extension as it is (repeatable), for example `lang-diff`
    #[arg(long)]
    keep: Vec<String>,
    /// Only list where the files of this type are, for example `.rs` or `Makefile`
    #[arg(long, value_name = "TYPE", conflicts_with_all = ["install", "uninstall", "keep"])]
    files: Option<String>,
}

fn kind(one: &FileType) -> Value {
    json!({ "type": one.label, "files": one.files, "example": one.example })
}

fn language(one: &Language) -> Value {
    let types: Vec<Value> = one.types.iter().map(kind).collect();
    json!({ "name": one.name, "title": one.title, "spec": one.spec, "types": types })
}

fn value(report: &Report) -> Value {
    let source =
        |(name, one): (&String, &scan::Source)| json!({ "marketplace": name, "url": one.url, "commit": one.commit });
    json!({
        "missing": report.missing.iter().map(language).collect::<Vec<_>>(),
        "unsupported": report.unsupported.iter().map(kind).collect::<Vec<_>>(),
        "unused": report.unused.iter().map(language).collect::<Vec<_>>(),
        "disabled": report.disabled,
        "sources": report.sources.iter().map(source).collect::<Vec<_>>(),
        "incomplete": report.incomplete,
    })
}

fn lines(report: &Report) -> Vec<String> {
    let mut lines = vec![tr("In your files, not installed:").to_owned()];
    lines.extend(report.missing.iter().map(|one| format!("  {}  {}", one.spec, scan::summary(&one.types))));
    lines.extend(
        report.sources.values().map(|one| trf!("  from {url}, commit {commit}", url = one.url, commit = one.commit)),
    );
    lines.push(tr("In your files, no extension yet:").to_owned());
    lines.extend(
        report.unsupported.iter().map(|one| format!("  {} ({})  {}", one.label, one.files, one.example.display())),
    );
    lines.push(tr("Installed, not in your files:").to_owned());
    lines.extend(report.unused.iter().map(|one| format!("  {}  {}", one.name, one.title)));
    if !report.disabled.is_empty() {
        lines.push(trf!("In your files, installed but disabled: {names}", names = report.disabled.join(tr(", "))));
    }
    lines.extend(scan::warning(report));
    lines
}

/// 一種檔案在哪些位置
fn locate(output: Output, found: &Found, label: &str) -> Outcome {
    let Some(kind) = found.types.iter().find(|one| one.label.eq_ignore_ascii_case(label)) else {
        return Err(Problem::Refused(trf!("No {label} files in the folders", label)));
    };
    let places = scan::places(slice::from_ref(kind));
    let mut lines: Vec<String> = places.paths.iter().map(|one| one.display().to_string()).collect();
    if places.more > 0 {
        lines.push(trf!("And {count} more files.", count = places.more));
    }
    output.emit(&json!({ "type": kind.label, "files": kind.files, "paths": places.paths }), &lines);
    Ok(())
}

pub fn run(context: &Context, output: Output, wanted: &Scan) -> Outcome {
    let found = scan::scan(context)?;
    if let Some(label) = &wanted.files {
        return locate(output, &found, label);
    }
    let report = scan::report(context, &found)?;
    let names = |all: &[Language]| -> Vec<String> {
        all.iter().map(|one| one.name.clone()).filter(|one| !wanted.keep.contains(one)).collect()
    };
    let mut lines = lines(&report);
    // 還沒動手之前就擋：沒看完整時不能說沒用到
    if wanted.uninstall && !report.incomplete.is_empty() {
        let hint =
            tr("Not every folder could be read, so nothing was changed; name the languages with `extension uninstall`");
        return Err(Problem::Refused(hint.to_owned()));
    }
    if wanted.install {
        let names = names(&report.missing);
        if !names.is_empty() {
            scan::install_missing(context, &report, &names)?;
            lines.push(trf!("Installed {name}", name = names.join(tr(", "))));
        }
    }
    if wanted.uninstall {
        let names = names(&report.unused);
        if !names.is_empty() {
            scan::uninstall_unused(context, &report, &names)?;
            lines.push(trf!("Uninstalled {names}; the data they saved is kept", names = names.join(tr(", "))));
        }
    }
    output.emit(&value(&report), &lines);
    Ok(())
}
