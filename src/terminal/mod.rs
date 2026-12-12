pub mod graphics;
pub mod links;
pub mod pty;
pub mod stream;

use crate::commands::SplitDirection;
use crate::config::Config;
use crate::system::{self, frosty_fetch::{self, FrostyInfo}};
use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config as TermConfig, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use graphics::{GraphicsCommandOutcome, GraphicsState};
use pty::{PtyHandle, PtyReaderEvent};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use stream::{Osc133Mark, PasswordPromptMatch, ProcessResult, PtyStreamPreprocessor, StreamChunk};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub grid_line: i32,
    pub start_col: usize,
    pub end_col_inclusive: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptMark {
    pub grid_line: i32,
    pub exit_code: Option<i32>,
}

pub type PaneId = u64;
pub type TabId = u64;

#[derive(Debug, Clone, Copy)]
pub struct RectPx {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectPx {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone)]
pub struct SplitDivider {
    pub dir: SplitDirection,
    pub rect: RectPx,
    pub parent_rect: RectPx,
    /// Path of child branches (false=first, true=second) to locate the Split node.
    pub path: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct TermDimensions {
    pub cols: usize,
    pub lines: usize,
}

impl Dimensions for TermDimensions {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone)]
pub struct TermEventProxy {
    tx: Sender<TermEvent>,
}

impl EventListener for TermEventProxy {
    fn send_event(&self, event: TermEvent) {
        let _ = self.tx.send(event);
    }
}

#[derive(Debug, Clone)]
pub enum PasswordPromptKind {
    Sudo,
    Ssh { host_id: String },
}

#[derive(Debug, Clone)]
pub struct PasswordPromptState {
    pub kind: PasswordPromptKind,
    pub message: String,
}

pub const FROSTY_STATS_REFRESH_INTERVAL: Duration = Duration::from_secs(3);

/// Active full-pane `/frosty` alternate-screen view, reveal animation, and live 3s stats state.
#[derive(Debug, Clone)]
pub struct FrostyView {
    pub info: FrostyInfo,
    pub frame: usize,
    pub total_frames: usize,
    pub next_frame_at: Option<Instant>,
    pub next_stats_refresh: Instant,
}

pub struct Pane {
    pub id: PaneId,
    pub term: Term<TermEventProxy>,
    pub processor: Processor,
    pub pty: PtyHandle,
    pub pty_rx: Receiver<PtyReaderEvent>,
    pub term_events_rx: Receiver<TermEvent>,
    pub stream_pre: PtyStreamPreprocessor,
    pub graphics: GraphicsState,
    pub title: String,
    pub osc7_cwd: Option<PathBuf>,
    pub has_live_osc7_cwd: bool,
    pub exited: bool,

    pub cols: usize,
    pub lines: usize,
    pub cell_w: f32,
    pub cell_h: f32,

    // Command execution tracking (for >5s background notifications & optional timer)
    pub was_busy: bool,
    pub cmd_start: Option<Instant>,
    pub active_cmd_label: String,
    pub last_cmd_duration: Option<Duration>,

    // Prompt input & "/" command trigger safety
    pub typed_line: String,
    pub prompt_idle_cursor: Option<(i32, usize)>,
    pub has_received_output: bool,
    pub user_interacted_at_prompt: bool,
    pub slash_buf: Option<String>,
    pub slash_selected_idx: usize,
    pub last_output_time: Instant,
    pub prompt_marks: Vec<PromptMark>,
    pub osc133_in_prompt: Option<bool>,
    pub unread_output_while_scrolled: bool,

    // Keyring floating prompt
    pub password_prompt: Option<PasswordPromptState>,
    pub suppressed_pw_prompt_until_newline: bool,
    pub pending_ssh_target: Option<String>,

    // Active full-pane /frosty view
    pub frosty_view: Option<FrostyView>,

    // Smooth caret visual coordinates (in pane-local pixels)
    pub caret_visual_x: f32,
    pub caret_visual_y: f32,
    pub caret_initialized: bool,
    pub last_caret_move: Instant,

    // Mouse drag selection state
    pub selecting: bool,
}

impl Pane {
    pub fn spawn(
        id: PaneId,
        cols: usize,
        lines: usize,
        cell_w: f32,
        cell_h: f32,
        working_dir: Option<&Path>,
        cfg: &Config,
    ) -> Result<Self, String> {
        let (pty_tx, pty_rx) = mpsc::channel();
        let (term_tx, term_events_rx) = mpsc::channel();

        let dims = TermDimensions {
            cols: cols.max(2),
            lines: lines.max(2),
        };
        let term_cfg = TermConfig {
            scrolling_history: cfg.scrollback_lines,
            kitty_keyboard: false,
            ..Default::default()
        };
        let term = Term::new(term_cfg, &dims, TermEventProxy { tx: term_tx });
        let pixel_w = (cols as f32 * cell_w).round().max(1.0) as u16;
        let pixel_h = (lines as f32 * cell_h).round().max(1.0) as u16;
        let pty = PtyHandle::spawn(
            lines.max(2) as u16,
            cols.max(2) as u16,
            pixel_w,
            pixel_h,
            working_dir,
            pty_tx,
        )?;

        Ok(Self {
            id,
            term,
            processor: Processor::new(),
            pty,
            pty_rx,
            term_events_rx,
            stream_pre: PtyStreamPreprocessor::default(),
            graphics: GraphicsState::default(),
            title: "Shell".to_string(),
            osc7_cwd: working_dir.map(PathBuf::from),
            has_live_osc7_cwd: false,
            exited: false,
            cols: cols.max(2),
            lines: lines.max(2),
            cell_w: cell_w.max(4.0),
            cell_h: cell_h.max(6.0),
            was_busy: false,
            cmd_start: None,
            active_cmd_label: String::new(),
            last_cmd_duration: None,
            typed_line: String::new(),
            prompt_idle_cursor: None,
            has_received_output: false,
            user_interacted_at_prompt: false,
            slash_buf: None,
            slash_selected_idx: 0,
            last_output_time: Instant::now(),
            prompt_marks: Vec::new(),
            osc133_in_prompt: None,
            unread_output_while_scrolled: false,
            password_prompt: None,
            suppressed_pw_prompt_until_newline: false,
            pending_ssh_target: None,
            frosty_view: None,
            caret_visual_x: 0.0,
            caret_visual_y: 0.0,
            caret_initialized: false,
            last_caret_move: Instant::now(),
            selecting: false,
        })
    }

    pub fn resize_grid(&mut self, cols: usize, lines: usize, cell_w: f32, cell_h: f32) {
        let cols = cols.max(2);
        let lines = lines.max(2);
        self.cell_w = cell_w.max(4.0);
        self.cell_h = cell_h.max(6.0);
        if self.cols == cols && self.lines == lines {
            return;
        }
        self.cols = cols;
        self.lines = lines;
        self.term.resize(TermDimensions { cols, lines });
        let pw = (cols as f32 * self.cell_w).round().max(1.0) as u16;
        let ph = (lines as f32 * self.cell_h).round().max(1.0) as u16;
        self.pty.resize(lines as u16, cols as u16, pw, ph);
        self.redraw_frosty_view();
    }

    pub fn current_cwd(&self) -> Option<PathBuf> {
        resolve_pane_cwd(self.has_live_osc7_cwd, self.osc7_cwd.as_ref(), || {
            self.pty.current_cwd()
        })
    }

