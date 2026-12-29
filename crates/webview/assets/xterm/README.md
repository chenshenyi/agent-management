# xterm.js

內建終端機的畫面，跟 VS Code 用的是同一個。這裡放的是 npm 上發行的檔案，除了拿掉最後一行的 source map 位置，沒有改過：

| 檔案 | 套件 |
|---|---|
| `xterm.js`、`xterm.css` | `@xterm/xterm` 6.0.0 |
| `addon-fit.js` | `@xterm/addon-fit` 0.11.0 |
| `addon-web-links.js` | `@xterm/addon-web-links` 0.12.0 |

更新：從 `https://registry.npmjs.org/<套件>/latest` 找到 `tarball` 與 `integrity`，下載後先對過雜湊（`openssl dgst -sha512 -binary <檔案> | base64`）再換掉，改上面的版本。
授權是 MIT（`LICENSE`，隨程式一起編進執行檔）。跟本程式接起來的部分在 `../terminal.js`。
