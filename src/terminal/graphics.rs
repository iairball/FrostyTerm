use base64::Engine as _;
use flate2::read::ZlibDecoder;
use icy_sixel::SixelImage;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;

const MAX_UNPLACED_IMAGES: usize = 16;

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width_px: u32,
    pub height_px: u32,
    pub rgba: Arc<Vec<u8>>,
    pub revision: u64,
    pub has_been_placed: bool,
}

#[derive(Debug, Clone)]
pub struct ImagePlacement {
    pub image_id: u32,
    /// Line index in alacritty grid coordinates (0 = top of screen when display_offset == 0; negative = scrollback).
    pub anchor_line: i32,
    pub anchor_col: usize,
    pub rows: u16,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

#[derive(Default)]
struct ChunkAssembly {
    params: HashMap<String, String>,
    payload_b64: String,
}

pub struct GraphicsState {
    next_id: u32,
    revision_counter: u64,
    pub images: HashMap<u32, DecodedImage>,
    pub placements: Vec<ImagePlacement>,
    pending_kitty_chunk: Option<ChunkAssembly>,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            next_id: 1,
            revision_counter: 1,
            images: HashMap::new(),
            placements: Vec::new(),
            pending_kitty_chunk: None,
        }
    }
}

pub enum GraphicsCommandOutcome {
    None,
    Placed {
        rows_to_advance: u16,
        pty_reply: Option<String>,
    },
    PtyReply(String),
}

impl GraphicsState {
    pub fn clear(&mut self) {
        self.images.clear();
        self.placements.clear();
        self.pending_kitty_chunk = None;
    }

    pub fn scroll_placements(&mut self, lines_up: i32, max_scrollback: usize) {
        if lines_up == 0 {
            return;
        }
        let prev_len = self.placements.len();
        let min_line = -(max_scrollback as i32);
        self.placements.retain_mut(|p| {
            p.anchor_line -= lines_up;
            p.anchor_line + (p.rows as i32) >= min_line
        });
        if self.placements.len() < prev_len {
            self.prune_orphaned_images();
        }
    }

    /// Removes images whose placements scrolled off while keeping unplaced `a=t` images
    /// up to `MAX_UNPLACED_IMAGES`.
    fn prune_orphaned_images(&mut self) {
        let active_ids: HashSet<u32> = self.placements.iter().map(|p| p.image_id).collect();
        self.images
            .retain(|id, img| active_ids.contains(id) || !img.has_been_placed);

        let mut unplaced: Vec<(u64, u32)> = self
            .images
            .iter()
            .filter(|(id, img)| !active_ids.contains(id) && !img.has_been_placed)
            .map(|(&id, img)| (img.revision, id))
            .collect();
        if unplaced.len() > MAX_UNPLACED_IMAGES {
            unplaced.sort_unstable();
            let excess = unplaced.len() - MAX_UNPLACED_IMAGES;
            for (_, id) in unplaced.into_iter().take(excess) {
                self.images.remove(&id);
            }
        }
    }