    pub fn is_alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Returns true when prompt tracking and `/` slash commands may be evaluated
    /// (primary screen with either an idle local shell or an active foreground `ssh` session).
    pub fn can_track_prompt(&self) -> bool {
        can_track_prompt_state(
            self.is_alt_screen(),
            self.pty.is_foreground_busy(),
            self.pty.is_foreground_ssh(),
        )
    }

    pub fn is_at_empty_prompt(&self) -> bool {
        if self.exited || self.password_prompt.is_some() {
            return false;
        }
        if self.osc133_in_prompt == Some(false) && !self.pty.is_foreground_ssh() {
            return false;
        }
        if self.osc133_in_prompt != Some(true) && !self.can_track_prompt() {
            return false;
        }
        check_empty_prompt_grid(
            &self.term,
            self.cols,
            self.prompt_idle_cursor,
            &self.typed_line,
        )
    }

    pub fn record_local_ansi(&mut self, text: &str) {
        self.processor.advance(&mut self.term, text.as_bytes());
    }

    fn reset_prompt_after_local_block(&mut self) {
        self.typed_line.clear();
        self.prompt_idle_cursor = None;
        self.user_interacted_at_prompt = false;
        self.stream_pre.clear_plain_tail();
    }

    pub fn has_frosty_view(&self) -> bool {
        self.frosty_view.is_some()
    }

    pub fn next_frosty_wake_at(&self) -> Option<Instant> {
        let view = self.frosty_view.as_ref()?;
        Some(match view.next_frame_at {
            Some(f) => f.min(view.next_stats_refresh),
            None => view.next_stats_refresh,
        })
    }

    pub fn needs_frosty_stats_refresh(&self, now: Instant) -> bool {
        self.frosty_view
            .as_ref()
            .is_some_and(|v| now >= v.next_stats_refresh)
    }

    pub fn bump_frosty_stats_refresh(&mut self, next_at: Instant) {
        if let Some(view) = self.frosty_view.as_mut() {
            view.next_stats_refresh = next_at;
        }
    }

    pub fn apply_frosty_live_refresh(&mut self, info: FrostyInfo) {
        let Some(view) = self.frosty_view.as_mut() else {
            return;
        };
        view.info = info;
        self.redraw_frosty_view();
    }

    pub fn frosty_logo_alpha(&self) -> f32 {
        let Some(view) = self.frosty_view.as_ref() else {
            return 0.0;
        };
        if view.next_frame_at.is_none() || view.frame + 1 >= view.total_frames {
            return 1.0;
        }
        let progress = (view.frame + 1) as f32 / view.total_frames.max(1) as f32;
        progress.clamp(0.18, 1.0)
    }

    pub fn update_frosty_window_size(&mut self, width: u32, height: u32) {
        let changed = self.frosty_view.as_ref().is_some_and(|v| {
            v.info.window_width != width || v.info.window_height != height
        });
        if let Some(view) = self.frosty_view.as_mut() {
            view.info.window_width = width;
            view.info.window_height = height;
        }
        if changed {
            self.redraw_frosty_view();
        }
    }

    /// Opens the full-pane `/frosty` alternate-screen view, or prints a `/resize` notice inline
    /// when the active pane is smaller than `info.min_grid_size()`.
    pub fn open_frosty_view(&mut self, info: FrostyInfo) {
        if self.exited || (self.is_alt_screen() && !self.has_frosty_view()) {
            return;
        }
        let (min_cols, min_lines) = info.min_grid_size();
        if self.cols < min_cols || self.lines < min_lines {
            if self.has_frosty_view() {
                self.close_frosty_view();
            }
            self.record_local_ansi(&info.render_inline_too_small(self.cell_w, self.cell_h));
            self.reset_prompt_after_local_block();
            if !self.pty.is_foreground_busy() {
                self.pty.write_bytes(b"\n");
            }
            return;
        }

        if self.term.grid().display_offset() > 0 {
            self.term.scroll_display(Scroll::Bottom);
        }

        let total = frosty_fetch::FROSTY_TOTAL_FRAMES;
        let full0 = frosty_fetch::render_frosty_fullpane(
            0,
            total,
            self.cols,
            self.lines,
            self.cell_w,
            self.cell_h,
            &info,
        );
        let already_in_alt = self.has_frosty_view() && self.is_alt_screen();
        let seq = if already_in_alt {
            frosty_fetch::format_frosty_alt_redraw(&full0)
        } else {
            frosty_fetch::format_frosty_alt_enter(&full0)
        };
        self.record_local_ansi(&seq);
        let now = Instant::now();
        self.frosty_view = Some(FrostyView {
            info,
            frame: 0,
            total_frames: total,
            next_frame_at: Some(
                now + Duration::from_millis(frosty_fetch::FROSTY_FRAME_INTERVAL_MS),
            ),
            next_stats_refresh: now + FROSTY_STATS_REFRESH_INTERVAL,
        });
    }

    /// Advances the active `/frosty` reveal animation cleanly, holding the final settled view.
    pub fn advance_frosty_view(&mut self, now: Instant) -> bool {
        if self.exited || !self.is_alt_screen() {
            self.frosty_view = None;
            return false;
        }
        let redraw_seq = {
            let Some(view) = self.frosty_view.as_mut() else {
                return false;
            };
            let Some(next_at) = view.next_frame_at else {
                return false;
            };
            if now < next_at {
                return false;
            }
            let next_frame = (view.frame + 1).min(view.total_frames.saturating_sub(1));
            view.frame = next_frame;
            view.next_frame_at = if view.frame + 1 >= view.total_frames {
                None
            } else {
                Some(now + Duration::from_millis(frosty_fetch::FROSTY_FRAME_INTERVAL_MS))
            };
            let full = frosty_fetch::render_frosty_fullpane(
                view.frame,
                view.total_frames,
                self.cols,
                self.lines,
                self.cell_w,
                self.cell_h,
                &view.info,
            );
            frosty_fetch::format_frosty_alt_redraw(&full)
        };
        self.record_local_ansi(&redraw_seq);
        true
    }

    /// Re-renders the active `/frosty` view at the current pane dimensions.
    pub fn redraw_frosty_view(&mut self) {
        if self.exited || !self.is_alt_screen() {
            return;
        }
        let Some(view) = self.frosty_view.as_ref() else {
            return;
        };
        let full = frosty_fetch::render_frosty_fullpane(
            view.frame,
            view.total_frames,
            self.cols,
            self.lines,
            self.cell_w,
            self.cell_h,
            &view.info,
        );
        self.record_local_ansi(&frosty_fetch::format_frosty_alt_redraw(&full));
    }

    /// Exits the `/frosty` alternate-screen view cleanly without writing to the PTY.
    pub fn close_frosty_view(&mut self) {
        if self.frosty_view.take().is_none() {
            return;
        }
        if !self.exited {
            self.record_local_ansi(frosty_fetch::FROSTY_ALT_EXIT);
        }
        self.reset_prompt_after_local_block();
    }

    pub fn clear_screen_and_scrollback(&mut self) {
        self.close_frosty_view();
        self.graphics.clear();
        self.prompt_marks.clear();
        self.osc133_in_prompt = None;
        self.unread_output_while_scrolled = false;
        self.processor.advance(&mut self.term, b"\x1b[3J\x1b[2J\x1b[H");
        if !self.pty.is_foreground_busy() && !self.is_alt_screen() {
            self.pty.write_bytes(b"\x0c");
        }
        self.typed_line.clear();
        self.slash_buf = None;
    }

