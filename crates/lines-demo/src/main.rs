//! `Lines` 畫面元件的示範視窗：打字（含注音）、點擊移游標、大量輸出與每秒畫格數。

mod buffer;
mod ui;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use am_lines::{Event, Modifiers, Rgb, Span, Style, key, runs};
use slint::winit_030::WinitWindowAccessor as _;
use slint::{Color, ComponentHandle as _, ModelRc, RenderingState, Timer, TimerMode, VecModel};

use buffer::Buffer;
use ui::{DemoWindow, LinesRow, LinesRun};

/// 大量輸出時保留的行數與每一格畫面加幾行
const KEEP: usize = 5000;
const PER_TICK: usize = 50;
const TICK: Duration = Duration::from_millis(16);

fn color(rgb: Option<Rgb>) -> (Color, bool) {
    rgb.map_or_else(|| (Color::default(), false), |Rgb(red, green, blue)| (Color::from_rgb_u8(red, green, blue), true))
}

fn cell(number: usize) -> i32 {
    i32::try_from(number).unwrap_or(i32::MAX)
}

fn row(spans: &[Span]) -> LinesRow {
    let runs: Vec<LinesRun> = runs(spans)
        .into_iter()
        .map(|run| {
            let (foreground, has_foreground) = color(run.style.foreground);
            let (background, has_background) = color(run.style.background);
            LinesRun {
                column: cell(run.column),
                cells: cell(run.cells),
                text: run.text.as_str().into(),
                foreground,
                has_foreground,
                background,
                has_background,
                bold: run.style.bold,
            }
        })
        .collect();
    LinesRow { runs: ModelRc::new(VecModel::from(runs)) }
}

/// 像編譯輸出那樣的一行
fn noise(number: usize) -> Vec<Span> {
    let span = |text: String, foreground: Rgb, bold: bool| Span {
        text,
        style: Style { foreground: Some(foreground), bold, ..Style::default() },
    };
    vec![
        span(format!("{number:>7} "), Rgb(130, 130, 135), false),
        span("Compiling ".to_owned(), Rgb(90, 190, 110), true),
        span("some-crate v1.2.3 ".to_owned(), Rgb(80, 150, 230), false),
        Span { text: "中文與全形標點，對齊測試。|".to_owned(), style: Style::default() },
    ]
}

struct Demo {
    window: slint::Weak<DemoWindow>,
    buffer: RefCell<Buffer>,
    rows: Rc<VecModel<LinesRow>>,
    produced: Cell<usize>,
}

impl Demo {
    /// 把看得到的那幾行與游標放上畫面
    fn show(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let buffer = self.buffer.borrow();
        self.rows.set_vec(buffer.visible().map(|spans| row(&spans)).collect::<Vec<_>>());
        let cursor = buffer.visible_cursor();
        window.set_cursor_row(cursor.map_or(-1, |one| cell(one.row)));
        window.set_cursor_column(cursor.map_or(0, |one| cell(one.column)));
    }

    fn handle(&self, event: &Event) {
        self.buffer.borrow_mut().apply(event);
        self.show();
    }

    fn stream(&self) {
        let mut buffer = self.buffer.borrow_mut();
        for _ in 0..PER_TICK {
            let number = self.produced.get().saturating_add(1);
            self.produced.set(number);
            buffer.append_above(noise(number));
        }
        buffer.trim(KEEP);
        drop(buffer);
        self.show();
    }
}

fn bind(window: &DemoWindow, demo: &Rc<Demo>) {
    let typed = Rc::clone(demo);
    window.on_typed(move |text| typed.handle(&Event::Text(text.into())));
    let pressed = Rc::clone(demo);
    window.on_key(move |text, control, alt, shift| {
        let modifiers = Modifiers { control, alt, shift };
        key(&text, modifiers).is_some_and(|found| {
            pressed.handle(&Event::Key(found, modifiers));
            true
        })
    });
    let clicked = Rc::clone(demo);
    window.on_clicked_cell(move |line, column| {
        let [line, column] = [line, column].map(|one| usize::try_from(one).unwrap_or_default());
        clicked.handle(&Event::Click { row: line, column });
    });
    let scrolled = Rc::clone(demo);
    window.on_scrolled(move |lines| scrolled.handle(&Event::Scroll { lines }));
    let resized = Rc::clone(demo);
    window.on_resized(move |columns, height| {
        let [columns, rows] = [columns, height].map(|one| usize::try_from(one).unwrap_or_default());
        resized.handle(&Event::Resize { columns, rows });
    });
}

fn main() -> Result<(), slint::PlatformError> {
    let window = DemoWindow::new()?;
    let buffer = Buffer::new("打字（切到注音）、Enter 換行、方向鍵與滑鼠移游標。按「大量輸出」看捲動順不順。");
    let rows = Rc::new(VecModel::<LinesRow>::default());
    window.set_rows(ModelRc::from(Rc::clone(&rows)));
    let demo = Rc::new(Demo { window: window.as_weak(), buffer: RefCell::new(buffer), rows, produced: Cell::new(0) });
    bind(&window, &demo);
    demo.show();

    let frames = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&frames);
    // 沒有這個通知的繪圖後端就只是不顯示畫格數
    drop(window.window().set_rendering_notifier(move |state, _| {
        if matches!(state, RenderingState::BeforeRendering) {
            counted.set(counted.get().saturating_add(1));
        }
    }));

    am_ime::install_later(&window);
    window.window().on_winit_window_event(am_ime::filter);

    let timer = Timer::default();
    let weak = window.as_weak();
    let (mut second, mut last, mut slowest) = (Instant::now(), Instant::now(), Duration::ZERO);
    timer.start(TimerMode::Repeated, TICK, move || {
        let Some(shown) = weak.upgrade() else {
            return;
        };
        slowest = slowest.max(last.elapsed());
        last = Instant::now();
        if shown.get_streaming() {
            demo.stream();
        }
        if second.elapsed() >= Duration::from_secs(1) {
            let status = format!(
                "畫格 {}／秒　最長停頓 {} ms　累計輸出 {} 行",
                frames.replace(0),
                slowest.as_millis(),
                demo.produced.get()
            );
            shown.set_status(status.into());
            second = Instant::now();
            slowest = Duration::ZERO;
        }
    });
    window.run()
}
