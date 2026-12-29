//! Safari 的 `Cookies.binarycookies`：只解析，不讀檔。
//! 格式（2026-12-22 用 macOS 27 的 `HTTPCookieStorage` 寫出的檔對過）：`cook`、頁數與每頁長度（大端序）、
//! 各頁（小端序）：頁首、幾個 cookie、各自的位置；一個 cookie 是固定欄位加上幾個以 0 結尾的字串。

use am_webview::Cookie;

const MAGIC: &[u8] = b"cook";
const PAGE: [u8; 4] = [0, 0, 1, 0];
/// 檔案裡的時間從 2001-01-01 起算，差多少秒到 Unix 時間
const EPOCH: f64 = 978_307_200.0;
const SECURE: u32 = 1;
const HTTP_ONLY: u32 = 4;

/// 讀不懂的地方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

fn four(bytes: &[u8], at: usize) -> Result<[u8; 4], Unreadable> {
    let found = at.checked_add(4).and_then(|end| bytes.get(at..end)).ok_or(Unreadable)?;
    found.try_into().map_err(|_error| Unreadable)
}

fn big(bytes: &[u8], at: usize) -> Result<usize, Unreadable> {
    usize::try_from(u32::from_be_bytes(four(bytes, at)?)).map_err(|_error| Unreadable)
}

fn little(bytes: &[u8], at: usize) -> Result<usize, Unreadable> {
    usize::try_from(u32::from_le_bytes(four(bytes, at)?)).map_err(|_error| Unreadable)
}

/// `at` 那個欄位指到的字串
fn text(cookie: &[u8], at: usize) -> Result<String, Unreadable> {
    let rest = cookie.get(little(cookie, at)?..).ok_or(Unreadable)?;
    let end = rest.iter().position(|byte| *byte == 0).ok_or(Unreadable)?;
    rest.get(..end).map(|found| String::from_utf8_lossy(found).into_owned()).ok_or(Unreadable)
}

fn one(cookie: &[u8]) -> Result<Cookie, Unreadable> {
    let flags = u32::from_le_bytes(four(cookie, 8)?);
    let expires: [u8; 8] = cookie.get(40..48).and_then(|found| found.try_into().ok()).ok_or(Unreadable)?;
    Ok(Cookie {
        domain: text(cookie, 16)?,
        name: text(cookie, 20)?,
        path: text(cookie, 24)?,
        value: text(cookie, 28)?,
        expires: Some(f64::from_le_bytes(expires) + EPOCH),
        secure: flags & SECURE != 0,
        http_only: flags & HTTP_ONLY != 0,
    })
}

fn page(bytes: &[u8], found: &mut Vec<Cookie>) -> Result<(), Unreadable> {
    if four(bytes, 0)? != PAGE {
        return Err(Unreadable);
    }
    let offsets = bytes.get(8..).ok_or(Unreadable)?.as_chunks::<4>().0.iter().take(little(bytes, 4)?);
    for offset in offsets {
        let start = little(offset, 0)?;
        let size = little(bytes, start)?;
        let end = start.checked_add(size).ok_or(Unreadable)?;
        found.push(one(bytes.get(start..end).ok_or(Unreadable)?)?);
    }
    Ok(())
}

/// 檔案裡全部的 cookie；任何一處對不上就整個不收，不猜
pub fn parse(bytes: &[u8]) -> Result<Vec<Cookie>, Unreadable> {
    if !bytes.starts_with(MAGIC) {
        return Err(Unreadable);
    }
    let sizes = bytes.get(8..).ok_or(Unreadable)?.as_chunks::<4>().0.iter().take(big(bytes, 4)?);
    let mut start = big(bytes, 4)?.checked_mul(4).and_then(|table| table.checked_add(8)).ok_or(Unreadable)?;
    let mut found = Vec::new();
    for size in sizes {
        let end = start.checked_add(big(size, 0)?).ok_or(Unreadable)?;
        page(bytes.get(start..end).ok_or(Unreadable)?, &mut found)?;
        start = end;
    }
    if start > bytes.len() { Err(Unreadable) } else { Ok(found) }
}

/// 這幾個網站用得到的：網域本身、它的子網域，與上層網域給子網域用的；`sites` 空的是全部。過期的不要
pub fn wanted(all: Vec<Cookie>, sites: &[String], now: f64) -> Vec<Cookie> {
    let within =
        |inner: &str, outer: &str| inner == outer || inner.strip_suffix(outer).is_some_and(|rest| rest.ends_with('.'));
    let applies = |domain: &str| {
        let shared = domain.starts_with('.');
        let domain = domain.trim_start_matches('.').to_lowercase();
        sites.is_empty() || sites.iter().any(|site| within(&domain, site) || (shared && within(site, &domain)))
    };
    let alive = |one: &Cookie| one.expires.is_none_or(|at| at > now);
    all.into_iter().filter(|one| alive(one) && applies(&one.domain)).collect()
}

