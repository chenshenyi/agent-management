// 把 xterm.js 接到主程式。往外送的是一個字串，第一個字母是種類：
// s 大小（欄,列）、i 打的字、b 一個字元一個位元組的輸入（滑鼠）、d 畫好的位元組數、t 標題、l 要打開的連結、c 要拷貝的字
const send = (kind, text) => window.webkit.messageHandlers.terminal.postMessage(kind + text);
const link = (event, address) => event.metaKey && send("l", address);
const terminal = new Terminal({
  cursorBlink: true,
  fontFamily: "Menlo, monospace",
  fontSize: 13,
  // 顏色照主題的底色調到讀得清楚
  minimumContrastRatio: 4.5,
  scrollback: 10000,
  linkHandler: { activate: link },
  theme: STYLE,
});
const fit = new FitAddon.FitAddon();
terminal.loadAddon(fit);
terminal.loadAddon(new WebLinksAddon.WebLinksAddon(link));
terminal.open(document.getElementById("terminal"));

terminal.onData((text) => send("i", text));
terminal.onBinary((text) => send("b", text));
terminal.onTitleChange((title) => send("t", title));
terminal.onResize(({ cols, rows }) => send("s", `${cols},${rows}`));
// Cmd 開頭的是主程式與系統的，不送進 shell
terminal.attachCustomKeyEventHandler((event) => {
  if (!event.metaKey) return true;
  if (event.type === "keydown" && event.key === "a") terminal.selectAll();
  if (event.type === "keydown" && event.key === "c" && terminal.hasSelection()) send("c", terminal.getSelection());
  return false;
});

// 主程式呼叫的
const feed = (encoded) => {
  const text = atob(encoded);
  const bytes = new Uint8Array(text.length);
  for (let at = 0; at < text.length; at++) bytes[at] = text.charCodeAt(at);
  terminal.write(bytes, () => send("d", bytes.length));
};
const restyle = (style) => { terminal.options.theme = style; document.body.style.background = style.background; };
const focusTerminal = () => terminal.focus();

const settle = () => { if (innerWidth > 0 && innerHeight > 0) fit.fit(); };
document.body.style.background = STYLE.background;
new ResizeObserver(settle).observe(document.body);
settle();
send("s", `${terminal.cols},${terminal.rows}`);