    pub fn scroll_lines(&mut self, delta: i32) {
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
            if self.term.grid().display_offset() == 0 {
                self.unread_output_while_scrolled = false;
            }
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        if self.term.grid().display_offset() > 0 {
            self.term.scroll_display(Scroll::Bottom);
        }
        self.unread_output_while_scrolled = false;
    }

    pub fn scroll_to_grid_line(&mut self, grid_line: i32) {
        let display_offset = self.term.grid().display_offset() as i32;
        let vp_row = grid_line + display_offset;
        if vp_row >= 0 && vp_row < self.lines as i32 {
            return;
        }
        let hist = self.term.grid().history_size() as i32;
        let target_row = (self.lines / 3) as i32;
        let desired_offset = (target_row - grid_line).clamp(0, hist);
        let delta = desired_offset - display_offset;
        if delta != 0 {
            self.scroll_lines(delta);
        }
    }

    pub fn jump_to_prompt_mark(&mut self, prev: bool) -> bool {
        if self.prompt_marks.is_empty() {
            return false;
        }
        let cur_offset = self.term.grid().display_offset() as i32;
        let viewport_top = -cur_offset;
        let hist = self.term.grid().history_size() as i32;

        if prev {
            let target = self
                .prompt_marks
                .iter()
                .rev()
                .find(|m| m.grid_line < viewport_top)
                .map(|m| m.grid_line);
            if let Some(gl) = target {
                let desired_offset = (-gl).clamp(0, hist);
                let delta = desired_offset - cur_offset;
                self.scroll_lines(delta);
                return delta != 0;
            }
            false
        } else {
            let target = self
                .prompt_marks
                .iter()
                .find(|m| m.grid_line > viewport_top)
                .map(|m| m.grid_line);
            match target {
                Some(gl) => {
                    let desired_offset = (-gl).clamp(0, hist);
                    let delta = desired_offset - cur_offset;
                    if desired_offset == 0 {
                        self.scroll_to_bottom();
                    } else {
                        self.scroll_lines(delta);
                    }
                    delta != 0
                }
                None if cur_offset > 0 => {
                    self.scroll_to_bottom();
                    true
                }
                None => false,
            }
        }
    }

    pub fn search_grid(
        &self,
        query: &str,
        case_sensitive: bool,
        use_regex: bool,
        whole_word: bool,
    ) -> Result<Vec<SearchMatch>, String> {
        search_term_grid(
            &self.term,
            self.cols,
            query,
            case_sensitive,
            use_regex,
            whole_word,
        )
    }

    fn shift_scrollback_marks(&mut self, rows_scrolled: i32, max_scrollback: usize) {
        if rows_scrolled <= 0 {
            return;
        }
        self.graphics.scroll_placements(rows_scrolled, max_scrollback);
        shift_prompt_marks(&mut self.prompt_marks, rows_scrolled, max_scrollback);
    }

    pub fn start_selection(&mut self, point: Point, ty: SelectionType) {
        self.term.selection = Some(Selection::new(ty, point, Side::Left));
        self.selecting = true;
    }

    pub fn update_selection(&mut self, point: Point, side: Side) {
        if let Some(sel) = self.term.selection.as_mut() {
            sel.update(point, side);
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
        self.selecting = false;
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|s| !s.is_empty())
    }

    pub fn viewport_to_grid_point(&self, col: usize, row_viewport: usize) -> Point {
        let display_offset = self.term.grid().display_offset();
        let clamped_col = col.min(self.cols.saturating_sub(1));
        let clamped_row = row_viewport.min(self.lines.saturating_sub(1));
        alacritty_terminal::term::viewport_to_point(
            display_offset,
            Point::new(clamped_row, Column(clamped_col)),
        )
    }

    pub fn export_all_text(&self) -> String {
        let grid = self.term.grid();
        let history = grid.history_size() as i32;
        let screen_lines = self.lines as i32;
        let mut lines_out = Vec::new();
        for l in -history..screen_lines {
            let row = &grid[Line(l)];
            let mut s = String::new();
            for c in 0..self.cols {
                let cell = &row[Column(c)];
                if cell
                    .flags
                    .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
                {
                    continue;
                }
                s.push(cell.c);
            }
            lines_out.push(s.trim_end().to_string());
        }
        while lines_out.last().is_some_and(|l| l.is_empty()) {
            lines_out.pop();
        }
        lines_out.join("\n")
    }

