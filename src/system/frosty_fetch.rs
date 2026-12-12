use crate::config::{Config, display_version};
use crate::system::sysinfo_snap::SysSnapshot;
use std::fmt::Write as _;
use unicode_width::UnicodeWidthChar;

pub const FROSTY_CARD_LINES: usize = 13;
pub const FROSTY_TOTAL_FRAMES: usize = 24;
pub const FROSTY_FRAME_INTERVAL_MS: u64 = 80;
pub const FROSTY_LEFT_WIDTH: usize = 30;
pub const FROSTY_LOGO_SLOT_COLS: usize = FROSTY_LEFT_WIDTH;
pub const FROSTY_LOGO_SLOT_ROWS: usize = 7;
pub const FROSTY_HINT_TEXT: &str = "Live · 3s  ·  Ctrl+C / Esc / q to exit";
pub const FROSTY_ALT_EXIT: &str = "\x1b[?25h\x1b[?1049l";
const COLUMN_GAP: &str = "   ";
const CARD_HORIZONTAL_MARGIN: usize = 2;
const DIVIDER_DEFAULT_WIDTH: usize = 32;

/// Pixel-snapped destination rectangle for the `/frosty` PNG logo inside a pane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrostyLogoRect {
    pub x: f32,
    pub y: f32,
    pub w: u32,
    pub h: u32,
}

/// Base 13x30 artwork: 7-row reserved transparent PNG logo slot (rows 0..=6), 1-row gap (row 7),
/// and 5-row geometric `FROSTY` block lettering (rows 8..=12).
const LEFT_ART_ROWS: [&str; FROSTY_CARD_LINES] = [
    "                              ",
    "                              ",
    "                              ",
    "                              ",
    "                              ",
    "                              ",
    "                              ",
    "                              ",
    "████ ███▖ ▗██▖ ▗███ ████ █  █ ",
    "█    █  █ █  █ █     ▐▌  ▝▙▟▘ ",
    "███  ███▘ █  █ ▝██▖  ▐▌   ▐▌  ",
    "█    █ ▚  █  █    █  ▐▌   ▐▌  ",
    "█    █  █ ▝██▘ ███▘  ▐▌   ▐▌  ",
];

/// Snapshot of system metrics and active FrostyTerm session state rendered by `/frosty`.
#[derive(Debug, Clone)]
pub struct FrostyInfo {
    pub version: String,
    pub os_name: String,
    pub host_name: String,
    pub cpu_brand: String,
    pub cpu_cores: usize,
    pub cpu_percent: f32,
    pub ram_used_gib: f64,
    pub ram_total_gib: f64,
    pub gpu_name: String,
    pub gpu_util_percent: Option<f32>,
    pub gpu_vram_used_mib: Option<u64>,
    pub gpu_vram_total_mib: Option<u64>,
    pub gpu_temp_c: Option<f32>,
    pub display_server: String,
    pub window_width: u32,
    pub window_height: u32,
    pub theme_name: String,
    pub opacity_pct: u8,
    pub blur_enabled: bool,
    pub grain_enabled: bool,
    pub font_family: String,
    pub font_size: f32,
    pub shell_name: String,
    pub tab_count: usize,
    pub pane_count: usize,
    pub app_uptime_secs: u64,
    pub is_light: bool,
    pub palette: [[u8; 3]; 16],
    pub chrome_w_px: u32,
    pub chrome_h_px: u32,
}

impl FrostyInfo {
    /// Builds `FrostyInfo` from a live `SysSnapshot`, active `Config`, and window/pane context.
    #[allow(clippy::too_many_arguments)]
    pub fn from_snapshot(
        snap: SysSnapshot,
        cfg: &Config,
        display_server: &str,
        window_size: (u32, u32),
        shell_name: String,
        tab_count: usize,
        pane_count: usize,
        app_uptime_secs: u64,
        chrome_padding_px: (u32, u32),
    ) -> Self {
        Self {
            version: display_version(),
            os_name: snap.os_name,
            host_name: snap.host_name,
            cpu_brand: snap.cpu_brand,
            cpu_cores: snap.cpu_cores,
            cpu_percent: snap.cpu_percent,
            ram_used_gib: snap.ram_used_gib,
            ram_total_gib: snap.ram_total_gib,
            gpu_name: snap.gpu_adapter_name,
            gpu_util_percent: snap.gpu_util_percent,
            gpu_vram_used_mib: snap.gpu_vram_used_mib,
            gpu_vram_total_mib: snap.gpu_vram_total_mib,
            gpu_temp_c: snap.gpu_temp_c,
            display_server: display_server.to_string(),
            window_width: window_size.0,
            window_height: window_size.1,
            theme_name: cfg.theme_name.clone(),
            opacity_pct: (cfg.opacity * 100.0).round().clamp(0.0, 100.0) as u8,
            blur_enabled: is_blur_active_for_display_server(display_server, cfg),
            grain_enabled: cfg.glass_grain,
            font_family: cfg.font_family.clone(),
            font_size: cfg.font_size,
            shell_name,
            tab_count,
            pane_count,
            app_uptime_secs,
            is_light: cfg.is_light_theme(),
            palette: cfg.palette,
            chrome_w_px: chrome_padding_px.0,
            chrome_h_px: chrome_padding_px.1,
        }
    }