    pub fn handle_sixel(
        &mut self,
        raw_dcs: &[u8],
        cursor_line: i32,
        cursor_col: usize,
        _cell_w: f32,
        cell_h: f32,
    ) -> Option<u16> {
        let decoded = SixelImage::decode(raw_dcs).ok()?;
        let w = decoded.width as u32;
        let h = decoded.height as u32;
        if w == 0 || h == 0 || decoded.pixels.len() < (w * h * 4) as usize {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.revision_counter += 1;

        self.images.insert(
            id,
            DecodedImage {
                width_px: w,
                height_px: h,
                rgba: Arc::new(decoded.pixels),
                revision: self.revision_counter,
                has_been_placed: true,
            },
        );

        let rows = ((h as f32) / cell_h.max(1.0)).ceil().max(1.0) as u16;
        self.placements.push(ImagePlacement {
            image_id: id,
            anchor_line: cursor_line,
            anchor_col: cursor_col,
            rows,
            pixel_w: w,
            pixel_h: h,
        });
        Some(rows)
    }

    pub fn handle_kitty_apc(
        &mut self,
        apc_body: &str,
        cursor_line: i32,
        cursor_col: usize,
        cell_w: f32,
        cell_h: f32,
    ) -> GraphicsCommandOutcome {
        let (header, payload) = match apc_body.split_once(';') {
            Some((h, p)) => (h, p),
            None => (apc_body, ""),
        };

        let mut params = parse_kitty_params(header);

        // Handle chunked transfers (`m=1` continues, `m=0` finishes)
        let more = params.get("m").map(|s| s.as_str()) == Some("1");
        let full_payload = if let Some(mut chunk) = self.pending_kitty_chunk.take() {
            chunk.payload_b64.push_str(payload);
            for (k, v) in chunk.params {
                params.entry(k).or_insert(v);
            }
            if more {
                self.pending_kitty_chunk = Some(ChunkAssembly {
                    params,
                    payload_b64: chunk.payload_b64,
                });
                return GraphicsCommandOutcome::None;
            }
            chunk.payload_b64
        } else if more {
            self.pending_kitty_chunk = Some(ChunkAssembly {
                params,
                payload_b64: payload.to_string(),
            });
            return GraphicsCommandOutcome::None;
        } else {
            payload.to_string()
        };

        let action = params.get("a").map(|s| s.as_str()).unwrap_or("T");
        let quiet = params
            .get("q")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(0);
        let requested_id = params.get("i").and_then(|s| s.parse::<u32>().ok());

        if action == "q" {
            let reply_id = requested_id.unwrap_or(1);
            if quiet == 2 {
                return GraphicsCommandOutcome::None;
            }
            return GraphicsCommandOutcome::PtyReply(format!("\x1b_Gi={reply_id};OK\x1b\\"));
        }

        if action == "d" {
            let d = params.get("d").map(|s| s.as_str()).unwrap_or("a");
            match d {
                "a" | "A" => {
                    self.placements.clear();
                    if d == "A" {
                        self.images.clear();
                    }
                }
                "i" | "I" => {
                    if let Some(id) = requested_id {
                        self.placements.retain(|p| p.image_id != id);
                        if d == "I" {
                            self.images.remove(&id);
                        }
                    }
                }
                _ => {}
            }
            return GraphicsCommandOutcome::None;
        }

        let image_id = if action == "p" {
            match requested_id {
                Some(id) if self.images.contains_key(&id) => id,
                _ => return GraphicsCommandOutcome::None,
            }
        } else {
            // Decode image bytes for `a=t` or `a=T`
            let Ok(raw_bytes) = decode_kitty_payload(&full_payload, &params) else {
                if quiet == 0
                    && let Some(id) = requested_id
                {
                    return GraphicsCommandOutcome::PtyReply(format!(
                        "\x1b_Gi={id};EINVAL:bad image payload\x1b\\"
                    ));
                }
                return GraphicsCommandOutcome::None;
            };
            let Some((rgba, w, h)) = decode_kitty_pixels(&raw_bytes, &params) else {
                return GraphicsCommandOutcome::None;
            };
            let id = requested_id.unwrap_or_else(|| {
                let nid = self.next_id;
                self.next_id = self.next_id.wrapping_add(1).max(1);
                nid
            });
            self.revision_counter += 1;
            self.images.insert(
                id,
                DecodedImage {
                    width_px: w,
                    height_px: h,
                    rgba: Arc::new(rgba),
                    revision: self.revision_counter,
                    has_been_placed: action != "t",
                },
            );
            if action == "t" {
                self.prune_orphaned_images();
            }
            id
        };

        let pty_reply = if quiet == 0 && requested_id.is_some() {
            Some(format!("\x1b_Gi={image_id};OK\x1b\\"))
        } else {
            None
        };

        if action == "t" {
            return match pty_reply {
                Some(r) => GraphicsCommandOutcome::PtyReply(r),
                None => GraphicsCommandOutcome::None,
            };
        }

        // `a=T` or `a=p`: place image at cursor
        let (cols, rows) = {
            let Some(img) = self.images.get_mut(&image_id) else {
                return GraphicsCommandOutcome::None;
            };
            img.has_been_placed = true;
            let cols = params
                .get("c")
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|&c| c > 0)
                .unwrap_or_else(|| {
                    ((img.width_px as f32) / cell_w.max(1.0)).ceil().max(1.0) as u16
                });
            let rows = params
                .get("r")
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|&r| r > 0)
                .unwrap_or_else(|| {
                    ((img.height_px as f32) / cell_h.max(1.0)).ceil().max(1.0) as u16
                });
            (cols, rows)
        };

        let pixel_w = (cols as f32 * cell_w).round().max(1.0) as u32;
        let pixel_h = (rows as f32 * cell_h).round().max(1.0) as u32;

        self.placements.push(ImagePlacement {
            image_id,
            anchor_line: cursor_line,
            anchor_col: cursor_col,
            rows,
            pixel_w,
            pixel_h,
        });

        let no_move_cursor = params.get("C").map(|s| s.as_str()) == Some("1");
        GraphicsCommandOutcome::Placed {
            rows_to_advance: if no_move_cursor { 0 } else { rows },
            pty_reply,
        }
    }
}