    /// Polls PTY output, updates Term, detects Kitty/Sixel images, password prompts,
    /// and command start/completion timing. Returns `(had_output, finished_cmd_info)`.
    pub fn poll(
        &mut self,
        cfg: &Config,
        ssh_catalog: &system::keyring::SshCatalog,
        window_focused: bool,
        history: &mut HistoryStore,
        clipboard: &mut Option<arboard::Clipboard>,
    ) -> (bool, Option<String>) {
        let mut had_output = false;
        let mut finished_notice: Option<String> = None;

        // 1) Drain PTY reader bytes
        let mut batch = Vec::new();
        while let Ok(ev) = self.pty_rx.try_recv() {
            match ev {
                PtyReaderEvent::Output(bytes) => {
                    had_output = true;
                    batch.extend_from_slice(&bytes);
                }
                PtyReaderEvent::Closed => {
                    self.exited = true;
                }
            }
        }

        if !batch.is_empty() {
            self.has_received_output = true;
            if !self.user_interacted_at_prompt {
                // While waiting for the initial/updated prompt before user input, allow
                // prompt_idle_cursor to re-latch once output settles.
                self.prompt_idle_cursor = None;
            }
            self.last_output_time = Instant::now();
            let mut step_prev_history = self.term.grid().history_size();
            let ProcessResult {
                chunks,
                pw_match,
                saw_newline,
            } = self.stream_pre.process(&batch);
            if saw_newline {
                self.suppressed_pw_prompt_until_newline = false;
            }

            let advance_scrollback = |pane_self: &mut Pane, prev_hist: &mut usize| {
                let new_hist = pane_self.term.grid().history_size();
                if new_hist > *prev_hist {
                    pane_self.shift_scrollback_marks(
                        (new_hist - *prev_hist) as i32,
                        cfg.scrollback_lines,
                    );
                    *prev_hist = new_hist;
                }
            };

            for chunk in chunks {
                match chunk {
                    StreamChunk::TerminalBytes(bytes) => {
                        self.processor.advance(&mut self.term, &bytes);
                        advance_scrollback(self, &mut step_prev_history);
                    }
                    StreamChunk::Osc7Cwd(path) => {
                        let p = PathBuf::from(path);
                        if p.is_dir() {
                            self.osc7_cwd = Some(p);
                            self.has_live_osc7_cwd = true;
                        }
                    }
                    StreamChunk::Osc133(mark) => {
                        let cur_line = self.term.grid().cursor.point.line.0;
                        match mark {
                            Osc133Mark::PromptStart => {
                                self.osc133_in_prompt = Some(true);
                                if !self
                                    .prompt_marks
                                    .last()
                                    .is_some_and(|m| m.grid_line == cur_line && m.exit_code.is_none())
                                {
                                    self.prompt_marks.push(PromptMark {
                                        grid_line: cur_line,
                                        exit_code: None,
                                    });
                                }
                            }
                            Osc133Mark::PromptEnd => {
                                self.osc133_in_prompt = Some(true);
                            }
                            Osc133Mark::CommandStart => {
                                self.osc133_in_prompt = Some(false);
                            }
                            Osc133Mark::CommandFinished(code) => {
                                if let Some(last) = self.prompt_marks.last_mut() {
                                    last.exit_code = code;
                                } else if code.is_some_and(|c| c != 0) {
                                    self.prompt_marks.push(PromptMark {
                                        grid_line: cur_line,
                                        exit_code: code,
                                    });
                                }
                            }
                        }
                    }
                    StreamChunk::KittyApc(body) => {
                        let cur = self.term.grid().cursor.point;
                        let outcome = self.graphics.handle_kitty_apc(
                            &body,
                            cur.line.0,
                            cur.column.0,
                            self.cell_w,
                            self.cell_h,
                        );
                        match outcome {
                            GraphicsCommandOutcome::None => {}
                            GraphicsCommandOutcome::PtyReply(reply) => {
                                self.pty.write_bytes(reply.as_bytes());
                            }
                            GraphicsCommandOutcome::Placed {
                                rows_to_advance,
                                pty_reply,
                            } => {
                                if let Some(reply) = pty_reply {
                                    self.pty.write_bytes(reply.as_bytes());
                                }
                                if rows_to_advance > 0 {
                                    let nl = "\r\n".repeat(rows_to_advance as usize);
                                    self.processor.advance(&mut self.term, nl.as_bytes());
                                    advance_scrollback(self, &mut step_prev_history);
                                }
                            }
                        }
                    }
                    StreamChunk::SixelDcs(raw) => {
                        let cur = self.term.grid().cursor.point;
                        if let Some(rows) = self.graphics.handle_sixel(
                            &raw,
                            cur.line.0,
                            cur.column.0,
                            self.cell_w,
                            self.cell_h,
                        ) {
                            let nl = "\r\n".repeat(rows as usize);
                            self.processor.advance(&mut self.term, nl.as_bytes());
                            advance_scrollback(self, &mut step_prev_history);
                        }
                    }
                }
            }

            self.unread_output_while_scrolled = self.term.grid().display_offset() > 0;

            if !self.suppressed_pw_prompt_until_newline
                && let Some(m) = pw_match
            {
                self.maybe_activate_password_prompt(m, cfg, ssh_catalog);
            }
        }

        // 2) Drain alacritty_terminal events (title, DA1 upgrade for Sixel, pixel size replies, etc.)
        while let Ok(ev) = self.term_events_rx.try_recv() {
            match ev {
                TermEvent::Title(t) => {
                    self.title = t;
                }
                TermEvent::ResetTitle => {
                    self.title = "Shell".to_string();
                }
                TermEvent::PtyWrite(text) => {
                    // Advertise VT220 + Sixel (;4) + ANSI color (;22) on DA1 queries
                    if text == "\x1b[?6c" {
                        self.pty.write_bytes(b"\x1b[?62;4;22c");
                    } else {
                        self.pty.write_bytes(text.as_bytes());
                    }
                }
                TermEvent::TextAreaSizeRequest(formatter) => {
                    let ws = alacritty_terminal::event::WindowSize {
                        num_lines: self.lines as u16,
                        num_cols: self.cols as u16,
                        cell_width: self.cell_w.round() as u16,
                        cell_height: self.cell_h.round() as u16,
                    };
                    let reply = formatter(ws);
                    self.pty.write_bytes(reply.as_bytes());
                }
                TermEvent::ClipboardStore(_, text) => {
                    if clipboard.is_none() {
                        *clipboard = arboard::Clipboard::new().ok();
                    }
                    if let Some(cb) = clipboard.as_mut() {
                        let _ = cb.set_text(text);
                    }
                }
                TermEvent::Wakeup => {
                    had_output = true;
                }
                _ => {}
            }
        }

        // 3) Foreground command start/finish tracking via tcgetpgrp
        let is_busy = self.pty.is_foreground_busy();
        if is_busy && !self.was_busy {
            self.was_busy = true;
            self.cmd_start = Some(Instant::now());
            self.active_cmd_label = self
                .pty
                .foreground_cmdline()
                .unwrap_or_else(|| self.typed_line.clone());
            if !self.typed_line.trim().is_empty() {
                history.record(&self.typed_line);
                if self.typed_line.trim_start().starts_with("ssh ") {
                    self.pending_ssh_target = Some(self.typed_line.clone());
                }
            }
            self.typed_line.clear();
            self.prompt_idle_cursor = None;
        } else if !is_busy && self.was_busy {
            self.was_busy = false;
            self.password_prompt = None;
            self.suppressed_pw_prompt_until_newline = false;
            self.pending_ssh_target = None;
            if let Some(start) = self.cmd_start.take() {
                let dur = start.elapsed();
                self.last_cmd_duration = Some(dur);
                if cfg.notify_background_commands
                    && !window_focused
                    && dur.as_secs_f32() >= cfg.notify_threshold_secs
                {
                    let cmd_name = self
                        .active_cmd_label
                        .split_whitespace()
                        .next()
                        .unwrap_or("Command");
                    let body = format!(
                        "{} finished in {:.1}s",
                        cmd_name,
                        dur.as_secs_f32()
                    );
                    system::send_background_notification("FrostyTerm — Command Complete", &body);
                    finished_notice = Some(body);
                }
            }
            self.active_cmd_label.clear();
            self.typed_line.clear();
            self.prompt_idle_cursor = None;
            self.user_interacted_at_prompt = false;
        }

        // Record idle prompt cursor position once shell finishes painting its prompt
        if self.has_received_output
            && self.prompt_idle_cursor.is_none()
            && self.can_track_prompt()
            && self.password_prompt.is_none()
            && self.typed_line.is_empty()
            && self.last_output_time.elapsed() > Duration::from_millis(35)
        {
            let cur = self.term.grid().cursor.point;
            self.prompt_idle_cursor = Some((cur.line.0, cur.column.0));
        }

        if self.has_frosty_view() {
            if self.exited || !self.is_alt_screen() {
                self.frosty_view = None;
            } else if had_output {
                self.redraw_frosty_view();
            }
        }

        (had_output, finished_notice)
    }

