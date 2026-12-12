use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
#[cfg(target_os = "linux")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use winit::window::Window;
#[cfg(target_os = "linux")]
use x11rb::connection::Connection;
#[cfg(target_os = "linux")]
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, ImageFormat, PropMode};

#[derive(Debug, Clone)]
pub struct CapturedBackdrop {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub content_rev: u64,
    pub rgba: Arc<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub enum BackdropCapture {
    Unchanged,
    Ready(CapturedBackdrop),
    Unavailable,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClampedCrop {
    src_x: i16,
    src_y: i16,
    crop_w: u16,
    crop_h: u16,
    dst_x: usize,
    dst_y: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayServer {
    X11,
    Wayland,
    MacOs,
    Other,
}

impl DisplayServer {
    pub fn detect(window: &Window) -> Self {
        match window.display_handle().map(|h| h.as_raw()) {
            Ok(RawDisplayHandle::Xlib(_)) | Ok(RawDisplayHandle::Xcb(_)) => DisplayServer::X11,
            Ok(RawDisplayHandle::Wayland(_)) => DisplayServer::Wayland,
            Ok(RawDisplayHandle::AppKit(_)) => DisplayServer::MacOs,
            _ => DisplayServer::Other,
        }
    }

    pub fn is_wayland(self) -> bool {
        matches!(self, DisplayServer::Wayland)
    }

    pub fn label(self) -> &'static str {
        match self {
            DisplayServer::X11 => "X11",
            DisplayServer::Wayland => "Wayland",
            DisplayServer::MacOs => "macOS",
            DisplayServer::Other => "Other",
        }
    }
}

#[cfg(target_os = "linux")]
struct X11Atoms {
    wm_state: u32,
    max_v: u32,
    max_h: u32,
    fs: u32,
    gtk_edge: u32,
    workarea: u32,
    current_desktop: u32,
    gtk_frame_extents: u32,
    kde_blur: u32,
    xrootpmap_id: u32,
    esetroot_pmap_id: u32,
}

#[cfg(target_os = "linux")]
struct CachedX11Client {
    conn: x11rb::rust_connection::RustConnection,
    screen_num: usize,
    atoms: X11Atoms,
}

#[cfg(target_os = "linux")]
impl CachedX11Client {
    fn connect() -> Option<Self> {
        let (conn, screen_num) = x11rb::connect(None).ok()?;
        let c_wm_state = conn.intern_atom(false, b"_NET_WM_STATE").ok()?;
        let c_max_v = conn.intern_atom(false, b"_NET_WM_STATE_MAXIMIZED_VERT").ok()?;
        let c_max_h = conn.intern_atom(false, b"_NET_WM_STATE_MAXIMIZED_HORZ").ok()?;
        let c_fs = conn.intern_atom(false, b"_NET_WM_STATE_FULLSCREEN").ok()?;
        let c_gtk_edge = conn.intern_atom(false, b"_GTK_EDGE_CONSTRAINTS").ok()?;
        let c_workarea = conn.intern_atom(false, b"_NET_WORKAREA").ok()?;
        let c_desktop = conn.intern_atom(false, b"_NET_CURRENT_DESKTOP").ok()?;
        let c_extents = conn.intern_atom(false, b"_GTK_FRAME_EXTENTS").ok()?;
        let c_kde_blur = conn
            .intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")
            .ok()?;
        let c_xroot = conn.intern_atom(false, b"_XROOTPMAP_ID").ok()?;
        let c_eset = conn.intern_atom(false, b"ESETROOT_PMAP_ID").ok()?;

        let atoms = X11Atoms {
            wm_state: c_wm_state.reply().ok()?.atom,
            max_v: c_max_v.reply().ok()?.atom,
            max_h: c_max_h.reply().ok()?.atom,
            fs: c_fs.reply().ok()?.atom,
            gtk_edge: c_gtk_edge.reply().ok()?.atom,
            workarea: c_workarea.reply().ok()?.atom,
            current_desktop: c_desktop.reply().ok()?.atom,
            gtk_frame_extents: c_extents.reply().ok()?.atom,
            kde_blur: c_kde_blur.reply().ok()?.atom,
            xrootpmap_id: c_xroot.reply().ok()?.atom,
            esetroot_pmap_id: c_eset.reply().ok()?.atom,
        };
        Some(Self {
            conn,
            screen_num,
            atoms,
        })
    }
}

#[cfg(target_os = "linux")]
fn x11_window_id(window: &Window) -> Option<u32> {
    let raw_win = window.window_handle().ok()?;
    match raw_win.as_raw() {
        RawWindowHandle::Xlib(h) => Some(h.window as u32),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn with_x11_window<T>(
    window: &Window,
    mut f: impl FnMut(u32, &CachedX11Client) -> Result<T, ()>,
) -> Option<T> {
    static CLIENT: OnceLock<Mutex<Option<CachedX11Client>>> = OnceLock::new();
    let xid = x11_window_id(window)?;
    let mutex = CLIENT.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().ok()?;
    if guard.is_none() {
        *guard = CachedX11Client::connect();
    }
    if let Some(client) = guard.as_ref() {
        if let Ok(res) = f(xid, client) {
            return Some(res);
        }
        // Drop broken connection and retry once
        *guard = None;
    }
    *guard = CachedX11Client::connect();
    let client = guard.as_ref()?;
    f(xid, client).ok()
}

/// Applies behind-window blur / compositor hints across X11, Wayland, and macOS.
/// Calls `window.set_blur(enable_blur)` and sets/clears `_KDE_NET_WM_BLUR_BEHIND_REGION` on X11.
#[cfg(target_os = "linux")]
pub fn apply_window_compositor_hints(window: &Window, enable_blur: bool) {
    window.set_blur(enable_blur);

    let _ = with_x11_window(window, |xid, client| {
        let extents: [u32; 4] = [0, 0, 0, 0];
        let bytes: Vec<u8> = extents.iter().flat_map(|v| v.to_ne_bytes()).collect();
        client
            .conn
            .change_property(
                PropMode::REPLACE,
                xid,
                client.atoms.gtk_frame_extents,
                AtomEnum::CARDINAL,
                32,
                4,
                &bytes,
            )
            .map_err(|_| ())?;

        if enable_blur {
            let empty_region: [u32; 0] = [];
            client
                .conn
                .change_property(
                    PropMode::REPLACE,
                    xid,
                    client.atoms.kde_blur,
                    AtomEnum::CARDINAL,
                    32,
                    0,
                    bytemuck::cast_slice(&empty_region),
                )
                .map_err(|_| ())?;
        } else {
            client
                .conn
                .delete_property(xid, client.atoms.kde_blur)
                .map_err(|_| ())?;
        }

        client.conn.flush().map_err(|_| ())
    });
}

#[cfg(not(target_os = "linux"))]
pub fn apply_window_compositor_hints(window: &Window, enable_blur: bool) {
    window.set_blur(enable_blur);
}

/// Captures the active monitor's desktop backdrop via `_XROOTPMAP_ID` / `ESETROOT_PMAP_ID`,
/// falling back to the active desktop wallpaper (e.g. GNOME / Mutter) when root pixmap atoms are
/// absent. Comparing against `current_origin` avoids cloning or re-uploading unchanged buffers;
/// setting `force_recapture` bypasses the pixmap-ID-only fast path so in-place pixmap updates
/// are detected on periodic refreshes.
#[cfg(target_os = "linux")]
pub fn capture_x11_backdrop_region(
    window: &Window,
    current_origin: Option<(i32, i32, u32, u32, u64)>,
    force_recapture: bool,
) -> BackdropCapture {
    let monitor_hint = window.current_monitor().map(|mon| {
        let pos = mon.position();
        let sz = mon.size();
        (pos.x, pos.y, sz.width.max(1), sz.height.max(1))
    });

    enum X11PixmapResult {
        Hit(BackdropCapture),
        NoPixmap((i32, i32, u32, u32)),
    }

    let x11_res = with_x11_window(window, |_xid, client| {
        let screen = client.conn.setup().roots.get(client.screen_num).ok_or(())?;
        let (mon_x, mon_y, mon_w, mon_h) = monitor_hint.unwrap_or((
            0,
            0,
            (screen.width_in_pixels as u32).max(1),
            (screen.height_in_pixels as u32).max(1),
        ));

        if let Some(pmap_id) = query_root_pixmap(client, screen.root)
            && let Ok(pmap_geom_cookie) = client.conn.get_geometry(pmap_id)
            && let Ok(pmap_geom) = pmap_geom_cookie.reply()
        {
            if should_skip_x11_pixmap_fetch(
                current_origin,
                mon_x,
                mon_y,
                mon_w,
                mon_h,
                pmap_id,
                force_recapture,
            ) {
                return Ok(X11PixmapResult::Hit(BackdropCapture::Unchanged));
            }
            let pmap_w = pmap_geom.width as i32;
            let pmap_h = pmap_geom.height as i32;
            if let Some(crop) = compute_clamped_crop(mon_x, mon_y, mon_w, mon_h, pmap_w, pmap_h)
                && let Ok(img_cookie) = client.conn.get_image(
                    ImageFormat::Z_PIXMAP,
                    pmap_id,
                    crop.src_x,
                    crop.src_y,
                    crop.crop_w,
                    crop.crop_h,
                    !0,
                )
                && let Ok(img_rep) = img_cookie.reply()
            {
                let bpp = client
                    .conn
                    .setup()
                    .pixmap_formats
                    .iter()
                    .find(|f| f.depth == img_rep.depth)
                    .map(|f| f.bits_per_pixel)
                    .unwrap_or(32);
                let msb_first = client.conn.setup().image_byte_order
                    == x11rb::protocol::xproto::ImageOrder::MSB_FIRST;

                if let Some(rgba) = decode_x11_pixmap_into_rgba(
                    &img_rep.data,
                    bpp,
                    msb_first,
                    crop,
                    mon_w,
                    mon_h,
                ) {
                    return Ok(X11PixmapResult::Hit(finalize_x11_pixmap_capture(
                        current_origin,
                        mon_x,
                        mon_y,
                        mon_w,
                        mon_h,
                        pmap_id,
                        rgba,
                    )));
                }
            }
        }

        Ok(X11PixmapResult::NoPixmap((mon_x, mon_y, mon_w, mon_h)))
    });

    let (mon_x, mon_y, mon_w, mon_h) = match x11_res {
        Some(X11PixmapResult::Hit(cap)) => return cap,
        Some(X11PixmapResult::NoPixmap(geom)) => geom,
        None => return BackdropCapture::Unavailable,
    };

    capture_gnome_wallpaper_region(mon_x, mon_y, mon_w, mon_h, current_origin)
}

#[cfg(target_os = "linux")]
struct CachedWallpaper {
    path: String,
    mtime: Option<std::time::SystemTime>,
    mon_w: u32,
    mon_h: u32,
    content_rev: u64,
    rgba: Arc<Vec<u8>>,
}

#[cfg(target_os = "linux")]
fn wallpaper_cache() -> &'static Mutex<Option<CachedWallpaper>> {
    static CACHE: OnceLock<Mutex<Option<CachedWallpaper>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

#[cfg(any(target_os = "linux", test))]
const WALLPAPER_REV_TAG: u64 = 1u64 << 63;

#[cfg(target_os = "linux")]
fn next_wallpaper_rev() -> u64 {
    static NEXT_REV: AtomicU64 = AtomicU64::new(WALLPAPER_REV_TAG | 1);
    NEXT_REV.fetch_add(1, Ordering::Relaxed)
}

#[cfg(any(target_os = "linux", test))]
fn hash_rgba_sample(width: u32, height: u32, rgba: &[u8]) -> u32 {
    let w = width as usize;
    let h = height as usize;
    let expected_len = w.saturating_mul(h).saturating_mul(4);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mix_bytes = |h_state: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h_state ^= u64::from(b);
            *h_state = h_state.wrapping_mul(0x0100_0000_01b3);
        }
    };
    mix_bytes(&mut hash, &width.to_le_bytes());
    mix_bytes(&mut hash, &height.to_le_bytes());

    if w > 0 && h > 0 && rgba.len() >= expected_len {
        let sample_rows = h.min(32);
        let sample_cols = w.min(64);
        for ri in 0..sample_rows {
            let y = if sample_rows <= 1 {
                0
            } else {
                (ri * (h - 1)) / (sample_rows - 1)
            };
            let row_off = y * w * 4;
            for ci in 0..sample_cols {
                let x = if sample_cols <= 1 {
                    0
                } else {
                    (ci * (w - 1)) / (sample_cols - 1)
                };
                let px = row_off + x * 4;
                mix_bytes(&mut hash, &rgba[px..px + 4]);
            }
        }
    } else {
        mix_bytes(&mut hash, rgba);
    }

    ((hash >> 32) ^ hash) as u32
}

#[cfg(any(target_os = "linux", test))]
fn make_x11_pixmap_content_rev(pmap_id: u32, width: u32, height: u32, rgba: &[u8]) -> u64 {
    let sample_hash = hash_rgba_sample(width, height, rgba);
    (u64::from(pmap_id & 0x7fff_ffff) << 32) | u64::from(sample_hash)
}

#[cfg(any(target_os = "linux", test))]
fn pixmap_id_from_content_rev(rev: u64) -> Option<u32> {
    if (rev & WALLPAPER_REV_TAG) == 0 {
        Some(((rev >> 32) & 0x7fff_ffff) as u32)
    } else {
        None
    }
}

#[cfg(any(target_os = "linux", test))]
fn should_skip_x11_pixmap_fetch(
    current_origin: Option<(i32, i32, u32, u32, u64)>,
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    pmap_id: u32,
    force_recapture: bool,
) -> bool {
    if force_recapture {
        return false;
    }
    let Some((ox, oy, ow, oh, prev_rev)) = current_origin else {
        return false;
    };
    (ox, oy, ow, oh) == (mon_x, mon_y, mon_w, mon_h)
        && pixmap_id_from_content_rev(prev_rev) == Some(pmap_id)
}

#[cfg(any(target_os = "linux", test))]
fn finalize_x11_pixmap_capture(
    current_origin: Option<(i32, i32, u32, u32, u64)>,
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    pmap_id: u32,
    rgba: Vec<u8>,
) -> BackdropCapture {
    let content_rev = make_x11_pixmap_content_rev(pmap_id, mon_w, mon_h, &rgba);
    if current_origin == Some((mon_x, mon_y, mon_w, mon_h, content_rev)) {
        return BackdropCapture::Unchanged;
    }
    BackdropCapture::Ready(CapturedBackdrop {
        origin_x: mon_x,
        origin_y: mon_y,
        width: mon_w,
        height: mon_h,
        content_rev,
        rgba: Arc::new(rgba),
    })
}

#[cfg(target_os = "linux")]
fn gsettings_get(schema: &str, key: &str) -> Option<String> {
    let out = std::process::Command::new("gsettings")
        .args(["get", schema, key])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let unquoted = val.trim_matches('\'').trim_matches('"').to_string();
    if unquoted.is_empty() {
        None
    } else {
        Some(unquoted)
    }
}

#[cfg(target_os = "linux")]
fn active_gnome_wallpaper_path() -> Option<String> {
    let prefer_dark = gsettings_get("org.gnome.desktop.interface", "color-scheme")
        .is_some_and(|s| s.contains("dark"));
    let keys = if prefer_dark {
        ["picture-uri-dark", "picture-uri"]
    } else {
        ["picture-uri", "picture-uri-dark"]
    };
    for key in keys {
        if let Some(uri) = gsettings_get("org.gnome.desktop.background", key)
            && let Some(path) = decode_file_uri(&uri)
            && std::path::Path::new(&path).is_file()
        {
            return Some(path);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn capture_gnome_wallpaper_region(
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    current_origin: Option<(i32, i32, u32, u32, u64)>,
) -> BackdropCapture {
    let Some(path) = active_gnome_wallpaper_path() else {
        return BackdropCapture::Unavailable;
    };
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();

    let Ok(mut guard) = wallpaper_cache().lock() else {
        return BackdropCapture::Unavailable;
    };
    let needs_reload = guard.as_ref().is_none_or(|c| {
        c.path != path || c.mtime != mtime || c.mon_w != mon_w || c.mon_h != mon_h
    });

    if needs_reload {
        let Ok(img) = image::open(&path) else {
            return BackdropCapture::Unavailable;
        };
        let rgba_img = img.to_rgba8();
        let (src_w, src_h) = rgba_img.dimensions();
        if src_w == 0 || src_h == 0 {
            return BackdropCapture::Unavailable;
        }
        // Cover-fit image to monitor resolution (matching GNOME `zoom` wallpaper scaling)
        let scale = (mon_w as f64 / src_w as f64).max(mon_h as f64 / src_h as f64);
        let scaled_w = ((src_w as f64 * scale).round() as u32).max(mon_w);
        let scaled_h = ((src_h as f64 * scale).round() as u32).max(mon_h);
        let resized = image::imageops::resize(
            &rgba_img,
            scaled_w,
            scaled_h,
            image::imageops::FilterType::Triangle,
        );
        let crop_x = (scaled_w - mon_w) / 2;
        let crop_y = (scaled_h - mon_h) / 2;
        let cropped = image::imageops::crop_imm(&resized, crop_x, crop_y, mon_w, mon_h).to_image();
        *guard = Some(CachedWallpaper {
            path,
            mtime,
            mon_w,
            mon_h,
            content_rev: next_wallpaper_rev(),
            rgba: Arc::new(cropped.into_raw()),
        });
    }

    let Some(cached) = guard.as_ref() else {
        return BackdropCapture::Unavailable;
    };
    if current_origin == Some((mon_x, mon_y, cached.mon_w, cached.mon_h, cached.content_rev)) {
        return BackdropCapture::Unchanged;
    }
    BackdropCapture::Ready(CapturedBackdrop {
        origin_x: mon_x,
        origin_y: mon_y,
        width: cached.mon_w,
        height: cached.mon_h,
        content_rev: cached.content_rev,
        rgba: Arc::clone(&cached.rgba),
    })
}

#[cfg(any(target_os = "linux", test))]
fn decode_file_uri(uri: &str) -> Option<String> {
    let raw = uri.strip_prefix("file://")?;
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
fn crop_rgba_region(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    win_x: i32,
    win_y: i32,
    win_w: u32,
    win_h: u32,
) -> Vec<u8> {
    let sw = src_w as i32;
    let sh = src_h as i32;
    let ww = win_w as usize;
    let wh = win_h as usize;
    let mut out = vec![0u8; ww * wh * 4];
    if sw <= 0 || sh <= 0 || src.len() < (src_w as usize * src_h as usize * 4) {
        return out;
    }
    for dy in 0..wh {
        let sy = (win_y + dy as i32).clamp(0, sh - 1) as usize;
        let dst_row = dy * ww * 4;
        let src_row = sy * (src_w as usize) * 4;
        for dx in 0..ww {
            let sx = (win_x + dx as i32).clamp(0, sw - 1) as usize;
            let s = src_row + sx * 4;
            let d = dst_row + dx * 4;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

#[cfg(not(target_os = "linux"))]
pub fn capture_x11_backdrop_region(
    _window: &Window,
    _current_origin: Option<(i32, i32, u32, u32, u64)>,
    _force_recapture: bool,
) -> BackdropCapture {
    BackdropCapture::Unavailable
}

#[cfg(target_os = "linux")]
fn query_root_pixmap(client: &CachedX11Client, root: u32) -> Option<u32> {
    for atom in [client.atoms.xrootpmap_id, client.atoms.esetroot_pmap_id] {
        if let Ok(prop_cookie) = client.conn.get_property(false, root, atom, AtomEnum::PIXMAP, 0, 1)
            && let Ok(prop) = prop_cookie.reply()
            && let Some(pmap) = prop.value32().and_then(|mut it| it.next())
            && pmap != 0
        {
            return Some(pmap);
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn compute_clamped_crop(
    win_x: i32,
    win_y: i32,
    win_w: u32,
    win_h: u32,
    pmap_w: i32,
    pmap_h: i32,
) -> Option<ClampedCrop> {
    if win_w == 0 || win_h == 0 || pmap_w <= 0 || pmap_h <= 0 {
        return None;
    }
    let x0 = win_x.max(0);
    let y0 = win_y.max(0);
    let x1 = win_x.saturating_add(win_w as i32).min(pmap_w);
    let y1 = win_y.saturating_add(win_h as i32).min(pmap_h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let src_x = i16::try_from(x0).ok()?;
    let src_y = i16::try_from(y0).ok()?;
    let crop_w = u16::try_from(x1 - x0).ok()?;
    let crop_h = u16::try_from(y1 - y0).ok()?;
    let dst_x = usize::try_from(x0 - win_x).ok()?;
    let dst_y = usize::try_from(y0 - win_y).ok()?;
    Some(ClampedCrop {
        src_x,
        src_y,
        crop_w,
        crop_h,
        dst_x,
        dst_y,
    })
}

#[cfg(any(target_os = "linux", test))]
fn decode_x11_pixmap_into_rgba(
    data: &[u8],
    bpp: u8,
    msb_first: bool,
    crop: ClampedCrop,
    win_w: u32,
    win_h: u32,
) -> Option<Vec<u8>> {
    let cw = crop.crop_w as usize;
    let ch = crop.crop_h as usize;
    let ww = win_w as usize;
    let wh = win_h as usize;
    if cw == 0 || ch == 0 || ww == 0 || wh == 0 {
        return None;
    }
    let bytes_per_px = match bpp {
        32 => 4usize,
        24 => 3usize,
        _ => return None,
    };
    let row_bytes = (cw * bytes_per_px).div_ceil(4) * 4;
    if data.len() < ch * row_bytes {
        return None;
    }

    let mut out = vec![0u8; ww * wh * 4];
    for sy in 0..ch {
        let dy = crop.dst_y + sy;
        if dy >= wh {
            break;
        }
        let src_row = &data[sy * row_bytes..sy * row_bytes + cw * bytes_per_px];
        for sx in 0..cw {
            let dx = crop.dst_x + sx;
            if dx >= ww {
                break;
            }
            let p = &src_row[sx * bytes_per_px..(sx + 1) * bytes_per_px];
            let (r, g, b) = if bytes_per_px == 4 {
                if msb_first {
                    (p[1], p[2], p[3])
                } else {
                    (p[2], p[1], p[0])
                }
            } else if msb_first {
                (p[0], p[1], p[2])
            } else {
                (p[2], p[1], p[0])
            };
            let dst_idx = (dy * ww + dx) * 4;
            out[dst_idx] = r;
            out[dst_idx + 1] = g;
            out[dst_idx + 2] = b;
            out[dst_idx + 3] = 255;
        }
        // Clamp-fill horizontal margins when window extends past screen/pixmap edges
        if crop.dst_x > 0 {
            let edge_idx = (dy * ww + crop.dst_x) * 4;
            let edge_px = [out[edge_idx], out[edge_idx + 1], out[edge_idx + 2], 255];
            for dx in 0..crop.dst_x.min(ww) {
                let dst_idx = (dy * ww + dx) * 4;
                out[dst_idx..dst_idx + 4].copy_from_slice(&edge_px);
            }
        }
        let end_x = (crop.dst_x + cw).min(ww);
        if end_x < ww {
            let edge_idx = (dy * ww + (end_x - 1)) * 4;
            let edge_px = [out[edge_idx], out[edge_idx + 1], out[edge_idx + 2], 255];
            for dx in end_x..ww {
                let dst_idx = (dy * ww + dx) * 4;
                out[dst_idx..dst_idx + 4].copy_from_slice(&edge_px);
            }
        }
    }

    // Clamp-fill vertical top/bottom margins
    let first_valid_row = crop.dst_y.min(wh.saturating_sub(1));
    for dy in 0..first_valid_row {
        let (top_half, rest) = out.split_at_mut(first_valid_row * ww * 4);
        let dst = &mut top_half[dy * ww * 4..(dy + 1) * ww * 4];
        dst.copy_from_slice(&rest[..ww * 4]);
    }
    let end_y = (crop.dst_y + ch).min(wh);
    if end_y > 0 && end_y < wh {
        let src_start = (end_y - 1) * ww * 4;
        for dy in end_y..wh {
            let (head, tail) = out.split_at_mut(dy * ww * 4);
            tail[..ww * 4].copy_from_slice(&head[src_start..src_start + ww * 4]);
        }
    }

    Some(out)
}

/// Returns whether the window is snapped/tiled to a screen edge, maximized, or fullscreen.
pub fn detect_window_snapped_or_tiled(window: &Window, display_server: DisplayServer) -> bool {
    if window.is_maximized() || window.fullscreen().is_some() {
        return true;
    }

    match display_server {
        #[cfg(target_os = "linux")]
        DisplayServer::X11 => detect_x11_snapped_or_tiled(window),
        DisplayServer::MacOs => detect_macos_snapped_or_tiled(window),
        _ => detect_wayland_snapped_or_tiled(window),
    }
}

fn detect_macos_snapped_or_tiled(window: &Window) -> bool {
    let Some(monitor) = window.current_monitor() else {
        return false;
    };
    let Ok(pos) = window.outer_position() else {
        return detect_wayland_snapped_or_tiled(window);
    };
    let mon_pos = monitor.position();
    let mon_sz = monitor.size();
    let win_sz = window.outer_size();
    is_macos_rect_snapped_to_monitor(
        (pos.x, pos.y, win_sz.width, win_sz.height),
        (mon_pos.x, mon_pos.y, mon_sz.width, mon_sz.height),
        window.scale_factor(),
    )
}

pub fn is_macos_rect_snapped_to_monitor(
    win: (i32, i32, u32, u32),
    mon: (i32, i32, u32, u32),
    scale: f64,
) -> bool {
    let (wx, wy, ww, wh) = win;
    let (mx, my, mw, mh) = mon;
    if ww == 0 || wh == 0 || mw == 0 || mh == 0 {
        return false;
    }
    let s = scale.max(1.0);
    let edge_tol = (12.0 * s).round() as i32;
    let top_bar_tol = (56.0 * s).round() as i32;
    let dock_tol = (100.0 * s).round() as i32;

    let win_r = wx + ww as i32;
    let win_b = wy + wh as i32;
    let mon_r = mx + mw as i32;
    let mon_b = my + mh as i32;

    let touches_left = (wx - mx).abs() <= dock_tol && wx >= mx - edge_tol;
    let touches_right = (mon_r - win_r).abs() <= dock_tol && win_r <= mon_r + edge_tol;
    let touches_top = (wy - my) >= -edge_tol && (wy - my) <= top_bar_tol;
    let touches_bottom = (mon_b - win_b) >= -edge_tol && (mon_b - win_b) <= dock_tol;

    let spans_h = (wh as u64) * 100 >= (mh as u64) * 85;
    let spans_w = (ww as u64) * 100 >= (mw as u64) * 92;
    let half_w = (ww as i32 - (mw as i32 / 2)).abs() <= ((mw as i32) / 10).clamp(16, 100);
    let half_h = (wh as i32 - (mh as i32 / 2)).abs() <= ((mh as i32) / 10).clamp(16, 100);

    if spans_h && (touches_left || touches_right || spans_w) {
        return touches_top || touches_bottom;
    }
    if spans_w && half_h && (touches_top || touches_bottom) {
        return true;
    }
    if half_w && half_h && (touches_left || touches_right) && (touches_top || touches_bottom) {
        return true;
    }
    false
}

#[cfg(target_os = "linux")]
fn detect_x11_snapped_or_tiled(window: &Window) -> bool {
    let res = with_x11_window(window, |xid, client| {
        let conn = &client.conn;
        let atoms = &client.atoms;

        if let Ok(cookie) = conn.get_property(false, xid, atoms.wm_state, AtomEnum::ATOM, 0, 64)
            && let Ok(rep) = cookie.reply()
            && let Some(mut list) = rep.value32()
            && list.any(|a| a == atoms.max_v || a == atoms.max_h || a == atoms.fs)
        {
            return Ok(true);
        }

        if let Ok(cookie) = conn.get_property(false, xid, atoms.gtk_edge, AtomEnum::CARDINAL, 0, 16)
            && let Ok(rep) = cookie.reply()
            && let Some(mut vals) = rep.value32()
            && vals.any(has_gtk_tiled_edge)
        {
            return Ok(true);
        }

        if let Some(screen) = conn.setup().roots.get(client.screen_num)
            && let Ok(wa_cookie) =
                conn.get_property(false, screen.root, atoms.workarea, AtomEnum::CARDINAL, 0, 128)
            && let Ok(wa_rep) = wa_cookie.reply()
            && let Some(vals) = wa_rep.value32()
        {
            let wa_vals: Vec<u32> = vals.collect();
            let desktop_idx = conn
                .get_property(
                    false,
                    screen.root,
                    atoms.current_desktop,
                    AtomEnum::CARDINAL,
                    0,
                    1,
                )
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32()?.next())
                .unwrap_or(0) as usize;
            let base = if (desktop_idx + 1) * 4 <= wa_vals.len() {
                desktop_idx * 4
            } else {
                0
            };
            if wa_vals.len() >= base + 4 {
                let area_x = wa_vals[base] as i32;
                let area_y = wa_vals[base + 1] as i32;
                let area_w = wa_vals[base + 2] as i32;
                let area_h = wa_vals[base + 3] as i32;

                let rect = conn
                    .get_geometry(xid)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .zip(
                        conn.translate_coordinates(xid, screen.root, 0, 0)
                            .ok()
                            .and_then(|c| c.reply().ok()),
                    )
                    .map(|(geom, tr)| {
                        (
                            tr.dst_x as i32,
                            tr.dst_y as i32,
                            geom.width as i32,
                            geom.height as i32,
                        )
                    })
                    .or_else(|| {
                        let pos = window.outer_position().ok()?;
                        let sz = window.outer_size();
                        Some((pos.x, pos.y, sz.width as i32, sz.height as i32))
                    });

                if let Some((wx, wy, ww, wh)) = rect
                    && is_rect_snapped_to_bounds((wx, wy, ww, wh), (area_x, area_y, area_w, area_h))
                {
                    return Ok(true);
                }
            }
        }

        Ok(false)
    });

    res.unwrap_or_else(|| detect_wayland_snapped_or_tiled(window))
}

fn detect_wayland_snapped_or_tiled(window: &Window) -> bool {
    let Some(monitor) = window.current_monitor() else {
        return false;
    };
    let mon_size = monitor.size();
    let win_size = window.outer_size();
    is_size_snapped_to_monitor(
        win_size.width,
        win_size.height,
        mon_size.width,
        mon_size.height,
    )
}

pub fn has_gtk_tiled_edge(constraints: u32) -> bool {
    const GTK_EDGE_TILED_MASK: u32 = (1 << 0) | (1 << 2) | (1 << 4) | (1 << 6); // 0x55
    (constraints & GTK_EDGE_TILED_MASK) != 0
}

pub fn is_rect_snapped_to_bounds(
    win: (i32, i32, i32, i32),
    area: (i32, i32, i32, i32),
) -> bool {
    let (win_x, win_y, win_w, win_h) = win;
    let (area_x, area_y, area_w, area_h) = area;
    if win_w <= 0 || win_h <= 0 || area_w <= 0 || area_h <= 0 {
        return false;
    }
    let tol = 4;
    let touches_left = (win_x - area_x).abs() <= tol;
    let touches_right = ((win_x + win_w) - (area_x + area_w)).abs() <= tol;
    let touches_top = (win_y - area_y).abs() <= tol;
    let touches_bottom = ((win_y + win_h) - (area_y + area_h)).abs() <= tol;
    let touches_edge = touches_left || touches_right || touches_top || touches_bottom;

    let spans_height = (win_h as i64) * 100 >= (area_h as i64) * 95;
    let spans_width = (win_w as i64) * 100 >= (area_w as i64) * 95;
    touches_edge && (spans_height || spans_width)
}

pub fn is_size_snapped_to_monitor(win_w: u32, win_h: u32, mon_w: u32, mon_h: u32) -> bool {
    if win_w == 0 || win_h == 0 || mon_w == 0 || mon_h == 0 {
        return false;
    }
    if (win_h as u64) * 100 >= (mon_h as u64) * 93 {
        return true;
    }
    let half_w = (mon_w as i32) / 2;
    let half_tol = ((mon_w as i32) / 14).clamp(16, 80);
    let matches_half_w = ((win_w as i32) - half_w).abs() <= half_tol;
    let matches_full_w = (win_w as u64) * 100 >= (mon_w as u64) * 94;
    let tall_with_bars = (win_h as u64) * 100 >= (mon_h as u64) * 85;
    (matches_half_w || matches_full_w) && tall_with_bars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gtk_edge_constraints_distinguishes_floating_from_tiled() {
        assert!(!has_gtk_tiled_edge(0));
        assert!(!has_gtk_tiled_edge(170));
        assert!(has_gtk_tiled_edge(85));
        assert!(has_gtk_tiled_edge(89));
        assert!(has_gtk_tiled_edge(149));
        assert!(has_gtk_tiled_edge(65));
    }

    #[test]
    fn x11_workarea_rect_snap_detection_handles_edges_and_floating() {
        let area = (0, 32, 1920, 1048);
        assert!(is_rect_snapped_to_bounds((0, 32, 960, 1048), area));
        assert!(is_rect_snapped_to_bounds((960, 32, 960, 1048), area));
        assert!(is_rect_snapped_to_bounds((0, 32, 1920, 524), area));
        assert!(!is_rect_snapped_to_bounds((120, 100, 1060, 660), area));
        assert!(!is_rect_snapped_to_bounds((120, 32, 900, 900), area));
    }

    #[test]
    fn wayland_monitor_fallback_detects_snapped_without_triggering_default_floating() {
        assert!(!is_size_snapped_to_monitor(1060, 660, 1920, 1080));
        assert!(!is_size_snapped_to_monitor(1060, 660, 1280, 720));
        assert!(is_size_snapped_to_monitor(960, 1048, 1920, 1080));
        assert!(is_size_snapped_to_monitor(925, 976, 1920, 1080));
        assert!(is_size_snapped_to_monitor(1920, 976, 1920, 1080));
    }

    #[test]
    fn clamped_crop_and_pixmap_decode_handle_partial_offscreen_regions() {
        // Window partially off top-left of a 1920x1080 pixmap
        let crop = compute_clamped_crop(-2, -1, 4, 3, 1920, 1080).expect("overlap exists");
        assert_eq!(crop.src_x, 0);
        assert_eq!(crop.src_y, 0);
        assert_eq!(crop.crop_w, 2);
        assert_eq!(crop.crop_h, 2);
        assert_eq!(crop.dst_x, 2);
        assert_eq!(crop.dst_y, 1);

        // 2x2 BGRA LSBFirst test pixels: top row blue & green, bottom row red & white
        let raw = [
            255, 0, 0, 255, 0, 255, 0, 255, // y=0
            0, 0, 255, 255, 255, 255, 255, 255, // y=1
        ];
        let rgba = decode_x11_pixmap_into_rgba(&raw, 32, false, crop, 4, 3).expect("decodes");
        assert_eq!(rgba.len(), 4 * 3 * 4);
        // Pixel (3, 1) is top-right (green)
        assert_eq!(&rgba[(4 + 3) * 4..(4 + 3) * 4 + 4], &[0, 255, 0, 255]);
        // Off-screen left margin at (0, 1) clamps to (2, 1) = blue
        assert_eq!(&rgba[4 * 4..4 * 4 + 4], &[0, 0, 255, 255]);
        // Off-screen top row at (2, 0) clamps down to (2, 1) = blue
        assert_eq!(&rgba[2 * 4..2 * 4 + 4], &[0, 0, 255, 255]);

        // Completely off-screen window yields None
        assert!(compute_clamped_crop(1920, 0, 100, 100, 1920, 1080).is_none());
    }

    #[test]
    fn wallpaper_uri_decoding_and_clamped_rgba_crop_work() {
        assert_eq!(
            decode_file_uri("file:///usr/share/backgrounds/Zorin%20Dark.jpg").as_deref(),
            Some("/usr/share/backgrounds/Zorin Dark.jpg")
        );
        assert!(decode_file_uri("https://example.com/bg.jpg").is_none());

        let src = [
            10, 20, 30, 255, 40, 50, 60, 255, // y=0
            70, 80, 90, 255, 100, 110, 120, 255, // y=1
        ];
        let out = crop_rgba_region(&src, 2, 2, -1, 0, 2, 2);
        // x=-1 clamps to x=0
        assert_eq!(&out[0..4], &[10, 20, 30, 255]);
        assert_eq!(&out[4..8], &[10, 20, 30, 255]);
        assert_eq!(&out[8..12], &[70, 80, 90, 255]);
    }

    #[test]
    fn x11_pixmap_force_recapture_detects_inplace_pixel_change_with_same_pmap_id() {
        let w = 64u32;
        let h = 32u32;
        let pmap_id = 42u32;
        let rgba_v1 = vec![12u8; (w * h * 4) as usize];
        let mut rgba_v2 = rgba_v1.clone();
        // Mutate a row in-place while reusing the same X11 pixmap ID
        let mid_off = ((h / 2) * w * 4) as usize;
        rgba_v2[mid_off..mid_off + 16].fill(220u8);

        let BackdropCapture::Ready(cap1) =
            finalize_x11_pixmap_capture(None, 0, 0, w, h, pmap_id, rgba_v1.clone())
        else {
            panic!("initial capture must be Ready");
        };
        assert_ne!(cap1.content_rev, pmap_id as u64);
        assert_eq!(pixmap_id_from_content_rev(cap1.content_rev), Some(pmap_id));

        let prev_origin = Some((cap1.origin_x, cap1.origin_y, cap1.width, cap1.height, cap1.content_rev));

        // Within the 5-second window (`force_recapture == false`), same geometry & pixmap ID skips fetch
        assert!(should_skip_x11_pixmap_fetch(
            prev_origin,
            0,
            0,
            w,
            h,
            pmap_id,
            false
        ));
        // On forced periodic recapture (`force_recapture == true`), never treat pmap_id alone as unchanged
        assert!(!should_skip_x11_pixmap_fetch(
            prev_origin,
            0,
            0,
            w,
            h,
            pmap_id,
            true
        ));
        // GNOME wallpaper fallback rev tag never collides with X11 pixmap fast path
        assert!(!should_skip_x11_pixmap_fetch(
            Some((0, 0, w, h, WALLPAPER_REV_TAG | u64::from(pmap_id))),
            0,
            0,
            w,
            h,
            pmap_id,
            false
        ));

        // Re-evaluating with identical pixels returns Unchanged even after forced recapture
        assert!(matches!(
            finalize_x11_pixmap_capture(prev_origin, 0, 0, w, h, pmap_id, rgba_v1),
            BackdropCapture::Unchanged
        ));

        // Re-evaluating with modified pixels under the SAME pmap_id emits Ready with updated hash
        assert!(matches!(
            finalize_x11_pixmap_capture(prev_origin, 0, 0, w, h, pmap_id, rgba_v2),
            BackdropCapture::Ready(_)
        ));
    }

    #[test]
    fn macos_edge_aware_snap_detection_distinguishes_tiled_from_tall_floating() {
        let mon = (0, 0, 1920, 1080);
        // Snapped left & right halves (accounting for macOS menu bar & dock) -> true
        assert!(is_macos_rect_snapped_to_monitor((0, 28, 960, 1052), mon, 1.0));
        assert!(is_macos_rect_snapped_to_monitor((960, 28, 960, 1052), mon, 1.0));
        assert!(is_macos_rect_snapped_to_monitor((0, 28, 1920, 526), mon, 1.0));

        // Tall centered floating window (doesn't touch monitor edges) -> false!
        assert!(!is_macos_rect_snapped_to_monitor((260, 48, 1240, 1010), mon, 1.0));

        // Retina 2x scale factor: left half snapped vs tall centered floating
        let retina_mon = (0, 0, 2880, 1800);
        assert!(is_macos_rect_snapped_to_monitor(
            (0, 64, 1440, 1736),
            retina_mon,
            2.0
        ));
        assert!(!is_macos_rect_snapped_to_monitor(
            (320, 100, 2000, 1650),
            retina_mon,
            2.0
        ));
    }
}
