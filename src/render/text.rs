use crate::config::Config;
use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent,
    Weight, Wrap,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

const ATLAS_SIZE: u32 = 2048;
const MAX_SHAPED_RUN_CACHE: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ShapedRunKey {
    text: String,
    font_family: String,
    font_size_bits: u32,
    cell_h_bits: u32,
    bold: bool,
    italic: bool,
    ligatures: bool,
    nerd_font_fallback: bool,
}

#[derive(Debug, Clone, Copy)]
struct CachedShapedGlyph {
    cell_idx: usize,
    x_off: f32,
    y_off: f32,
    cache_key: CacheKey,
}

#[derive(Debug, Clone, Copy)]
pub struct AtlasEntry {
    pub uv: [f32; 4],
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub is_color: bool,
}

#[derive(Debug, Clone)]
pub struct CellMetrics {
    pub cell_w: f32,
    pub cell_h: f32,
    pub baseline_offset: f32,
    pub font_size_px: f32,
}

pub struct TextEngine {
    pub font_system: FontSystem,
    pub swash_cache: SwashCache,
    pub available_mono_fonts: Vec<String>,
    pub nerd_fallback_family: Option<String>,
    atlas_rgba: Vec<u8>,
    atlas_x: u32,
    atlas_y: u32,
    atlas_row_h: u32,
    atlas_dirty: bool,
    needs_atlas_reset: bool,
    glyph_cache: HashMap<CacheKey, Option<AtlasEntry>>,
    shaped_run_cache: HashMap<ShapedRunKey, Arc<[CachedShapedGlyph]>>,
    cached_metrics_key: Option<(String, u32, u32)>,
    cached_metrics: CellMetrics,
}

impl TextEngine {
    pub fn new() -> Self {
        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();

        let mut mono_set = BTreeSet::new();
        let mut nerd_fallback: Option<String> = None;

        for face in font_system.db().faces() {
            if let Some((fam, _)) = face.families.first() {
                let lc = fam.to_lowercase();
                if face.monospaced
                    || lc.contains("mono")
                    || lc.contains("code")
                    || lc.contains("console")
                    || lc.contains("nerd")
                {
                    mono_set.insert(fam.clone());
                }
                if lc.contains("symbols nerd font")
                    || (nerd_fallback.is_none() && lc.contains("nerd font"))
                {
                    nerd_fallback = Some(fam.clone());
                }
            }
        }

        let available_mono_fonts: Vec<String> = mono_set.into_iter().collect();

        Self {
            font_system,
            swash_cache,
            available_mono_fonts,
            nerd_fallback_family: nerd_fallback,
            atlas_rgba: vec![0u8; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize],
            atlas_x: 1,
            atlas_y: 1,
            atlas_row_h: 0,
            atlas_dirty: true,
            needs_atlas_reset: false,
            glyph_cache: HashMap::new(),
            shaped_run_cache: HashMap::new(),
            cached_metrics_key: None,
            cached_metrics: CellMetrics {
                cell_w: 9.0,
                cell_h: 19.0,
                baseline_offset: 14.0,
                font_size_px: 14.5,
            },
        }
    }

    pub fn invalidate_atlas(&mut self) {
        self.glyph_cache.clear();
        self.shaped_run_cache.clear();
        self.atlas_rgba.fill(0);
        self.atlas_x = 1;
        self.atlas_y = 1;
        self.atlas_row_h = 0;
        self.atlas_dirty = true;
        self.needs_atlas_reset = false;
        self.cached_metrics_key = None;
    }

    /// Resets the glyph atlas cleanly at frame boundaries (>85% full or pending overflow)
    /// so in-frame quads never lose their UVs due to mid-frame clears.
    pub fn prepare_frame(&mut self) {
        if self.needs_atlas_reset || self.atlas_y >= (ATLAS_SIZE * 85) / 100 {
            self.glyph_cache.clear();
            self.atlas_rgba.fill(0);
            self.atlas_x = 1;
            self.atlas_y = 1;
            self.atlas_row_h = 0;
            self.atlas_dirty = true;
            self.needs_atlas_reset = false;
        }
    }

