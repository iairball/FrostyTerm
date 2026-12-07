use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
#[cfg(target_os = "linux")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;
#[cfg(target_os = "linux")]
use x11rb::connection::Connection;
#[cfg(target_os = "linux")]
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropMode};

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

/// Applies X11 compositor hints for behind-window blur and zero shadow/frame extents.
/// Cleanly no-ops on Wayland and macOS.
#[cfg(target_os = "linux")]
pub fn apply_window_compositor_hints(window: &Window, enable_blur: bool) {
    let Some((xid, conn, _screen_num)) = connect_x11_window(window) else {
        return;
    };

    if let Ok(atom_reply) = conn.intern_atom(false, b"_GTK_FRAME_EXTENTS")
        && let Ok(atom) = atom_reply.reply()
    {
        let extents: [u32; 4] = [0, 0, 0, 0];
        let bytes: Vec<u8> = extents.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let _ = conn.change_property(
            PropMode::REPLACE,
            xid,
            atom.atom,
            AtomEnum::CARDINAL,
            32,
            4,
            &bytes,
        );
    }

    if let Ok(atom_reply) = conn.intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")
        && let Ok(atom) = atom_reply.reply()
    {
        if enable_blur {
            let empty_region: [u32; 0] = [];
            let _ = conn.change_property(
                PropMode::REPLACE,
                xid,
                atom.atom,
                AtomEnum::CARDINAL,
                32,
                0,
                bytemuck::cast_slice(&empty_region),
            );
        } else {
            let _ = conn.delete_property(xid, atom.atom);
        }
    }

    let _ = conn.flush();
}

#[cfg(not(target_os = "linux"))]
pub fn apply_window_compositor_hints(_window: &Window, _enable_blur: bool) {}

/// Returns whether the window is snapped/tiled to a screen edge, maximized, or fullscreen.
pub fn detect_window_snapped_or_tiled(window: &Window, display_server: DisplayServer) -> bool {
    if window.is_maximized() || window.fullscreen().is_some() {
        return true;
    }

    match display_server {
        #[cfg(target_os = "linux")]
        DisplayServer::X11 => detect_x11_snapped_or_tiled(window),
        _ => detect_wayland_snapped_or_tiled(window),
    }
}

#[cfg(target_os = "linux")]
fn connect_x11_window(window: &Window) -> Option<(u32, x11rb::rust_connection::RustConnection, usize)> {
    let raw_win = window.window_handle().ok()?;
    let xid: u32 = match raw_win.as_raw() {
        RawWindowHandle::Xlib(h) => h.window as u32,
        RawWindowHandle::Xcb(h) => h.window.get(),
        _ => return None,
    };
    let (conn, screen_num) = x11rb::connect(None).ok()?;
    Some((xid, conn, screen_num))
}

#[cfg(target_os = "linux")]
fn detect_x11_snapped_or_tiled(window: &Window) -> bool {
    let Some((xid, conn, screen_num)) = connect_x11_window(window) else {
        return detect_wayland_snapped_or_tiled(window);
    };

    let c_wm_state = conn.intern_atom(false, b"_NET_WM_STATE").ok();
    let c_max_v = conn.intern_atom(false, b"_NET_WM_STATE_MAXIMIZED_VERT").ok();
    let c_max_h = conn.intern_atom(false, b"_NET_WM_STATE_MAXIMIZED_HORZ").ok();
    let c_fs = conn.intern_atom(false, b"_NET_WM_STATE_FULLSCREEN").ok();
    let c_gtk_edge = conn.intern_atom(false, b"_GTK_EDGE_CONSTRAINTS").ok();
    let c_workarea = conn.intern_atom(false, b"_NET_WORKAREA").ok();
    let c_desktop = conn.intern_atom(false, b"_NET_CURRENT_DESKTOP").ok();

    let a_wm_state = c_wm_state.and_then(|c| c.reply().ok()).map(|r| r.atom);
    let a_max_v = c_max_v.and_then(|c| c.reply().ok()).map(|r| r.atom);
    let a_max_h = c_max_h.and_then(|c| c.reply().ok()).map(|r| r.atom);
    let a_fs = c_fs.and_then(|c| c.reply().ok()).map(|r| r.atom);

    if let (Some(wm_state), Some(max_v), Some(max_h), Some(fs)) =
        (a_wm_state, a_max_v, a_max_h, a_fs)
        && let Ok(cookie) = conn.get_property(false, xid, wm_state, AtomEnum::ATOM, 0, 64)
        && let Ok(rep) = cookie.reply()
        && let Some(mut atoms) = rep.value32()
        && atoms.any(|a| a == max_v || a == max_h || a == fs)
    {
        return true;
    }

    if let Some(gtk_edge) = c_gtk_edge.and_then(|c| c.reply().ok()).map(|r| r.atom)
        && let Ok(cookie) = conn.get_property(false, xid, gtk_edge, AtomEnum::CARDINAL, 0, 16)
        && let Ok(rep) = cookie.reply()
        && let Some(mut vals) = rep.value32()
        && vals.any(has_gtk_tiled_edge)
    {
        return true;
    }

    if let Some(screen) = conn.setup().roots.get(screen_num)
        && let Some(workarea_atom) = c_workarea.and_then(|c| c.reply().ok()).map(|r| r.atom)
        && let Ok(wa_cookie) = conn.get_property(false, screen.root, workarea_atom, AtomEnum::CARDINAL, 0, 128)
        && let Ok(wa_rep) = wa_cookie.reply()
        && let Some(vals) = wa_rep.value32()
    {
        let wa_vals: Vec<u32> = vals.collect();
        let desktop_idx = c_desktop
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom)
            .and_then(|atom| {
                conn.get_property(false, screen.root, atom, AtomEnum::CARDINAL, 0, 1)
                    .ok()?
                    .reply()
                    .ok()
            })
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
                return true;
            }
        }
    }

    false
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
}
