use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaretShape {
    Block,
    Bar,
    Underline,
}

impl CaretShape {
    pub fn label(self) -> &'static str {
        match self {
            CaretShape::Block => "Block",
            CaretShape::Bar => "Bar",
            CaretShape::Underline => "Underline",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabBarMode {
    Auto,
    Always,
}

impl TabBarMode {
    pub fn label(self) -> &'static str {
        match self {
            TabBarMode::Auto => "Auto (when >1 tab)",
            TabBarMode::Always => "Always visible",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_blur_strength() -> f32 {
    0.65
}

fn default_refraction_strength() -> f32 {
    0.45
}

fn default_blur_refresh_hz() -> u32 {
    30
}

fn default_find_bar_opacity() -> f32 {
    0.72
}

fn default_find_bar_border_radius() -> f32 {
    24.0
}

fn default_find_bar_blur() -> f32 {
    0.45
}

fn default_find_bar_refraction() -> f32 {
    0.55
}

pub fn default_sftp_local_start_dir() -> String {
    std::env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string())
}

pub fn default_sftp_remote_start_dir() -> String {
    "/".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub setup_completed: bool,
    pub theme_name: String,
    pub accent_color: [u8; 3],
    pub bg_color: [u8; 3],
    pub gradient_color: [u8; 3],
    pub fg_color: [u8; 3],
    pub opacity: f32,
    pub glass_grain: bool,
    pub grain_intensity: f32,
    #[serde(default)]
    pub bg_blur_refraction: bool,
    #[serde(default = "default_blur_strength")]
    pub blur_strength: f32,
    #[serde(default = "default_refraction_strength")]
    pub refraction_strength: f32,
    #[serde(default = "default_blur_refresh_hz")]
    pub blur_refresh_hz: u32,
    #[serde(default = "default_find_bar_opacity")]
    pub find_bar_opacity: f32,
    #[serde(default = "default_find_bar_border_radius")]
    pub find_bar_border_radius: f32,
    #[serde(default = "default_find_bar_blur")]
    pub find_bar_blur: f32,
    #[serde(default = "default_find_bar_refraction")]
    pub find_bar_refraction: f32,
    pub gradient_angle: f32,
    pub gradient_intensity: f32,

    pub border_radius: f32,
    #[serde(default = "default_true")]
    pub sharp_corners_when_snapped: bool,
    #[serde(default = "default_true")]
    pub opaque_when_snapped: bool,
    pub inner_padding: f32,
    pub inset_outline_thickness: f32,
    pub inset_outline_offset: f32,
    pub inset_outline_alpha: f32,

    pub font_family: String,
    pub nerd_font_fallback: bool,
    pub ligatures: bool,
    pub font_size: f32,
    pub line_height: f32,

    pub caret_shape: CaretShape,
    pub smooth_caret: bool,
    pub caret_speed: f32,
    pub caret_blink: bool,

    pub sudo_autofill_prompt: bool,
    pub ssh_autofill_prompt: bool,
    pub auto_copy_on_select: bool,
    pub smart_ctrl_c: bool,
    pub notify_background_commands: bool,
    pub notify_threshold_secs: f32,
    pub show_command_timer: bool,
    pub restore_session: bool,
    pub tab_bar_mode: TabBarMode,
    pub editor_command: String,
    pub scrollback_lines: usize,
    pub x11_compositor_blur: bool,
    #[serde(default)]
    pub macos_liquid_glass: bool,
    #[serde(default = "default_sftp_local_start_dir")]
    pub sftp_local_start_dir: String,
    #[serde(default = "default_sftp_remote_start_dir")]
    pub sftp_remote_start_dir: String,
    #[serde(default)]
    pub sftp_show_hidden: bool,

    pub palette: [[u8; 3]; 16],
}

impl Default for Config {
    fn default() -> Self {
        let preset = ThemePreset::by_name("Frost Glass").unwrap_or_else(|| ThemePreset::all()[0].clone());
        Self {
            setup_completed: false,
            theme_name: preset.name.to_string(),
            accent_color: preset.accent,
            bg_color: preset.bg,
            gradient_color: preset.gradient,
            fg_color: preset.fg,
            opacity: 0.78,
            glass_grain: true,
            grain_intensity: 0.065,
            bg_blur_refraction: false,
            blur_strength: default_blur_strength(),
            refraction_strength: default_refraction_strength(),
            blur_refresh_hz: default_blur_refresh_hz(),
            find_bar_opacity: default_find_bar_opacity(),
            find_bar_border_radius: default_find_bar_border_radius(),
            find_bar_blur: default_find_bar_blur(),
            find_bar_refraction: default_find_bar_refraction(),
            gradient_angle: 135.0,
            gradient_intensity: 0.30,

            border_radius: 24.0,
            sharp_corners_when_snapped: true,
            opaque_when_snapped: true,
            inner_padding: 18.0,
            inset_outline_thickness: 1.5,
            inset_outline_offset: 3.5,
            inset_outline_alpha: 0.55,

            font_family: "JetBrains Mono".to_string(),
            nerd_font_fallback: true,
            ligatures: true,
            font_size: 14.5,
            line_height: 1.28,

            caret_shape: CaretShape::Bar,
            smooth_caret: true,
            caret_speed: 20.0,
            caret_blink: true,

            sudo_autofill_prompt: true,
            ssh_autofill_prompt: true,
            auto_copy_on_select: false,
            smart_ctrl_c: true,
            notify_background_commands: true,
            notify_threshold_secs: 5.0,
            show_command_timer: false,
            restore_session: false,
            tab_bar_mode: TabBarMode::Auto,
            editor_command: String::new(),
            scrollback_lines: 10_000,
            x11_compositor_blur: false,
            macos_liquid_glass: false,
            sftp_local_start_dir: default_sftp_local_start_dir(),
            sftp_remote_start_dir: default_sftp_remote_start_dir(),
            sftp_show_hidden: false,

            palette: preset.palette,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThemePreset {
    pub name: &'static str,
    pub bg: [u8; 3],
    pub fg: [u8; 3],
    pub accent: [u8; 3],
    pub gradient: [u8; 3],
    pub palette: [[u8; 3]; 16],
}

impl ThemePreset {
    pub fn all() -> Vec<ThemePreset> {
        vec![
            ThemePreset {
                name: "Frost Glass",
                bg: [18, 22, 32],
                fg: [232, 238, 248],
                accent: [108, 198, 255],
                gradient: [96, 152, 245],
                palette: [
                    [30, 35, 48],
                    [255, 108, 134],
                    [114, 229, 168],
                    [255, 214, 112],
                    [108, 198, 255],
                    [196, 148, 255],
                    [106, 232, 238],
                    [218, 226, 240],
                    [92, 104, 128],
                    [255, 138, 160],
                    [144, 245, 190],
                    [255, 228, 148],
                    [146, 216, 255],
                    [214, 178, 255],
                    [144, 245, 248],
                    [248, 250, 255],
                ],
            },
            ThemePreset {
                name: "Cyber Cyan",
                bg: [12, 18, 26],
                fg: [218, 246, 255],
                accent: [0, 232, 255],
                gradient: [0, 148, 220],
                palette: [
                    [22, 32, 46],
                    [255, 84, 128],
                    [56, 242, 178],
                    [255, 212, 92],
                    [0, 206, 255],
                    [188, 118, 255],
                    [64, 255, 242],
                    [202, 234, 246],
                    [78, 106, 128],
                    [255, 122, 156],
                    [112, 255, 204],
                    [255, 226, 132],
                    [88, 224, 255],
                    [208, 154, 255],
                    [128, 255, 248],
                    [244, 252, 255],
                ],
            },
            ThemePreset {
                name: "Catppuccin Mocha",
                bg: [24, 24, 37],
                fg: [205, 214, 244],
                accent: [137, 180, 250],
                gradient: [203, 166, 247],
                palette: [
                    [69, 71, 90],
                    [243, 139, 168],
                    [166, 227, 161],
                    [249, 226, 175],
                    [137, 180, 250],
                    [245, 194, 231],
                    [148, 226, 213],
                    [186, 194, 222],
                    [88, 91, 112],
                    [243, 139, 168],
                    [166, 227, 161],
                    [249, 226, 175],
                    [137, 180, 250],
                    [245, 194, 231],
                    [148, 226, 213],
                    [205, 214, 244],
                ],
            },
            ThemePreset {
                name: "Tokyo Night",
                bg: [22, 24, 36],
                fg: [192, 202, 245],
                accent: [122, 162, 247],
                gradient: [187, 154, 247],
                palette: [
                    [21, 22, 30],
                    [247, 118, 142],
                    [158, 206, 106],
                    [224, 175, 104],
                    [122, 162, 247],
                    [187, 154, 247],
                    [125, 207, 255],
                    [169, 177, 214],
                    [65, 72, 104],
                    [247, 118, 142],
                    [158, 206, 106],
                    [224, 175, 104],
                    [122, 162, 247],
                    [187, 154, 247],
                    [125, 207, 255],
                    [192, 202, 245],
                ],
            },
            ThemePreset {
                name: "Nordic Ice",
                bg: [36, 42, 54],
                fg: [229, 233, 240],
                accent: [136, 192, 208],
                gradient: [129, 161, 193],
                palette: [
                    [59, 66, 82],
                    [191, 97, 106],
                    [163, 190, 140],
                    [235, 203, 139],
                    [129, 161, 193],
                    [180, 142, 173],
                    [136, 192, 208],
                    [229, 233, 240],
                    [76, 86, 106],
                    [191, 97, 106],
                    [163, 190, 140],
                    [235, 203, 139],
                    [129, 161, 193],
                    [180, 142, 173],
                    [143, 188, 187],
                    [236, 239, 244],
                ],
            },
            ThemePreset {
                name: "Midnight Rose",
                bg: [25, 19, 28],
                fg: [244, 228, 238],
                accent: [255, 122, 168],
                gradient: [212, 108, 210],
                palette: [
                    [44, 34, 49],
                    [255, 102, 136],
                    [146, 224, 172],
                    [255, 206, 128],
                    [146, 178, 255],
                    [240, 138, 222],
                    [138, 228, 224],
                    [228, 206, 220],
                    [104, 84, 112],
                    [255, 136, 164],
                    [172, 240, 194],
                    [255, 222, 160],
                    [174, 198, 255],
                    [250, 168, 236],
                    [166, 242, 238],
                    [252, 242, 248],
                ],
            },
            ThemePreset {
                name: "Dracula Violet",
                bg: [28, 30, 42],
                fg: [248, 248, 242],
                accent: [189, 147, 249],
                gradient: [255, 121, 198],
                palette: [
                    [33, 34, 44],
                    [255, 85, 85],
                    [80, 250, 123],
                    [241, 250, 140],
                    [189, 147, 249],
                    [255, 121, 198],
                    [139, 233, 253],
                    [248, 248, 242],
                    [98, 114, 164],
                    [255, 110, 110],
                    [105, 255, 148],
                    [255, 255, 165],
                    [214, 172, 255],
                    [255, 146, 223],
                    [164, 255, 255],
                    [255, 255, 255],
                ],
            },
            ThemePreset {
                name: "Emerald Matrix",
                bg: [14, 24, 20],
                fg: [216, 248, 228],
                accent: [62, 238, 152],
                gradient: [32, 184, 148],
                palette: [
                    [24, 40, 32],
                    [255, 108, 118],
                    [62, 238, 152],
                    [242, 218, 112],
                    [98, 208, 242],
                    [196, 152, 255],
                    [84, 242, 212],
                    [202, 236, 216],
                    [78, 110, 92],
                    [255, 138, 146],
                    [108, 255, 182],
                    [255, 232, 146],
                    [138, 224, 252],
                    [214, 180, 255],
                    [128, 252, 228],
                    [240, 255, 246],
                ],
            },
            ThemePreset {
                name: "Gruvbox Amber",
                bg: [34, 30, 28],
                fg: [235, 219, 178],
                accent: [250, 189, 47],
                gradient: [254, 128, 25],
                palette: [
                    [40, 40, 40],
                    [204, 36, 29],
                    [152, 151, 26],
                    [215, 153, 33],
                    [69, 133, 136],
                    [177, 98, 134],
                    [104, 157, 106],
                    [168, 153, 132],
                    [146, 131, 116],
                    [251, 73, 52],
                    [184, 187, 38],
                    [250, 189, 47],
                    [131, 165, 152],
                    [211, 134, 155],
                    [142, 192, 124],
                    [235, 219, 178],
                ],
            },
            ThemePreset {
                name: "Sunset Coral",
                bg: [28, 20, 24],
                fg: [248, 234, 228],
                accent: [255, 132, 104],
                gradient: [255, 186, 116],
                palette: [
                    [48, 34, 40],
                    [255, 98, 106],
                    [138, 228, 166],
                    [255, 204, 112],
                    [126, 184, 255],
                    [238, 142, 216],
                    [124, 228, 218],
                    [236, 216, 210],
                    [112, 86, 94],
                    [255, 128, 134],
                    [168, 242, 190],
                    [255, 220, 148],
                    [156, 204, 255],
                    [248, 172, 230],
                    [158, 242, 234],
                    [255, 246, 242],
                ],
            },
            ThemePreset {
                name: "Solarized Mist",
                bg: [12, 38, 48],
                fg: [224, 232, 228],
                accent: [42, 161, 152],
                gradient: [38, 139, 210],
                palette: [
                    [7, 54, 66],
                    [220, 50, 47],
                    [133, 153, 0],
                    [181, 137, 0],
                    [38, 139, 210],
                    [211, 54, 130],
                    [42, 161, 152],
                    [238, 232, 213],
                    [88, 110, 117],
                    [203, 75, 22],
                    [147, 161, 161],
                    [181, 137, 0],
                    [108, 176, 236],
                    [224, 108, 164],
                    [84, 208, 198],
                    [253, 246, 227],
                ],
            },
            ThemePreset {
                name: "Solarized Dark",
                bg: [0, 43, 54],
                fg: [131, 148, 150],
                accent: [42, 161, 152],
                gradient: [7, 54, 66],
                palette: [
                    [7, 54, 66],
                    [220, 50, 47],
                    [133, 153, 0],
                    [181, 137, 0],
                    [38, 139, 210],
                    [211, 54, 130],
                    [42, 161, 152],
                    [238, 232, 213],
                    [88, 110, 117],
                    [203, 75, 22],
                    [88, 110, 117],
                    [101, 123, 131],
                    [131, 148, 150],
                    [108, 113, 196],
                    [147, 161, 161],
                    [253, 246, 227],
                ],
            },
            ThemePreset {
                name: "Solarized Light",
                bg: [253, 246, 227],
                fg: [88, 110, 117],
                accent: [38, 139, 210],
                gradient: [238, 232, 213],
                palette: [
                    [7, 54, 66],
                    [220, 50, 47],
                    [133, 153, 0],
                    [181, 137, 0],
                    [38, 139, 210],
                    [211, 54, 130],
                    [42, 161, 152],
                    [101, 123, 131],
                    [88, 110, 117],
                    [203, 75, 22],
                    [101, 123, 131],
                    [131, 148, 150],
                    [38, 139, 210],
                    [108, 113, 196],
                    [42, 161, 152],
                    [7, 54, 66],
                ],
            },
            ThemePreset {
                name: "Monochrome Obsidian",
                bg: [18, 18, 20],
                fg: [236, 236, 240],
                accent: [212, 216, 228],
                gradient: [130, 136, 154],
                palette: [
                    [32, 32, 36],
                    [238, 108, 108],
                    [142, 224, 158],
                    [236, 208, 128],
                    [158, 184, 236],
                    [208, 164, 232],
                    [146, 218, 222],
                    [214, 214, 220],
                    [96, 96, 104],
                    [250, 140, 140],
                    [172, 240, 184],
                    [246, 224, 158],
                    [184, 204, 246],
                    [224, 188, 242],
                    [174, 234, 238],
                    [250, 250, 252],
                ],
            },
        ]
    }

    pub fn by_name(query: &str) -> Option<ThemePreset> {
        let norm = |s: &str| s.trim().to_lowercase().replace(['-', '_'], " ");
        let q = norm(query);
        let q_compact = q.replace(' ', "");
        let all = Self::all();
        if let Some(exact) = all.iter().find(|t| norm(t.name) == q) {
            return Some(exact.clone());
        }
        all.into_iter().find(|t| {
            let n = norm(t.name);
            n.contains(&q) || n.replace(' ', "") == q_compact
        })
    }
}

impl Config {
    pub fn config_dir() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("frostyterm");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config").join("frostyterm")
    }

    pub fn data_dir() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("frostyterm");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".local").join("share").join("frostyterm")
    }

    pub fn default_config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn load_or_default(path_override: Option<&Path>) -> (Self, bool) {
        let path = path_override
            .map(PathBuf::from)
            .unwrap_or_else(Self::default_config_path);
        if !path.exists() {
            return (Self::default(), true);
        }
        match fs::read_to_string(&path) {
            Ok(content) => match toml::from_str::<Config>(&content) {
                Ok(mut cfg) => {
                    cfg.clamp_values();
                    let first_run = !cfg.setup_completed;
                    (cfg, first_run)
                }
                Err(err) => {
                    log::warn!("Failed to parse config at {}: {err}", path.display());
                    (Self::default(), false)
                }
            },
            Err(err) => {
                log::warn!("Failed to read config at {}: {err}", path.display());
                (Self::default(), true)
            }
        }
    }

    pub fn save_to_default(&self) -> Result<(), String> {
        self.save_to_path(&Self::default_config_path())
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Create dir failed: {e}"))?;
        }
        let mut copy = self.clone();
        copy.clamp_values();
        let data = toml::to_string_pretty(&copy).map_err(|e| format!("Serialize TOML failed: {e}"))?;
        fs::write(path, data).map_err(|e| format!("Write config failed: {e}"))
    }

    pub fn import_from_path(&mut self, path: &Path) -> Result<(), String> {
        let raw = fs::read_to_string(path).map_err(|e| format!("Read failed: {e}"))?;
        let mut parsed: Config = toml::from_str(&raw).map_err(|e| format!("Invalid TOML: {e}"))?;
        parsed.setup_completed = true;
        parsed.clamp_values();
        *self = parsed;
        self.save_to_default()?;
        Ok(())
    }

    pub fn apply_theme(&mut self, preset: &ThemePreset) {
        self.theme_name = preset.name.to_string();
        self.bg_color = preset.bg;
        self.fg_color = preset.fg;
        self.accent_color = preset.accent;
        self.gradient_color = preset.gradient;
        self.palette = preset.palette;
        if is_light_color(preset.bg) && self.opacity < 0.88 {
            self.opacity = 0.90;
        }
    }

    pub fn is_light_theme(&self) -> bool {
        is_light_color(self.bg_color)
    }

    pub fn clamp_values(&mut self) {
        self.opacity = self.opacity.clamp(0.10, 1.0);
        self.grain_intensity = self.grain_intensity.clamp(0.0, 0.35);
        self.blur_strength = self.blur_strength.clamp(0.0, 1.0);
        self.refraction_strength = self.refraction_strength.clamp(0.0, 1.0);
        self.blur_refresh_hz = self.blur_refresh_hz.clamp(5, 120);
        self.find_bar_opacity = self.find_bar_opacity.clamp(0.15, 1.0);
        self.find_bar_border_radius = self.find_bar_border_radius.clamp(0.0, 32.0);
        self.find_bar_blur = self.find_bar_blur.clamp(0.0, 1.0);
        self.find_bar_refraction = self.find_bar_refraction.clamp(0.0, 1.0);
        self.gradient_angle = self.gradient_angle.rem_euclid(360.0);
        self.gradient_intensity = self.gradient_intensity.clamp(0.0, 1.0);
        self.border_radius = self.border_radius.clamp(0.0, 48.0);
        self.inner_padding = self.inner_padding.clamp(4.0, 48.0);
        self.inset_outline_thickness = self.inset_outline_thickness.clamp(0.0, 6.0);
        self.inset_outline_offset = self.inset_outline_offset.clamp(0.0, 12.0);
        self.inset_outline_alpha = self.inset_outline_alpha.clamp(0.0, 1.0);
        self.font_size = self.font_size.clamp(8.0, 32.0);
        self.line_height = self.line_height.clamp(1.0, 2.0);
        self.caret_speed = self.caret_speed.clamp(5.0, 60.0);
        self.notify_threshold_secs = self.notify_threshold_secs.clamp(1.0, 300.0);
        self.scrollback_lines = self.scrollback_lines.clamp(500, 100_000);
    }

    pub fn effective_border_radius(&self, is_snapped_or_tiled: bool) -> f32 {
        if is_snapped_or_tiled && self.sharp_corners_when_snapped {
            0.0
        } else {
            self.border_radius
        }
    }

    pub fn effective_opacity(&self, is_snapped_or_tiled: bool) -> f32 {
        if is_snapped_or_tiled && self.opaque_when_snapped {
            1.0
        } else {
            self.opacity
        }
    }

    pub fn effective_blur_refraction(&self, is_snapped_or_tiled: bool) -> bool {
        self.bg_blur_refraction && !(is_snapped_or_tiled && self.opaque_when_snapped)
    }

    pub fn effective_x11_blur(&self, is_snapped_or_tiled: bool) -> bool {
        (self.bg_blur_refraction || self.x11_compositor_blur)
            && !(is_snapped_or_tiled && self.opaque_when_snapped)
    }

    pub fn effective_macos_liquid_glass(&self, is_snapped_or_tiled: bool) -> bool {
        self.macos_liquid_glass && !(is_snapped_or_tiled && self.opaque_when_snapped)
    }

    pub fn blur_refresh_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(1.0 / self.blur_refresh_hz.clamp(5, 120) as f64)
    }

    pub fn resolved_sftp_local_dir(&self) -> PathBuf {
        let trimmed = self.sftp_local_start_dir.trim();
        let home = std::env::var("HOME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let resolved = if trimmed.is_empty() {
            home.unwrap_or_else(|| "/".to_string())
        } else if trimmed == "~" {
            home.unwrap_or_else(|| "/".to_string())
        } else if let Some(rest) = trimmed.strip_prefix("~/") {
            match home {
                Some(h) => format!("{}/{}", h.trim_end_matches('/'), rest),
                None => format!("/{rest}"),
            }
        } else {
            trimmed.to_string()
        };
        PathBuf::from(resolved)
    }

    pub fn resolved_sftp_remote_dir(&self) -> String {
        let trimmed = self.sftp_remote_start_dir.trim();
        if trimmed.is_empty() {
            "/".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

pub fn relative_luminance(rgb: [u8; 3]) -> f32 {
    fn chan(v: u8) -> f32 {
        let s = v as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * chan(rgb[0]) + 0.7152 * chan(rgb[1]) + 0.0722 * chan(rgb[2])
}

pub fn is_light_color(rgb: [u8; 3]) -> bool {
    relative_luminance(rgb) > 0.42
}

pub fn display_version() -> String {
    format_display_version(env!("CARGO_PKG_VERSION"))
}

pub fn format_display_version(semver: &str) -> String {
    let mut parts = semver.split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    format!("{major}.{minor:02}.{patch:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_defaults() {
        let mut cfg = Config::default();
        assert!(!cfg.show_command_timer, "command timer must be off by default");
        assert!(!cfg.setup_completed);
        assert!(
            !cfg.bg_blur_refraction,
            "background blur & refraction must be opt-in (off by default)"
        );
        assert!(
            !cfg.x11_compositor_blur,
            "compositor blur must default to false"
        );
        assert!(
            !cfg.macos_liquid_glass,
            "macOS Liquid Glass must be opt-in (default false)"
        );
        assert!(cfg.sharp_corners_when_snapped);
        assert!(cfg.opaque_when_snapped);
        assert_eq!(
            display_version(),
            format_display_version(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(format_display_version("0.2.0"), "0.02.000");
        assert_eq!(format_display_version("0.3.0"), "0.03.000");

        let preset = ThemePreset::by_name("tokyo").expect("tokyo theme exists");
        cfg.apply_theme(&preset);
        assert_eq!(cfg.theme_name, "Tokyo Night");

        let toml_str = toml::to_string_pretty(&cfg).unwrap();
        let decoded: Config = toml::from_str(&toml_str).unwrap();
        assert_eq!(decoded.theme_name, "Tokyo Night");
        assert_eq!(decoded.accent_color, preset.accent);
        assert!(!decoded.bg_blur_refraction);
        assert!(!decoded.x11_compositor_blur);
        assert!(!decoded.macos_liquid_glass);

        // Explicit opt-in roundtrip for macos_liquid_glass
        cfg.macos_liquid_glass = true;
        let roundtrip_lg: Config =
            toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        assert!(roundtrip_lg.macos_liquid_glass);
        assert!(roundtrip_lg.effective_macos_liquid_glass(false));
        assert!(!roundtrip_lg.effective_macos_liquid_glass(true));

        // Existing config.toml files without snap/blur fields must preserve defaults safely.
        let legacy: Config = toml::from_str("border_radius = 18.0\nopacity = 0.72\n").unwrap();
        assert!(legacy.sharp_corners_when_snapped);
        assert!(legacy.opaque_when_snapped);
        assert!(!legacy.bg_blur_refraction);
        assert!(!legacy.x11_compositor_blur);
        assert!(!legacy.macos_liquid_glass);
        assert_eq!(legacy.blur_refresh_hz, 30);
        assert!((legacy.border_radius - 18.0).abs() < f32::EPSILON);
        assert!((legacy.opacity - 0.72).abs() < f32::EPSILON);
    }

    #[test]
    fn blur_refresh_hz_defaults_clamps_and_roundtrips() {
        let mut cfg = Config::default();
        assert_eq!(cfg.blur_refresh_hz, 30);

        cfg.blur_refresh_hz = 1;
        cfg.clamp_values();
        assert_eq!(cfg.blur_refresh_hz, 5);

        cfg.blur_refresh_hz = 240;
        cfg.clamp_values();
        assert_eq!(cfg.blur_refresh_hz, 120);

        cfg.blur_refresh_hz = 60;
        let encoded = toml::to_string_pretty(&cfg).unwrap();
        let decoded: Config = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.blur_refresh_hz, 60);
        assert_eq!(
            decoded.blur_refresh_interval(),
            std::time::Duration::from_secs_f64(1.0 / 60.0)
        );
    }

    #[test]
    fn snapped_effective_values_cover_all_toggle_combinations() {
        let mut cfg = Config {
            border_radius: 24.0,
            opacity: 0.78,
            x11_compositor_blur: true,
            ..Default::default()
        };

        let cases = [
            // (sharp, opaque, snapped_radius, snapped_opacity, snapped_blur)
            (true, true, 0.0, 1.0, false),
            (true, false, 0.0, 0.78, true),
            (false, true, 24.0, 1.0, false),
            (false, false, 24.0, 0.78, true),
        ];

        for (sharp, opaque, exp_r, exp_o, exp_blur) in cases {
            cfg.sharp_corners_when_snapped = sharp;
            cfg.opaque_when_snapped = opaque;

            // Floating always uses configured values
            assert!((cfg.effective_border_radius(false) - 24.0).abs() < f32::EPSILON);
            assert!((cfg.effective_opacity(false) - 0.78).abs() < f32::EPSILON);
            assert!(cfg.effective_x11_blur(false));

            // Snapped / tiled / maximized respects independent toggles
            assert!(
                (cfg.effective_border_radius(true) - exp_r).abs() < f32::EPSILON,
                "sharp={sharp}, opaque={opaque}"
            );
            assert!(
                (cfg.effective_opacity(true) - exp_o).abs() < f32::EPSILON,
                "sharp={sharp}, opaque={opaque}"
            );
            assert_eq!(
                cfg.effective_x11_blur(true),
                exp_blur,
                "sharp={sharp}, opaque={opaque}"
            );
        }

        // Disabled x11_compositor_blur stays false even when snapped with opaque=false
        cfg.x11_compositor_blur = false;
        cfg.opaque_when_snapped = false;
        assert!(!cfg.effective_x11_blur(true));
        assert!(!cfg.effective_x11_blur(false));
    }

    #[test]
    fn solarized_themes_and_light_detection() {
        let dark = ThemePreset::by_name("solarized-dark").expect("Solarized Dark exists");
        assert_eq!(dark.name, "Solarized Dark");
        assert!(!is_light_color(dark.bg));

        let light = ThemePreset::by_name("solarized-light").expect("Solarized Light exists");
        assert_eq!(light.name, "Solarized Light");
        assert!(is_light_color(light.bg));

        let mut cfg = Config { opacity: 0.75, ..Default::default() };
        cfg.apply_theme(&light);
        assert!(cfg.is_light_theme());
        assert!(cfg.opacity >= 0.88);
    }

    #[test]
    fn find_bar_glass_settings_default_clamp_and_roundtrip() {
        let mut cfg = Config::default();
        assert!((cfg.find_bar_opacity - 0.72).abs() < f32::EPSILON);
        assert!((cfg.find_bar_border_radius - 24.0).abs() < f32::EPSILON);
        assert!((cfg.find_bar_blur - 0.45).abs() < f32::EPSILON);
        assert!((cfg.find_bar_refraction - 0.55).abs() < f32::EPSILON);

        cfg.find_bar_opacity = 0.01;
        cfg.find_bar_border_radius = 99.0;
        cfg.find_bar_blur = 2.0;
        cfg.find_bar_refraction = -1.0;
        cfg.clamp_values();

        assert!((cfg.find_bar_opacity - 0.15).abs() < f32::EPSILON);
        assert!((cfg.find_bar_border_radius - 32.0).abs() < f32::EPSILON);
        assert!((cfg.find_bar_blur - 1.0).abs() < f32::EPSILON);
        assert!((cfg.find_bar_refraction - 0.0).abs() < f32::EPSILON);

        let encoded = toml::to_string_pretty(&cfg).unwrap();
        let decoded: Config = toml::from_str(&encoded).unwrap();
        assert!((decoded.find_bar_opacity - 0.15).abs() < f32::EPSILON);
        assert!((decoded.find_bar_border_radius - 32.0).abs() < f32::EPSILON);
    }

    #[test]
    fn sftp_start_dir_defaults_expansion_and_roundtrip() {
        let mut cfg = Config::default();
        assert_eq!(cfg.resolved_sftp_remote_dir(), "/");
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            assert_eq!(cfg.resolved_sftp_local_dir(), PathBuf::from(home.trim()));
        }

        // Empty local falls back cleanly to HOME (or "/").
        cfg.sftp_local_start_dir = "   ".to_string();
        let fallback_local = cfg.resolved_sftp_local_dir();
        assert!(!fallback_local.as_os_str().is_empty());

        // Tilde expansion.
        cfg.sftp_local_start_dir = "~/Projects".to_string();
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            assert_eq!(
                cfg.resolved_sftp_local_dir(),
                PathBuf::from(format!("{}/Projects", home.trim().trim_end_matches('/')))
            );
        }

        // Empty remote falls back to "/".
        cfg.sftp_remote_start_dir = " ".to_string();
        assert_eq!(cfg.resolved_sftp_remote_dir(), "/");

        // Backwards-compatible legacy config without SFTP fields.
        let legacy: Config = toml::from_str("border_radius = 12.0\n").unwrap();
        assert_eq!(legacy.resolved_sftp_remote_dir(), "/");
        assert!(!legacy.resolved_sftp_local_dir().as_os_str().is_empty());
        assert!(!legacy.sftp_show_hidden);

        // Custom roundtrip.
        cfg.sftp_local_start_dir = "/tmp".to_string();
        cfg.sftp_remote_start_dir = "/var/www".to_string();
        cfg.sftp_show_hidden = true;
        let decoded: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        assert_eq!(decoded.resolved_sftp_local_dir(), PathBuf::from("/tmp"));
        assert_eq!(decoded.resolved_sftp_remote_dir(), "/var/www");
        assert!(decoded.sftp_show_hidden);
    }
}