    pub fn measure_metrics(&mut self, cfg: &Config, scale_factor: f32) -> CellMetrics {
        let font_px = (cfg.font_size * scale_factor).round().max(8.0);
        let line_px = (font_px * cfg.line_height).round().max(font_px + 2.0);
        let key = (
            cfg.font_family.clone(),
            font_px.to_bits(),
            line_px.to_bits(),
        );
        if self.cached_metrics_key.as_ref() == Some(&key) {
            return self.cached_metrics.clone();
        }

        let metrics = Metrics::new(font_px, line_px);
        let mut buf = Buffer::new(&mut self.font_system, metrics);
        let fam = self.resolve_family(&cfg.font_family);
        let attrs = Attrs::new().family(fam);
        {
            let mut b = buf.borrow_with(&mut self.font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some(500.0), Some(line_px * 2.0));
            b.set_text("MMMM", &attrs, Shaping::Basic, None);
            b.shape_until_scroll(true);
        }

        let mut cell_w = (font_px * 0.6).round().max(5.0);
        let mut baseline = (line_px * 0.78).round();
        if let Some(run) = buf.layout_runs().next() {
            if let Some(g) = run.glyphs.first()
                && g.w > 2.0
            {
                cell_w = g.w.round().max(5.0);
            }
            baseline = run.line_y.round();
        }

        let computed = CellMetrics {
            cell_w,
            cell_h: line_px,
            baseline_offset: baseline,
            font_size_px: font_px,
        };
        self.cached_metrics_key = Some(key);
        self.cached_metrics = computed.clone();
        computed
    }

