# Performance & Appearance Review — Work Plan

Code-level review of `litty` (custom CPU renderer, `vite`/`winit` event loop, Tokyo Night themes).
Each item below is tracked as a GitLab work item. This document is the index and suggested order of work.

## Performance

| # | Item | Issue | Priority |
|---|------|-------|----------|
| 1 | Present only damaged rows on Linux (`softbuffer`) | [#2](https://gitlab.com/sutipojr/litty/-/work_items/2) | High |
| 2 | Do not repaint the whole scrollback view on cursor blink | [#3](https://gitlab.com/sutipojr/litty/-/work_items/3) | High |
| 3 | Avoid full-grid repaints while streaming output | [#4](https://gitlab.com/sutipojr/litty/-/work_items/4) | Medium |
| 4 | Reduce per-row allocations and cache ligature shaping | [#5](https://gitlab.com/sutipojr/litty/-/work_items/5) | Medium |
| 5 | Only mark damage when glyph pixels actually change | [#6](https://gitlab.com/sutipojr/litty/-/work_items/6) | Medium |
| 6 | Avoid locking every pane of every tab on redraw | [#7](https://gitlab.com/sutipojr/litty/-/work_items/7) | Low |

### Notes from the review

- `present.rs:57-74` ignores the damage range on Linux and copies the full framebuffer every frame (~33 MB for a 4K surface).
- `render.rs:289` forces all rows dirty whenever `g.scroll > 0`; with cursor blink this re-renders the whole visible history on every blink.
- `grid.rs:957` marks all rows dirty on each full-screen line scroll, so streaming output repaints the entire grid per newline.
- `render.rs:383-499` allocates scratch `Vec`s per row, scans every row for emoji sequences, and re-shapes ligature rows with `rustybuzz` on every repaint.
- `render.rs:766` / `:775` always mark glyph rows damaged, and static chrome (tab bar, rail) is redrawn every frame, over-reporting damage.
- `main.rs:549-553` locks every pane of every tab during redraw just to clear `pending` and collect clipboard data.

### Suggested order

1. Linux damaged-row present (#12) — largest cross-platform gap, low risk.
2. Scrolled-back repaint policy (#13) — small, removes periodic full repaints.
3. Over-reported glyph/chrome damage (#16) — improves every frame, including macOS surface copies.
4. Per-row allocations and shaping cache (#15).
5. Scroll-aware framebuffer update for streaming output (#14).
6. Redraw lock scope (#17).

## Appearance

| # | Item | Issue | Priority |
|---|------|-------|----------|
| 7 | Improve light-theme and secondary-UI contrast | [#8](https://gitlab.com/sutipojr/litty/-/work_items/8) | High |
| 8 | Strengthen unfocused-pane and tab chrome cues | [#9](https://gitlab.com/sutipojr/litty/-/work_items/9) | Medium |

### Measured contrast highlights (`theme.rs`)

| Element | Dark | Light |
|---|---|---|
| Foreground on background | 10.59:1 | 4.52:1 |
| Inactive tab text | 2.91:1 | 2.24:1 |
| ANSI black | 1.05:1 | 1.58:1 |
| ANSI bright black | 1.91:1 | 1.85:1 |
| ANSI red | 6.46:1 | 3.01:1 |
| ANSI blue | 6.79:1 | 3.11:1 |
| ANSI yellow | 8.55:1 | 3.75:1 |
| Selection bg vs bg | 1.88:1 | 1.38:1 |
| Panel bg vs bg | 1.17:1 | 1.13:1 |
| `badge_ok` / accent | 2.76:1 / 6.79:1 | n/a / 3.11:1 |

### Notes

- The light theme's ANSI palette and selection are the main legibility concern; dark mode's body text is excellent but bright-black comments and inactive chrome are faint.
- Unfocused panes dim only 10% toward the background (`render.rs:419`); the hollow cursor carries most of the cue.
- The active tab's close `×` uses the inactive color and has no hover state.
- Flat find-bar / notice panels rely on low-contrast borders, especially in the light theme.

### Suggested order

1. Contrast pass on `theme.rs` (#18) — user-visible, measurable, low risk.
2. Unfocused pane dimming and tab chrome cues (#19).

## Validation

- `cargo test` for all workspace tests.
- Manual checks on macOS and Linux: streaming output, scrolled-back view with blinking cursor, resize, split panes, multiple tabs, light/dark themes.
- For #18, re-run the contrast-ratio calculation used for the table above and attach before/after numbers to the MR.
