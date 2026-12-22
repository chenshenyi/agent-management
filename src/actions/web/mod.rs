//! 視窗中間的網頁：整理網址、請開著的視窗打開它。

pub mod bookmarks;
pub mod safari;

use std::net::Ipv4Addr;

use super::{Context, inspect};
use crate::model::panel::{Command, Panel, Web};
use crate::model::plugins;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

pub const PLUGIN: &str = "webview";

/// 開發中的網站常在本機或區域網路上，沒有 https
fn is_local(host: &str) -> bool {
    host == "localhost"
        || host.starts_with('[')
        || [".localhost", ".local"].iter().any(|end| host.ends_with(end))
        || host.parse::<Ipv4Addr>().is_ok_and(|one| one.is_loopback() || one.is_private() || one.is_unspecified())
}

/// 使用者打的字變成完整的網址：沒寫 `http(s)://` 的補上，本機與區域網路用 `http`，其他用 `https`
pub fn address(text: &str) -> Outcome<String> {
    let text = text.trim();
    let refused = || Problem::Refused(trf!("“{text}” is not a web address", text));
    if text.chars().any(|one| one.is_whitespace() || one.is_control()) {
        return Err(refused());
    }
    let (scheme, rest) =
        text.split_once("://").map_or((None, text), |(scheme, rest)| (Some(scheme.to_lowercase()), rest));
    let place = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = match place.rsplit_once(':') {
        // `[::1]` 裡的冒號不是連接埠
        Some((host, port)) if !port.ends_with(']') => (host, Some(port)),
        _ => (place, None),
    };
    let host = host.to_lowercase();
    if host.is_empty() || port.is_some_and(|port| port.parse::<u16>().is_err()) {
        return Err(refused());
    }
    match scheme.as_deref() {
        Some("http" | "https") => Ok(text.to_owned()),
        None if is_local(&host) || (port.is_some() && !host.contains('.')) => Ok(format!("http://{text}")),
        None if host.contains('.') && !host.contains('@') => Ok(format!("https://{text}")),
        _ => Err(refused()),
    }
}

/// 請開著的視窗做一件事
pub fn send(context: &Context, action: Web) -> Outcome {
    Panel::new(&context.local.state()).send(&Command::Web(action))
}

/// 在視窗裡打開網址；`browser` 或沒有網頁 plugin 時用預設的瀏覽器
pub fn open(context: &Context, text: &str, browser: bool) -> Outcome {
    let address = address(text)?;
    if browser || !plugins::enabled(&context.config, PLUGIN) {
        inspect::open_url(&address)
    } else {
        send(context, Web::Open { address })
    }
}

/// 給人看的簡短網址：網域加路徑
pub fn short(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    rest.split(['?', '#']).next().unwrap_or(rest).trim_end_matches('/')
}

/// 網址的網域，不含連接埠
pub fn host(address: &str) -> &str {
    let place = short(address).split('/').next().unwrap_or_default();
    place.rsplit_once(':').filter(|(_, port)| port.parse::<u16>().is_ok()).map_or(place, |(host, _)| host)
}

/// 沒有網址
pub fn nothing_open() -> Problem {
    Problem::Refused(tr("No web page is open").to_owned())
}

#[cfg(test)]
mod tests {
    use super::{address, host, short};

    #[test]
    fn typed_text_becomes_a_full_address() {
        let cases = [
            ("example.com", "https://example.com"),
            (" example.com/a?b#c ", "https://example.com/a?b#c"),
            ("HTTP://Example.com", "HTTP://Example.com"),
            ("localhost:5173/app", "http://localhost:5173/app"),
            ("127.0.0.1", "http://127.0.0.1"),
            ("192.168.1.4:80", "http://192.168.1.4:80"),
            ("8.8.8.8", "https://8.8.8.8"),
            ("[::1]:3000", "http://[::1]:3000"),
            ("printer.local", "http://printer.local"),
            ("devbox:8080", "http://devbox:8080"),
        ];
        for (typed, expected) in cases {
            assert_eq!(address(typed).unwrap(), expected, "{typed}");
        }
        let refused = [
            "",
            "hello",
            "two words.com",
            "javascript:alert(1)",
            "file:///etc/hosts",
            "mailto:me@example.com",
            "https://",
            "example.com:port",
            "me@example.com",
            "a.com\nb",
        ];
        for typed in refused {
            assert!(address(typed).unwrap_err().to_string().contains("not a web address"), "{typed}");
        }
    }

    #[test]
    fn addresses_are_shortened_for_reading() {
        assert_eq!(short("https://example.com/a/?q=1#x"), "example.com/a");
        assert_eq!(host("http://localhost:5173/app"), "localhost");
        assert_eq!(host("https://example.com"), "example.com");
    }
}