    pub fn resolve_family<'a>(&self, preferred: &'a str) -> Family<'a> {
        let trimmed = preferred.trim();
        if !trimmed.is_empty()
            && self
                .font_system
                .db()
                .faces()
                .any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(trimmed)))
        {
            Family::Name(trimmed)
        } else {
            Family::Monospace
        }
    }

    /// Shapes a contiguous styled run (e.g. a slice of cells with uniform bold/italic/color)
    /// and returns positioned glyph entries ready for GPU quad generation.
    #[allow(clippy::too_many_arguments)]
    pub fn shape_run(
        &mut self,
        text: &str,
        col_offsets: &[usize],
        cfg: &Config,
        metrics: &CellMetrics,
        bold: bool,
        italic: bool,
        origin_x: f32,
        origin_y: f32,
    ) -> Vec<(f32, f32, AtlasEntry)> {
        if text.is_empty() {
            return Vec::new();
        }

        let run_key = ShapedRunKey {
            text: text.to_string(),
            font_family: cfg.font_family.clone(),
            font_size_bits: metrics.font_size_px.to_bits(),
            cell_h_bits: metrics.cell_h.to_bits(),
            bold,
            italic,
            ligatures: cfg.ligatures,
            nerd_font_fallback: cfg.nerd_font_fallback,
        };

        let cached_glyphs: Arc<[CachedShapedGlyph]> =
            if let Some(cached) = self.shaped_run_cache.get(&run_key) {
                Arc::clone(cached)
            } else {
                let cosmic_metrics = Metrics::new(metrics.font_size_px, metrics.cell_h);
                let fam = self.resolve_family(&cfg.font_family);
                let mut attrs = Attrs::new()
                    .family(fam)
                    .weight(if bold { Weight::BOLD } else { Weight::NORMAL })
                    .style(if italic { Style::Italic } else { Style::Normal });

                // If the run is purely Nerd Font PUA icons and a Nerd Font is installed, hint it cleanly
                let all_pua = text.chars().all(is_nerd_pua);
                if all_pua
                    && cfg.nerd_font_fallback
                    && let Some(nf) = self.nerd_fallback_family.as_deref()
                {
                    attrs = attrs.family(Family::Name(nf));
                }

                let shaping = if cfg.ligatures {
                    Shaping::Advanced
                } else {
                    Shaping::Basic
                };

                let mut buf = Buffer::new(&mut self.font_system, cosmic_metrics);
                {
                    let mut b = buf.borrow_with(&mut self.font_system);
                    b.set_wrap(Wrap::None);
                    b.set_size(Some(10000.0), Some(metrics.cell_h * 2.0));
                    b.set_text(text, &attrs, shaping, None);
                    b.shape_until_scroll(true);
                }

                // Map byte offsets in `text` back to terminal cell indices in `col_offsets`
                let mut byte_to_cell_idx: Vec<usize> = vec![0; text.len() + 1];
                for (cell_i, (b_idx, _)) in text.char_indices().enumerate() {
                    let end_b = text[b_idx..]
                        .char_indices()
                        .nth(1)
                        .map(|(off, _)| b_idx + off)
                        .unwrap_or(text.len());
                    for item in &mut byte_to_cell_idx[b_idx..=end_b] {
                        *item = cell_i.min(col_offsets.len().saturating_sub(1));
                    }
                }

                let mut glyphs = Vec::new();
                for run in buf.layout_runs() {
                    for g in run.glyphs.iter() {
                        let start_b = g.start.min(text.len());
                        let cell_idx = byte_to_cell_idx[start_b];
                        let (cache_key, phys_x, phys_y) = cosmic_text::CacheKey::new(
                            g.font_id,
                            g.glyph_id,
                            g.font_size,
                            (0.0, 0.0),
                            g.font_weight,
                            g.cache_key_flags,
                        );
                        glyphs.push(CachedShapedGlyph {
                            cell_idx,
                            x_off: g.font_size * g.x_offset + phys_x as f32,
                            y_off: g.font_size * g.y_offset - phys_y as f32,
                            cache_key,
                        });
                    }
                }

                if self.shaped_run_cache.len() >= MAX_SHAPED_RUN_CACHE {
                    self.shaped_run_cache.clear();
                }
                let arc: Arc<[CachedShapedGlyph]> = glyphs.into();
                self.shaped_run_cache.insert(run_key, Arc::clone(&arc));
                arc
            };

        let mut out = Vec::with_capacity(cached_glyphs.len());
        let baseline_y = (origin_y + metrics.baseline_offset).round();

        for cg in cached_glyphs.iter() {
            let col = col_offsets[cg.cell_idx.min(col_offsets.len().saturating_sub(1))];
            let cell_x = (origin_x + (col as f32) * metrics.cell_w).round();

            let Some(entry) = self.get_or_rasterize(cg.cache_key) else {
                continue;
            };

            let gx = (cell_x + cg.x_off + entry.left as f32).round();
            let gy = (baseline_y - cg.y_off - entry.top as f32).round();
            out.push((gx, gy, entry));
        }

        out
    }

    pub fn get_or_rasterize(&mut self, key: CacheKey) -> Option<AtlasEntry> {
        if let Some(cached) = self.glyph_cache.get(&key) {
            return *cached;
        }
        let img = self.swash_cache.get_image(&mut self.font_system, key).clone();
        let Some(img) = img else {
            self.glyph_cache.insert(key, None);
            return None;
        };

        let w = img.placement.width;
        let h = img.placement.height;
        if w == 0 || h == 0 {
            self.glyph_cache.insert(key, None);
            return None;
        }

        if w + 2 >= ATLAS_SIZE || h + 2 >= ATLAS_SIZE {
            self.glyph_cache.insert(key, None);
            return None;
        }

        if self.atlas_x + w + 1 >= ATLAS_SIZE {
            self.atlas_x = 1;
            self.atlas_y += self.atlas_row_h + 1;
            self.atlas_row_h = 0;
        }
        if self.atlas_y + h + 1 >= ATLAS_SIZE {
            // Defer atlas wipe to the next frame boundary so earlier quads in this frame stay valid.
            self.needs_atlas_reset = true;
            return None;
        }

        let ax = self.atlas_x;
        let ay = self.atlas_y;
        self.atlas_x += w + 1;
        self.atlas_row_h = self.atlas_row_h.max(h);

        let is_color = matches!(img.content, SwashContent::Color);
        match img.content {
            SwashContent::Mask => {
                for row in 0..h {
                    let src_start = (row * w) as usize;
                    let dst_start = (((ay + row) * ATLAS_SIZE + ax) * 4) as usize;
                    for col in 0..w as usize {
                        let a = img.data[src_start + col];
                        let d = dst_start + col * 4;
                        self.atlas_rgba[d] = 255;
                        self.atlas_rgba[d + 1] = 255;
                        self.atlas_rgba[d + 2] = 255;
                        self.atlas_rgba[d + 3] = a;
                    }
                }
            }
            SwashContent::Color => {
                for row in 0..h {
                    let src_start = (row * w * 4) as usize;
                    let dst_start = (((ay + row) * ATLAS_SIZE + ax) * 4) as usize;
                    let len = (w * 4) as usize;
                    self.atlas_rgba[dst_start..dst_start + len]
                        .copy_from_slice(&img.data[src_start..src_start + len]);
                }
            }
            SwashContent::SubpixelMask => {
                for row in 0..h {
                    let src_start = (row * w * 3) as usize;
                    let dst_start = (((ay + row) * ATLAS_SIZE + ax) * 4) as usize;
                    for col in 0..w as usize {
                        let r = img.data[src_start + col * 3];
                        let g = img.data[src_start + col * 3 + 1];
                        let b = img.data[src_start + col * 3 + 2];
                        let a = ((r as u16 + g as u16 + b as u16) / 3) as u8;
                        let d = dst_start + col * 4;
                        self.atlas_rgba[d] = 255;
                        self.atlas_rgba[d + 1] = 255;
                        self.atlas_rgba[d + 2] = 255;
                        self.atlas_rgba[d + 3] = a;
                    }
                }
            }
        }

        self.atlas_dirty = true;
        let af = ATLAS_SIZE as f32;
        let entry = AtlasEntry {
            uv: [
                ax as f32 / af,
                ay as f32 / af,
                (ax + w) as f32 / af,
                (ay + h) as f32 / af,
            ],
            left: img.placement.left,
            top: img.placement.top,
            width: w,
            height: h,
            is_color,
        };
        self.glyph_cache.insert(key, Some(entry));
        Some(entry)
    }

    pub fn upload_atlas_if_dirty(&mut self, queue: &wgpu::Queue, texture: &wgpu::Texture) {
        if !self.atlas_dirty {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &self.atlas_rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_SIZE * 4),
                rows_per_image: Some(ATLAS_SIZE),
            },
            wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
        );
        self.atlas_dirty = false;
    }

    pub fn atlas_dimensions() -> u32 {
        ATLAS_SIZE
    }
}