    fn build_right_data(&self) -> RightCardData {
        let os_str = if self.host_name.is_empty()
            || self
                .os_name
                .to_lowercase()
                .contains(&self.host_name.to_lowercase())
        {
            self.os_name.clone()
        } else {
            format!("{} · {}", self.os_name, self.host_name)
        };

        let cpu_str = format!(
            "{} ({}c) · {:.0}%",
            compact_cpu_brand(&self.cpu_brand),
            self.cpu_cores,
            self.cpu_percent
        );
        let mem_str = format!("{:.2} / {:.2} GiB", self.ram_used_gib, self.ram_total_gib);
        let gpu_str = format_gpu_telemetry(
            &self.gpu_name,
            self.gpu_util_percent,
            self.gpu_vram_used_mib,
            self.gpu_vram_total_mib,
            self.gpu_temp_c,
        );
        let disp_str = format!(
            "{} · {}×{}",
            self.display_server, self.window_width, self.window_height
        );
        let fx = match (self.blur_enabled, self.grain_enabled) {
            (true, true) => "blur+grain",
            (true, false) => "blur",
            (false, true) => "grain",
            (false, false) => "flat",
        };
        let theme_str = format!("{} · {}% · {}", self.theme_name, self.opacity_pct, fx);
        let size_str = format!("{:.1}", self.font_size);
        let size_clean = size_str.trim_end_matches('0').trim_end_matches('.');
        let font_str = format!("{} · {}pt", self.font_family, size_clean);
        let shell_str = self.shell_name.clone();
        let session_str = format!(
            "{} {} · {} {} · up {}",
            self.tab_count,
            if self.tab_count == 1 { "tab" } else { "tabs" },
            self.pane_count,
            if self.pane_count == 1 { "pane" } else { "panes" },
            format_uptime(self.app_uptime_secs),
        );

        RightCardData {
            header: format!("FrostyTerm v{}", self.version),
            divider_len: DIVIDER_DEFAULT_WIDTH,
            fields: [
                ("OS", os_str),
                ("CPU", cpu_str),
                ("Memory", mem_str),
                ("GPU", gpu_str),
                ("Display", disp_str),
                ("Theme", theme_str),
                ("Font", font_str),
                ("Shell", shell_str),
                ("Session", session_str),
            ],
            swatch_width: 31,
        }
    }

    /// Exact full side-by-side card width (`left_art + gap + longest_right_row`), untruncated.
    pub fn card_width(&self) -> usize {
        FROSTY_LEFT_WIDTH + COLUMN_GAP.len() + self.build_right_data().max_width()
    }

    /// Exact minimum grid dimensions `(min_cols, min_lines)` required to display the centered
    /// `/frosty` card without wrapping or truncation, plus spacing and the bottom exit hint.
    pub fn min_grid_size(&self) -> (usize, usize) {
        let min_cols = (self.card_width() + CARD_HORIZONTAL_MARGIN)
            .max(display_width(FROSTY_HINT_TEXT) + CARD_HORIZONTAL_MARGIN);
        let min_lines = FROSTY_CARD_LINES + 3;
        (min_cols, min_lines)
    }

    /// Computes the pixel-snapped destination rectangle for the `/frosty` PNG logo centered inside
    /// the reserved `30×7` left-column slot, or `None` if the pane is below `min_grid_size()`.
    #[allow(clippy::too_many_arguments)]
    pub fn logo_target_rect(
        &self,
        pane_x: f32,
        pane_y: f32,
        cols: usize,
        lines: usize,
        cell_w: f32,
        cell_h: f32,
        src_w: u32,
        src_h: u32,
    ) -> Option<FrostyLogoRect> {
        let (min_cols, min_lines) = self.min_grid_size();
        if cols < min_cols
            || lines < min_lines
            || cell_w <= 0.0
            || cell_h <= 0.0
            || src_w == 0
            || src_h == 0
        {
            return None;
        }
        let left_margin = cols.saturating_sub(self.card_width()) / 2;
        let usable = lines - 1;
        let top_pad = usable.saturating_sub(FROSTY_CARD_LINES) / 2;

        let slot_x = pane_x + left_margin as f32 * cell_w;
        let slot_y = pane_y + top_pad as f32 * cell_h;
        let slot_w = FROSTY_LOGO_SLOT_COLS as f32 * cell_w;
        let slot_h = FROSTY_LOGO_SLOT_ROWS as f32 * cell_h;

        let aspect = src_w as f32 / src_h as f32;
        let mut draw_w = slot_w;
        let mut draw_h = draw_w / aspect;
        if draw_h > slot_h {
            draw_h = slot_h;
            draw_w = draw_h * aspect;
        }

        let max_w = slot_w.round().max(1.0) as u32;
        let max_h = slot_h.round().max(1.0) as u32;
        let w = (draw_w.round().max(1.0) as u32).min(max_w);
        let h = (draw_h.round().max(1.0) as u32).min(max_h);
        let x = (slot_x + (slot_w - w as f32) * 0.5).round();
        let y = (slot_y + (slot_h - h as f32) * 0.5).round();
        Some(FrostyLogoRect { x, y, w, h })
    }
}

/// Returns true only if the active display server actually supports the enabled blur/glass
/// option in `cfg` (preserving shared `config.toml` values across X11, Wayland, and macOS).
pub fn is_blur_active_for_display_server(display_server: &str, cfg: &Config) -> bool {
    if display_server.eq_ignore_ascii_case("X11") {
        cfg.bg_blur_refraction || cfg.x11_compositor_blur
    } else if display_server.eq_ignore_ascii_case("macOS") {
        cfg.macos_liquid_glass
    } else {
        false
    }
}

/// Computes the pixel-aligned grid origin inside a `/frosty` pane so any sub-cell horizontal or
/// vertical remainder (`pane_w - cols * cell_w`, `pane_h - lines * cell_h`) is split evenly on
/// both sides, keeping the centered text card and PNG logo aligned inside the pane rect.
#[allow(clippy::too_many_arguments)]
pub fn frosty_pane_grid_origin(
    pane_x: f32,
    pane_y: f32,
    pane_w: f32,
    pane_h: f32,
    cols: usize,
    lines: usize,
    cell_w: f32,
    cell_h: f32,
) -> (f32, f32) {
    let rem_x = (pane_w - cols as f32 * cell_w).max(0.0);
    let rem_y = (pane_h - lines as f32 * cell_h).max(0.0);
    (
        (pane_x + rem_x * 0.5).round(),
        (pane_y + rem_y * 0.5).round(),
    )
}