/// 測試資料：macOS 寫出的檔，裡面三個都是編的（`value-a`、`value-b`、`value-c`）
#[cfg(test)]
pub fn sample() -> Vec<u8> {
    let hex = "636f6f6b0000000200000142000000a4000001000200000014000000ab0000000000000097000000000000003042000000000000\
         38000000480000004a0000004d00000000000000000000000000009f0a75c9410000009f5e6dc8416170702e6578616d706c652e\
         6f72670062002f700076616c75652d620062706c6973743030d101025a41636365737354696d652341c86d5e9f0179b7080b1600\
         0000000000010100000000000000030000000000000000000000000000001f970000000000000031420000000000003800000048\
         0000004a0000004d00000000000000000000000000009f0a75c9410000009f5e6dc8416170702e6578616d706c652e6f72670063\
         002f700076616c75652d630062706c6973743030d101025a41636365737354696d652341c86d5e9f017d85080b16000000000000\
         010100000000000000030000000000000000000000000000001f0000010001000000100000000000000094000000000000001542\
         0000000000003800000045000000470000004a00000000000000000000000000009f0a75c9410000009f5e6dc8412e6578616d70\
         6c652e636f6d0061002f700076616c75652d610062706c6973743030d101025a41636365737354696d652341c86d5e9f0157d608\
         0b16000000000000010100000000000000030000000000000000000000000000001f0000166f071720050000004b62706c697374\
         3030d101025f10184e5348545450436f6f6b6965416363657074506f6c6963791002080b26000000000000010100000000000000\
         0300000000000000000000000000000028";
    let digits: Vec<char> = hex.chars().collect();
    digits.chunks(2).map(|pair| u8::from_str_radix(&String::from_iter(pair), 16).unwrap()).collect()
}

#[cfg(test)]
mod tests {
    use super::{Unreadable, parse, sample, wanted};

    #[test]
    fn a_file_written_by_macos_is_read() {
        let found = parse(&sample()).unwrap();
        let shown: Vec<_> = found
            .iter()
            .map(|one| (one.name.as_str(), one.value.as_str(), one.domain.as_str(), one.secure, one.http_only))
            .collect();
        let expected = [
            ("b", "value-b", "app.example.org", false, false),
            ("c", "value-c", "app.example.org", true, false),
            ("a", "value-a", ".example.com", true, true),
        ];
        assert_eq!(shown, expected);
        assert!(found.iter().all(|one| one.path == "/p"));
        assert_eq!(found[2].expires, Some(1_832_508_862.0), "macOS keeps a cookie for 400 days at most");
    }

    #[test]
    fn damaged_files_are_refused_without_guessing() {
        let whole = sample();
        assert_eq!(parse(b""), Err(Unreadable));
        assert_eq!(parse(b"not cookies"), Err(Unreadable));
        assert_eq!(parse(b"cook\xff\xff\xff\xff"), Err(Unreadable));
        // 兩頁資料到 0x1fe 為止，後面是檢查碼與設定，不需要
        for end in 0..0x1f6 {
            assert_eq!(parse(&whole[..end]), Err(Unreadable), "{end}");
        }
        // 任何一個位元組壞掉都不能 panic
        for at in 0..whole.len() {
            let mut broken = whole.clone();
            broken[at] = 0xff;
            drop(parse(&broken));
        }
    }

    #[test]
    fn only_the_sites_asked_for_are_taken() {
        let names = |sites: &[&str], now: f64| -> Vec<String> {
            let sites: Vec<String> = sites.iter().map(|&one| one.to_owned()).collect();
            wanted(parse(&sample()).unwrap(), &sites, now).into_iter().map(|one| one.name).collect()
        };
        assert_eq!(names(&[], 0.0), ["b", "c", "a"]);
        assert_eq!(names(&["example.org"], 0.0), ["b", "c"]);
        // `.example.com` 的 cookie 子網域也用；只差字尾的不算
        assert_eq!(names(&["shop.example.com"], 0.0), ["a"]);
        assert_eq!(names(&["notexample.com", "org.uk"], 0.0), Vec::<String>::new());
        assert_eq!(names(&["www.app.example.org"], 0.0), Vec::<String>::new());
        assert_eq!(names(&[], 1_832_508_861.0).len(), 3);
        assert_eq!(names(&[], 1_832_508_863.0), Vec::<String>::new());
    }
}