fn is_nerd_pua(c: char) -> bool {
    let cp = c as u32;
    (0xE000..=0xF8FF).contains(&cp) || (0xF0000..=0xFFFFD).contains(&cp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_align_to_single_cell_width_grid() {
        let mut engine = TextEngine::new();
        let cfg = Config::default();
        let metrics = engine.measure_metrics(&cfg, 1.0);
        let text = "ayaan@tuffpc";
        let cols: Vec<usize> = (0..text.len()).collect();
        let glyphs = engine.shape_run(text, &cols, &cfg, &metrics, false, false, 100.0, 50.0);
        assert_eq!(glyphs.len(), text.len());
        // Last glyph ('c' at col 11) must sit near 100.0 + 11 * cell_w (never 2x)
        let last_x = glyphs.last().unwrap().0;
        let expected_cell_x = 100.0 + 11.0 * metrics.cell_w;
        assert!(
            (last_x - expected_cell_x).abs() < metrics.cell_w,
            "last_x={last_x} drifted from expected_cell_x={expected_cell_x} (cell_w={})",
            metrics.cell_w
        );
    }

    #[test]
    fn shaped_run_cache_and_deferred_atlas_reset_work() {
        let mut engine = TextEngine::new();
        let cfg = Config::default();
        let metrics = engine.measure_metrics(&cfg, 1.0);
        let text = "abc";
        let g1 = engine.shape_run(text, &[0, 1, 2], &cfg, &metrics, false, false, 10.0, 20.0);
        assert_eq!(engine.shaped_run_cache.len(), 1);
        let g2 = engine.shape_run(text, &[2, 3, 4], &cfg, &metrics, false, false, 10.0, 20.0);
        assert_eq!(engine.shaped_run_cache.len(), 1);
        assert_eq!(g1.len(), g2.len());
        assert!((g2[0].0 - g1[0].0 - 2.0 * metrics.cell_w).abs() <= 1.0);

        // prepare_frame resets when atlas exceeds 85% height
        engine.atlas_y = (ATLAS_SIZE * 86) / 100;
        engine.prepare_frame();
        assert_eq!(engine.atlas_y, 1);
        assert!(engine.glyph_cache.is_empty());

        // Mid-frame overflow must preserve already-cached glyphs until next prepare_frame()
        let _ = engine.shape_run("x", &[0], &cfg, &metrics, false, false, 0.0, 0.0);
        let populated_len = engine.glyph_cache.len();
        assert!(populated_len > 0);
        engine.atlas_y = ATLAS_SIZE - 1;
        let overflowed = engine.shape_run("Z", &[0], &cfg, &metrics, false, false, 0.0, 0.0);
        assert!(overflowed.is_empty());
        assert!(engine.needs_atlas_reset);
        assert_eq!(engine.glyph_cache.len(), populated_len);
        engine.prepare_frame();
        assert!(!engine.needs_atlas_reset);
        assert!(engine.glyph_cache.is_empty());
    }
}