impl FrostyInfo {
    /// Converts `(min_cols, min_lines)` into physical window pixels matching `/resize`.
    pub fn min_window_px(&self, cell_w: f32, cell_h: f32) -> (u32, u32) {
        let (min_cols, min_lines) = self.min_grid_size();
        let cw = cell_w.max(1.0);
        let ch = cell_h.max(1.0);
        let pad_w = self.chrome_w_px as f32;
        let pad_h = self.chrome_h_px as f32;

        let mut w = (min_cols as f32 * cw + pad_w).ceil().max(1.0) as u32;
        while (((w as f32 - pad_w) / cw).floor() as usize) < min_cols {
            w += 1;
        }
        let mut h = (min_lines as f32 * ch + pad_h).ceil().max(1.0) as u32;
        while (((h as f32 - pad_h) / ch).floor() as usize) < min_lines {
            h += 1;
        }
        (w, h)
    }

    /// Formats the standardized `/resize` dimension hint for undersized panes.
    pub fn format_resize_warning(&self, cell_w: f32, cell_h: f32) -> String {
        let (min_cols, min_lines) = self.min_grid_size();
        let (min_w_px, min_h_px) = self.min_window_px(cell_w, cell_h);
        format!(
            "Use /resize to resize the terminal to at least {min_w_px}×{min_h_px} ({min_cols}×{min_lines})"
        )
    }

    /// Formats a contrast-safe inline notice when the pane is too small on `/frosty` launch.
    pub fn render_inline_too_small(&self, cell_w: f32, cell_h: f32) -> String {
        let pal = FrostPalette::for_mode(self.is_light);
        let msg = self.format_resize_warning(cell_w, cell_h);
        format!(
            "\r\n{}\x1b[0m\r\n",
            highlight_resize_warning(&msg, &pal)
        )
    }
}