fn parse_kitty_params(header: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in header.split(',') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn decode_kitty_payload(b64: &str, params: &HashMap<String, String>) -> Result<Vec<u8>, ()> {
    let clean: String = b64.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .map_err(|_| ())?;

    if params.get("o").map(|s| s.as_str()) == Some("z") {
        let mut z = ZlibDecoder::new(decoded.as_slice());
        let mut out = Vec::new();
        z.read_to_end(&mut out).map_err(|_| ())?;
        Ok(out)
    } else {
        Ok(decoded)
    }
}

fn decode_kitty_pixels(
    raw: &[u8],
    params: &HashMap<String, String>,
) -> Option<(Vec<u8>, u32, u32)> {
    let fmt = params
        .get("f")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(32);

    match fmt {
        100 => {
            // PNG
            let img = image::load_from_memory(raw).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            Some((img.into_raw(), w, h))
        }
        24 => {
            // RGB
            let w = params.get("s").and_then(|s| s.parse::<u32>().ok())?;
            let h = params.get("v").and_then(|s| s.parse::<u32>().ok())?;
            let expected = (w as usize) * (h as usize) * 3;
            if raw.len() < expected || w == 0 || h == 0 {
                return None;
            }
            let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for px in raw[..expected].chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            Some((rgba, w, h))
        }
        32 => {
            // RGBA
            let w = params.get("s").and_then(|s| s.parse::<u32>().ok())?;
            let h = params.get("v").and_then(|s| s.parse::<u32>().ok())?;
            let expected = (w as usize) * (h as usize) * 4;
            if raw.len() < expected || w == 0 || h == 0 {
                return None;
            }
            Some((raw[..expected].to_vec(), w, h))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_kitty_query_and_rgba_placement() {
        let mut gfx = GraphicsState::default();
        match gfx.handle_kitty_apc("a=q,i=9;", 0, 0, 10.0, 20.0) {
            GraphicsCommandOutcome::PtyReply(r) => assert_eq!(r, "\x1b_Gi=9;OK\x1b\\"),
            _ => panic!("expected OK reply"),
        }

        // 1x1 red RGBA pixel
        let b64 = base64::engine::general_purpose::STANDARD.encode([255u8, 0, 0, 255]);
        let apc = format!("a=T,f=32,s=1,v=1,i=10;{b64}");
        match gfx.handle_kitty_apc(&apc, 3, 2, 10.0, 20.0) {
            GraphicsCommandOutcome::Placed { rows_to_advance, .. } => {
                assert_eq!(rows_to_advance, 1);
            }
            _ => panic!("expected placement"),
        }
        assert_eq!(gfx.placements.len(), 1);
        assert_eq!(gfx.images[&10].rgba.as_slice(), &[255, 0, 0, 255]);
    }

    #[test]
    fn decodes_sixel_dcs_image() {
        let mut gfx = GraphicsState::default();
        let sixel = b"\x1bPq#0;2;100;0;0#0~-\x1b\\";
        let rows = gfx.handle_sixel(sixel, 0, 0, 10.0, 20.0);
        assert!(rows.is_some());
        assert_eq!(gfx.placements.len(), 1);
    }

    #[test]
    fn scroll_eviction_prunes_orphaned_images_and_preserves_unplaced_a_t() {
        let mut gfx = GraphicsState::default();
        let b64 = base64::engine::general_purpose::STANDARD.encode([255u8, 0, 0, 255]);

        // Image 1 placed high up (will scroll out of scrollback)
        gfx.handle_kitty_apc(&format!("a=T,f=32,s=1,v=1,i=1;{b64}"), -9, 0, 10.0, 20.0);
        // Image 2 placed near current cursor (stays alive)
        gfx.handle_kitty_apc(&format!("a=T,f=32,s=1,v=1,i=2;{b64}"), 5, 0, 10.0, 20.0);
        // Image 3 preloaded via `a=t` (no placement yet, should remain cached)
        gfx.handle_kitty_apc(&format!("a=t,f=32,s=1,v=1,i=3;{b64}"), 5, 0, 10.0, 20.0);

        assert_eq!(gfx.images.len(), 3);
        // Scroll up 5 lines with max_scrollback = 10 -> image 1 moves to -14 + 1 = -13 (< -10) and is evicted
        gfx.scroll_placements(5, 10);
        assert!(!gfx.images.contains_key(&1), "evicted image should be pruned");
        assert!(gfx.images.contains_key(&2), "active placed image must stay");
        assert!(gfx.images.contains_key(&3), "unplaced a=t preload must stay");
    }
}

