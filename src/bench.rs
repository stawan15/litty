//! Headless micro-benchmark for litty's parser/renderer hot path.
//!
//! `litty bench` exercises cell parsing, ligatures, Thai/emoji fallback, dirty-row painting and
//! the rail without opening a window, so it can be used in CI and as the PGO training workload.

use crate::grid::Grid;
use crate::render::{Chrome, PaneView, Renderer, TabHit, TabStatus};
use crate::theme;
use std::time::Instant;
use vte::Parser;

pub fn run(args: &[String]) -> i32 {
    let iters = args
        .first()
        .and_then(|a| a.parse::<usize>().ok())
        .or_else(|| std::env::var("LITTY_BENCH_ITERS").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(120)
        .clamp(1, 10_000);
    theme::init(false, false, &[]);
    let mut r = Renderer::new(28.0, 20);
    r.resize(1600, 1000);
    let rect = r.area();
    let (cols, rows) = r.grid_size(rect);
    let mut g = Grid::new(cols, rows);
    let mut parser = Parser::new();
    let sample = "\x1b]133;A\x07$ cargo test --release\r\n\x1b]133;C;cmdline_url=cargo%20test%20--release\x07\x1b[38;2;110;230;200mrunning\x1b[0m tests ... \x1b[1;38;2;255;200;87mok\x1b[0m\r\n\x1b]0;OC | benchmark session\x07\x1b]7;file://host/Users/me/project\x07\x1b[38;2;255;107;122mfailed\x1b[0m Thai ภาษาไทย 😀 ＡＢＣ ┌─┐ => != -> 0x1f600\r\n".as_bytes();
    let titles = vec!["opencode".to_string(), "build".to_string(), "shell".to_string()];
    let statuses = [TabStatus::Running, TabStatus::Failed, TabStatus::Idle];
    let start = Instant::now();
    for i in 0..iters {
        parser.advance(&mut g, sample);
        parser.advance(&mut g, format!("line {i:05} with enough output to scroll the grid nicely\r\n").as_bytes());
        let view = PaneView {
            rect,
            focused: true,
            cursor_on: i % 2 == 0,
            find: None,
            notice: None,
            recording: i % 17 == 0,
        };
        r.draw_pane(&mut g, &view);
        let _ = r.take_damage();
        let _ = r.rail_tip(&g, (r.w as f64, 40.0));
        r.draw_chrome(&Chrome {
            dividers: &[],
            rail: Some(&g),
            rail_hover: false,
            tabs: &titles,
            statuses: &statuses,
            active: i % titles.len(),
            active_status: statuses[i % statuses.len()],
            tab_hover: TabHit::None,
            rail_tip: None,
            pulse: i % 2 == 0,
            focused: None,
        });
        let _ = r.take_damage();
    }
    let elapsed = start.elapsed();
    let per_frame = elapsed.as_secs_f64() * 1e6 / iters as f64;
    println!("litty bench: {iters} frames in {:.2} ms ({per_frame:.1} µs/frame)", elapsed.as_secs_f64() * 1e3);
    let _ = rows;
    0
}