struct RightCardData {
    header: String,
    divider_len: usize,
    fields: [(&'static str, String); 9],
    swatch_width: usize,
}

impl RightCardData {
    fn max_width(&self) -> usize {
        let mut max_w = display_width(&self.header)
            .max(self.divider_len)
            .max(self.swatch_width);
        for (label, val) in &self.fields {
            let prefix_w = format!("{label:<7}  ").chars().count();
            max_w = max_w.max(prefix_w + display_width(val));
        }
        max_w
    }
}

#[derive(Debug, Clone, Copy)]
struct FrostPalette {
    deep: [u8; 3],
    azure: [u8; 3],
    cyan: [u8; 3],
    frost: [u8; 3],
    header: [u8; 3],
    version: [u8; 3],
    divider: [u8; 3],
    label: [u8; 3],
    value: [u8; 3],
    muted: [u8; 3],
}

impl FrostPalette {
    fn for_mode(is_light: bool) -> Self {
        if is_light {
            Self {
                deep: [12, 74, 110],
                azure: [3, 105, 161],
                cyan: [2, 132, 199],
                frost: [51, 65, 85],
                header: [12, 74, 110],
                version: [3, 105, 161],
                divider: [100, 116, 139],
                label: [3, 105, 161],
                value: [30, 41, 59],
                muted: [71, 85, 105],
            }
        } else {
            Self {
                deep: [56, 189, 248],
                azure: [96, 165, 250],
                cyan: [147, 230, 255],
                frost: [242, 250, 255],
                header: [147, 230, 255],
                version: [235, 248, 255],
                divider: [71, 85, 105],
                label: [96, 165, 250],
                value: [235, 248, 255],
                muted: [148, 163, 184],
            }
        }
    }
}

/// Renders a full-pane `(cols × lines)` centered `/frosty` frame (or centered `/resize` notice
/// when the pane is smaller than `info.min_grid_size()`), including the bottom exit hint row.
pub fn render_frosty_fullpane(
    frame: usize,
    total_frames: usize,
    cols: usize,
    lines: usize,
    cell_w: f32,
    cell_h: f32,
    info: &FrostyInfo,
) -> String {
    if lines == 0 {
        return String::new();
    }
    let pal = FrostPalette::for_mode(info.is_light);
    let (min_cols, min_lines) = info.min_grid_size();
    let hint_row = lines - 1;
    let hint_line = center_ansi_line(
        FROSTY_HINT_TEXT,
        display_width(FROSTY_HINT_TEXT),
        cols,
        &format!(
            "\x1b[38;2;{};{};{}m{}\x1b[0m",
            pal.muted[0], pal.muted[1], pal.muted[2], FROSTY_HINT_TEXT
        ),
        pal.muted,
    );

    let mut out = String::with_capacity(lines * 64 + 2048);

    if cols < min_cols || lines < min_lines {
        let msg = info.format_resize_warning(cell_w, cell_h);
        let wrap_limit = cols.saturating_sub(2).max(1);
        let wrapped = wrap_words(&msg, wrap_limit);
        let usable = if lines >= 2 { lines - 1 } else { 0 };
        let top_pad = usable.saturating_sub(wrapped.len()) / 2;

        for r in 0..lines {
            out.push_str("\x1b[2K");
            if lines >= 2 && r == hint_row {
                out.push_str(&hint_line);
            } else if r >= top_pad && r - top_pad < wrapped.len() {
                let text = &wrapped[r - top_pad];
                let styled = highlight_resize_warning(text, &pal);
                let centered = center_ansi_line(text, display_width(text), cols, &styled, pal.value);
                out.push_str(&centered);
            }
            if r + 1 < lines {
                out.push_str("\r\n");
            }
        }
        return out;
    }

    let card_lines = render_card_lines(frame, total_frames, info, &pal);
    let card_w = info.card_width();
    let left_margin = cols.saturating_sub(card_w) / 2;
    let pad_str = " ".repeat(left_margin);
    let usable = lines - 1;
    let top_pad = usable.saturating_sub(FROSTY_CARD_LINES) / 2;

    for r in 0..lines {
        out.push_str("\x1b[2K");
        if r == hint_row {
            out.push_str(&hint_line);
        } else if r >= top_pad && r - top_pad < FROSTY_CARD_LINES {
            out.push_str(&pad_str);
            out.push_str(&card_lines[r - top_pad]);
        }
        if r + 1 < lines {
            out.push_str("\r\n");
        }
    }
    out
}

/// Wraps the initial full-pane frame with alternate-screen entry and cursor hide.
pub fn format_frosty_alt_enter(fullpane_frame: &str) -> String {
    format!("\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H{fullpane_frame}")
}

/// Homes the cursor before overwriting all full-pane rows in place.
pub fn format_frosty_alt_redraw(fullpane_frame: &str) -> String {
    format!("\x1b[H{fullpane_frame}")
}

fn render_card_lines(
    frame: usize,
    total_frames: usize,
    info: &FrostyInfo,
    pal: &FrostPalette,
) -> [String; FROSTY_CARD_LINES] {
    let total = total_frames.max(1);
    let clamped_frame = frame.min(total - 1);
    let settled = total == 1 || clamped_frame + 1 >= total;
    let right_rows = build_right_rows(info, pal);

    std::array::from_fn(|row_idx| {
        let left_row = render_left_row(row_idx, clamped_frame, total, settled, pal);
        let right_row = &right_rows[row_idx];
        if !right_row.is_empty() {
            format!("{left_row}{COLUMN_GAP}{right_row}\x1b[0m")
        } else {
            format!("{left_row}\x1b[0m")
        }
    })
}

/// Returns the printable column width of `s`, ignoring ANSI CSI escape sequences.
pub fn visible_width_ansi(s: &str) -> usize {
    let mut width = 0usize;
    let mut in_csi = false;
    let mut prev_esc = false;

    for ch in s.chars() {
        if in_csi {
            if ('@'..='~').contains(&ch) {
                in_csi = false;
            }
            continue;
        }
        if prev_esc {
            prev_esc = false;
            if ch == '[' {
                in_csi = true;
            }
            continue;
        }
        if ch == '\x1b' {
            prev_esc = true;
            continue;
        }
        width += UnicodeWidthChar::width(ch).unwrap_or(0);
    }
    width
}

fn render_left_row(
    row: usize,
    frame: usize,
    total_frames: usize,
    settled: bool,
    pal: &FrostPalette,
) -> String {
    let base = LEFT_ART_ROWS[row];
    let maturity = row_reveal_maturity(row, frame, total_frames, settled);
    if maturity <= 0.0 || row < 8 {
        return " ".repeat(FROSTY_LEFT_WIDTH);
    }

    let mut out = String::with_capacity(220);
    let mut active_fg: Option<[u8; 3]> = None;

    for (col, ch) in base.chars().enumerate() {
        if ch == ' ' {
            if active_fg.is_some() {
                out.push_str("\x1b[0m");
                active_fg = None;
            }
            out.push(' ');
            continue;
        }

        let target = settled_gradient_color(row, col, pal);
        let rgb = lerp_rgb(pal.deep, target, maturity);
        if active_fg != Some(rgb) {
            let _ = write!(out, "\x1b[38;2;{};{};{}m", rgb[0], rgb[1], rgb[2]);
            active_fg = Some(rgb);
        }
        out.push(ch);
    }

    if active_fg.is_some() {
        out.push_str("\x1b[0m");
    }

    let vis = visible_width_ansi(&out);
    for _ in vis..FROSTY_LEFT_WIDTH {
        out.push(' ');
    }
    out
}

/// Smooth top-to-bottom reveal progression without twinkling or abrupt pops.
fn row_reveal_maturity(row: usize, frame: usize, total_frames: usize, settled: bool) -> f32 {
    if row < 8 {
        return 0.0;
    }
    if settled {
        return 1.0;
    }
    let step = (row - 8) as f32 * 2.2;
    let progress = frame as f32 / (total_frames.saturating_sub(1).max(1)) as f32;
    let reveal_head = 1.0 + progress * 12.0;
    if reveal_head < step {
        0.0
    } else {
        ((reveal_head - step) / 3.5).clamp(0.15, 1.0)
    }
}

fn settled_gradient_color(row: usize, col: usize, pal: &FrostPalette) -> [u8; 3] {
    let vert = 1.0 - ((row.saturating_sub(8)) as f32 / 4.0);
    let sheen = (1.0 - (col as f32 / 29.0)) * 0.10;
    let t = (vert * 0.88 + sheen).clamp(0.0, 1.0);
    blue_to_white_gradient(t, pal)
}

fn blue_to_white_gradient(t: f32, pal: &FrostPalette) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    if t < 0.35 {
        lerp_rgb(pal.deep, pal.azure, t / 0.35)
    } else if t < 0.72 {
        lerp_rgb(pal.azure, pal.cyan, (t - 0.35) / 0.37)
    } else {
        lerp_rgb(pal.cyan, pal.frost, (t - 0.72) / 0.28)
    }
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

fn build_right_rows(info: &FrostyInfo, pal: &FrostPalette) -> [String; FROSTY_CARD_LINES] {
    let data = info.build_right_data();
    let header_row = if let Some((name, ver)) = data.header.split_once(' ') {
        format!(
            "\x1b[1;38;2;{};{};{}m{} \x1b[1;38;2;{};{};{}m{}",
            pal.header[0], pal.header[1], pal.header[2], name, pal.version[0], pal.version[1], pal.version[2], ver
        )
    } else {
        format!(
            "\x1b[1;38;2;{};{};{}m{}",
            pal.header[0], pal.header[1], pal.header[2], data.header
        )
    };

    let divider_row = format!(
        "\x1b[38;2;{};{};{}m{}",
        pal.divider[0],
        pal.divider[1],
        pal.divider[2],
        "─".repeat(data.divider_len)
    );

    let mut rows: [String; FROSTY_CARD_LINES] = std::array::from_fn(|_| String::new());
    rows[0] = header_row;
    rows[1] = divider_row;
    for (idx, (label, val)) in data.fields.iter().enumerate() {
        rows[2 + idx] = format_kv_row(label, val, pal);
    }
    rows[11] = String::new();
    rows[12] = format_palette_swatches(&info.palette);
    rows
}

fn format_kv_row(label: &str, value: &str, pal: &FrostPalette) -> String {
    let prefix = format!("{label:<7}  ");
    let mut out = format!(
        "\x1b[1;38;2;{};{};{}m{}",
        pal.label[0], pal.label[1], pal.label[2], prefix
    );
    let mut first = true;
    for part in value.split(" · ") {
        if !first {
            let _ = write!(
                out,
                "\x1b[0;38;2;{};{};{}m · ",
                pal.muted[0], pal.muted[1], pal.muted[2]
            );
        }
        first = false;
        let _ = write!(
            out,
            "\x1b[0;38;2;{};{};{}m{}",
            pal.value[0], pal.value[1], pal.value[2], part
        );
    }
    out
}

fn format_palette_swatches(palette: &[[u8; 3]; 16]) -> String {
    let mut out = String::with_capacity(200);
    for (i, rgb) in palette.iter().take(8).enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let _ = write!(
            out,
            "\x1b[38;2;{};{};{}m███",
            rgb[0], rgb[1], rgb[2]
        );
    }
    out
}

fn compact_cpu_brand(brand: &str) -> String {
    let mut s = brand.trim().to_string();
    for noise in ["(R)", "(TM)", " CPU", " Processor", " with Radeon Graphics"] {
        s = s.replace(noise, "");
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_gpu_telemetry(
    name: &str,
    util: Option<f32>,
    vram_used: Option<u64>,
    vram_total: Option<u64>,
    temp_c: Option<f32>,
) -> String {
    let mut out = name.to_string();
    if let Some(u) = util {
        let _ = write!(out, " · {u:.0}%");
    }
    match (vram_used, vram_total) {
        (Some(used), Some(total)) if total >= 1024 => {
            let _ = write!(
                out,
                " · {:.1}/{:.1} GiB",
                used as f64 / 1024.0,
                total as f64 / 1024.0
            );
        }
        (Some(used), Some(total)) => {
            let _ = write!(out, " · {used}/{total} MiB");
        }
        (Some(used), None) => {
            let _ = write!(out, " · {used} MiB");
        }
        _ => {}
    }
    if let Some(t) = temp_c {
        let _ = write!(out, " · {t:.0}°C");
    }
    out
}

fn format_uptime(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
        .sum()
}

fn highlight_resize_warning(text: &str, pal: &FrostPalette) -> String {
    if let Some((before, after)) = text.split_once("/resize") {
        format!(
            "\x1b[38;2;{};{};{}m{before}\x1b[1;38;2;{};{};{}m/resize\x1b[0;38;2;{};{};{}m{after}\x1b[0m",
            pal.value[0], pal.value[1], pal.value[2],
            pal.header[0], pal.header[1], pal.header[2],
            pal.value[0], pal.value[1], pal.value[2],
        )
    } else {
        format!(
            "\x1b[38;2;{};{};{}m{text}\x1b[0m",
            pal.value[0], pal.value[1], pal.value[2]
        )
    }
}

fn center_ansi_line(
    plain: &str,
    plain_w: usize,
    cols: usize,
    styled: &str,
    fallback_rgb: [u8; 3],
) -> String {
    if cols == 0 {
        return String::new();
    }
    if plain_w > cols {
        let clipped = truncate_display_width(plain, cols);
        let clip_w = display_width(&clipped);
        let pad = cols.saturating_sub(clip_w) / 2;
        return format!(
            "{}\x1b[38;2;{};{};{}m{clipped}\x1b[0m",
            " ".repeat(pad),
            fallback_rgb[0],
            fallback_rgb[1],
            fallback_rgb[2]
        );
    }
    let pad = cols.saturating_sub(plain_w) / 2;
    format!("{}{styled}", " ".repeat(pad))
}

fn wrap_words(text: &str, max_cols: usize) -> Vec<String> {
    let limit = max_cols.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut cur_w = 0usize;

    for word in text.split_whitespace() {
        let word_w = display_width(word);
        if word_w > limit {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                cur_w = 0;
            }
            let clipped = truncate_display_width(word, limit);
            lines.push(clipped);
            continue;
        }
        let need = if current.is_empty() { word_w } else { 1 + word_w };
        if cur_w + need <= limit {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
            cur_w += need;
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current.push_str(word);
            cur_w = word_w;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn truncate_display_width(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    let total_w: usize = s
        .chars()
        .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
        .sum();
    if total_w <= max_cols {
        return s.to_string();
    }
    if max_cols == 1 {
        return "…".to_string();
    }
    let target = max_cols - 1;
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > target {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ThemePreset, relative_luminance};

    fn sample_info(is_light: bool) -> FrostyInfo {
        let preset_name = if is_light {
            "Solarized Light"
        } else {
            "Frost Glass"
        };
        let preset = ThemePreset::by_name(preset_name).expect("preset exists");
        FrostyInfo {
            version: "0.01.000".to_string(),
            os_name: "Ubuntu 24.04.1 LTS".to_string(),
            host_name: "workstation".to_string(),
            cpu_brand: "AMD Ryzen 9 7950X 16-Core Processor".to_string(),
            cpu_cores: 32,
            cpu_percent: 12.4,
            ram_used_gib: 11.42,
            ram_total_gib: 31.28,
            gpu_name: "AMD Radeon RX 7900 XTX (RADV NAVI31)".to_string(),
            gpu_util_percent: None,
            gpu_vram_used_mib: None,
            gpu_vram_total_mib: None,
            gpu_temp_c: None,
            display_server: "X11".to_string(),
            window_width: 1060,
            window_height: 660,
            theme_name: preset.name.to_string(),
            opacity_pct: if is_light { 90 } else { 78 },
            blur_enabled: true,
            grain_enabled: true,
            font_family: "JetBrains Mono".to_string(),
            font_size: 14.5,
            shell_name: "bash".to_string(),
            tab_count: 2,
            pane_count: 3,
            app_uptime_secs: 185,
            is_light,
            palette: preset.palette,
            chrome_w_px: 46,
            chrome_h_px: 46,
        }
    }

    fn extract_truecolor_fg(ansi: &str) -> Vec<[u8; 3]> {
        let mut out = Vec::new();
        for seg in ansi.split("\x1b[").skip(1) {
            if let Some((params, _)) = seg.split_once('m') {
                let nums: Vec<u8> = params
                    .split(';')
                    .filter_map(|p| p.parse::<u8>().ok())
                    .collect();
                for w in nums.windows(5) {
                    if w[0] == 38 && w[1] == 2 {
                        out.push([w[2], w[3], w[4]]);
                    }
                }
            }
        }
        out
    }

    fn strip_ansi(s: &str) -> String {
        let mut out = String::new();
        let mut in_csi = false;
        let mut prev_esc = false;
        for ch in s.chars() {
            if in_csi {
                if ('@'..='~').contains(&ch) {
                    in_csi = false;
                }
                continue;
            }
            if prev_esc {
                prev_esc = false;
                if ch == '[' {
                    in_csi = true;
                }
                continue;
            }
            if ch == '\x1b' {
                prev_esc = true;
                continue;
            }
            out.push(ch);
        }
        out
    }

    #[test]
    fn left_template_rows_have_exact_single_width_geometry() {
        for (idx, row) in LEFT_ART_ROWS.iter().enumerate() {
            let vis = visible_width_ansi(row);
            assert_eq!(vis, FROSTY_LEFT_WIDTH, "row {idx} '{row}' width was {vis}");
            for particle in ['*', '·', '+', '✦', '✧'] {
                assert!(
                    !row.contains(particle),
                    "row {idx} should not contain particle '{particle}'"
                );
            }
            if idx <= FROSTY_LOGO_SLOT_ROWS {
                assert!(
                    row.chars().all(|c| c == ' '),
                    "logo slot/gap row {idx} must remain reserved spaces"
                );
            }
        }
    }

    #[test]
    fn logo_target_rect_preserves_aspect_ratio_centers_and_snaps_to_pixels() {
        let info = sample_info(false);
        let (min_cols, min_lines) = info.min_grid_size();
        // Undersized pane hides the logo cleanly (matches /resize warning screen)
        assert!(
            info.logo_target_rect(10.0, 20.0, min_cols - 1, min_lines, 9.0, 18.0, 1024, 1024)
                .is_none()
        );
        assert!(
            info.logo_target_rect(10.0, 20.0, min_cols, min_lines - 1, 9.0, 18.0, 1024, 1024)
                .is_none()
        );

        let cols = min_cols + 16;
        let lines = min_lines + 8;
        let cell_w = 9.25;
        let cell_h = 18.5;
        let rect = info
            .logo_target_rect(12.0, 34.0, cols, lines, cell_w, cell_h, 1024, 1024)
            .expect("logo rect fits above min size");

        // Pixel-snapped coordinates
        assert_eq!(rect.x, rect.x.round());
        assert_eq!(rect.y, rect.y.round());
        // Square PNG inside 30x7 cells (~277.5 x 129.5 px) constrains by height and stays 1:1
        assert_eq!(rect.w, rect.h);
        assert!(rect.h > 0 && (rect.h as f32) <= (FROSTY_LOGO_SLOT_ROWS as f32 * cell_h).round());

        // Wide 2:1 source preserves aspect ratio cleanly
        let wide = info
            .logo_target_rect(0.0, 0.0, cols, lines, 9.0, 18.0, 2000, 1000)
            .expect("wide logo rect");
        assert!((wide.w as f32 / wide.h as f32 - 2.0).abs() < 0.05);
    }

    #[test]
    fn every_frame_emits_exact_line_count_and_aligned_columns() {
        let info = sample_info(false);
        let pal = FrostPalette::for_mode(false);
        let (min_cols, min_lines) = info.min_grid_size();
        for frame in 0..FROSTY_TOTAL_FRAMES {
            let settled = frame + 1 >= FROSTY_TOTAL_FRAMES;
            for row in 0..FROSTY_CARD_LINES {
                let left = render_left_row(row, frame, FROSTY_TOTAL_FRAMES, settled, &pal);
                assert_eq!(
                    visible_width_ansi(&left),
                    FROSTY_LEFT_WIDTH,
                    "frame {frame} row {row} left width drifted"
                );
            }

            let card = render_card_lines(frame, FROSTY_TOTAL_FRAMES, &info, &pal);
            assert_eq!(card.len(), FROSTY_CARD_LINES);
            for (idx, line) in card.iter().enumerate() {
                if (2..=10).contains(&idx)
                    && let Some((left_plus_gap, _)) = line.split_once("\x1b[1;38;2;")
                {
                    assert_eq!(
                        visible_width_ansi(left_plus_gap),
                        FROSTY_LEFT_WIDTH + COLUMN_GAP.len(),
                        "frame {frame} row {idx} column start drifted"
                    );
                }
                assert!(visible_width_ansi(line) <= info.card_width());
            }

            let full = render_frosty_fullpane(
                frame,
                FROSTY_TOTAL_FRAMES,
                min_cols + 4,
                min_lines + 4,
                9.0,
                18.0,
                &info,
            );
            assert_eq!(full.split("\r\n").count(), min_lines + 4);
        }
    }

    #[test]
    fn min_grid_size_and_pixel_conversion_cover_card_without_truncation() {
        let info = sample_info(false);
        let pal = FrostPalette::for_mode(false);
        let (min_cols, min_lines) = info.min_grid_size();
        assert_eq!(min_lines, FROSTY_CARD_LINES + 3);
        assert!(min_cols >= info.card_width() + CARD_HORIZONTAL_MARGIN);

        let cell_w = 9.2f32;
        let cell_h = 18.6f32;
        let (min_w_px, min_h_px) = info.min_window_px(cell_w, cell_h);

        // Resizing to (min_w_px, min_h_px) must guarantee at least (min_cols, min_lines)
        let derived_cols = ((min_w_px as f32 - info.chrome_w_px as f32) / cell_w).floor() as usize;
        let derived_lines = ((min_h_px as f32 - info.chrome_h_px as f32) / cell_h).floor() as usize;
        assert!(derived_cols >= min_cols);
        assert!(derived_lines >= min_lines);

        // Rendered card fits comfortably inside min_cols with zero truncation ellipsis
        let lines = render_card_lines(FROSTY_TOTAL_FRAMES - 1, FROSTY_TOTAL_FRAMES, &info, &pal);
        for line in &lines {
            assert!(!line.contains('…'));
            assert!(visible_width_ansi(line) <= min_cols - CARD_HORIZONTAL_MARGIN);
        }

        let warn = info.format_resize_warning(cell_w, cell_h);
        assert_eq!(
            warn,
            format!("Use /resize to resize the terminal to at least {min_w_px}×{min_h_px} ({min_cols}×{min_lines})")
        );
        assert!(info.render_inline_too_small(cell_w, cell_h).contains("/resize"));
    }

    #[test]
    fn fullpane_renders_centered_card_and_bottom_hint_and_too_small_warning() {
        use alacritty_terminal::Term;
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::grid::Dimensions as _;
        use alacritty_terminal::index::{Column, Line};
        use alacritty_terminal::term::Config as TermConfig;
        use alacritty_terminal::vte::ansi::Processor;

        #[derive(Clone)]
        struct Dims {
            cols: usize,
            lines: usize,
        }
        impl alacritty_terminal::grid::Dimensions for Dims {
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

        let info = sample_info(false);
        let (min_cols, min_lines) = info.min_grid_size();
        let cols = (min_cols + 16).max(100);
        let lines = min_lines + 8;
        let cell_w = 9.0;
        let cell_h = 18.0;

        let mut term = Term::new(TermConfig::default(), &Dims { cols, lines }, VoidListener);
        let mut proc = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();

        // Write primary prompt line before entering /frosty alternate screen
        proc.advance(&mut term, b"user@host:~$ ");

        let frame0 = render_frosty_fullpane(0, FROSTY_TOTAL_FRAMES, cols, lines, cell_w, cell_h, &info);
        proc.advance(&mut term, format_frosty_alt_enter(&frame0).as_bytes());
        assert!(term.mode().contains(alacritty_terminal::term::TermMode::ALT_SCREEN));

        for f in [5, FROSTY_TOTAL_FRAMES - 1] {
            let full = render_frosty_fullpane(f, FROSTY_TOTAL_FRAMES, cols, lines, cell_w, cell_h, &info);
            proc.advance(&mut term, format_frosty_alt_redraw(&full).as_bytes());
        }

        assert_eq!(term.grid().history_size(), 0);
        let expected_top = ((lines - 1) - FROSTY_CARD_LINES) / 2;
        let expected_left = (cols - info.card_width()) / 2;
        let right_col = Column(expected_left + FROSTY_LEFT_WIDTH + COLUMN_GAP.len());
        assert_eq!(term.grid()[Line(expected_top as i32)][right_col].c, 'F');

        // Bottom row shows centered "Press Ctrl+C to exit"
        let hint_row_text: String = (0..cols)
            .map(|c| term.grid()[Line((lines - 1) as i32)][Column(c)].c)
            .collect();
        let trimmed_hint = hint_row_text.trim();
        assert_eq!(trimmed_hint, FROSTY_HINT_TEXT);
        let leading = hint_row_text.find(FROSTY_HINT_TEXT).expect("hint present");
        assert_eq!(leading, (cols - display_width(FROSTY_HINT_TEXT)) / 2);

        // Shrink pane below min_cols -> renders warning above bottom hint
        let small_cols = min_cols - 6;
        let small_lines = lines;
        term.resize(Dims { cols: small_cols, lines: small_lines });
        let too_small = render_frosty_fullpane(
            FROSTY_TOTAL_FRAMES - 1,
            FROSTY_TOTAL_FRAMES,
            small_cols,
            small_lines,
            cell_w,
            cell_h,
            &info,
        );
        proc.advance(&mut term, format_frosty_alt_redraw(&too_small).as_bytes());
        let mut screen_dump = String::new();
        for l in 0..small_lines {
            let row: String = (0..small_cols)
                .map(|c| term.grid()[Line(l as i32)][Column(c)].c)
                .collect();
            screen_dump.push_str(row.trim_end());
            screen_dump.push('\n');
        }
        assert!(screen_dump.contains("Use /resize to resize the terminal to at least"));
        assert!(screen_dump.contains(FROSTY_HINT_TEXT));

        // Height-only too small -> also triggers warning above bottom hint
        let short_lines = min_lines - 2;
        let short_warn = render_frosty_fullpane(
            FROSTY_TOTAL_FRAMES - 1,
            FROSTY_TOTAL_FRAMES,
            cols,
            short_lines,
            cell_w,
            cell_h,
            &info,
        );
        assert!(strip_ansi(&short_warn).contains("Use /resize to resize the terminal to at least"));
        assert!(short_warn.split("\r\n").last().is_some_and(|l| l.contains(FROSTY_HINT_TEXT)));

        // Grow back -> full centered card reappears
        term.resize(Dims { cols, lines });
        let restored = render_frosty_fullpane(
            FROSTY_TOTAL_FRAMES - 1,
            FROSTY_TOTAL_FRAMES,
            cols,
            lines,
            cell_w,
            cell_h,
            &info,
        );
        proc.advance(&mut term, format_frosty_alt_redraw(&restored).as_bytes());
        assert_eq!(term.grid()[Line(expected_top as i32)][right_col].c, 'F');

        // Exiting alt screen cleanly restores original prompt on primary buffer
        proc.advance(&mut term, FROSTY_ALT_EXIT.as_bytes());
        assert!(!term.mode().contains(alacritty_terminal::term::TermMode::ALT_SCREEN));
        let line0: String = (0..13).map(|c| term.grid()[Line(0)][Column(c)].c).collect();
        assert_eq!(line0, "user@host:~$ ");
    }

    #[test]
    fn dark_and_light_modes_emit_distinct_contrast_safe_palettes() {
        let dark = sample_info(false);
        let light = sample_info(true);
        let dark_pal = FrostPalette::for_mode(false);
        let light_pal = FrostPalette::for_mode(true);
        let (min_cols, min_lines) = dark.min_grid_size();
        let cols = (min_cols + 10).max(96);
        let lines = min_lines + 6;

        for frame in [8, FROSTY_TOTAL_FRAMES - 1] {
            let dark_lines = render_card_lines(frame, FROSTY_TOTAL_FRAMES, &dark, &dark_pal);
            let light_lines = render_card_lines(frame, FROSTY_TOTAL_FRAMES, &light, &light_pal);
            assert_ne!(dark_lines, light_lines);

            if frame == FROSTY_TOTAL_FRAMES - 1 {
                let top_colors = extract_truecolor_fg(&dark_lines[8]);
                let bot_colors = extract_truecolor_fg(&dark_lines[12]);
                assert!(top_colors.iter().any(|&c| relative_luminance(c) > 0.70));
                assert!(bot_colors.iter().any(|&c| relative_luminance(c) < 0.55));
            } else {
                let dark_colors = extract_truecolor_fg(&dark_lines[8]);
                assert!(dark_colors.iter().any(|&c| relative_luminance(c) > 0.45));
            }

            // Card rows 0..12 stay dark & high contrast on light backgrounds
            for (idx, line) in light_lines.iter().enumerate().take(FROSTY_CARD_LINES - 1) {
                for rgb in extract_truecolor_fg(line) {
                    let lum = relative_luminance(rgb);
                    assert!(
                        lum < 0.30,
                        "light mode frame {frame} row {idx} emitted overly pale color {rgb:?} (lum={lum:.3})"
                    );
                }
            }

            // Full-pane hint row & inline warning in light mode also stay high contrast
            let light_full =
                render_frosty_fullpane(frame, FROSTY_TOTAL_FRAMES, cols, lines, 9.0, 18.0, &light);
            if let Some(hint_line) = light_full.split("\r\n").last() {
                for rgb in extract_truecolor_fg(hint_line) {
                    assert!(relative_luminance(rgb) < 0.30);
                }
            }
            for rgb in extract_truecolor_fg(&light.render_inline_too_small(9.0, 18.0)) {
                assert!(relative_luminance(rgb) < 0.30);
            }
        }
    }

    #[test]
    fn frosty_pane_grid_origin_splits_subcell_remainder_symmetrically() {
        // 100 cols * 9.0 = 900.0 inside 910.0 wide pane -> 10px remainder -> +5px offset
        // 40 lines * 18.0 = 720.0 inside 734.0 tall pane -> 14px remainder -> +7px offset
        let (gx, gy) = frosty_pane_grid_origin(20.0, 40.0, 910.0, 734.0, 100, 40, 9.0, 18.0);
        assert!((gx - 25.0).abs() < f32::EPSILON);
        assert!((gy - 47.0).abs() < f32::EPSILON);

        let info = sample_info(false);
        let logo = info
            .logo_target_rect(gx, gy, 100, 40, 9.0, 18.0, 512, 512)
            .expect("logo fits");
        assert!(logo.x >= gx && logo.y >= gy);
    }

    #[test]
    fn frosty_info_blur_enabled_respects_active_display_server() {
        let mut x11_only_cfg = Config {
            bg_blur_refraction: true,
            x11_compositor_blur: true,
            macos_liquid_glass: false,
            ..Default::default()
        };
        let snap = SysSnapshot {
            os_name: "Ubuntu 24.04".to_string(),
            host_name: "host".to_string(),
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
            uptime_secs: 100,
        };

        let wayland_info = FrostyInfo::from_snapshot(
            snap.clone(),
            &x11_only_cfg,
            "Wayland",
            (1200, 800),
            "bash".to_string(),
            1,
            1,
            5,
            (36, 36),
        );
        assert!(!wayland_info.blur_enabled);

        let x11_info = FrostyInfo::from_snapshot(
            snap.clone(),
            &x11_only_cfg,
            "X11",
            (1200, 800),
            "bash".to_string(),
            1,
            1,
            5,
            (36, 36),
        );
        assert!(x11_info.blur_enabled);

        // On Linux (X11/Wayland), macos_liquid_glass alone must NOT mark blur as active
        x11_only_cfg.bg_blur_refraction = false;
        x11_only_cfg.x11_compositor_blur = false;
        x11_only_cfg.macos_liquid_glass = true;
        let x11_macos_cfg = FrostyInfo::from_snapshot(
            snap.clone(),
            &x11_only_cfg,
            "X11",
            (1200, 800),
            "bash".to_string(),
            1,
            1,
            5,
            (36, 36),
        );
        assert!(!x11_macos_cfg.blur_enabled);

        let wayland_macos_cfg = FrostyInfo::from_snapshot(
            snap.clone(),
            &x11_only_cfg,
            "Wayland",
            (1200, 800),
            "bash".to_string(),
            1,
            1,
            5,
            (36, 36),
        );
        assert!(!wayland_macos_cfg.blur_enabled);

        let macos_info = FrostyInfo::from_snapshot(
            snap,
            &x11_only_cfg,
            "macOS",
            (1200, 800),
            "zsh".to_string(),
            1,
            1,
            5,
            (36, 36),
        );
        assert!(macos_info.blur_enabled);
    }
}