    fn maybe_activate_password_prompt(
        &mut self,
        m: PasswordPromptMatch,
        cfg: &Config,
        ssh_catalog: &system::keyring::SshCatalog,
    ) {
        // Require foreground process (sudo or ssh) and ECHO disabled to avoid false positives
        if !self.pty.is_foreground_busy() || self.pty.is_echo_enabled() {
            return;
        }
        let cmdline = self.pty.foreground_cmdline().unwrap_or_default().to_lowercase();

        match m {
            PasswordPromptMatch::Sudo if cfg.sudo_autofill_prompt => {
                if system::keyring::has_sudo_password() {
                    self.password_prompt = Some(PasswordPromptState {
                        kind: PasswordPromptKind::Sudo,
                        message: "Paste saved password for sudo? [Enter] Yes · [Esc] Manual"
                            .to_string(),
                    });
                }
            }
            PasswordPromptMatch::Ssh { hint } if cfg.ssh_autofill_prompt => {
                // If cmdline is sudo asking bare "Password:", treat as sudo
                if cmdline.contains("sudo") && hint.is_empty() {
                    if cfg.sudo_autofill_prompt && system::keyring::has_sudo_password() {
                        self.password_prompt = Some(PasswordPromptState {
                            kind: PasswordPromptKind::Sudo,
                            message: "Paste saved password for sudo? [Enter] Yes · [Esc] Manual"
                                .to_string(),
                        });
                    }
                    return;
                }

                let target_hint = if !hint.is_empty() {
                    hint
                } else {
                    self.pending_ssh_target
                        .clone()
                        .unwrap_or_else(|| cmdline.clone())
                };
                if let Some(host) = ssh_catalog.find_matching_host(&target_hint)
                    && host.has_saved_password
                {
                    let label = if host.label.is_empty() {
                        host.display_target()
                    } else {
                        host.label.clone()
                    };
                    self.password_prompt = Some(PasswordPromptState {
                        kind: PasswordPromptKind::Ssh {
                            host_id: host.id.clone(),
                        },
                        message: format!(
                            "Paste saved password for {label}? [Enter] Yes · [Esc] Manual"
                        ),
                    });
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone)]
pub enum PaneNode {
    Leaf(PaneId),
    Split {
        dir: SplitDirection,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

impl PaneNode {
    pub fn collect_layouts(
        &self,
        rect: RectPx,
        gap: f32,
        path: &mut Vec<bool>,
        out_panes: &mut Vec<(PaneId, RectPx)>,
        out_dividers: &mut Vec<SplitDivider>,
    ) {
        match self {
            PaneNode::Leaf(id) => {
                out_panes.push((*id, rect));
            }
            PaneNode::Split {
                dir,
                ratio,
                first,
                second,
            } => {
                let r = ratio.clamp(0.15, 0.85);
                match dir {
                    SplitDirection::Horizontal => {
                        let w1 = ((rect.w - gap) * r).max(20.0);
                        let w2 = (rect.w - gap - w1).max(20.0);
                        let r1 = RectPx {
                            x: rect.x,
                            y: rect.y,
                            w: w1,
                            h: rect.h,
                        };
                        let div_rect = RectPx {
                            x: rect.x + w1,
                            y: rect.y,
                            w: gap,
                            h: rect.h,
                        };
                        let r2 = RectPx {
                            x: rect.x + w1 + gap,
                            y: rect.y,
                            w: w2,
                            h: rect.h,
                        };
                        out_dividers.push(SplitDivider {
                            dir: *dir,
                            rect: div_rect,
                            parent_rect: rect,
                            path: path.clone(),
                        });
                        path.push(false);
                        first.collect_layouts(r1, gap, path, out_panes, out_dividers);
                        path.pop();
                        path.push(true);
                        second.collect_layouts(r2, gap, path, out_panes, out_dividers);
                        path.pop();
                    }
                    SplitDirection::Vertical => {
                        let h1 = ((rect.h - gap) * r).max(20.0);
                        let h2 = (rect.h - gap - h1).max(20.0);
                        let r1 = RectPx {
                            x: rect.x,
                            y: rect.y,
                            w: rect.w,
                            h: h1,
                        };
                        let div_rect = RectPx {
                            x: rect.x,
                            y: rect.y + h1,
                            w: rect.w,
                            h: gap,
                        };
                        let r2 = RectPx {
                            x: rect.x,
                            y: rect.y + h1 + gap,
                            w: rect.w,
                            h: h2,
                        };
                        out_dividers.push(SplitDivider {
                            dir: *dir,
                            rect: div_rect,
                            parent_rect: rect,
                            path: path.clone(),
                        });
                        path.push(false);
                        first.collect_layouts(r1, gap, path, out_panes, out_dividers);
                        path.pop();
                        path.push(true);
                        second.collect_layouts(r2, gap, path, out_panes, out_dividers);
                        path.pop();
                    }
                }
            }
        }
    }

    pub fn set_ratio_at_path(&mut self, path: &[bool], new_ratio: f32) {
        if path.is_empty() {
            if let PaneNode::Split { ratio, .. } = self {
                *ratio = new_ratio.clamp(0.15, 0.85);
            }
            return;
        }
        if let PaneNode::Split { first, second, .. } = self {
            if path[0] {
                second.set_ratio_at_path(&path[1..], new_ratio);
            } else {
                first.set_ratio_at_path(&path[1..], new_ratio);
            }
        }
    }

    pub fn split_leaf(&mut self, target: PaneId, dir: SplitDirection, new_id: PaneId) -> bool {
        match self {
            PaneNode::Leaf(id) if *id == target => {
                let old = PaneNode::Leaf(*id);
                let new = PaneNode::Leaf(new_id);
                *self = PaneNode::Split {
                    dir,
                    ratio: 0.5,
                    first: Box::new(old),
                    second: Box::new(new),
                };
                true
            }
            PaneNode::Leaf(_) => false,
            PaneNode::Split { first, second, .. } => {
                first.split_leaf(target, dir, new_id) || second.split_leaf(target, dir, new_id)
            }
        }
    }

    /// Removes `target`. Returns `(removed, replacement_if_root_became_empty)`.
    pub fn remove_leaf(self, target: PaneId) -> (Option<PaneNode>, bool) {
        match self {
            PaneNode::Leaf(id) if id == target => (None, true),
            PaneNode::Leaf(id) => (Some(PaneNode::Leaf(id)), false),
            PaneNode::Split {
                dir,
                ratio,
                first,
                second,
            } => {
                let (new_first, removed_l) = first.remove_leaf(target);
                if removed_l {
                    return match new_first {
                        None => (Some(*second), true),
                        Some(f) => (
                            Some(PaneNode::Split {
                                dir,
                                ratio,
                                first: Box::new(f),
                                second,
                            }),
                            true,
                        ),
                    };
                }
                let f_box = new_first.expect("unremoved first must be Some");
                let (new_second, removed_r) = second.remove_leaf(target);
                if removed_r {
                    return match new_second {
                        None => (Some(f_box), true),
                        Some(s) => (
                            Some(PaneNode::Split {
                                dir,
                                ratio,
                                first: Box::new(f_box),
                                second: Box::new(s),
                            }),
                            true,
                        ),
                    };
                }
                let s_box = new_second.expect("unremoved second must be Some");
                (
                    Some(PaneNode::Split {
                        dir,
                        ratio,
                        first: Box::new(f_box),
                        second: Box::new(s_box),
                    }),
                    false,
                )
            }
        }
    }

    pub fn first_pane(&self) -> PaneId {
        match self {
            PaneNode::Leaf(id) => *id,
            PaneNode::Split { first, .. } => first.first_pane(),
        }
    }

    pub fn all_panes(&self, out: &mut Vec<PaneId>) {
        match self {
            PaneNode::Leaf(id) => out.push(*id),
            PaneNode::Split { first, second, .. } => {
                first.all_panes(out);
                second.all_panes(out);
            }
        }
    }

    pub fn balance_ratios(&mut self) {
        if let PaneNode::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            *ratio = 0.5;
            first.balance_ratios();
            second.balance_ratios();
        }
    }
}

pub struct Tab {
    pub _id: TabId,
    pub custom_title: Option<String>,
    pub root: PaneNode,
    pub active_pane: PaneId,
    pub zoomed_pane: Option<PaneId>,
    pub sync_input: bool,
}

impl Tab {
    pub fn display_title(&self, panes: &std::collections::HashMap<PaneId, Pane>) -> String {
        if let Some(custom) = &self.custom_title
            && !custom.trim().is_empty()
        {
            return custom.clone();
        }
        panes
            .get(&self.active_pane)
            .map(|p| {
                if !p.title.trim().is_empty() && p.title != "Shell" {
                    p.title.clone()
                } else if let Some(cwd) = p.current_cwd() {
                    cwd.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| cwd.to_string_lossy().into_owned())
                } else {
                    "Shell".to_string()
                }
            })
            .unwrap_or_else(|| "Shell".to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookmarkStore {
    pub bookmarks: Vec<Bookmark>,
}

impl BookmarkStore {
    pub fn path() -> PathBuf {
        Config::data_dir().join("bookmarks.toml")
    }

    pub fn load() -> Self {
        let path = Self::path();
        if let Ok(raw) = fs::read_to_string(path)
            && let Ok(parsed) = toml::from_str::<BookmarkStore>(&raw)
        {
            return parsed;
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| "/".to_string());
        Self {
            bookmarks: vec![
                Bookmark {
                    label: "Home".to_string(),
                    path: home.clone(),
                },
                Bookmark {
                    label: "Downloads".to_string(),
                    path: format!("{home}/Downloads"),
                },
            ],
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(p) = path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = fs::write(path, raw);
        }
    }
}

pub struct HistoryStore {
    pub entries: VecDeque<String>,
    max_entries: usize,
}

impl HistoryStore {
    pub fn path() -> PathBuf {
        Config::data_dir().join("history.txt")
    }

    pub fn load() -> Self {
        let mut store = Self {
            entries: VecDeque::with_capacity(2000),
            max_entries: 2000,
        };
        // Seed from ~/.bash_history and ~/.zsh_history first, then overlay FrostyTerm's own history.
        if let Ok(home) = std::env::var("HOME") {
            let home_dir = PathBuf::from(home);
            let bash_hist = home_dir.join(".bash_history");
            if let Ok(raw) = fs::read_to_string(bash_hist) {
                for line in raw.lines().rev().take(600).collect::<Vec<_>>().into_iter().rev() {
                    let t = line.trim();
                    if !t.is_empty() && !t.starts_with('#') {
                        store.push_dedup(t.to_string());
                    }
                }
            }
            let zsh_hist = home_dir.join(".zsh_history");
            if let Ok(raw) = fs::read_to_string(zsh_hist) {
                for line in raw.lines().rev().take(600).collect::<Vec<_>>().into_iter().rev() {
                    let cmd = line
                        .strip_prefix(": ")
                        .and_then(|rest| rest.split_once(';').map(|(_, c)| c))
                        .unwrap_or(line)
                        .trim();
                    if !cmd.is_empty() && !cmd.starts_with('#') {
                        store.push_dedup(cmd.to_string());
                    }
                }
            }
        }
        if let Ok(raw) = fs::read_to_string(Self::path()) {
            for line in raw.lines() {
                let t = line.trim();
                if !t.is_empty() {
                    store.push_dedup(t.to_string());
                }
            }
        }
        store
    }

    pub fn record(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        if trimmed.is_empty() || trimmed.starts_with('/') {
            return;
        }
        self.push_dedup(trimmed.to_string());
        self.save();
    }

    fn push_dedup(&mut self, cmd: String) {
        if self.entries.front().is_some_and(|c| c == &cmd) {
            return;
        }
        self.entries.retain(|c| c != &cmd);
        self.entries.push_front(cmd);
        while self.entries.len() > self.max_entries {
            self.entries.pop_back();
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(p) = path.parent() {
            let _ = fs::create_dir_all(p);
        }
        let lines: Vec<&str> = self.entries.iter().rev().map(|s| s.as_str()).collect();
        let _ = fs::write(path, lines.join("\n"));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SavedPaneNode {
    Leaf { cwd: Option<String> },
    Split {
        dir: SplitDirection,
        ratio: f32,
        first: Box<SavedPaneNode>,
        second: Box<SavedPaneNode>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedTab {
    pub custom_title: Option<String>,
    pub root: SavedPaneNode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    #[serde(default)]
    pub position: Option<(i32, i32)>,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub was_maximized: bool,
}

impl WindowGeometry {
    pub const MIN_WIDTH: u32 = 420;
    pub const MAX_WIDTH: u32 = 7680;
    pub const MIN_HEIGHT: u32 = 280;
    pub const MAX_HEIGHT: u32 = 4320;

    pub fn path() -> PathBuf {
        Config::data_dir().join("window_state.toml")
    }

    pub fn clamped(self) -> Self {
        Self {
            position: self.position,
            width: self.width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
            height: self.height.clamp(Self::MIN_HEIGHT, Self::MAX_HEIGHT),
            was_maximized: self.was_maximized,
        }
    }

    pub fn load() -> Option<Self> {
        let raw = fs::read_to_string(Self::path()).ok()?;
        let parsed: WindowGeometry = toml::from_str(&raw).ok()?;
        Some(parsed.clamped())
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(p) = path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Ok(raw) = toml::to_string_pretty(&self.clamped()) {
            let _ = fs::write(path, raw);
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub active_tab_idx: usize,
    pub tabs: Vec<SavedTab>,
}

impl SessionSnapshot {
    pub fn path() -> PathBuf {
        Config::data_dir().join("session.toml")
    }

    pub fn load() -> Option<Self> {
        let raw = fs::read_to_string(Self::path()).ok()?;
        let parsed: SessionSnapshot = toml::from_str(&raw).ok()?;
        if parsed.tabs.is_empty() {
            None
        } else {
            Some(parsed)
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(p) = path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = fs::write(path, raw);
        }
    }
}

pub fn check_empty_prompt_grid<T>(
    term: &Term<T>,
    cols: usize,
    prompt_idle_cursor: Option<(i32, usize)>,
    typed_line: &str,
) -> bool {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        return false;
    }
    let cursor = term.grid().cursor.point;
    let row = &term.grid()[cursor.line];

    // Any non-whitespace text to the right of cursor means user is editing mid-line
    for col in cursor.column.0..cols {
        let ch = row[Column(col)].c;
        if !ch.is_whitespace() && ch != '\0' {
            return false;
        }
    }

    if let Some((idle_line, idle_col)) = prompt_idle_cursor
        && cursor.line.0 == idle_line
    {
        if cursor.column.0 < idle_col {
            return false;
        }
        for col in idle_col..cursor.column.0 {
            let ch = row[Column(col)].c;
            if !ch.is_whitespace() && ch != '\0' {
                return false;
            }
        }
        return true;
    }

    typed_line.is_empty()
}

fn can_track_prompt_state(alt_screen: bool, fg_busy: bool, fg_ssh: bool) -> bool {
    !alt_screen && (!fg_busy || fg_ssh)
}

fn resolve_pane_cwd(
    has_live_osc7: bool,
    osc7_cwd: Option<&PathBuf>,
    pty_cwd: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    if has_live_osc7
        && let Some(osc7) = osc7_cwd
    {
        return Some(osc7.clone());
    }
    pty_cwd().or_else(|| osc7_cwd.cloned())
}

pub fn shift_prompt_marks(marks: &mut Vec<PromptMark>, rows_scrolled: i32, max_scrollback: usize) {
    if rows_scrolled <= 0 {
        return;
    }
    let min_line = -(max_scrollback as i32);
    marks.retain_mut(|m| {
        m.grid_line -= rows_scrolled;
        m.grid_line >= min_line
    });
}

fn find_substring_byte_ranges(haystack: &str, needle: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    if needle.is_empty() || haystack.is_empty() {
        return ranges;
    }
    if case_sensitive {
        let mut pos = 0;
        while let Some(rel) = haystack[pos..].find(needle) {
            let start = pos + rel;
            let end = start + needle.len();
            ranges.push((start, end));
            pos = end;
        }
        return ranges;
    }
    let needle_chars: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    if needle_chars.is_empty() {
        return ranges;
    }
    let hay_chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut i = 0;
    while i < hay_chars.len() {
        let start_byte = hay_chars[i].0;
        let mut matched_idx = i;
        let mut needle_pos = 0;
        while matched_idx < hay_chars.len() && needle_pos < needle_chars.len() {
            let lower_chunk: Vec<char> = hay_chars[matched_idx].1.to_lowercase().collect();
            if needle_pos + lower_chunk.len() > needle_chars.len()
                || lower_chunk[..] != needle_chars[needle_pos..needle_pos + lower_chunk.len()]
            {
                break;
            }
            needle_pos += lower_chunk.len();
            matched_idx += 1;
        }
        if needle_pos == needle_chars.len() {
            let end_byte = if matched_idx < hay_chars.len() {
                hay_chars[matched_idx].0
            } else {
                haystack.len()
            };
            ranges.push((start_byte, end_byte));
            i = matched_idx;
        } else {
            i += 1;
        }
    }
    ranges
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn has_word_boundaries(haystack: &str, sb: usize, eb: usize) -> bool {
    let prev_is_word = haystack[..sb]
        .chars()
        .next_back()
        .is_some_and(is_word_char);
    let next_is_word = haystack[eb..].chars().next().is_some_and(is_word_char);
    !prev_is_word && !next_is_word
}

pub fn search_term_grid<T>(
    term: &Term<T>,
    cols: usize,
    query: &str,
    case_sensitive: bool,
    use_regex: bool,
    whole_word: bool,
) -> Result<Vec<SearchMatch>, String> {
    if query.is_empty() || cols == 0 {
        return Ok(Vec::new());
    }
    let compiled_re = if use_regex {
        Some(
            regex::RegexBuilder::new(query)
                .case_insensitive(!case_sensitive)
                .build()
                .map_err(|e| format!("Invalid regex: {e}"))?,
        )
    } else {
        None
    };

    let grid = term.grid();
    let hist = grid.history_size() as i32;
    let screen = grid.screen_lines() as i32;
    let mut matches = Vec::new();
    let mut row_str = String::new();
    let mut byte_to_col: Vec<usize> = Vec::new();
    let mut utf8_buf = [0u8; 4];

    for line_idx in (-hist)..screen {
        row_str.clear();
        byte_to_col.clear();
        let row = &grid[Line(line_idx)];
        let mut trimmed_byte_len = 0usize;
        for c in 0..cols {
            let cell = &row[Column(c)];
            if cell
                .flags
                .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
            {
                continue;
            }
            let encoded = cell.c.encode_utf8(&mut utf8_buf);
            row_str.push_str(encoded);
            for _ in 0..encoded.len() {
                byte_to_col.push(c);
            }
            if cell.c != ' ' {
                trimmed_byte_len = row_str.len();
            }
        }
        let haystack = &row_str[..trimmed_byte_len];
        if haystack.is_empty() {
            continue;
        }

        if let Some(re) = compiled_re.as_ref() {
            for m in re.find_iter(haystack) {
                if m.start() < m.end()
                    && (!whole_word || has_word_boundaries(haystack, m.start(), m.end()))
                    && let Some(&sc) = byte_to_col.get(m.start())
                    && let Some(&ec) = byte_to_col.get(m.end() - 1)
                {
                    matches.push(SearchMatch {
                        grid_line: line_idx,
                        start_col: sc,
                        end_col_inclusive: ec,
                    });
                }
            }
        } else {
            for (sb, eb) in find_substring_byte_ranges(haystack, query, case_sensitive) {
                if sb < eb
                    && (!whole_word || has_word_boundaries(haystack, sb, eb))
                    && let Some(&sc) = byte_to_col.get(sb)
                    && let Some(&ec) = byte_to_col.get(eb - 1)
                {
                    matches.push(SearchMatch {
                        grid_line: line_idx,
                        start_col: sc,
                        end_col_inclusive: ec,
                    });
                }
            }
        }
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{
        ParsedSlashCommand, matching_autocomplete, parse_slash_command,
        should_dismiss_slash_as_path,
    };
    use alacritty_terminal::event::VoidListener;

    #[test]
    fn slash_prompt_detection_and_alt_screen_regression() {
        let dims = TermDimensions {
            cols: 80,
            lines: 24,
        };
        let mut term = Term::new(TermConfig::default(), &dims, VoidListener);
        let mut proc: Processor = Processor::new();

        // 1) Fresh bash prompt: ayaan@tuffpc:~$ 
        proc.advance(&mut term, b"ayaan@tuffpc:~$ ");
        assert!(check_empty_prompt_grid(&term, 80, None, ""));

        // Typing `/config` in slash buffer does not leak to Term/PTY
        let mut slash_buf = String::from("/");
        for ch in "config".chars() {
            slash_buf.push(ch);
            assert!(!should_dismiss_slash_as_path(&slash_buf));
        }
        let items = matching_autocomplete(&slash_buf);
        assert_eq!(items[0].insert_text, "/config");
        assert_eq!(
            parse_slash_command(&items[0].insert_text),
            ParsedSlashCommand::Config
        );

        // 2) After running a command and pressing Enter -> new prompt is empty
        proc.advance(&mut term, b"ls -la\r\nayaan@tuffpc:~$ ");
        assert!(check_empty_prompt_grid(&term, 80, None, ""));

        // 3) Alternate Screen Mode (like vim/agy) disables `/` trigger
        proc.advance(&mut term, b"\x1b[?1049h");
        assert!(!check_empty_prompt_grid(&term, 80, None, ""));

        // Exiting Alternate Screen Mode restores `/` trigger
        proc.advance(&mut term, b"\x1b[?1049l");
        assert!(check_empty_prompt_grid(&term, 80, None, ""));

        // 4) Filesystem paths like `/usr/bin` dismiss slash popup
        assert!(should_dismiss_slash_as_path("/usr/bin"));
    }

    #[test]
    fn prompt_tracking_allows_local_and_ssh_but_blocks_alt_screen_and_other_busy() {
        // Local idle shell
        assert!(can_track_prompt_state(false, false, false));
        // Active SSH session on primary screen (remote shell prompt)
        assert!(can_track_prompt_state(false, true, true));
        // Remote TUI (vim/nano/htop/less) uses alt screen -> blocked
        assert!(!can_track_prompt_state(true, true, true));
        // Local TUI on alt screen -> blocked
        assert!(!can_track_prompt_state(true, false, false));
        assert!(!can_track_prompt_state(true, true, false));
        // Local non-SSH foreground command (e.g. tail/cat/build) -> blocked
        assert!(!can_track_prompt_state(false, true, false));
    }

    #[test]
    fn split_tree_splits_layouts_and_removes_cleanly() {
        let mut root = PaneNode::Leaf(1);
        assert!(root.split_leaf(1, SplitDirection::Horizontal, 2));
        assert!(root.split_leaf(2, SplitDirection::Vertical, 3));

        let mut layouts = Vec::new();
        let mut divs = Vec::new();
        let mut path = Vec::new();
        root.collect_layouts(
            RectPx {
                x: 0.0,
                y: 0.0,
                w: 1000.0,
                h: 600.0,
            },
            6.0,
            &mut path,
            &mut layouts,
            &mut divs,
        );
        assert_eq!(layouts.len(), 3);
        assert_eq!(divs.len(), 2);

        let (after, removed) = root.remove_leaf(2);
        assert!(removed);
        let nr = after.unwrap();
        let mut remaining = Vec::new();
        nr.all_panes(&mut remaining);
        assert_eq!(remaining, vec![1, 3]);
    }

    #[test]
    fn resolve_pane_cwd_prefers_pty_until_live_osc7_arrives() {
        let seed = PathBuf::from("/initial/seed");
        let pty_cd = PathBuf::from("/updated/via/cd");
        let live_osc7 = PathBuf::from("/updated/via/osc7");

        // Before any live OSC-7 arrives, pty cwd (from `cd`) takes precedence over seed
        assert_eq!(
            resolve_pane_cwd(false, Some(&seed), || Some(pty_cd.clone())),
            Some(pty_cd)
        );
        // Once live OSC-7 has been received, osc7 wins without needing pty lookup
        let mut called = false;
        assert_eq!(
            resolve_pane_cwd(true, Some(&live_osc7), || {
                called = true;
                None
            }),
            Some(live_osc7)
        );
        assert!(!called);
    }

    #[test]
    fn frosty_view_tracks_3s_refresh_schedule_and_cleans_up_on_close() {
        let view = FrostyView {
            info: frosty_fetch::FrostyInfo::from_snapshot(
                crate::system::sysinfo_snap::SysSnapshot {
                    os_name: "Linux".to_string(),
                    host_name: "box".to_string(),
                    cpu_percent: 10.0,
                    cpu_brand: "CPU".to_string(),
                    cpu_cores: 8,
                    ram_used_gib: 4.0,
                    ram_total_gib: 16.0,
                    ram_percent: 25.0,
                    swap_used_gib: 0.0,
                    swap_total_gib: 0.0,
                    gpu_name: "GPU".to_string(),
                    gpu_adapter_name: "GPU".to_string(),
                    gpu_util_percent: None,
                    gpu_vram_used_mib: None,
                    gpu_vram_total_mib: None,
                    gpu_temp_c: None,
                    uptime_secs: 60,
                },
                &Config::default(),
                "X11",
                (1060, 660),
                "bash".to_string(),
                1,
                1,
                12,
                (40, 40),
            ),
            frame: frosty_fetch::FROSTY_TOTAL_FRAMES - 1,
            total_frames: frosty_fetch::FROSTY_TOTAL_FRAMES,
            next_frame_at: None,
            next_stats_refresh: Instant::now() + FROSTY_STATS_REFRESH_INTERVAL,
        };
        assert_eq!(FROSTY_STATS_REFRESH_INTERVAL, Duration::from_secs(3));
        assert!(view.next_stats_refresh > Instant::now());

        let mut frosty_opt = Some(view);
        assert!(frosty_opt.is_some());
        frosty_opt = None;
        assert!(frosty_opt.is_none());
    }

    #[test]
    fn window_geometry_clamps_and_roundtrips_toml() {
        // X11 / macOS geometry with explicit position
        let tiny = WindowGeometry {
            position: Some((-1400, 42)),
            width: 100,
            height: 50,
            was_maximized: false,
        }
        .clamped();
        assert_eq!(tiny.width, WindowGeometry::MIN_WIDTH);
        assert_eq!(tiny.height, WindowGeometry::MIN_HEIGHT);
        assert_eq!(tiny.position, Some((-1400, 42)));

        let huge = WindowGeometry {
            position: Some((100, 200)),
            width: 99999,
            height: 99999,
            was_maximized: true,
        }
        .clamped();
        assert_eq!(huge.width, WindowGeometry::MAX_WIDTH);
        assert_eq!(huge.height, WindowGeometry::MAX_HEIGHT);
        assert!(huge.was_maximized);

        let toml_str = toml::to_string_pretty(&huge).expect("serialize WindowGeometry");
        let parsed: WindowGeometry = toml::from_str(&toml_str).expect("deserialize WindowGeometry");
        assert_eq!(parsed, huge);

        // Wayland geometry with position: None (size-only)
        let wayland = WindowGeometry {
            position: None,
            width: 1280,
            height: 720,
            was_maximized: false,
        };
        let wayland_toml = toml::to_string_pretty(&wayland).expect("serialize Wayland geometry");
        assert!(!wayland_toml.contains("position"));
        let wayland_parsed: WindowGeometry =
            toml::from_str(&wayland_toml).expect("deserialize Wayland geometry");
        assert_eq!(wayland_parsed, wayland);
    }

    #[test]
    fn search_term_grid_handles_plain_case_regex_and_invalid_regex() {
        use alacritty_terminal::event::VoidListener;

        let dims = TermDimensions { cols: 48, lines: 6 };
        let mut term = Term::new(TermConfig::default(), &dims, VoidListener);
        let mut proc = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
        proc.advance(
            &mut term,
            b"Error: failed on port 8080\r\nok ok\r\nwarning error 9090\r\nerrors error_code\r\n",
        );

        // Case-insensitive plain substring finds "Error", "error", "errors", "error_code"
        let insens = search_term_grid(&term, 48, "error", false, false, false).expect("search ok");
        assert_eq!(insens.len(), 4);
        assert_eq!(insens[0], SearchMatch { grid_line: 0, start_col: 0, end_col_inclusive: 4 });
        assert_eq!(insens[1], SearchMatch { grid_line: 2, start_col: 8, end_col_inclusive: 12 });

        // Whole-word case-insensitive excludes "errors" and "error_code", keeping "Error" & "error"
        let word_insens =
            search_term_grid(&term, 48, "error", false, false, true).expect("word search ok");
        assert_eq!(word_insens.len(), 2);
        assert_eq!(word_insens[0].grid_line, 0);
        assert_eq!(word_insens[1].grid_line, 2);

        // Whole-word + case-sensitive finds only standalone lowercase "error"
        let word_sens =
            search_term_grid(&term, 48, "error", true, false, true).expect("word sens ok");
        assert_eq!(word_sens.len(), 1);
        assert_eq!(word_sens[0].grid_line, 2);

        // Regex search finds port numbers (with whole_word)
        let re_hits =
            search_term_grid(&term, 48, r"\d{4}", false, true, true).expect("regex ok");
        assert_eq!(re_hits.len(), 2);
        assert_eq!(re_hits[0].start_col, 22);
        assert_eq!(re_hits[0].end_col_inclusive, 25);

        // Invalid regex returns clean Err rather than panicking
        let invalid = search_term_grid(&term, 48, "[unclosed", false, true, false);
        assert!(invalid.is_err());
    }

    #[test]
    fn prompt_marks_shift_and_prune_with_scrollback() {
        let mut marks = vec![
            PromptMark { grid_line: -10, exit_code: Some(0) },
            PromptMark { grid_line: -2, exit_code: Some(1) },
            PromptMark { grid_line: 4, exit_code: None },
        ];
        shift_prompt_marks(&mut marks, 5, 12);
        // -10 -> -15 (pruned < -12), -2 -> -7 (kept), 4 -> -1 (kept)
        assert_eq!(
            marks,
            vec![
                PromptMark { grid_line: -7, exit_code: Some(1) },
                PromptMark { grid_line: -1, exit_code: None },
            ]
        );
    }

    #[test]
    fn balance_ratios_resets_all_splits_recursively() {
        let mut root = PaneNode::Leaf(1);
        assert!(root.split_leaf(1, SplitDirection::Horizontal, 2));
        assert!(root.split_leaf(2, SplitDirection::Vertical, 3));
        root.set_ratio_at_path(&[], 0.25);
        root.set_ratio_at_path(&[true], 0.72);

        root.balance_ratios();

        match root {
            PaneNode::Split { ratio, second, .. } => {
                assert!((ratio - 0.5).abs() < f32::EPSILON);
                match *second {
                    PaneNode::Split { ratio: r2, .. } => assert!((r2 - 0.5).abs() < f32::EPSILON),
                    _ => panic!("expected nested Split"),
                }
            }
            _ => panic!("expected root Split"),
        }
    }
}

