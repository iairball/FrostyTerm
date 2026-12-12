use crate::commands::{
    ParsedSlashCommand, SplitDirection, matching_autocomplete, parse_slash_command,
    should_dismiss_slash_as_path,
};
use crate::config::{Config, ThemePreset};
use crate::render::text::CellMetrics;
use crate::render::{
    GpuContext, QuadInstance, WindowRenderer, extract_viewport_line_and_osc8,
    pane_cursor_viewport_pos, viewport_point_from_pixels,
};
use crate::system::{self, frosty_fetch::FrostyInfo};
use crate::system::keyring::{self, SshCatalog};
use crate::system::macos_glass::{AppliedMacOsGlassState, sync_macos_liquid_glass};
use crate::system::sftp_client::{
    self, SftpBatchItem, SftpOpResult, SftpSessionHandle, SftpWorkerRequest,
};
use crate::system::sysinfo_snap::{SysMonitor, SysSnapshot, format_ansi_snapshot};
use crate::system::x11_wayland::{
    BackdropCapture, DisplayServer, apply_window_compositor_hints, detect_window_snapped_or_tiled,
};
use crate::terminal::links::{DetectedLink, LinkTarget, find_link_at};
use crate::terminal::{
    BookmarkStore, HistoryStore, Pane, PaneId, PaneNode, RectPx, SavedPaneNode, SavedTab,
    SessionSnapshot, SplitDivider, Tab, TabId, WindowGeometry,
};
use crate::ui::config_modal::ConfigModalState;
use crate::ui::overlays::{
    BookmarkModalState, CommandPaletteState, ExportModalState, HistoryModalState, ResizeModalState,
    SearchBarState, parse_find_query,
};
use crate::ui::python_pad::PythonPadState;
use crate::ui::setup_wizard::SetupWizardState;
use crate::ui::sftp_modal::{SftpAction, SftpFocusPane, SftpModalState};
use crate::ui::ssh_modal::SshModalState;
use crate::ui::tab_bar::{TAB_BAR_HEIGHT_LOGICAL, is_tab_bar_visible};
use crate::ui::{ActiveModal, UiAction, UiState};
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};
use zeroize::Zeroizing;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Fullscreen, Window, WindowAttributes, WindowId, WindowLevel};

pub struct LaunchOptions {
    pub config_path: Option<PathBuf>,
    pub working_dir: Option<PathBuf>,
    pub initial_command: Option<String>,
}

type NormalWindowBounds = (Option<(i32, i32)>, u32, u32);

struct TerminalWindow {
    window: Arc<Window>,
    renderer: WindowRenderer,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    display_server: DisplayServer,

    tabs: Vec<Tab>,
    active_tab_idx: usize,
    panes: HashMap<PaneId, Pane>,
    next_pane_id: PaneId,
    next_tab_id: TabId,

    ui: UiState,
    search: Option<SearchBarState>,
    is_file_drag_hovering: bool,
    focused: bool,
    is_pinned: bool,
    is_maximized: bool,
    is_fullscreen: bool,
    is_snapped_or_tiled: bool,
    last_snap_check: Instant,

    modifiers: ModifiersState,
    cursor_pos_px: (f32, f32),
    hovered_link: Option<(PaneId, DetectedLink)>,
    dragging_divider: Option<SplitDivider>,
    last_divider_click: Option<(Instant, Vec<bool>)>,

    last_click_time: Instant,
    last_click_pos: (f32, f32),
    click_streak: u8,
    last_frame_time: Instant,
    last_caret_blink_redraw: Instant,
    applied_config_version: u64,
    next_egui_repaint: Option<Instant>,
    backdrop_dirty: bool,
    backdrop_last_capture: Instant,
    backdrop_settle_at: Option<Instant>,
    backdrop_last_uv_update: Instant,
    backdrop_next_redraw: Option<Instant>,
    window_pos_px: (i32, i32),
    last_normal_bounds: Option<NormalWindowBounds>,
    last_macos_glass_state: Option<AppliedMacOsGlassState>,
}

struct ResizeOverlayWindow {
    window: Arc<Window>,
    renderer: WindowRenderer,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    target_window_id: WindowId,
    monitor_origin: PhysicalPosition<i32>,
    drag_start: Option<(f32, f32)>,
    drag_current: (f32, f32),
}

pub struct App {
    launch: LaunchOptions,
    cfg: Config,
    first_run_wizard: bool,
    start_time: Instant,
    gpu: Option<GpuContext>,
    sys_monitor: Option<Arc<Mutex<SysMonitor>>>,
    window_icon: Option<winit::window::Icon>,

    ssh_catalog: SshCatalog,
    bookmarks: BookmarkStore,
    history: HistoryStore,

    windows: HashMap<WindowId, TerminalWindow>,
    resize_overlay: Option<ResizeOverlayWindow>,
    pending_event_loop_actions: Vec<(WindowId, UiAction)>,
    default_term_rx: Option<mpsc::Receiver<(WindowId, system::DefaultTerminalResult)>>,
    frosty_refresh_rx: Option<mpsc::Receiver<SysSnapshot>>,
    sftp_tx: mpsc::Sender<(WindowId, SftpOpResult)>,
    sftp_rx: mpsc::Receiver<(WindowId, SftpOpResult)>,
    clipboard: Option<arboard::Clipboard>,
    config_version: u64,
    base_font_size: f32,
    last_config_mtime: Option<SystemTime>,
    last_config_poll: Instant,
    last_session_save: Instant,
}

impl App {
    pub fn new(launch: LaunchOptions) -> Self {
        let (cfg, first_run_wizard) = Config::load_or_default(launch.config_path.as_deref());
        let cfg_path = launch
            .config_path
            .clone()
            .unwrap_or_else(Config::default_config_path);
        let last_config_mtime = config_file_mtime(&cfg_path);
        let base_font_size = cfg.font_size;
        let window_icon = crate::system::decode_embedded_logo_rgba().and_then(|(w, h, rgba)| {
            let icon_sz = 256u32;
            let resized =
                crate::system::resample_rgba_premultiplied(w, h, &rgba, icon_sz, icon_sz, false);
            winit::window::Icon::from_rgba(resized, icon_sz, icon_sz).ok()
        });
        let (sftp_tx, sftp_rx) = mpsc::channel();
        Self {
            launch,
            cfg,
            first_run_wizard,
            start_time: Instant::now(),
            gpu: None,
            sys_monitor: None,
            window_icon,
            ssh_catalog: SshCatalog::load(),
            bookmarks: BookmarkStore::load(),
            history: HistoryStore::load(),
            windows: HashMap::new(),
            resize_overlay: None,
            pending_event_loop_actions: Vec::new(),
            default_term_rx: None,
            frosty_refresh_rx: None,
            sftp_tx,
            sftp_rx,
            clipboard: arboard::Clipboard::new().ok(),
            config_version: 1,
            base_font_size,
            last_config_mtime,
            last_config_poll: Instant::now(),
            last_session_save: Instant::now(),
        }
    }

    fn create_terminal_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        working_dir: Option<PathBuf>,
        open_wizard: bool,
        restore_from_session: bool,
        initial_command: Option<String>,
    ) {
        let monitors: Vec<(i32, i32, u32, u32)> = event_loop
            .available_monitors()
            .map(|m| {
                let p = m.position();
                let s = m.size();
                (p.x, p.y, s.width, s.height)
            })
            .collect();

        let target_geom: Option<WindowGeometry> = if let Some(existing) = self.windows.values().next()
        {
            let mut g = existing.capture_window_geometry().clamped();
            if allows_window_position(existing.display_server)
                && let Some((bx, by)) = g.position
            {
                let mon_rect = existing.window.current_monitor().map(|m| {
                    let p = m.position();
                    let s = m.size();
                    (p.x, p.y, s.width, s.height)
                });
                let (nx, ny) = cascade_position_on_monitor(bx, by, g.width, g.height, mon_rect);
                g.position = Some((nx, ny));
            } else {
                g.position = None;
            }
            g.was_maximized = false;
            Some(g)
        } else {
            WindowGeometry::load()
        };

        let is_wayland_display = matches!(
            raw_window_handle::HasDisplayHandle::display_handle(
                &event_loop.owned_display_handle()
            )
            .map(|h| h.as_raw()),
            Ok(raw_window_handle::RawDisplayHandle::Wayland(_))
        );

        let mut attrs = WindowAttributes::default()
            .with_title("FrostyTerm")
            .with_transparent(true)
            .with_decorations(false)
            .with_min_inner_size(LogicalSize::new(420.0, 280.0));
        let mut restored_pos: Option<(i32, i32)> = None;
        if let Some(geom) = target_geom {
            attrs = attrs.with_inner_size(PhysicalSize::new(geom.width, geom.height));
            if !is_wayland_display
                && let Some((gx, gy)) = geom.position
                && is_window_rect_visible_on_monitors(
                    gx,
                    gy,
                    geom.width,
                    geom.height,
                    &monitors,
                    64,
                )
            {
                restored_pos = Some((gx, gy));
                attrs = attrs.with_position(PhysicalPosition::new(gx, gy));
            }
        } else {
            attrs = attrs.with_inner_size(LogicalSize::new(1060.0, 660.0));
        }
        if let Some(icon) = self.window_icon.clone() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        let Ok(window) = event_loop.create_window(attrs) else {
            log::error!("Failed creating winit window");
            return;
        };
        let window = Arc::new(window);
        let display_server = DisplayServer::detect(&window);
        if let Some((rx, ry)) = restored_pos
            && allows_window_position(display_server)
        {
            window.set_outer_position(PhysicalPosition::new(rx, ry));
        }
        let restored_maximized = target_geom.is_some_and(|g| g.was_maximized);
        if restored_maximized {
            window.set_maximized(true);
        }
        let is_snapped_or_tiled = detect_window_snapped_or_tiled(&window, display_server);
        let mut last_macos_glass_state = None;
        let macos_glass_active = sync_macos_liquid_glass(
            &window,
            &self.cfg,
            is_snapped_or_tiled,
            &mut last_macos_glass_state,
        );
        apply_window_compositor_hints(
            &window,
            !macos_glass_active && self.cfg.effective_x11_blur(is_snapped_or_tiled),
        );

        let renderer = if let Some(gpu) = &self.gpu {
            match WindowRenderer::new(gpu, window.clone()) {
                Ok(r) => r,
                Err(e) => {
                    log::error!("Failed creating WindowRenderer: {e}");
                    return;
                }
            }
        } else {
            let dh: Box<dyn wgpu::wgt::WgpuHasDisplayHandle> =
                Box::new(event_loop.owned_display_handle());
            match GpuContext::new_for_window(window.clone(), Some(dh)) {
                Ok((gpu, r)) => {
                    self.sys_monitor =
                        Some(Arc::new(Mutex::new(SysMonitor::new(gpu.adapter_name.clone()))));
                    self.gpu = Some(gpu);
                    r
                }
                Err(e) => {
                    log::error!("Failed initializing GPU context: {e}");
                    return;
                }
            }
        };

        let egui_ctx = egui::Context::default();
        crate::ui::install_ui_fonts(&egui_ctx);
        crate::ui::apply_frosted_egui_style(&egui_ctx, &self.cfg);
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            Some(winit::window::Theme::Dark),
            None,
        );

        let window_pos_px = window
            .inner_position()
            .map(|p| (p.x, p.y))
            .unwrap_or((0, 0));
        let record_pos = allows_window_position(display_server);
        let init_outer = window
            .outer_position()
            .map(|p| (p.x, p.y))
            .unwrap_or_else(|_| restored_pos.unwrap_or(window_pos_px));
        let init_inner = window.inner_size();
        let last_normal_bounds = if let Some(geom) = target_geom {
            let pos = if record_pos {
                Some(restored_pos.unwrap_or(init_outer))
            } else {
                None
            };
            Some((pos, geom.width, geom.height))
        } else {
            compute_normal_bounds_update(
                None,
                !restored_maximized,
                record_pos,
                init_outer,
                init_inner.width,
                init_inner.height,
            )
        };

        let mut tw = TerminalWindow {
            window: window.clone(),
            renderer,
            egui_ctx,
            egui_state,
            display_server,
            tabs: Vec::new(),
            active_tab_idx: 0,
            panes: HashMap::new(),
            next_pane_id: 1,
            next_tab_id: 1,
            ui: UiState::default(),
            search: None,
            is_file_drag_hovering: false,
            focused: true,
            is_pinned: false,
            is_maximized: restored_maximized,
            is_fullscreen: false,
            is_snapped_or_tiled,
            last_snap_check: Instant::now(),
            modifiers: ModifiersState::empty(),
            cursor_pos_px: (0.0, 0.0),
            hovered_link: None,
            dragging_divider: None,
            last_divider_click: None,
            last_click_time: Instant::now() - Duration::from_secs(10),
            last_click_pos: (0.0, 0.0),
            click_streak: 0,
            last_frame_time: Instant::now(),
            last_caret_blink_redraw: Instant::now(),
            applied_config_version: self.config_version,
            next_egui_repaint: None,
            backdrop_dirty: display_server == DisplayServer::X11
                && self.cfg.effective_blur_refraction(is_snapped_or_tiled),
            backdrop_last_capture: Instant::now() - Duration::from_secs(10),
            backdrop_settle_at: None,
            backdrop_last_uv_update: Instant::now() - Duration::from_secs(10),
            backdrop_next_redraw: None,
            window_pos_px,
            last_normal_bounds,
            last_macos_glass_state,
        };

        if restore_from_session
            && self.cfg.restore_session
            && let Some(snap) = SessionSnapshot::load()
        {
            tw.restore_session(&snap, &self.cfg, self.gpu.as_mut().unwrap());
        }

        if tw.tabs.is_empty() {
            let gpu = self.gpu.as_mut().unwrap();
            let metrics = gpu
                .text_engine
                .measure_metrics(&self.cfg, window.scale_factor() as f32);
            let rect = tw.content_rect(&self.cfg);
            let cols = (rect.w / metrics.cell_w).floor().max(20.0) as usize;
            let lines = (rect.h / metrics.cell_h).floor().max(6.0) as usize;
            let pane_id = tw.alloc_pane_id();
            let tab_id = tw.alloc_tab_id();

            if let Ok(mut pane) = Pane::spawn(
                pane_id,
                cols,
                lines,
                metrics.cell_w,
                metrics.cell_h,
                working_dir.as_deref(),
                &self.cfg,
            ) {
                if let Some(cmd) = initial_command {
                    let mut bytes = cmd.into_bytes();
                    bytes.push(b'\n');
                    pane.pty.write_bytes(&bytes);
                }
                tw.panes.insert(pane_id, pane);
                tw.tabs.push(Tab {
                    _id: tab_id,
                    custom_title: None,
                    root: PaneNode::Leaf(pane_id),
                    active_pane: pane_id,
                    zoomed_pane: None,
                    sync_input: false,
                });
            }
        }

        if open_wizard {
            tw.ui.modal = ActiveModal::SetupWizard(SetupWizardState::default());
        }

        let wid = window.id();
        self.windows.insert(wid, tw);
        window.request_redraw();
    }

    fn spawn_resize_overlay(&mut self, event_loop: &ActiveEventLoop, target_wid: WindowId) {
        let Some(target) = self.windows.get(&target_wid) else {
            return;
        };
        let monitor = target
            .window
            .current_monitor()
            .or_else(|| event_loop.primary_monitor());
        let monitor_origin = monitor
            .as_ref()
            .map(|m| m.position())
            .unwrap_or(PhysicalPosition::new(0, 0));

        let attrs = WindowAttributes::default()
            .with_title("FrostyTerm Resize Area")
            .with_transparent(true)
            .with_decorations(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_fullscreen(Some(Fullscreen::Borderless(monitor)));

        let Ok(win) = event_loop.create_window(attrs) else {
            return;
        };
        let win = Arc::new(win);
        let Some(gpu) = &self.gpu else {
            return;
        };
        let Ok(renderer) = WindowRenderer::new(gpu, win.clone()) else {
            return;
        };
        win.set_cursor(CursorIcon::Crosshair);

        let egui_ctx = egui::Context::default();
        crate::ui::install_ui_fonts(&egui_ctx);
        crate::ui::apply_frosted_egui_style(&egui_ctx, &self.cfg);
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            event_loop,
            Some(win.scale_factor() as f32),
            None,
            None,
        );

        win.request_redraw();
        self.resize_overlay = Some(ResizeOverlayWindow {
            window: win,
            renderer,
            egui_ctx,
            egui_state,
            target_window_id: target_wid,
            monitor_origin,
            drag_start: None,
            drag_current: (0.0, 0.0),
        });
    }

    fn save_session_if_enabled(&mut self) {
        if !self.cfg.restore_session {
            return;
        }
        if let Some(tw) = self.windows.values().next() {
            let snap = tw.capture_session();
            snap.save();
        }
    }

    fn save_window_geometry_for(&self, wid: Option<WindowId>) {
        let tw = wid
            .and_then(|id| self.windows.get(&id))
            .or_else(|| self.windows.values().next());
        if let Some(tw) = tw {
            tw.capture_window_geometry().save();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.windows.is_empty() {
            let open_wizard = self.first_run_wizard;
            self.first_run_wizard = false;
            self.create_terminal_window(
                event_loop,
                self.launch.working_dir.clone(),
                open_wizard,
                true,
                self.launch.initial_command.clone(),
            );
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_config_hot_reload();
        if !self.pending_event_loop_actions.is_empty() {
            let queued = std::mem::take(&mut self.pending_event_loop_actions);
            for (wid, action) in queued {
                self.apply_single_action(Some(event_loop), wid, action);
            }
        }

        if let Some(rx) = self.default_term_rx.take() {
            match rx.try_recv() {
                Ok((wid, res)) => {
                    if let Some(tw) = self.windows.get_mut(&wid) {
                        tw.ui.default_term_feedback = Some(res.details);
                        tw.ui.show_toast(if res.success {
                            "Default terminal updated."
                        } else {
                            "Default terminal partially updated (see details)."
                        });
                        tw.window.request_redraw();
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.default_term_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }

        let mut completed_frosty_snap: Option<SysSnapshot> = None;
        if let Some(rx) = self.frosty_refresh_rx.take() {
            match rx.try_recv() {
                Ok(snap) => {
                    completed_frosty_snap = Some(snap);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.frosty_refresh_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }

        while let Ok((wid, sftp_res)) = self.sftp_rx.try_recv() {
            if let Some(tw) = self.windows.get_mut(&wid) {
                if let ActiveModal::Sftp(state) = &mut tw.ui.modal {
                    match sftp_res {
                        SftpOpResult::ListedRemote { host_id, result } => {
                            if state.host_id.as_deref() == Some(host_id.as_str()) {
                                state.busy = false;
                                match result {
                                    Ok((resolved_dir, entries)) => {
                                        state.connected = true;
                                        state.remote_dir = resolved_dir.clone();
                                        state.remote_path_input = resolved_dir;
                                        state.remote_entries = entries;
                                        state.remote_selection.clear();
                                        state.status_is_error = false;
                                        let visible_count = state.visible_remote_entries().len();
                                        state.status_msg = Some(format!(
                                            "Loaded {visible_count} remote items."
                                        ));
                                    }
                                    Err(err) => {
                                        state.connected = false;
                                        state.status_is_error = true;
                                        state.status_msg = Some(err);
                                    }
                                }
                            }
                        }
                        SftpOpResult::Progress { host_id, message } => {
                            if state.host_id.as_deref() == Some(host_id.as_str()) {
                                state.busy = true;
                                state.status_is_error = false;
                                state.status_msg = Some(message);
                            }
                        }
                        SftpOpResult::BatchFinished {
                            host_id,
                            status,
                            refresh_local,
                            refreshed_remote,
                            clear_new_folder,
                        } => {
                            if state.host_id.as_deref() == Some(host_id.as_str()) {
                                state.busy = false;
                                if refresh_local {
                                    let dir = state.local_dir.clone();
                                    state.refresh_local(dir);
                                }
                                if let Some(Ok((resolved_dir, entries))) = refreshed_remote {
                                    state.connected = true;
                                    state.remote_dir = resolved_dir.clone();
                                    state.remote_path_input = resolved_dir;
                                    state.remote_entries = entries;
                                    state.remote_selection.clear();
                                }
                                match status {
                                    Ok(msg) => {
                                        if clear_new_folder {
                                            state.new_folder_name.clear();
                                        }
                                        state.status_is_error = false;
                                        state.status_msg = Some(msg);
                                    }
                                    Err(err) => {
                                        state.status_is_error = true;
                                        state.status_msg = Some(err);
                                    }
                                }
                            }
                        }
                        SftpOpResult::LocalFolderPicked(picked) => {
                            if let Some(dir) = picked {
                                state.refresh_local(dir);
                                state.active_pane = SftpFocusPane::Local;
                            }
                        }
                    }
                }
                tw.window.request_redraw();
            }
        }

        let now = Instant::now();
        let app_uptime_secs = self.start_time.elapsed().as_secs();
        let mut to_close = Vec::new();
        let mut any_needs_redraw = false;
        let mut any_frosty_open = false;
        let mut any_frosty_due = false;
        let mut next_wake: Option<Instant> = None;

        for (&wid, tw) in &mut self.windows {
            let mut had_activity = false;
            let active_pid_for_search = tw.active_pane_id();
            let mut active_pane_changed = false;
            let mut exited_panes = Vec::new();
            let frosty_ctx = if completed_frosty_snap.is_some() {
                Some(frosty_window_metrics(tw, &self.cfg))
            } else {
                None
            };

            for (&pid, pane) in &mut tw.panes {
                let (changed, toast_msg) = pane.poll(
                    &self.cfg,
                    &self.ssh_catalog,
                    tw.focused,
                    &mut self.history,
                    &mut self.clipboard,
                );
                if changed {
                    had_activity = true;
                    if Some(pid) == active_pid_for_search {
                        active_pane_changed = true;
                    }
                }
                if pane.has_frosty_view() {
                    if pane.exited || !pane.is_alt_screen() {
                        pane.frosty_view = None;
                    } else {
                        any_frosty_open = true;
                        if let Some(snap) = completed_frosty_snap.as_ref()
                            && let Some((ref ds, win_sz, chrome_pad, tabs, panes_n)) = frosty_ctx
                        {
                            let info = FrostyInfo::from_snapshot(
                                snap.clone(),
                                &self.cfg,
                                ds,
                                win_sz,
                                pane.pty.shell_label(),
                                tabs,
                                panes_n,
                                app_uptime_secs,
                                chrome_pad,
                            );
                            pane.apply_frosty_live_refresh(info);
                            had_activity = true;
                        }
                        if pane.advance_frosty_view(now) {
                            had_activity = true;
                        }
                        if pane.needs_frosty_stats_refresh(now) {
                            any_frosty_due = true;
                            pane.bump_frosty_stats_refresh(
                                now + crate::terminal::FROSTY_STATS_REFRESH_INTERVAL,
                            );
                        }
                        if let Some(next_at) = pane.next_frosty_wake_at() {
                            next_wake = Some(
                                next_wake.map_or(next_at, |cur| cur.min(next_at)),
                            );
                        }
                    }
                }
                if let Some(msg) = toast_msg {
                    tw.ui.show_toast(msg);
                    had_activity = true;
                }
                if pane.exited {
                    exited_panes.push(pid);
                }
            }

            for pid in exited_panes {
                tw.close_pane(pid);
                had_activity = true;
            }
            if active_pane_changed && tw.search.is_some() {
                tw.refresh_search(false);
            }

            if let Some(t) = &tw.ui.toast {
                if now >= t.expires_at {
                    tw.ui.toast = None;
                    had_activity = true;
                } else {
                    next_wake = Some(next_wake.map_or(t.expires_at, |cur| cur.min(t.expires_at)));
                }
            }

            if let Some(repaint_at) = tw.next_egui_repaint {
                if now >= repaint_at {
                    tw.next_egui_repaint = None;
                    had_activity = true;
                } else {
                    next_wake = Some(next_wake.map_or(repaint_at, |cur| cur.min(repaint_at)));
                }
            }

            if let Some(settle_at) = tw.backdrop_settle_at {
                if now >= settle_at {
                    tw.backdrop_settle_at = None;
                    if tw.needs_backdrop_recapture() {
                        tw.backdrop_dirty = true;
                        had_activity = true;
                    }
                } else {
                    next_wake = Some(next_wake.map_or(settle_at, |cur| cur.min(settle_at)));
                }
            }

            if let Some(uv_redraw_at) = tw.backdrop_next_redraw {
                if now >= uv_redraw_at {
                    tw.backdrop_next_redraw = None;
                    tw.backdrop_last_uv_update = now;
                    had_activity = true;
                } else {
                    next_wake = Some(next_wake.map_or(uv_redraw_at, |cur| cur.min(uv_redraw_at)));
                }
            }

            if tw.tabs.is_empty() {
                to_close.push(wid);
            } else {
                let caret_animating = tw
                    .active_pane()
                    .is_some_and(|p| p.last_caret_move.elapsed() < Duration::from_millis(450));
                let caret_blinking = self.cfg.caret_blink
                    && tw.focused
                    && !tw.ui.modal.is_open()
                    && !tw.active_pane().is_some_and(|p| p.has_frosty_view());
                let blink_due = caret_blinking
                    && now.duration_since(tw.last_caret_blink_redraw) >= Duration::from_millis(33);
                if blink_due {
                    tw.last_caret_blink_redraw = now;
                }
                if had_activity || caret_animating || blink_due {
                    tw.window.request_redraw();
                    any_needs_redraw = true;
                } else if caret_blinking {
                    let next_blink = tw.last_caret_blink_redraw + Duration::from_millis(33);
                    next_wake = Some(next_wake.map_or(next_blink, |cur| cur.min(next_blink)));
                }
            }
        }

        if !to_close.is_empty() {
            self.save_window_geometry_for(to_close.first().copied());
            self.save_session_if_enabled();
            for wid in to_close {
                self.windows.remove(&wid);
            }
        }

        if self.windows.is_empty() && self.resize_overlay.is_none() {
            event_loop.exit();
            return;
        }

        if !any_frosty_open {
            self.frosty_refresh_rx = None;
        } else if any_frosty_due
            && self.frosty_refresh_rx.is_none()
            && let Some(mon) = self.sys_monitor.as_ref().map(Arc::clone)
        {
            let (tx, rx) = mpsc::channel();
            self.frosty_refresh_rx = Some(rx);
            std::thread::spawn(move || {
                if let Ok(mut guard) = mon.lock() {
                    let snap = guard.snapshot();
                    let _ = tx.send(snap);
                }
            });
        }

        if self.last_session_save.elapsed() > Duration::from_secs(10) {
            self.save_window_geometry_for(None);
            self.save_session_if_enabled();
            self.last_session_save = Instant::now();
        }

        let max_wait = if any_needs_redraw {
            Duration::from_millis(8)
        } else {
            Duration::from_millis(24)
        };
        let default_deadline = now + max_wait;
        let deadline = next_wake.map_or(default_deadline, |w| w.min(default_deadline));
        event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        // Handle X11 crop-select resize overlay window first
        if let Some(overlay) = &mut self.resize_overlay
            && overlay.window.id() == window_id
        {
            match event {
                WindowEvent::CloseRequested => {
                    self.resize_overlay = None;
                }
                WindowEvent::Resized(new_size) => {
                    if let Some(gpu) = &self.gpu {
                        overlay
                            .renderer
                            .resize(&gpu.device, new_size.width, new_size.height);
                    }
                    overlay.window.request_redraw();
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    if event.state == ElementState::Pressed
                        && matches!(event.logical_key, Key::Named(NamedKey::Escape))
                    {
                        self.resize_overlay = None;
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    overlay.drag_current = (position.x as f32, position.y as f32);
                    if overlay.drag_start.is_some() {
                        overlay.window.request_redraw();
                    }
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    if button == MouseButton::Right && state == ElementState::Pressed {
                        self.resize_overlay = None;
                        return;
                    }
                    if button == MouseButton::Left {
                        if state == ElementState::Pressed {
                            overlay.drag_start = Some(overlay.drag_current);
                            overlay.window.request_redraw();
                        } else if state == ElementState::Released
                            && let Some((sx, sy)) = overlay.drag_start.take()
                        {
                            let (ex, ey) = overlay.drag_current;
                            let min_x = sx.min(ex).round() as i32;
                            let min_y = sy.min(ey).round() as i32;
                            let w = (sx - ex).abs().round() as u32;
                            let h = (sy - ey).abs().round() as u32;
                            let target_wid = overlay.target_window_id;
                            let origin = overlay.monitor_origin;
                            self.resize_overlay = None;

                            if w >= 220 && h >= 160
                                && let Some(tw) = self.windows.get_mut(&target_wid)
                            {
                                let next_x = origin.x + min_x;
                                let next_y = origin.y + min_y;
                                tw.is_maximized = false;
                                tw.is_fullscreen = false;
                                tw.window.set_maximized(false);
                                tw.window.set_fullscreen(None);
                                tw.window.set_outer_position(PhysicalPosition::new(
                                    next_x, next_y,
                                ));
                                let _ = tw.window.request_inner_size(PhysicalSize::new(w, h));
                                tw.window_pos_px = (next_x, next_y);
                                tw.last_normal_bounds = compute_normal_bounds_update(
                                    tw.last_normal_bounds,
                                    true,
                                    allows_window_position(tw.display_server),
                                    (next_x, next_y),
                                    w,
                                    h,
                                );
                                tw.ui.show_toast(format!("Resized to {w}×{h}"));
                                tw.window.request_redraw();
                            }
                        }
                    }
                }
                WindowEvent::RedrawRequested => {
                    self.render_resize_overlay();
                }
                _ => {}
            }
            return;
        }

        let Some(tw) = self.windows.get_mut(&window_id) else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => {
                self.save_window_geometry_for(Some(window_id));
                self.save_session_if_enabled();
                self.windows.remove(&window_id);
                if self.windows.is_empty() {
                    event_loop.exit();
                }
                return;
            }
            WindowEvent::Focused(f) => {
                tw.focused = f;
                let _ = tw.egui_state.on_window_event(&tw.window, &event);
                if !f {
                    tw.modifiers = ModifiersState::empty();
                }
                tw.is_maximized = tw.window.is_maximized();
                tw.is_fullscreen = tw.window.fullscreen().is_some();
                let _ = tw.refresh_snap_state(&self.cfg, None);
                tw.window.request_redraw();
                return;
            }
            WindowEvent::ModifiersChanged(mods) => {
                tw.modifiers = mods.state();
                let _ = tw.egui_state.on_window_event(&tw.window, &event);
                tw.update_hovered_link(&self.cfg, self.gpu.as_mut().unwrap());
                tw.window.request_redraw();
                return;
            }
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &self.gpu {
                    tw.renderer.resize(&gpu.device, size.width, size.height);
                }
                if let Ok(p) = tw.window.inner_position() {
                    tw.window_pos_px = (p.x, p.y);
                }
                for pane in tw.panes.values_mut() {
                    pane.update_frosty_window_size(size.width, size.height);
                }
                tw.is_maximized = tw.window.is_maximized();
                tw.is_fullscreen = tw.window.fullscreen().is_some();
                tw.refresh_snap_state(&self.cfg, None);
                let record_pos = allows_window_position(tw.display_server);
                let pos = tw
                    .window
                    .outer_position()
                    .map(|p| (p.x, p.y))
                    .ok()
                    .or_else(|| tw.last_normal_bounds.and_then(|(p, _, _)| p))
                    .unwrap_or(tw.window_pos_px);
                tw.last_normal_bounds = compute_normal_bounds_update(
                    tw.last_normal_bounds,
                    tw.is_normal_window_state(),
                    record_pos,
                    pos,
                    size.width,
                    size.height,
                );
                if tw.display_server == DisplayServer::X11
                    && self.cfg.effective_blur_refraction(tw.is_snapped_or_tiled)
                {
                    tw.schedule_backdrop_recapture_if_needed(180);
                }
                tw.window.request_redraw();
                return;
            }
            WindowEvent::Moved(pos) => {
                tw.window_pos_px = (pos.x, pos.y);
                let mut redraw = if tw.last_snap_check.elapsed() >= Duration::from_millis(120) {
                    tw.refresh_snap_state(&self.cfg, None)
                } else {
                    false
                };
                let record_pos = allows_window_position(tw.display_server);
                if record_pos {
                    let outer = tw
                        .window
                        .outer_position()
                        .map(|p| (p.x, p.y))
                        .unwrap_or((pos.x, pos.y));
                    let sz = tw.window.inner_size();
                    tw.last_normal_bounds = compute_normal_bounds_update(
                        tw.last_normal_bounds,
                        tw.is_normal_window_state(),
                        true,
                        outer,
                        sz.width,
                        sz.height,
                    );
                }
                if tw.display_server == DisplayServer::X11
                    && self.cfg.effective_blur_refraction(tw.is_snapped_or_tiled)
                {
                    tw.schedule_backdrop_recapture_if_needed(200);
                    let interval = self.cfg.blur_refresh_interval();
                    if tw.backdrop_last_uv_update.elapsed() >= interval {
                        tw.backdrop_last_uv_update = Instant::now();
                        tw.backdrop_next_redraw = None;
                        redraw = true;
                    } else if tw.backdrop_next_redraw.is_none() {
                        tw.backdrop_next_redraw = Some(tw.backdrop_last_uv_update + interval);
                    }
                }
                if redraw {
                    tw.window.request_redraw();
                }
                return;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                let _ = tw.egui_state.on_window_event(&tw.window, &event);
                tw.renderer.needs_reconfigure = true;
                tw.window.request_redraw();
                return;
            }
            WindowEvent::RedrawRequested => {
                self.render_terminal_window(window_id);
                return;
            }
            WindowEvent::HoveredFile(_) => {
                tw.is_file_drag_hovering = true;
                tw.window.request_redraw();
                return;
            }
            WindowEvent::HoveredFileCancelled => {
                tw.is_file_drag_hovering = false;
                tw.window.request_redraw();
                return;
            }
            WindowEvent::DroppedFile(path) => {
                tw.is_file_drag_hovering = false;
                if let ActiveModal::Sftp(state) = &mut tw.ui.modal {
                    if state.host_id.is_some() {
                        let name = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| path.to_string_lossy().to_string());
                        let is_dir = path.is_dir();
                        let remote_dir = state.remote_dir.clone();
                        self.handle_sftp_action(
                            window_id,
                            SftpAction::UploadBatch {
                                items: vec![SftpBatchItem {
                                    name,
                                    is_dir,
                                    local_path: path,
                                    remote_path: String::new(),
                                }],
                                remote_dir,
                            },
                        );
                    } else {
                        state.status_is_error = true;
                        state.status_msg = Some(
                            "Select an SSH host before dropping files to upload.".to_string(),
                        );
                        tw.window.request_redraw();
                    }
                    return;
                }
                if !tw.ui.modal.is_open()
                    && !tw.active_pane().is_some_and(|p| p.has_frosty_view())
                {
                    let quoted = format_dropped_path_paste(&path);
                    tw.paste_to_active_or_synced(&quoted);
                }
                tw.window.request_redraw();
                return;
            }
            _ => {}
        }

        if let WindowEvent::CursorMoved { position, .. } = &event {
            tw.cursor_pos_px = (position.x as f32, position.y as f32);
        }

        // Click outside a floating liquid-glass pill (Find bar or Keyring prompt) dismisses it cleanly
        let modal_open = tw.ui.modal.is_open();
        let frosty_open = tw.active_pane().is_some_and(|p| p.has_frosty_view());
        if !modal_open
            && !frosty_open
            && let WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } = &event
        {
            let scale = tw.window.scale_factor() as f32;
            let pos_logical = egui::pos2(tw.cursor_pos_px.0 / scale, tw.cursor_pos_px.1 / scale);
            if tw.search.is_some()
                && should_dismiss_pill_on_click(tw.ui.search_bar_rect, pos_logical)
            {
                tw.close_search_bar();
                tw.window.request_redraw();
                return;
            }
            if tw
                .active_pane()
                .is_some_and(|p| p.password_prompt.is_some())
            {
                if should_dismiss_pill_on_click(tw.ui.password_prompt_rect, pos_logical) {
                    if let Some(pane) = tw.active_pane_mut() {
                        pane.password_prompt = None;
                        pane.suppressed_pw_prompt_until_newline = true;
                    }
                    tw.ui.password_prompt_rect = None;
                }
                tw.window.request_redraw();
                return;
            }
        }

        // Allow Alt + Left-Click window dragging anywhere regardless of UI overlays
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = &event
            && tw.modifiers.alt_key()
        {
            let _ = tw.window.drag_window();
            return;
        }

        // Let egui observe pointer/UI events when modal open or clicking top bar / popups
        if !modal_open
            && !frosty_open
            && let WindowEvent::KeyboardInput { event: key_ev, .. } = &event
            && key_ev.state == ElementState::Pressed
        {
            if is_command_palette_shortcut(tw.modifiers, &key_ev.logical_key) {
                tw.ui.modal = ActiveModal::CommandPalette(CommandPaletteState::default());
                tw.window.request_redraw();
                return;
            }
            if is_find_shortcut(tw.modifiers, &key_ev.logical_key) {
                tw.toggle_search_bar();
                tw.window.request_redraw();
                return;
            }
            if tw.search.is_some() {
                if matches!(key_ev.logical_key, Key::Named(NamedKey::Escape)) {
                    tw.close_search_bar();
                    tw.window.request_redraw();
                    return;
                }
                if matches!(key_ev.logical_key, Key::Named(NamedKey::Enter)) {
                    if tw
                        .search
                        .as_ref()
                        .is_some_and(|s| parse_find_query(&s.query).is_close_command)
                    {
                        tw.close_search_bar();
                    } else {
                        tw.step_search(!tw.modifiers.shift_key());
                    }
                    tw.window.request_redraw();
                    return;
                }
                let bare_mods = !tw.modifiers.control_key()
                    && !tw.modifiers.alt_key()
                    && !tw.modifiers.super_key()
                    && !tw.modifiers.shift_key();
                if bare_mods && matches!(key_ev.logical_key, Key::Named(NamedKey::ArrowDown)) {
                    tw.step_search(true);
                    tw.window.request_redraw();
                    return;
                }
                if bare_mods && matches!(key_ev.logical_key, Key::Named(NamedKey::ArrowUp)) {
                    tw.step_search(false);
                    tw.window.request_redraw();
                    return;
                }
            }
        }

        let egui_wants_keys = tw.egui_ctx.egui_wants_keyboard_input();
        let text_widget_focused = modal_open || egui_wants_keys;
        if text_widget_focused
            && let WindowEvent::KeyboardInput { event: key_ev, .. } = &event
            && key_ev.state == ElementState::Pressed
            && tw.modifiers.control_key()
            && tw.modifiers.shift_key()
            && !tw.modifiers.alt_key()
            && !tw.modifiers.super_key()
        {
            match &key_ev.logical_key {
                Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                    tw.egui_state.egui_input_mut().events.push(egui::Event::Copy);
                    tw.window.request_redraw();
                    return;
                }
                Key::Character(c) if c.eq_ignore_ascii_case("v") => {
                    if let Some(txt) = read_clipboard_text(&mut self.clipboard) {
                        let clean = txt.replace("\r\n", "\n");
                        if !clean.is_empty() {
                            tw.egui_state
                                .egui_input_mut()
                                .events
                                .push(egui::Event::Paste(clean));
                        }
                    }
                    tw.window.request_redraw();
                    return;
                }
                _ => {}
            }
        }

        let prev_egui_events = tw.egui_state.egui_input_mut().events.len();
        let egui_resp = tw.egui_state.on_window_event(&tw.window, &event);
        if text_widget_focused
            && let WindowEvent::KeyboardInput { event: key_ev, .. } = &event
            && key_ev.state == ElementState::Pressed
            && !tw.modifiers.shift_key()
            && !tw.modifiers.alt_key()
            && matches!(&key_ev.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v"))
        {
            let cmd_paste = if cfg!(target_os = "macos") {
                tw.modifiers.super_key() && !tw.modifiers.control_key()
            } else {
                tw.modifiers.control_key() && !tw.modifiers.super_key()
            };
            if cmd_paste {
                let pushed_paste = tw.egui_state.egui_input_mut().events[prev_egui_events..]
                    .iter()
                    .any(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_)));
                if !pushed_paste
                    && let Some(txt) = read_clipboard_text(&mut self.clipboard)
                {
                    let clean = txt.replace("\r\n", "\n");
                    if !clean.is_empty() {
                        tw.egui_state
                            .egui_input_mut()
                            .events
                            .push(egui::Event::Paste(clean));
                    }
                }
            }
        }
        if modal_open {
            tw.window.request_redraw();
            return;
        }
        if egui_resp.consumed {
            tw.window.request_redraw();
            return;
        }

        let mut pending_actions: Vec<UiAction> = Vec::new();
        let mut pending_slash_exec: Option<String> = None;

        match event {
            WindowEvent::CursorMoved { position, .. } => {
                tw.cursor_pos_px = (position.x as f32, position.y as f32);
                if let Some(div) = tw.dragging_divider.clone() {
                    let ratio = match div.dir {
                        SplitDirection::Horizontal => {
                            (tw.cursor_pos_px.0 - div.parent_rect.x) / div.parent_rect.w.max(1.0)
                        }
                        SplitDirection::Vertical => {
                            (tw.cursor_pos_px.1 - div.parent_rect.y) / div.parent_rect.h.max(1.0)
                        }
                    };
                    if let Some(tab) = tw.tabs.get_mut(tw.active_tab_idx) {
                        tab.root.set_ratio_at_path(&div.path, ratio);
                    }
                    tw.window.request_redraw();
                    return;
                }

                // Update selection drag or divider cursor
                let scale = tw.window.scale_factor() as f32;
                let metrics = self
                    .gpu
                    .as_mut()
                    .unwrap()
                    .text_engine
                    .measure_metrics(&self.cfg, scale);
                let (panes_layout, dividers) = tw.layout_active_tab(&self.cfg);

                if let Some(div) = dividers
                    .iter()
                    .find(|d| d.rect.contains(tw.cursor_pos_px.0, tw.cursor_pos_px.1))
                {
                    tw.window.set_cursor(match div.dir {
                        SplitDirection::Horizontal => CursorIcon::EwResize,
                        SplitDirection::Vertical => CursorIcon::NsResize,
                    });
                } else {
                    tw.update_hovered_link(&self.cfg, self.gpu.as_mut().unwrap());
                    if tw.hovered_link.is_some() {
                        tw.window.set_cursor(CursorIcon::Pointer);
                    } else {
                        tw.window.set_cursor(CursorIcon::Text);
                    }
                }

                if let Some(active_id) = tw.active_pane_id()
                    && let Some((_, rect)) = panes_layout.iter().find(|(id, _)| *id == active_id)
                    && let Some(pane) = tw.panes.get_mut(&active_id)
                    && pane.selecting
                {
                    let col = ((tw.cursor_pos_px.0 - rect.x) / metrics.cell_w)
                        .floor()
                        .clamp(0.0, (pane.cols.saturating_sub(1)) as f32)
                        as usize;
                    let row = ((tw.cursor_pos_px.1 - rect.y) / metrics.cell_h)
                        .floor()
                        .clamp(0.0, (pane.lines.saturating_sub(1)) as f32)
                        as usize;
                    let pt = pane.viewport_to_grid_point(col, row);
                    let side = if (tw.cursor_pos_px.0 - rect.x) % metrics.cell_w
                        > metrics.cell_w * 0.5
                    {
                        Side::Right
                    } else {
                        Side::Left
                    };
                    pane.update_selection(pt, side);
                    tw.window.request_redraw();
                }
            }

            WindowEvent::MouseInput { state, button, .. } => {
                let scale = tw.window.scale_factor() as f32;
                let metrics = self
                    .gpu
                    .as_mut()
                    .unwrap()
                    .text_engine
                    .measure_metrics(&self.cfg, scale);
                let (panes_layout, dividers) = tw.layout_active_tab(&self.cfg);

                if button == MouseButton::Left && state == ElementState::Pressed {
                    // Alt + Left-Click anywhere drags borderless window
                    if tw.modifiers.alt_key() {
                        let _ = tw.window.drag_window();
                        return;
                    }

                    // Ctrl + Click (or Cmd + Click on macOS) on highlighted URL / file path
                    if is_link_modifier(tw.modifiers)
                        && let Some((_, link)) = &tw.hovered_link
                    {
                        match &link.target {
                            LinkTarget::Url(url) => system::open_url(url),
                            LinkTarget::File(path) => {
                                system::open_file_in_editor(path, &self.cfg.editor_command)
                            }
                        }
                        return;
                    }

                    // Split divider double-click (balance) or drag
                    if let Some(div) = dividers
                        .into_iter()
                        .find(|d| d.rect.contains(tw.cursor_pos_px.0, tw.cursor_pos_px.1))
                    {
                        let now = Instant::now();
                        let is_double = tw.last_divider_click.as_ref().is_some_and(|(t, path)| {
                            now.duration_since(*t) < Duration::from_millis(380)
                                && *path == div.path
                        });
                        if is_double {
                            if let Some(tab) = tw.tabs.get_mut(tw.active_tab_idx) {
                                tab.root.set_ratio_at_path(&div.path, 0.5);
                            }
                            tw.last_divider_click = None;
                            tw.dragging_divider = None;
                            tw.window.request_redraw();
                        } else {
                            tw.last_divider_click = Some((now, div.path.clone()));
                            tw.dragging_divider = Some(div);
                        }
                        return;
                    }

                    // Focus clicked pane & start text selection
                    if let Some(&(pane_id, rect)) = panes_layout
                        .iter()
                        .find(|(_, r)| r.contains(tw.cursor_pos_px.0, tw.cursor_pos_px.1))
                    {
                        let mut switched_pane = false;
                        if let Some(tab) = tw.tabs.get_mut(tw.active_tab_idx)
                            && tab.active_pane != pane_id
                        {
                            tab.active_pane = pane_id;
                            tab.zoomed_pane = None;
                            switched_pane = true;
                        }
                        if switched_pane && tw.search.is_some() {
                            tw.refresh_search(false);
                        }
                        if let Some(pane) = tw.panes.get_mut(&pane_id)
                            && let Some((col, row)) = viewport_point_from_pixels(
                                pane,
                                rect,
                                &metrics,
                                tw.cursor_pos_px.0,
                                tw.cursor_pos_px.1,
                            )
                        {
                            // Forward SGR mouse press if application requested mouse mode
                            if pane.term.mode().intersects(TermMode::MOUSE_MODE) {
                                let seq = format!("\x1b[<0;{};{}M", col + 1, row + 1);
                                pane.pty.write_bytes(seq.as_bytes());
                            } else {
                                let now = Instant::now();
                                let close_pos = (tw.cursor_pos_px.0 - tw.last_click_pos.0).abs()
                                    < 6.0
                                    && (tw.cursor_pos_px.1 - tw.last_click_pos.1).abs() < 6.0;
                                if now.duration_since(tw.last_click_time)
                                    < Duration::from_millis(380)
                                    && close_pos
                                {
                                    tw.click_streak = (tw.click_streak % 3) + 1;
                                } else {
                                    tw.click_streak = 1;
                                }
                                tw.last_click_time = now;
                                tw.last_click_pos = tw.cursor_pos_px;

                                let ty = match tw.click_streak {
                                    2 => SelectionType::Semantic,
                                    3 => SelectionType::Lines,
                                    _ => SelectionType::Simple,
                                };
                                let pt = pane.viewport_to_grid_point(col, row);
                                pane.start_selection(pt, ty);
                            }
                            tw.window.request_redraw();
                        }
                    }
                } else if button == MouseButton::Left && state == ElementState::Released {
                    tw.dragging_divider = None;
                    let cursor_pos = tw.cursor_pos_px;
                    let mut auto_copied = false;
                    if let Some(pane) = tw.active_pane_mut() {
                        if pane.term.mode().intersects(TermMode::MOUSE_MODE)
                            && let Some((_, rect)) =
                                panes_layout.iter().find(|(id, _)| *id == pane.id)
                            && let Some((col, row)) = viewport_point_from_pixels(
                                pane,
                                *rect,
                                &metrics,
                                cursor_pos.0,
                                cursor_pos.1,
                            )
                        {
                            let seq = format!("\x1b[<0;{};{}m", col + 1, row + 1);
                            pane.pty.write_bytes(seq.as_bytes());
                        }
                        if pane.selecting {
                            pane.selecting = false;
                            if self.cfg.auto_copy_on_select
                                && let Some(text) = pane.selected_text()
                            {
                                write_clipboard_text(&mut self.clipboard, &text);
                                auto_copied = true;
                            }
                        }
                    }
                    if auto_copied {
                        tw.ui.show_toast("Copied selection.");
                    }
                } else if button == MouseButton::Middle
                    && state == ElementState::Pressed
                    && let Some(txt) = read_clipboard_text(&mut self.clipboard)
                {
                    tw.paste_to_active_or_synced(&txt);
                    tw.window.request_redraw();
                }
            }

            WindowEvent::MouseWheel { delta, .. } => {
                let zoom_mod = if cfg!(target_os = "macos") {
                    tw.modifiers.super_key()
                        && !tw.modifiers.control_key()
                        && !tw.modifiers.alt_key()
                } else {
                    tw.modifiers.control_key()
                        && !tw.modifiers.super_key()
                        && !tw.modifiers.alt_key()
                };
                if zoom_mod && !tw.active_pane().is_some_and(|p| p.has_frosty_view()) {
                    let wheel_y = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 24.0,
                    };
                    if wheel_y.abs() > 0.01 {
                        let step = if wheel_y > 0.0 { 1.0 } else { -1.0 };
                        self.adjust_font_size(window_id, Some(step));
                    }
                    return;
                }
                let scale = tw.window.scale_factor() as f32;
                let metrics = self
                    .gpu
                    .as_mut()
                    .unwrap()
                    .text_engine
                    .measure_metrics(&self.cfg, scale);
                let (panes_layout, _) = tw.layout_active_tab(&self.cfg);
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => (y * 3.0).round() as i32,
                    MouseScrollDelta::PixelDelta(p) => (p.y as f32 / metrics.cell_h).round() as i32,
                };
                let cursor_pos = tw.cursor_pos_px;
                let mut scrolled_display = false;
                if lines != 0
                    && let Some(pane) = tw.active_pane_mut()
                    && !pane.has_frosty_view()
                {
                    if pane.term.mode().intersects(TermMode::MOUSE_MODE) {
                        let btn = if lines > 0 { 64 } else { 65 };
                        let (col, row) = panes_layout
                            .iter()
                            .find(|(id, _)| *id == pane.id)
                            .and_then(|(_, r)| {
                                viewport_point_from_pixels(
                                    pane,
                                    *r,
                                    &metrics,
                                    cursor_pos.0,
                                    cursor_pos.1,
                                )
                            })
                            .unwrap_or((0, 0));
                        for _ in 0..lines.abs().min(5) {
                            let seq = format!("\x1b[<{btn};{};{}M", col + 1, row + 1);
                            pane.pty.write_bytes(seq.as_bytes());
                        }
                    } else {
                        pane.scroll_lines(lines);
                        scrolled_display = true;
                    }
                }
                if scrolled_display {
                    tw.window.request_redraw();
                }
            }

            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                let mods = tw.modifiers;

                // Intercept all keyboard input when full-pane /frosty view is open
                if tw.active_pane().is_some_and(|p| p.has_frosty_view()) {
                    let is_exit_key = (mods.control_key()
                        && !mods.shift_key()
                        && !mods.alt_key()
                        && !mods.super_key()
                        && (matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("c"))
                            || event.text.as_deref() == Some("\x03")))
                        || (!mods.control_key()
                            && !mods.alt_key()
                            && !mods.super_key()
                            && (matches!(event.logical_key, Key::Named(NamedKey::Escape))
                                || matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("q"))));

                    if is_exit_key {
                        if let Some(pane) = tw.active_pane_mut() {
                            pane.close_frosty_view();
                        }
                        tw.window.request_redraw();
                    }
                    return;
                }

                // 1) Floating Keyring Password Prompt handling
                if let Some(pw_prompt) = tw.active_pane().and_then(|p| p.password_prompt.clone()) {
                    if matches!(event.logical_key, Key::Named(NamedKey::Enter)) {
                        if let Some(pid) = tw.active_pane_id()
                            && let Some(pane) = tw.panes.get_mut(&pid)
                        {
                            submit_keyring_password(pane, &pw_prompt.kind, &mut tw.ui);
                        }
                        tw.ui.password_prompt_rect = None;
                        tw.window.request_redraw();
                        return;
                    }
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        if let Some(pane) = tw.active_pane_mut() {
                            pane.password_prompt = None;
                            pane.suppressed_pw_prompt_until_newline = true;
                        }
                        tw.ui.password_prompt_rect = None;
                        tw.window.request_redraw();
                        return;
                    }
                    // Any other key dismisses prompt immediately and falls through to manual typing
                    if !matches!(
                        event.logical_key,
                        Key::Named(NamedKey::Shift)
                            | Key::Named(NamedKey::Control)
                            | Key::Named(NamedKey::Alt)
                            | Key::Named(NamedKey::Super)
                    ) && let Some(pane) = tw.active_pane_mut()
                    {
                        pane.password_prompt = None;
                        pane.suppressed_pw_prompt_until_newline = true;
                        tw.ui.password_prompt_rect = None;
                    }
                }

                // 2) Active "/" command palette handling
                if tw.active_pane().and_then(|p| p.slash_buf.as_ref()).is_some() {
                    if let Some(pane) = tw.active_pane_mut() {
                        let mut buf = pane.slash_buf.take().unwrap();
                        let items = matching_autocomplete(&buf);

                        match &event.logical_key {
                            Key::Character(c)
                                if mods.control_key()
                                    && !mods.alt_key()
                                    && !mods.super_key()
                                    && !mods.shift_key()
                                    && c.eq_ignore_ascii_case("c") =>
                            {
                                // `take()` already cleared `pane.slash_buf`; dismiss cleanly without forwarding buffered text.
                                pane.slash_selected_idx = 0;
                                tw.window.request_redraw();
                                return;
                            }
                            Key::Named(NamedKey::Escape) => {
                                // Dismiss popup and pass accumulated input straight to shell normally
                                pane.pty.write_bytes(buf.as_bytes());
                                pane.typed_line.push_str(&buf);
                                tw.window.request_redraw();
                                return;
                            }
                            Key::Named(NamedKey::ArrowUp) => {
                                if !items.is_empty() {
                                    pane.slash_selected_idx = if pane.slash_selected_idx == 0 {
                                        items.len() - 1
                                    } else {
                                        pane.slash_selected_idx - 1
                                    };
                                }
                                pane.slash_buf = Some(buf);
                                tw.window.request_redraw();
                                return;
                            }
                            Key::Named(NamedKey::ArrowDown) => {
                                if !items.is_empty() {
                                    pane.slash_selected_idx =
                                        (pane.slash_selected_idx + 1) % items.len();
                                }
                                pane.slash_buf = Some(buf);
                                tw.window.request_redraw();
                                return;
                            }
                            Key::Named(NamedKey::Tab) => {
                                if !items.is_empty() {
                                    let idx = pane.slash_selected_idx.min(items.len() - 1);
                                    buf = items[idx].insert_text.clone();
                                    pane.slash_selected_idx = 0;
                                }
                                pane.slash_buf = Some(buf);
                                tw.window.request_redraw();
                                return;
                            }
                            Key::Named(NamedKey::Backspace) => {
                                buf.pop();
                                if !buf.is_empty() {
                                    pane.slash_selected_idx = 0;
                                    pane.slash_buf = Some(buf);
                                }
                                tw.window.request_redraw();
                                return;
                            }
                            Key::Named(NamedKey::Enter) => {
                                if buf.contains(' ') {
                                    let cmd_str = if !items.is_empty() && buf.split_once(' ').is_some_and(|(_, a)| !a.trim().is_empty()) {
                                        let idx = pane.slash_selected_idx.min(items.len() - 1);
                                        if items[idx].auto_execute {
                                            items[idx].insert_text.clone()
                                        } else {
                                            buf
                                        }
                                    } else {
                                        buf
                                    };
                                    pending_slash_exec = Some(cmd_str);
                                } else if !items.is_empty() {
                                    let idx = pane.slash_selected_idx.min(items.len() - 1);
                                    if items[idx].auto_execute {
                                        pending_slash_exec = Some(items[idx].insert_text.clone());
                                    } else {
                                        pane.slash_buf = Some(items[idx].insert_text.clone());
                                        pane.slash_selected_idx = 0;
                                        tw.window.request_redraw();
                                        return;
                                    }
                                } else {
                                    pending_slash_exec = Some(buf);
                                }
                            }
                            Key::Named(NamedKey::Space) => {
                                buf.push(' ');
                                if should_dismiss_slash_as_path(&buf) {
                                    pane.pty.write_bytes(buf.as_bytes());
                                    pane.typed_line.push_str(&buf);
                                } else {
                                    pane.slash_selected_idx = 0;
                                    pane.slash_buf = Some(buf);
                                }
                                tw.window.request_redraw();
                                return;
                            }
                            _ => {
                                if !mods.control_key()
                                    && !mods.alt_key()
                                    && !mods.super_key()
                                    && let Some(txt) = event.text.as_deref()
                                    && !txt.is_empty()
                                {
                                    buf.push_str(txt);
                                    if should_dismiss_slash_as_path(&buf) {
                                        // Dismiss popup and pass input straight to shell!
                                        pane.pty.write_bytes(buf.as_bytes());
                                        pane.typed_line.push_str(&buf);
                                    } else {
                                        pane.slash_selected_idx = 0;
                                        pane.slash_buf = Some(buf);
                                    }
                                    tw.window.request_redraw();
                                    return;
                                }
                                pane.slash_buf = Some(buf);
                            }
                        }
                    }

                    if let Some(cmd_str) = pending_slash_exec {
                        let parsed = parse_slash_command(&cmd_str);
                        pending_actions.push(UiAction::RunSlashCommand(parsed));
                    }
                } else {
                    // 3) Global / Terminal shortcuts
                    #[cfg(target_os = "macos")]
                    if mods.super_key() && !mods.control_key() && !mods.alt_key() {
                        match &event.logical_key {
                            Key::Character(c) if !mods.shift_key() && c.eq_ignore_ascii_case("c") => {
                                if let Some(pane) = tw.active_pane_mut()
                                    && let Some(text) = pane.selected_text()
                                {
                                    write_clipboard_text(&mut self.clipboard, &text);
                                    pane.clear_selection();
                                    tw.ui.show_toast("Copied to clipboard.");
                                }
                                return;
                            }
                            Key::Character(c) if !mods.shift_key() && c.eq_ignore_ascii_case("v") => {
                                if let Some(txt) = read_clipboard_text(&mut self.clipboard) {
                                    tw.paste_to_active_or_synced(&txt);
                                    tw.window.request_redraw();
                                }
                                return;
                            }
                            Key::Character(c) if !mods.shift_key() && c.eq_ignore_ascii_case("t") => {
                                pending_actions.push(UiAction::NewTab);
                            }
                            Key::Character(c) if !mods.shift_key() && c.eq_ignore_ascii_case("w") => {
                                pending_actions
                                    .push(UiAction::RunSlashCommand(ParsedSlashCommand::Exit));
                            }
                            Key::Character(c) if mods.shift_key() && c.eq_ignore_ascii_case("z") => {
                                pending_actions
                                    .push(UiAction::RunSlashCommand(ParsedSlashCommand::Zoom));
                            }
                            Key::Named(NamedKey::ArrowUp) if !mods.shift_key() => {
                                if let Some(pane) = tw.active_pane_mut() {
                                    pane.jump_to_prompt_mark(true);
                                    tw.window.request_redraw();
                                }
                                return;
                            }
                            Key::Named(NamedKey::ArrowDown) if !mods.shift_key() => {
                                if let Some(pane) = tw.active_pane_mut() {
                                    pane.jump_to_prompt_mark(false);
                                    tw.window.request_redraw();
                                }
                                return;
                            }
                            _ => {}
                        }
                    }

                    #[cfg(not(target_os = "macos"))]
                    if pending_actions.is_empty()
                        && mods.control_key()
                        && mods.shift_key()
                        && !mods.alt_key()
                        && !mods.super_key()
                    {
                        match &event.logical_key {
                            Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                                if let Some(pane) = tw.active_pane_mut()
                                    && let Some(text) = pane.selected_text()
                                {
                                    write_clipboard_text(&mut self.clipboard, &text);
                                    pane.clear_selection();
                                    tw.ui.show_toast("Copied to clipboard.");
                                }
                                return;
                            }
                            Key::Character(c) if c.eq_ignore_ascii_case("v") => {
                                if let Some(txt) = read_clipboard_text(&mut self.clipboard) {
                                    tw.paste_to_active_or_synced(&txt);
                                    tw.window.request_redraw();
                                }
                                return;
                            }
                            Key::Character(c) if c.eq_ignore_ascii_case("t") => {
                                pending_actions.push(UiAction::NewTab);
                            }
                            Key::Character(c) if c.eq_ignore_ascii_case("w") => {
                                pending_actions
                                    .push(UiAction::RunSlashCommand(ParsedSlashCommand::Exit));
                            }
                            Key::Character(c) if c.eq_ignore_ascii_case("z") => {
                                pending_actions
                                    .push(UiAction::RunSlashCommand(ParsedSlashCommand::Zoom));
                            }
                            Key::Named(NamedKey::ArrowUp) => {
                                if let Some(pane) = tw.active_pane_mut() {
                                    pane.jump_to_prompt_mark(true);
                                    tw.window.request_redraw();
                                }
                                return;
                            }
                            Key::Named(NamedKey::ArrowDown) => {
                                if let Some(pane) = tw.active_pane_mut() {
                                    pane.jump_to_prompt_mark(false);
                                    tw.window.request_redraw();
                                }
                                return;
                            }
                            _ => {}
                        }
                    }

                    if !pending_actions.is_empty() {
                        // handled below
                    } else if let Some(delta) = zoom_delta_for_key(mods, &event.logical_key) {
                        self.adjust_font_size(window_id, delta);
                        return;
                    } else if mods.control_key()
                        && !mods.alt_key()
                        && matches!(event.logical_key, Key::Named(NamedKey::Tab))
                    {
                        if !tw.tabs.is_empty() {
                            let len = tw.tabs.len();
                            tw.active_tab_idx = if mods.shift_key() {
                                (tw.active_tab_idx + len - 1) % len
                            } else {
                                (tw.active_tab_idx + 1) % len
                            };
                            if tw.search.is_some() {
                                tw.refresh_search(false);
                            }
                            tw.window.request_redraw();
                        }
                        return;
                    } else if mods.control_key()
                        && !mods.shift_key()
                        && !mods.alt_key()
                        && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("c"))
                        && self.cfg.smart_ctrl_c
                    {
                        if let Some(pane) = tw.active_pane_mut()
                            && let Some(text) = pane.selected_text()
                        {
                            write_clipboard_text(&mut self.clipboard, &text);
                            pane.clear_selection();
                            tw.ui.show_toast("Copied selection.");
                            tw.window.request_redraw();
                            return;
                        }
                        let targets = tw.active_tab_sync_targets();
                        for pid in targets {
                            if let Some(pane) = tw.panes.get_mut(&pid) {
                                pane.pty.write_bytes(&[0x03]);
                                pane.typed_line.clear();
                                pane.prompt_idle_cursor = None;
                                pane.user_interacted_at_prompt = false;
                                pane.stream_pre.clear_plain_tail();
                            }
                        }
                        return;
                    } else if mods.alt_key()
                        && !mods.control_key()
                        && matches!(
                            event.logical_key,
                            Key::Named(
                                NamedKey::ArrowLeft
                                    | NamedKey::ArrowRight
                                    | NamedKey::ArrowUp
                                    | NamedKey::ArrowDown
                            )
                        )
                        && tw
                            .tabs
                            .get(tw.active_tab_idx)
                            .is_some_and(|t| matches!(t.root, PaneNode::Split { .. }))
                    {
                        let (dx, dy) = match event.logical_key {
                            Key::Named(NamedKey::ArrowLeft) => (-1, 0),
                            Key::Named(NamedKey::ArrowRight) => (1, 0),
                            Key::Named(NamedKey::ArrowUp) => (0, -1),
                            Key::Named(NamedKey::ArrowDown) => (0, 1),
                            _ => (0, 0),
                        };
                        tw.focus_neighbor_pane(&self.cfg, dx, dy);
                        if tw.search.is_some() {
                            tw.refresh_search(false);
                        }
                        tw.window.request_redraw();
                        return;
                    } else if mods.shift_key()
                        && matches!(
                            event.logical_key,
                            Key::Named(NamedKey::PageUp | NamedKey::PageDown)
                        )
                    {
                        let delta = if matches!(event.logical_key, Key::Named(NamedKey::PageUp)) {
                            10
                        } else {
                            -10
                        };
                        if let Some(pane) = tw.active_pane_mut() {
                            pane.scroll_lines(delta);
                            tw.window.request_redraw();
                        }
                        return;
                    } else if !mods.control_key()
                        && !mods.alt_key()
                        && !mods.super_key()
                        && (event.text.as_deref() == Some("/")
                            || matches!(&event.logical_key, Key::Character(s) if s.as_str() == "/"))
                        && tw.active_pane().is_some_and(|p| p.is_at_empty_prompt())
                    {
                        // "/" typed as the first character on an empty prompt -> open command palette!
                        if let Some(pane) = tw.active_pane_mut() {
                            pane.slash_buf = Some("/".to_string());
                            pane.slash_selected_idx = 0;
                        }
                        tw.window.request_redraw();
                        return;
                    } else if let Some(active_id) = tw.active_pane_id()
                        && let Some(app_cursor) = tw
                            .panes
                            .get(&active_id)
                            .map(|p| p.term.mode().contains(TermMode::APP_CURSOR))
                        && let Some(bytes) = key_event_to_ansi_bytes(&event, mods, app_cursor)
                    {
                        let targets = tw.active_tab_sync_targets();
                        for pid in targets {
                            if let Some(pane) = tw.panes.get_mut(&pid) {
                                pane.scroll_to_bottom();
                                pane.clear_selection();
                                if let Some(cmd_line) = apply_prompt_tracking(pane, &bytes, mods)
                                    && pid == active_id
                                {
                                    self.history.record(&cmd_line);
                                }
                                pane.pty.write_bytes(&bytes);
                            }
                        }
                    }
                }
            }

            _ => {}
        }

        if !pending_actions.is_empty() {
            self.process_actions(event_loop, window_id, pending_actions);
        }
    }
}

impl App {
    fn render_terminal_window(&mut self, wid: WindowId) {
        let Some(tw) = self.windows.get_mut(&wid) else {
            return;
        };
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };

        let now = Instant::now();
        let dt = now.duration_since(tw.last_frame_time).as_secs_f32();
        tw.last_frame_time = now;
        let time_secs = self.start_time.elapsed().as_secs_f32();
        let scale = tw.window.scale_factor() as f32;

        let metrics = gpu.text_engine.measure_metrics(&self.cfg, scale);
        let (panes_layout, dividers) = tw.layout_active_tab(&self.cfg);

        // Resize panes if grid dimensions changed
        for &(pid, rect) in &panes_layout {
            if let Some(pane) = tw.panes.get_mut(&pid) {
                let cols = (rect.w / metrics.cell_w).floor().max(2.0) as usize;
                let lines = (rect.h / metrics.cell_h).floor().max(2.0) as usize;
                pane.resize_grid(cols, lines, metrics.cell_w, metrics.cell_h);
            }
        }

        let active_pane_id = tw.active_pane_id().unwrap_or(0);
        let cursor_pos_logical = panes_layout
            .iter()
            .find(|(id, _)| *id == active_pane_id)
            .and_then(|(id, rect)| {
                tw.panes
                    .get(id)
                    .map(|p| pane_cursor_viewport_pos(p, *rect, &metrics, scale))
            })
            .unwrap_or((40.0, 60.0));

        // Build egui UI frame (re-apply frosted style only when config changes)
        if tw.applied_config_version != self.config_version {
            crate::ui::apply_frosted_egui_style(&tw.egui_ctx, &self.cfg);
            tw.applied_config_version = self.config_version;
        }
        let style_before = (self.cfg.bg_color, self.cfg.accent_color, self.cfg.fg_color);
        let window_radius = self.cfg.effective_border_radius(tw.is_snapped_or_tiled);
        let raw_input = tw.egui_state.take_egui_input(&tw.window);
        let mut actions = Vec::new();
        let full_output = tw.egui_ctx.run_pass(raw_input, |ctx| {
            actions = tw.ui.draw(
                ctx,
                &mut self.cfg,
                tw.display_server,
                &tw.tabs,
                tw.active_tab_idx,
                &tw.panes,
                active_pane_id,
                tw.is_pinned,
                tw.is_file_drag_hovering,
                tw.search.as_mut(),
                window_radius,
                cursor_pos_logical,
                &mut self.ssh_catalog,
                &mut self.bookmarks,
                &self.history,
                &gpu.text_engine.available_mono_fonts,
            );
        });
        if (self.cfg.bg_color, self.cfg.accent_color, self.cfg.fg_color) != style_before {
            self.config_version = self.config_version.wrapping_add(1);
            crate::ui::apply_frosted_egui_style(&tw.egui_ctx, &self.cfg);
            tw.applied_config_version = self.config_version;
        }

        for cmd in &full_output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = cmd {
                write_clipboard_text(&mut self.clipboard, text);
            }
        }
        tw.egui_state
            .handle_platform_output(&tw.window, full_output.platform_output);
        let egui_primitives = tw
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let mut textures_delta = full_output.textures_delta;

        let link_ref = tw
            .hovered_link
            .as_ref()
            .map(|(id, l)| (*id, l));

        if self.cfg.effective_blur_refraction(tw.is_snapped_or_tiled)
            && tw.display_server == DisplayServer::X11
        {
            if tw.backdrop_dirty
                && (tw.renderer.backdrop_size().is_none()
                    || tw.backdrop_last_capture.elapsed() >= Duration::from_millis(150))
            {
                let force_recapture = tw.renderer.backdrop_size().is_none()
                    || tw.backdrop_last_capture.elapsed() >= Duration::from_secs(5);
                match system::x11_wayland::capture_x11_backdrop_region(
                    &tw.window,
                    tw.renderer.backdrop_origin(),
                    force_recapture,
                ) {
                    BackdropCapture::Ready(cap) => {
                        tw.renderer.upload_backdrop(gpu, &cap);
                    }
                    BackdropCapture::Unchanged => {}
                    BackdropCapture::Unavailable => {
                        tw.renderer.clear_backdrop(&gpu.device);
                    }
                }
                tw.backdrop_dirty = false;
                tw.backdrop_last_capture = Instant::now();
            }
        } else if tw.renderer.backdrop_size().is_some() {
            tw.renderer.clear_backdrop(&gpu.device);
        }

        let search_highlights = tw
            .search
            .as_ref()
            .filter(|s| s.regex_error.is_none() && !s.matches.is_empty())
            .map(|s| (active_pane_id, s.matches.as_slice(), s.current_idx));

        let search_bar_rect_px = tw
            .ui
            .search_bar_rect
            .or(tw.ui.password_prompt_rect)
            .map(|r| {
                let ppp = full_output.pixels_per_point;
                [
                    r.min.x * ppp,
                    r.min.y * ppp,
                    r.width() * ppp,
                    r.height() * ppp,
                ]
            });

        tw.renderer.render_frame(
            gpu,
            &self.cfg,
            tw.display_server,
            scale,
            full_output.pixels_per_point,
            dt,
            time_secs,
            tw.focused,
            tw.is_snapped_or_tiled,
            tw.window_pos_px,
            &panes_layout,
            &dividers,
            active_pane_id,
            &mut tw.panes,
            link_ref,
            search_highlights,
            search_bar_rect_px,
            &metrics,
            &egui_primitives,
            &mut textures_delta,
        );

        let repaint_delay = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        tw.next_egui_repaint = if repaint_delay.is_zero() {
            Some(Instant::now())
        } else if repaint_delay < Duration::from_secs(60) {
            Some(Instant::now() + repaint_delay)
        } else {
            None
        };
        let egui_wants_repaint = repaint_delay.is_zero();
        let had_actions = !actions.is_empty();

        if had_actions {
            self.process_actions_from_render(wid, actions);
        }
        if (had_actions || egui_wants_repaint)
            && let Some(tw) = self.windows.get(&wid)
        {
            tw.window.request_redraw();
        }
    }

    fn render_resize_overlay(&mut self) {
        let Some(ov) = self.resize_overlay.as_mut() else {
            return;
        };
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };

        let raw_input = ov.egui_state.take_egui_input(&ov.window);
        let drag_start = ov.drag_start;
        let drag_cur = ov.drag_current;
        let accent = self.cfg.accent_color;
        let scale = ov.window.scale_factor() as f32;

        let full_output = ov.egui_ctx.run_pass(raw_input, |ctx| {
            let [ar, ag, ab] = accent;
            let acc = egui::Color32::from_rgb(ar, ag, ab);
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("resize_crop_layer"),
            ));
            let screen = ctx.viewport_rect();
            painter.rect_filled(
                screen,
                0.0,
                egui::Color32::from_rgba_unmultiplied(10, 14, 22, 110),
            );

            if let Some((sx, sy)) = drag_start {
                let r = egui::Rect::from_two_pos(
                    egui::pos2(sx / scale, sy / scale),
                    egui::pos2(drag_cur.0 / scale, drag_cur.1 / scale),
                );
                painter.rect_filled(
                    r,
                    12.0,
                    egui::Color32::from_rgba_unmultiplied(ar, ag, ab, 40),
                );
                painter.rect_stroke(
                    r,
                    12.0,
                    egui::Stroke::new(2.0, acc),
                    egui::StrokeKind::Outside,
                );
                let w = (sx - drag_cur.0).abs().round() as u32;
                let h = (sy - drag_cur.1).abs().round() as u32;
                painter.text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{w} × {h} px\nRelease to apply"),
                    egui::FontId::proportional(16.0),
                    egui::Color32::WHITE,
                );
            } else {
                painter.text(
                    screen.center(),
                    egui::Align2::CENTER_CENTER,
                    "Click and drag an area on the screen to resize & position FrostyTerm\n(Esc or Right-Click to cancel)",
                    egui::FontId::proportional(17.0),
                    egui::Color32::WHITE,
                );
            }
        });

        let prims = ov
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let mut delta = full_output.textures_delta;

        let frame = match ov.renderer.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => return,
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("resize_overlay_enc"),
            });
        let screen_desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [ov.renderer.config.width, ov.renderer.config.height],
            pixels_per_point: scale,
        };
        for (id, deltas) in delta.set.drain() {
            for d in deltas {
                ov.renderer.egui_renderer.update_texture(&gpu.device, &gpu.queue, id, &d);
            }
        }
        let user_cmds = ov.renderer.egui_renderer.update_buffers(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &prims,
            &screen_desc,
        );
        ov.renderer
            .render_egui_overlay(&mut encoder, &view, &prims, &screen_desc, true);
        gpu.queue
            .submit(user_cmds.into_iter().chain(std::iter::once(encoder.finish())));
        gpu.queue.present(frame);
        for id in delta.free.drain() {
            ov.renderer.egui_renderer.free_texture(&id);
        }
    }

    fn process_actions_from_render(&mut self, wid: WindowId, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::RunSlashCommand(
                    ParsedSlashCommand::NewWin | ParsedSlashCommand::Resize,
                ) => {
                    self.pending_event_loop_actions.push((wid, action));
                }
                UiAction::ExecuteSlashItem(ref s)
                    if matches!(
                        parse_slash_command(s),
                        ParsedSlashCommand::NewWin | ParsedSlashCommand::Resize
                    ) =>
                {
                    self.pending_event_loop_actions.push((wid, action));
                }
                other => self.apply_single_action(None, wid, other),
            }
        }
    }

    fn process_actions(
        &mut self,
        event_loop: &ActiveEventLoop,
        wid: WindowId,
        actions: Vec<UiAction>,
    ) {
        for action in actions {
            self.apply_single_action(Some(event_loop), wid, action);
        }
    }

    fn active_config_path(&self) -> PathBuf {
        self.launch
            .config_path
            .clone()
            .unwrap_or_else(Config::default_config_path)
    }

    fn save_active_config(&mut self) -> Result<(), String> {
        let path = self.active_config_path();
        let res = self.cfg.save_to_path(&path);
        if res.is_ok() {
            self.last_config_mtime = config_file_mtime(&path);
        }
        res
    }

    fn poll_config_hot_reload(&mut self) {
        if self.last_config_poll.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_config_poll = Instant::now();
        let path = self.active_config_path();
        let Some(mtime) = config_file_mtime(&path) else {
            return;
        };
        if self.last_config_mtime == Some(mtime) {
            return;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            return;
        };
        match toml::from_str::<Config>(&raw) {
            Ok(mut new_cfg) => {
                new_cfg.clamp_values();
                let font_changed = self.cfg.font_family != new_cfg.font_family
                    || (self.cfg.font_size - new_cfg.font_size).abs() > f32::EPSILON;
                self.cfg = new_cfg;
                self.base_font_size = self.cfg.font_size;
                self.last_config_mtime = Some(mtime);
                self.config_version = self.config_version.wrapping_add(1);
                if font_changed && let Some(gpu) = self.gpu.as_mut() {
                    gpu.text_engine.invalidate_atlas();
                }
                for tw in self.windows.values_mut() {
                    tw.refresh_snap_state(&self.cfg, None);
                    tw.sync_x11_blur(&self.cfg);
                    tw.ui.show_toast("Reloaded config.toml");
                    tw.window.request_redraw();
                }
            }
            Err(err) => {
                log::warn!("Ignoring invalid config.toml during hot-reload: {err}");
                self.last_config_mtime = Some(mtime);
            }
        }
    }

    fn adjust_font_size(&mut self, wid: WindowId, delta: Option<f32>) {
        let next = match delta {
            Some(d) => (self.cfg.font_size + d).clamp(8.0, 32.0),
            None => self.base_font_size.clamp(8.0, 32.0),
        };
        let rounded = (next * 2.0).round() / 2.0;
        self.cfg.font_size = rounded;
        self.config_version = self.config_version.wrapping_add(1);
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.text_engine.invalidate_atlas();
        }
        for (&id, tw) in &mut self.windows {
            if id == wid {
                tw.ui.show_toast(format!("Font size: {:.1} pt", self.cfg.font_size));
            }
            tw.window.request_redraw();
        }
    }

    fn apply_single_action(
        &mut self,
        event_loop: Option<&ActiveEventLoop>,
        wid: WindowId,
        action: UiAction,
    ) {
        match action {
            UiAction::SaveConfig => {
                self.config_version = self.config_version.wrapping_add(1);
                self.base_font_size = self.cfg.font_size;
                for w in self.windows.values_mut() {
                    w.sync_macos_glass_only(&self.cfg);
                }
                if let Err(e) = self.save_active_config()
                    && let Some(tw) = self.windows.get_mut(&wid)
                {
                    tw.ui.show_toast(format!("Config save failed: {e}"));
                }
            }
            UiAction::ConfigChangedNeedAtlasReset => {
                self.config_version = self.config_version.wrapping_add(1);
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.text_engine.invalidate_atlas();
                }
            }
            UiAction::ApplyX11BlurSetting => {
                for tw in self.windows.values_mut() {
                    tw.refresh_snap_state(&self.cfg, None);
                    tw.sync_x11_blur(&self.cfg);
                    tw.window.request_redraw();
                }
            }
            UiAction::SelectTab(idx) => {
                if let Some(tw) = self.windows.get_mut(&wid)
                    && idx < tw.tabs.len()
                {
                    tw.active_tab_idx = idx;
                    if tw.search.is_some() {
                        tw.refresh_search(false);
                    }
                    tw.window.request_redraw();
                }
            }
            UiAction::NewTab => {
                if let (Some(tw), Some(gpu)) = (self.windows.get_mut(&wid), self.gpu.as_mut()) {
                    let cwd = tw.active_pane().and_then(|p| p.current_cwd());
                    tw.new_tab(&self.cfg, gpu, cwd.as_deref(), None);
                    if tw.search.is_some() {
                        tw.refresh_search(false);
                    }
                    tw.window.request_redraw();
                }
            }
            UiAction::CloseTab(idx) => {
                let mut close_win = false;
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.close_tab(idx);
                    if tw.tabs.is_empty() {
                        close_win = true;
                    } else if tw.search.is_some() {
                        tw.refresh_search(false);
                    }
                }
                if close_win {
                    self.save_window_geometry_for(Some(wid));
                }
                self.save_session_if_enabled();
                if close_win {
                    self.windows.remove(&wid);
                }
            }
            UiAction::SendBytesToActivePane(bytes) => {
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(pane) = tw.active_pane_mut()
                {
                    pane.pty.write_bytes(&bytes);
                }
            }
            UiAction::ExecuteSlashItem(cmd_str) => {
                if cmd_str.ends_with(' ') {
                    if let Some(tw) = self.windows.get_mut(&wid)
                        && let Some(pane) = tw.active_pane_mut()
                    {
                        pane.slash_buf = Some(cmd_str);
                        pane.slash_selected_idx = 0;
                    }
                } else {
                    if let Some(tw) = self.windows.get_mut(&wid)
                        && let Some(pane) = tw.active_pane_mut()
                    {
                        pane.slash_buf = None;
                    }
                    let parsed = parse_slash_command(&cmd_str);
                    self.apply_single_action(
                        event_loop,
                        wid,
                        UiAction::RunSlashCommand(parsed),
                    );
                }
            }
            UiAction::ImportToml(path) => {
                let mut imported = false;
                if let Some(tw) = self.windows.get_mut(&wid) {
                    match self.cfg.import_from_path(&path) {
                        Ok(()) => {
                            self.config_version = self.config_version.wrapping_add(1);
                            self.base_font_size = self.cfg.font_size;
                            imported = true;
                            if let Some(gpu) = self.gpu.as_mut() {
                                gpu.text_engine.invalidate_atlas();
                            }
                            tw.sync_x11_blur(&self.cfg);
                            if let ActiveModal::Config(ref mut c) = tw.ui.modal {
                                c.status_msg = Some(format!("Imported {}", path.display()));
                            }
                            tw.ui.show_toast("Imported TOML config!");
                        }
                        Err(e) => {
                            if let ActiveModal::Config(ref mut c) = tw.ui.modal {
                                c.status_msg = Some(e);
                            }
                        }
                    }
                }
                if imported {
                    let _ = self.save_active_config();
                }
            }
            UiAction::ExportToml(path) => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    match self.cfg.save_to_path(&path) {
                        Ok(()) => {
                            if let ActiveModal::Config(ref mut c) = tw.ui.modal {
                                c.status_msg = Some(format!("Exported to {}", path.display()));
                            }
                            tw.ui.show_toast(format!("Exported to {}", path.display()));
                        }
                        Err(e) => {
                            if let ActiveModal::Config(ref mut c) = tw.ui.modal {
                                c.status_msg = Some(e);
                            }
                        }
                    }
                }
            }
            UiAction::ExportScrollback { path, as_markdown } => {
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(pane) = tw.active_pane()
                {
                    let raw = pane.export_all_text();
                    let content = if as_markdown {
                        let cwd = pane
                            .current_cwd()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "~".to_string());
                        format!("# FrostyTerm Export\n\n- **CWD:** `{cwd}`\n\n```text\n{raw}\n```\n")
                    } else {
                        raw
                    };
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match std::fs::write(&path, content) {
                        Ok(()) => tw.ui.show_toast(format!("Saved output to {}", path.display())),
                        Err(e) => tw.ui.show_toast(format!("Export failed: {e}")),
                    }
                }
            }
            UiAction::SaveAndReloadSshCatalog => {
                self.ssh_catalog = SshCatalog::load();
            }
            UiAction::ConnectSsh {
                command,
                new_tab,
                target_hint,
            } => {
                if new_tab {
                    if let (Some(tw), Some(gpu)) = (self.windows.get_mut(&wid), self.gpu.as_mut()) {
                        let cwd = tw.active_pane().and_then(|p| p.current_cwd());
                        tw.new_tab(&self.cfg, gpu, cwd.as_deref(), Some(command));
                        if let Some(pane) = tw.active_pane_mut() {
                            pane.pending_ssh_target = Some(target_hint);
                        }
                    }
                } else if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(pane) = tw.active_pane_mut()
                {
                    pane.pending_ssh_target = Some(target_hint);
                    let mut bytes = command.into_bytes();
                    bytes.push(b'\n');
                    pane.pty.write_bytes(&bytes);
                }
            }
            UiAction::OpenSftpBrowser {
                host_id,
                remote_dir,
            } => {
                self.open_sftp_browser(wid, host_id.as_deref(), remote_dir.as_deref(), None);
            }
            UiAction::Sftp(action) => {
                self.handle_sftp_action(wid, action);
            }
            UiAction::SetSftpShowHidden(show) => {
                self.cfg.sftp_show_hidden = show;
                let _ = self.save_active_config();
            }
            UiAction::SetDefaultTerminal => {
                if self.default_term_rx.is_some() {
                    if let Some(tw) = self.windows.get_mut(&wid) {
                        tw.ui.show_toast("Default terminal update already in progress...");
                    }
                    return;
                }
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.default_term_feedback = Some(vec![
                        "Updating default terminal settings (waiting for polkit if prompted)..."
                            .to_string(),
                    ]);
                    tw.ui.show_toast("Updating default terminal...");
                }
                let (tx, rx) = mpsc::channel();
                self.default_term_rx = Some(rx);
                std::thread::spawn(move || {
                    let res = system::set_as_default_terminal();
                    let _ = tx.send((wid, res));
                });
            }
            UiAction::ApplyWaylandWindowSize { width, height } => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.is_maximized = false;
                    tw.is_fullscreen = false;
                    tw.window.set_maximized(false);
                    tw.window.set_fullscreen(None);
                    let _ = tw.window.request_inner_size(LogicalSize::new(width, height));
                }
            }
            UiAction::StartDragWindow => {
                if let Some(tw) = self.windows.get(&wid) {
                    let _ = tw.window.drag_window();
                }
            }
            UiAction::CloseModal => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::None;
                }
            }
            UiAction::RenameActiveTab(name) => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    let idx = tw.active_tab_idx;
                    rename_tab_at(tw, idx, &name);
                }
            }
            UiAction::RenameTabAt { idx, name } => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    rename_tab_at(tw, idx, &name);
                }
            }
            UiAction::ReorderTab { from, to } => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    apply_tab_reorder(&mut tw.tabs, &mut tw.active_tab_idx, from, to);
                    tw.window.request_redraw();
                }
            }
            UiAction::ScrollActivePaneToBottom => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    if let Some(pane) = tw.active_pane_mut() {
                        pane.scroll_to_bottom();
                    }
                    tw.window.request_redraw();
                }
            }
            UiAction::SearchQueryChanged => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.refresh_search(true);
                    tw.window.request_redraw();
                }
            }
            UiAction::ShowToast(msg) => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.show_toast(msg);
                }
            }
            UiAction::RunSlashCommand(cmd) => {
                self.execute_slash_command(event_loop, wid, cmd);
            }
        }
    }

    fn execute_slash_command(
        &mut self,
        event_loop: Option<&ActiveEventLoop>,
        wid: WindowId,
        cmd: ParsedSlashCommand,
    ) {
        match cmd {
            ParsedSlashCommand::Ssh => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::Ssh(SshModalState::default());
                }
            }
            ParsedSlashCommand::Sftp(opt_query) => {
                if let Some(query) = opt_query {
                    if let Some(host) = self.ssh_catalog.find_matching_host(&query).cloned() {
                        let rdir = (!host.sftp_remote_dir.trim().is_empty())
                            .then(|| host.sftp_remote_dir.trim().to_string());
                        self.open_sftp_browser(wid, Some(&host.id), rdir.as_deref(), None);
                    } else {
                        let note = format!(
                            "No saved SSH host matched '{query}' — pick a host below or add one in /ssh."
                        );
                        self.open_sftp_browser(wid, None, None, Some(note));
                    }
                } else {
                    self.open_sftp_browser(wid, None, None, None);
                }
            }
            ParsedSlashCommand::Exit => {
                let mut close_win = false;
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(pid) = tw.active_pane_id()
                {
                    tw.close_pane(pid);
                    if tw.tabs.is_empty() {
                        close_win = true;
                    }
                }
                if close_win {
                    self.save_window_geometry_for(Some(wid));
                    self.save_session_if_enabled();
                    self.windows.remove(&wid);
                    if self.windows.is_empty()
                        && let Some(el) = event_loop
                    {
                        el.exit();
                    }
                }
            }
            ParsedSlashCommand::Min => {
                if let Some(tw) = self.windows.get(&wid) {
                    tw.window.set_minimized(true);
                }
            }
            ParsedSlashCommand::Max => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    if tw.is_fullscreen {
                        tw.is_fullscreen = false;
                        tw.window.set_fullscreen(None);
                    }
                    let next_max = !tw.window.is_maximized();
                    tw.is_maximized = next_max;
                    tw.window.set_maximized(next_max);
                    tw.refresh_snap_state(&self.cfg, Some(next_max));
                    tw.window.request_redraw();
                }
            }
            ParsedSlashCommand::Fullscreen => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.is_fullscreen = !tw.is_fullscreen;
                    if tw.is_fullscreen {
                        let mon = tw.window.current_monitor();
                        tw.window.set_fullscreen(Some(Fullscreen::Borderless(mon)));
                    } else {
                        tw.window.set_fullscreen(None);
                    }
                    let assumed = if tw.is_fullscreen || tw.is_maximized {
                        Some(true)
                    } else {
                        None
                    };
                    tw.refresh_snap_state(&self.cfg, assumed);
                    tw.window.request_redraw();
                }
            }
            ParsedSlashCommand::Pin => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.is_pinned = !tw.is_pinned;
                    tw.window.set_window_level(if tw.is_pinned {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    });
                    tw.ui.show_toast(if tw.is_pinned {
                        "Always on Top enabled"
                    } else {
                        "Always on Top disabled"
                    });
                }
            }
            ParsedSlashCommand::NewTab => {
                if let (Some(tw), Some(gpu)) = (self.windows.get_mut(&wid), self.gpu.as_mut()) {
                    let cwd = tw.active_pane().and_then(|p| p.current_cwd());
                    tw.new_tab(&self.cfg, gpu, cwd.as_deref(), None);
                }
            }
            ParsedSlashCommand::NewWin => {
                let cwd = self
                    .windows
                    .get(&wid)
                    .and_then(|tw| tw.active_pane())
                    .and_then(|p| p.current_cwd());
                if let Some(el) = event_loop {
                    self.create_terminal_window(el, cwd, false, false, None);
                } else if let Ok(exe) = std::env::current_exe() {
                    let mut c = std::process::Command::new(exe);
                    if let Some(dir) = cwd {
                        c.arg("--working-directory").arg(dir);
                    }
                    let _ = c.spawn();
                }
            }
            ParsedSlashCommand::Split(dir) => {
                if let (Some(tw), Some(gpu)) = (self.windows.get_mut(&wid), self.gpu.as_mut()) {
                    tw.split_active_pane(dir, &self.cfg, gpu);
                }
            }
            ParsedSlashCommand::SplitBalance => {
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(tab) = tw.tabs.get_mut(tw.active_tab_idx)
                {
                    if matches!(tab.root, PaneNode::Split { .. }) {
                        tab.root.balance_ratios();
                        tw.ui.show_toast("Balanced split panes");
                    } else {
                        tw.ui.show_toast("No split panes to balance");
                    }
                }
            }
            ParsedSlashCommand::Zoom => {
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(tab) = tw.tabs.get_mut(tw.active_tab_idx)
                {
                    if matches!(tab.root, PaneNode::Split { .. }) {
                        if tab.zoomed_pane == Some(tab.active_pane) {
                            tab.zoomed_pane = None;
                            tw.ui.show_toast("Pane unzoomed");
                        } else {
                            tab.zoomed_pane = Some(tab.active_pane);
                            tw.ui.show_toast("Pane zoomed");
                        }
                    } else {
                        tw.ui.show_toast("Nothing to zoom (single pane)");
                    }
                }
            }
            ParsedSlashCommand::Sync => {
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(tab) = tw.tabs.get_mut(tw.active_tab_idx)
                {
                    if matches!(tab.root, PaneNode::Split { .. }) {
                        tab.sync_input = !tab.sync_input;
                        let msg = if tab.sync_input {
                            "Synchronized input enabled"
                        } else {
                            "Synchronized input disabled"
                        };
                        tw.ui.show_toast(msg);
                    } else {
                        tab.sync_input = false;
                        tw.ui.show_toast("Split panes first to use /sync");
                    }
                }
            }
            ParsedSlashCommand::Find(opt_query) => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    if tw.active_pane().is_some_and(|p| p.has_frosty_view()) {
                        tw.ui.show_toast("Exit /frosty before using /find");
                    } else {
                        tw.open_search_bar(opt_query);
                    }
                }
            }
            ParsedSlashCommand::Rename(opt_name) => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    if let Some(name) = opt_name {
                        let idx = tw.active_tab_idx;
                        rename_tab_at(tw, idx, &name);
                    } else {
                        let cur = tw
                            .tabs
                            .get(tw.active_tab_idx)
                            .and_then(|t| t.custom_title.clone())
                            .unwrap_or_default();
                        tw.ui.modal = ActiveModal::RenameTab(cur);
                    }
                }
            }
            ParsedSlashCommand::Resize => {
                let is_x11 = self
                    .windows
                    .get(&wid)
                    .is_some_and(|tw| tw.display_server == DisplayServer::X11);
                if is_x11 && let Some(el) = event_loop {
                    self.spawn_resize_overlay(el, wid);
                } else if let Some(tw) = self.windows.get_mut(&wid) {
                    let (lw, lh) = logical_window_size_for_resize(
                        tw.window.inner_size(),
                        tw.window.scale_factor(),
                    );
                    tw.ui.modal = ActiveModal::WaylandResize(ResizeModalState::new(lw, lh));
                }
            }
            ParsedSlashCommand::Python => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::PythonPad(PythonPadState::default());
                }
            }
            ParsedSlashCommand::Config => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::Config(ConfigModalState::default());
                }
            }
            ParsedSlashCommand::Setup => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::SetupWizard(SetupWizardState::default());
                }
            }
            ParsedSlashCommand::Theme(opt_name) => {
                if let Some(name) = opt_name {
                    if let Some(preset) = ThemePreset::by_name(&name) {
                        self.cfg.apply_theme(&preset);
                        self.config_version = self.config_version.wrapping_add(1);
                        for w in self.windows.values_mut() {
                            w.sync_macos_glass_only(&self.cfg);
                        }
                        let _ = self.save_active_config();
                        if let Some(tw) = self.windows.get_mut(&wid) {
                            tw.ui.show_toast(format!("Theme: {}", preset.name));
                        }
                    } else if let Some(tw) = self.windows.get_mut(&wid) {
                        let names: Vec<&str> =
                            ThemePreset::all().into_iter().map(|t| t.name).collect();
                        tw.ui
                            .show_toast(format!("Unknown theme '{name}'. Available: {}", names.join(", ")));
                    }
                } else if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::Config(ConfigModalState::default());
                }
            }
            ParsedSlashCommand::Opacity(opt_pct) => {
                if let Some(pct) = opt_pct {
                    let clamped = pct.clamp(10, 100);
                    self.cfg.opacity = clamped as f32 / 100.0;
                    self.config_version = self.config_version.wrapping_add(1);
                    for w in self.windows.values_mut() {
                        w.sync_macos_glass_only(&self.cfg);
                    }
                    let _ = self.save_active_config();
                    if let Some(tw) = self.windows.get_mut(&wid) {
                        tw.ui.show_toast(format!("Opacity set to {clamped}%"));
                    }
                } else if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.show_toast(format!(
                        "Usage: /opacity <0-100> (currently {}%)",
                        (self.cfg.opacity * 100.0).round()
                    ));
                }
            }
            ParsedSlashCommand::Reload => {
                let path = self.active_config_path();
                let (new_cfg, _) = Config::load_or_default(self.launch.config_path.as_deref());
                self.cfg = new_cfg;
                self.base_font_size = self.cfg.font_size;
                self.last_config_mtime = config_file_mtime(&path);
                self.config_version = self.config_version.wrapping_add(1);
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.text_engine.invalidate_atlas();
                }
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.refresh_snap_state(&self.cfg, None);
                    tw.sync_x11_blur(&self.cfg);
                    let reloaded_rc = if let Some(pane) = tw.active_pane_mut()
                        && !pane.is_alt_screen()
                        && !pane.pty.is_foreground_busy()
                        && let Some((cmd_bytes, rc_label)) = pane.pty.shell_rc_reload()
                    {
                        pane.pty.write_bytes(cmd_bytes);
                        Some(rc_label)
                    } else {
                        None
                    };
                    tw.ui.show_toast(if let Some(rc_label) = reloaded_rc {
                        format!("Reloaded FrostyTerm config & {rc_label}")
                    } else {
                        "Reloaded FrostyTerm config".to_string()
                    });
                }
            }
            ParsedSlashCommand::Clear => {
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(pane) = tw.active_pane_mut()
                {
                    pane.clear_screen_and_scrollback();
                }
            }
            ParsedSlashCommand::History => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::History(HistoryModalState::default());
                }
            }
            ParsedSlashCommand::Bookmark => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    let cwd = tw
                        .active_pane()
                        .and_then(|p| p.current_cwd())
                        .map(|p| p.to_string_lossy().into_owned());
                    tw.ui.modal = ActiveModal::Bookmark(BookmarkModalState::with_cwd(cwd.as_deref()));
                }
            }
            ParsedSlashCommand::Export(opt_name) => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal =
                        ActiveModal::Export(ExportModalState::new(opt_name.as_deref()));
                }
            }
            ParsedSlashCommand::Sys => {
                let Some(mon) = self.sys_monitor.as_ref().map(Arc::clone) else {
                    return;
                };
                let Ok(mut guard) = mon.lock() else {
                    return;
                };
                let snap = guard.snapshot();
                drop(guard);
                let ansi = format_ansi_snapshot(
                    &snap,
                    self.cfg.accent_color,
                    self.cfg.is_light_theme(),
                );
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let Some(pane) = tw.active_pane_mut()
                {
                    pane.record_local_ansi(&ansi);
                    if !pane.pty.is_foreground_busy() && !pane.is_alt_screen() {
                        pane.pty.write_bytes(b"\n");
                    }
                }
            }
            ParsedSlashCommand::Frosty => {
                if self
                    .windows
                    .get(&wid)
                    .and_then(|tw| tw.active_pane())
                    .is_some_and(|p| p.is_alt_screen() && !p.has_frosty_view())
                {
                    if let Some(tw) = self.windows.get_mut(&wid) {
                        tw.ui
                            .show_toast("Exit full-screen TUI app before running /frosty");
                    }
                    return;
                }
                let Some(mon) = self.sys_monitor.as_ref().map(Arc::clone) else {
                    return;
                };
                let Ok(mut guard) = mon.lock() else {
                    return;
                };
                let snap = guard.snapshot();
                drop(guard);
                let app_uptime_secs = self.start_time.elapsed().as_secs();
                if let Some(tw) = self.windows.get_mut(&wid) {
                    let (ds, win_sz, chrome_pad, tab_count, pane_count) =
                        frosty_window_metrics(tw, &self.cfg);
                    if let Some(pane) = tw.active_pane_mut() {
                        let shell_name = pane.pty.shell_label();
                        let info = FrostyInfo::from_snapshot(
                            snap,
                            &self.cfg,
                            &ds,
                            win_sz,
                            shell_name,
                            tab_count,
                            pane_count,
                            app_uptime_secs,
                            chrome_pad,
                        );
                        pane.open_frosty_view(info);
                    }
                }
            }
            ParsedSlashCommand::Help => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui.modal = ActiveModal::Help;
                }
            }
            ParsedSlashCommand::Unknown(raw) => {
                if let Some(tw) = self.windows.get_mut(&wid) {
                    tw.ui
                        .show_toast(format!("Unknown command '{raw}'. Try /help"));
                }
            }
        }
        if let Some(tw) = self.windows.get(&wid) {
            tw.window.request_redraw();
        }
    }

    fn open_sftp_browser(
        &mut self,
        wid: WindowId,
        host_id: Option<&str>,
        remote_dir: Option<&str>,
        override_status: Option<String>,
    ) {
        let host = host_id
            .and_then(|id| self.ssh_catalog.hosts.iter().find(|h| h.id == id))
            .cloned();
        let mut state = SftpModalState::new(&self.cfg, host.as_ref(), remote_dir);
        if let Some(note) = override_status {
            state.status_msg = Some(note);
        }
        let target_remote = state.remote_dir.clone();
        if let Some(ref h) = host {
            let session = SftpSessionHandle::spawn(wid, h.clone(), self.sftp_tx.clone());
            let _ = session.send(SftpWorkerRequest::List { dir: target_remote });
            state.session = Some(session);
        }
        if let Some(tw) = self.windows.get_mut(&wid) {
            tw.ui.modal = ActiveModal::Sftp(state);
            tw.window.request_redraw();
        }
    }

    fn handle_sftp_action(&mut self, wid: WindowId, action: SftpAction) {
        match action {
            SftpAction::PickLocalFolder { current_dir } => {
                let tx = self.sftp_tx.clone();
                std::thread::spawn(move || {
                    let picked = sftp_client::pick_local_folder_native(Some(&current_dir));
                    let _ = tx.send((wid, SftpOpResult::LocalFolderPicked(picked)));
                });
            }
            SftpAction::SelectHost { host_id } => {
                let Some(host) = self
                    .ssh_catalog
                    .hosts
                    .iter()
                    .find(|h| h.id == host_id)
                    .cloned()
                else {
                    if let Some(tw) = self.windows.get_mut(&wid)
                        && let ActiveModal::Sftp(state) = &mut tw.ui.modal
                    {
                        state.busy = false;
                        state.status_is_error = true;
                        state.status_msg = Some("Selected SSH host no longer exists.".to_string());
                    }
                    return;
                };
                let target_dir = if !host.sftp_remote_dir.trim().is_empty() {
                    host.sftp_remote_dir.trim().to_string()
                } else {
                    self.cfg.resolved_sftp_remote_dir()
                };
                let session = SftpSessionHandle::spawn(wid, host.clone(), self.sftp_tx.clone());
                let _ = session.send(SftpWorkerRequest::List {
                    dir: target_dir.clone(),
                });
                if let Some(tw) = self.windows.get_mut(&wid)
                    && let ActiveModal::Sftp(state) = &mut tw.ui.modal
                {
                    state.host_id = Some(host.id.clone());
                    state.session = Some(session);
                    state.connected = false;
                    state.remote_selection.clear();
                    state.remote_entries.clear();
                    state.remote_dir = target_dir.clone();
                    state.remote_path_input = target_dir;
                    state.busy = true;
                    state.status_is_error = false;
                    state.status_msg = Some(format!("Connecting to {}...", host.display_target()));
                    tw.window.request_redraw();
                }
            }
            SftpAction::RefreshRemote { dir } => {
                self.send_sftp_worker_req(
                    wid,
                    SftpWorkerRequest::List { dir: dir.clone() },
                    format!("Listing {dir}..."),
                );
            }
            SftpAction::UploadBatch { items, remote_dir } => {
                let status = if items.len() == 1 {
                    format!("Uploading {}...", items[0].name)
                } else {
                    format!("Uploading {} items...", items.len())
                };
                self.send_sftp_worker_req(
                    wid,
                    SftpWorkerRequest::UploadBatch { items, remote_dir },
                    status,
                );
            }
            SftpAction::DownloadBatch { items, local_dir } => {
                let status = if items.len() == 1 {
                    format!("Downloading {}...", items[0].name)
                } else {
                    format!("Downloading {} items...", items.len())
                };
                self.send_sftp_worker_req(
                    wid,
                    SftpWorkerRequest::DownloadBatch { items, local_dir },
                    status,
                );
            }
            SftpAction::MkdirRemote {
                parent_dir,
                folder_name,
            } => {
                let status = format!("Creating folder {folder_name}...");
                self.send_sftp_worker_req(
                    wid,
                    SftpWorkerRequest::Mkdir {
                        parent_dir,
                        folder_name,
                    },
                    status,
                );
            }
            SftpAction::DeleteBatch { items, parent_dir } => {
                let status = if items.len() == 1 {
                    format!("Deleting {}...", items[0].name)
                } else {
                    format!("Deleting {} items...", items.len())
                };
                self.send_sftp_worker_req(
                    wid,
                    SftpWorkerRequest::DeleteBatch { items, parent_dir },
                    status,
                );
            }
        }
    }

    fn send_sftp_worker_req(
        &mut self,
        wid: WindowId,
        req: SftpWorkerRequest,
        pending_status: String,
    ) {
        let host_opt = self.active_sftp_host(wid);
        let Some(tw) = self.windows.get_mut(&wid) else {
            return;
        };
        let ActiveModal::Sftp(state) = &mut tw.ui.modal else {
            return;
        };
        if state.session.is_none()
            && let Some(host) = host_opt
        {
            state.session = Some(SftpSessionHandle::spawn(wid, host, self.sftp_tx.clone()));
        }
        let Some(session) = state.session.as_ref() else {
            state.busy = false;
            state.status_is_error = true;
            state.status_msg = Some("Select an SSH host first.".to_string());
            tw.window.request_redraw();
            return;
        };

        if let Err(err) = session.send(req.clone()) {
            // Worker exited unexpectedly — respawn once if host is still available.
            if let Some(host) = self
                .ssh_catalog
                .hosts
                .iter()
                .find(|h| Some(h.id.as_str()) == state.host_id.as_deref())
                .cloned()
            {
                let new_session = SftpSessionHandle::spawn(wid, host, self.sftp_tx.clone());
                let _ = new_session.send(req);
                state.session = Some(new_session);
            } else {
                state.busy = false;
                state.status_is_error = true;
                state.status_msg = Some(err);
                tw.window.request_redraw();
                return;
            }
        }

        state.busy = true;
        state.status_is_error = false;
        state.status_msg = Some(pending_status);
        tw.window.request_redraw();
    }

    fn active_sftp_host(&self, wid: WindowId) -> Option<crate::system::keyring::SshHost> {
        let tw = self.windows.get(&wid)?;
        let ActiveModal::Sftp(state) = &tw.ui.modal else {
            return None;
        };
        let id = state.host_id.as_deref()?;
        self.ssh_catalog.hosts.iter().find(|h| h.id == id).cloned()
    }
}

impl TerminalWindow {
    fn alloc_pane_id(&mut self) -> PaneId {
        let id = self.next_pane_id;
        self.next_pane_id += 1;
        id
    }

    fn alloc_tab_id(&mut self) -> TabId {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn active_pane_id(&self) -> Option<PaneId> {
        self.tabs.get(self.active_tab_idx).map(|t| t.active_pane)
    }

    fn active_pane(&self) -> Option<&Pane> {
        let pid = self.active_pane_id()?;
        self.panes.get(&pid)
    }

    fn active_pane_mut(&mut self) -> Option<&mut Pane> {
        let pid = self.active_pane_id()?;
        self.panes.get_mut(&pid)
    }

    fn sync_macos_glass_only(&mut self, cfg: &Config) -> bool {
        sync_macos_liquid_glass(
            &self.window,
            cfg,
            self.is_snapped_or_tiled,
            &mut self.last_macos_glass_state,
        )
    }

    fn sync_x11_blur(&mut self, cfg: &Config) {
        let macos_glass_active = self.sync_macos_glass_only(cfg);
        apply_window_compositor_hints(
            &self.window,
            !macos_glass_active && cfg.effective_x11_blur(self.is_snapped_or_tiled),
        );
        if self.display_server == DisplayServer::X11
            && cfg.effective_blur_refraction(self.is_snapped_or_tiled)
        {
            self.backdrop_dirty = true;
            self.backdrop_settle_at = Some(Instant::now() + Duration::from_millis(80));
        } else {
            self.backdrop_dirty = false;
            self.backdrop_settle_at = None;
        }
    }

    fn needs_backdrop_recapture(&self) -> bool {
        let Some((orig_x, orig_y, orig_w, orig_h, _)) = self.renderer.backdrop_origin() else {
            return true;
        };
        if self.backdrop_last_capture.elapsed() >= Duration::from_secs(5) {
            return true;
        }
        self.window.current_monitor().is_some_and(|mon| {
            let pos = mon.position();
            let sz = mon.size();
            (pos.x, pos.y, sz.width.max(1), sz.height.max(1)) != (orig_x, orig_y, orig_w, orig_h)
        })
    }

    fn schedule_backdrop_recapture_if_needed(&mut self, settle_ms: u64) {
        if self.needs_backdrop_recapture() {
            self.backdrop_dirty = true;
            self.backdrop_settle_at = Some(Instant::now() + Duration::from_millis(settle_ms));
        }
    }

    fn is_normal_window_state(&self) -> bool {
        !self.window.is_minimized().unwrap_or(false)
            && !self.is_maximized
            && !self.window.is_maximized()
            && !self.is_fullscreen
            && self.window.fullscreen().is_none()
    }

    fn capture_window_geometry(&self) -> WindowGeometry {
        let record_pos = allows_window_position(self.display_server);
        let was_maximized = self.is_maximized || self.window.is_maximized();
        if let Some((position, width, height)) = self.last_normal_bounds {
            return WindowGeometry {
                position: if record_pos { position } else { None },
                width,
                height,
                was_maximized,
            };
        }
        let position = if record_pos {
            Some(
                self.window
                    .outer_position()
                    .map(|p| (p.x, p.y))
                    .unwrap_or(self.window_pos_px),
            )
        } else {
            None
        };
        let sz = self.window.inner_size();
        WindowGeometry {
            position,
            width: sz.width,
            height: sz.height,
            was_maximized,
        }
        .clamped()
    }

    fn refresh_snap_state(&mut self, cfg: &Config, forced_snapped: Option<bool>) -> bool {
        self.last_snap_check = Instant::now();
        let next = forced_snapped
            .unwrap_or_else(|| detect_window_snapped_or_tiled(&self.window, self.display_server));
        if next != self.is_snapped_or_tiled {
            self.is_snapped_or_tiled = next;
            self.sync_x11_blur(cfg);
            true
        } else {
            false
        }
    }

    fn content_rect(&self, cfg: &Config) -> RectPx {
        let scale = self.window.scale_factor() as f32;
        let sz = self.window.inner_size();
        let w = sz.width.max(1) as f32;
        let h = sz.height.max(1) as f32;

        let (pad, top_tab_extra) = window_chrome_padding(cfg, self.tabs.len(), scale);
        let top = (pad + top_tab_extra).min(h - 20.0);
        RectPx {
            x: pad,
            y: top,
            w: (w - pad * 2.0).max(40.0),
            h: (h - top - pad).max(40.0),
        }
    }

    fn layout_active_tab(&self, cfg: &Config) -> (Vec<(PaneId, RectPx)>, Vec<SplitDivider>) {
        let mut panes_layout = Vec::new();
        let mut dividers = Vec::new();
        let rect = self.content_rect(cfg);
        let gap = (6.0 * self.window.scale_factor() as f32).max(4.0);
        if let Some(tab) = self.tabs.get(self.active_tab_idx) {
            if let Some(zpid) = tab.zoomed_pane
                && self.panes.contains_key(&zpid)
                && matches!(tab.root, PaneNode::Split { .. })
            {
                return (vec![(zpid, rect)], Vec::new());
            }
            let mut path = Vec::new();
            tab.root
                .collect_layouts(rect, gap, &mut path, &mut panes_layout, &mut dividers);
        }
        (panes_layout, dividers)
    }

    fn active_tab_sync_targets(&self) -> Vec<PaneId> {
        let Some(tab) = self.tabs.get(self.active_tab_idx) else {
            return Vec::new();
        };
        if tab.sync_input && matches!(tab.root, PaneNode::Split { .. }) {
            let mut ids = Vec::new();
            tab.root.all_panes(&mut ids);
            ids.retain(|id| self.panes.get(id).is_some_and(|p| !p.has_frosty_view()));
            ids
        } else if self
            .panes
            .get(&tab.active_pane)
            .is_some_and(|p| !p.has_frosty_view())
        {
            vec![tab.active_pane]
        } else {
            Vec::new()
        }
    }

    fn paste_to_active_or_synced(&mut self, text: &str) {
        let targets = self.active_tab_sync_targets();
        for pid in targets {
            if let Some(pane) = self.panes.get_mut(&pid) {
                paste_to_pane(pane, text);
            }
        }
    }

    fn open_search_bar(&mut self, initial_query: Option<String>) {
        let state = self.search.get_or_insert_with(SearchBarState::default);
        state.needs_focus = true;
        if let Some(q) = initial_query {
            state.query = q;
        }
        self.refresh_search(true);
    }

    fn close_search_bar(&mut self) {
        self.search = None;
        self.ui.search_bar_rect = None;
    }

    fn toggle_search_bar(&mut self) {
        toggle_search_state(&mut self.search, &mut self.ui.search_bar_rect);
        if self.search.is_some() {
            self.refresh_search(true);
        }
    }

    fn refresh_search(&mut self, jump_to_match: bool) {
        let Some(active_id) = self.active_pane_id() else {
            return;
        };
        let (Some(pane), Some(state)) = (self.panes.get_mut(&active_id), self.search.as_mut())
        else {
            return;
        };
        let parsed = parse_find_query(&state.query);
        if parsed.is_close_command {
            state.regex_error = None;
            state.matches.clear();
            state.current_idx = 0;
            return;
        }
        match pane.search_grid(
            parsed.pattern,
            parsed.case_sensitive,
            parsed.regex,
            parsed.whole_word,
        ) {
            Ok(matches) => {
                state.regex_error = None;
                state.matches = matches;
                if state.matches.is_empty() {
                    state.current_idx = 0;
                } else if jump_to_match {
                    state.current_idx = state.matches.len() - 1;
                    pane.scroll_to_grid_line(state.matches[state.current_idx].grid_line);
                } else {
                    state.current_idx = state.current_idx.min(state.matches.len() - 1);
                }
            }
            Err(err) => {
                state.regex_error = Some(err);
                state.matches.clear();
                state.current_idx = 0;
            }
        }
    }

    fn step_search(&mut self, forward: bool) {
        let Some(active_id) = self.active_pane_id() else {
            return;
        };
        let (Some(pane), Some(state)) = (self.panes.get_mut(&active_id), self.search.as_mut())
        else {
            return;
        };
        if state.matches.is_empty() {
            return;
        }
        state.current_idx = next_search_index(state.current_idx, state.matches.len(), forward);
        pane.scroll_to_grid_line(state.matches[state.current_idx].grid_line);
    }

    fn new_tab(
        &mut self,
        cfg: &Config,
        gpu: &mut GpuContext,
        cwd: Option<&std::path::Path>,
        initial_command: Option<String>,
    ) {
        let scale = self.window.scale_factor() as f32;
        let metrics = gpu.text_engine.measure_metrics(cfg, scale);
        let tab_id = self.alloc_tab_id();
        let pane_id = self.alloc_pane_id();

        let prev_count = self.tabs.len();
        let rect = self.content_rect(cfg);
        let cols = (rect.w / metrics.cell_w).floor().max(20.0) as usize;
        let lines = (rect.h / metrics.cell_h).floor().max(6.0) as usize;

        if let Ok(mut pane) = Pane::spawn(
            pane_id,
            cols,
            lines,
            metrics.cell_w,
            metrics.cell_h,
            cwd,
            cfg,
        ) {
            if let Some(cmd) = initial_command {
                let mut bytes = cmd.into_bytes();
                bytes.push(b'\n');
                pane.pty.write_bytes(&bytes);
            }
            self.panes.insert(pane_id, pane);
            self.tabs.push(Tab {
                _id: tab_id,
                custom_title: None,
                root: PaneNode::Leaf(pane_id),
                active_pane: pane_id,
                zoomed_pane: None,
                sync_input: false,
            });
            self.active_tab_idx = prev_count;
        }
    }

    fn split_active_pane(
        &mut self,
        dir: SplitDirection,
        cfg: &Config,
        gpu: &mut GpuContext,
    ) {
        let Some(target_pane_id) = self.active_pane_id() else {
            return;
        };
        let cwd = self.active_pane().and_then(|p| p.current_cwd());
        let scale = self.window.scale_factor() as f32;
        let metrics = gpu.text_engine.measure_metrics(cfg, scale);
        let new_id = self.alloc_pane_id();

        if let Ok(new_pane) = Pane::spawn(
            new_id,
            40,
            12,
            metrics.cell_w,
            metrics.cell_h,
            cwd.as_deref(),
            cfg,
        ) {
            self.panes.insert(new_id, new_pane);
            if let Some(tab) = self.tabs.get_mut(self.active_tab_idx) {
                tab.root.split_leaf(target_pane_id, dir, new_id);
                tab.active_pane = new_id;
                tab.zoomed_pane = None;
            }
            if self.search.is_some() {
                self.refresh_search(false);
            }
        }
    }

    fn close_pane(&mut self, pid: PaneId) {
        self.panes.remove(&pid);
        let mut empty_tab_idx: Option<usize> = None;

        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            let root = std::mem::replace(&mut tab.root, PaneNode::Leaf(0));
            let (new_root, removed) = root.remove_leaf(pid);
            match new_root {
                None => {
                    empty_tab_idx = Some(idx);
                    break;
                }
                Some(nr) => {
                    if removed && tab.active_pane == pid {
                        tab.active_pane = nr.first_pane();
                    }
                    if tab.zoomed_pane == Some(pid) || !matches!(nr, PaneNode::Split { .. }) {
                        tab.zoomed_pane = None;
                    }
                    if !matches!(nr, PaneNode::Split { .. }) {
                        tab.sync_input = false;
                    }
                    tab.root = nr;
                }
            }
        }

        if let Some(idx) = empty_tab_idx {
            self.tabs.remove(idx);
            if self.active_tab_idx >= self.tabs.len() && !self.tabs.is_empty() {
                self.active_tab_idx = self.tabs.len() - 1;
            }
        }
        if self.search.is_some() {
            self.refresh_search(false);
        }
    }

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(idx);
        let mut ids = Vec::new();
        tab.root.all_panes(&mut ids);
        for id in ids {
            self.panes.remove(&id);
        }
        if self.active_tab_idx >= self.tabs.len() && !self.tabs.is_empty() {
            self.active_tab_idx = self.tabs.len() - 1;
        }
    }

    fn focus_neighbor_pane(&mut self, cfg: &Config, dx: i32, dy: i32) {
        let Some(cur_id) = self.active_pane_id() else {
            return;
        };
        let (layouts, _) = self.layout_active_tab(cfg);
        let Some((_, cur_rect)) = layouts.iter().find(|(id, _)| *id == cur_id).copied() else {
            return;
        };
        let cx = cur_rect.x + cur_rect.w * 0.5;
        let cy = cur_rect.y + cur_rect.h * 0.5;

        let mut best: Option<(PaneId, f32)> = None;
        for &(pid, rect) in &layouts {
            if pid == cur_id {
                continue;
            }
            let nx = rect.x + rect.w * 0.5;
            let ny = rect.y + rect.h * 0.5;
            let vx = nx - cx;
            let vy = ny - cy;
            let matches_dir = (dx < 0 && vx < -10.0)
                || (dx > 0 && vx > 10.0)
                || (dy < 0 && vy < -10.0)
                || (dy > 0 && vy > 10.0);
            if !matches_dir {
                continue;
            }
            let dist = vx * vx + vy * vy;
            if best.is_none_or(|(_, bd)| dist < bd) {
                best = Some((pid, dist));
            }
        }

        if let Some((pid, _)) = best
            && let Some(tab) = self.tabs.get_mut(self.active_tab_idx)
        {
            if tab.active_pane != pid {
                tab.zoomed_pane = None;
            }
            tab.active_pane = pid;
        }
    }

    fn update_hovered_link(&mut self, cfg: &Config, gpu: &mut GpuContext) {
        if !is_link_modifier(self.modifiers) || self.ui.modal.is_open() {
            self.hovered_link = None;
            return;
        }
        let scale = self.window.scale_factor() as f32;
        let metrics = gpu.text_engine.measure_metrics(cfg, scale);
        let (layouts, _) = self.layout_active_tab(cfg);

        self.hovered_link = None;
        for (pid, rect) in layouts {
            if !rect.contains(self.cursor_pos_px.0, self.cursor_pos_px.1) {
                continue;
            }
            if let Some(pane) = self.panes.get(&pid)
                && let Some((col, row)) = viewport_point_from_pixels(
                    pane,
                    rect,
                    &metrics,
                    self.cursor_pos_px.0,
                    self.cursor_pos_px.1,
                )
            {
                let (chars, osc8) = extract_viewport_line_and_osc8(pane, row, col);
                let cwd = pane.current_cwd();
                let osc8_ref = osc8
                    .as_ref()
                    .map(|(uri, start, end)| (uri.as_str(), *start, *end));
                if let Some(link) = find_link_at(&chars, row, col, cwd.as_deref(), osc8_ref)
                {
                    self.hovered_link = Some((pid, link));
                }
            }
        }
    }

    fn capture_session(&self) -> SessionSnapshot {
        fn save_node(node: &PaneNode, panes: &HashMap<PaneId, Pane>) -> SavedPaneNode {
            match node {
                PaneNode::Leaf(id) => SavedPaneNode::Leaf {
                    cwd: panes
                        .get(id)
                        .and_then(|p| p.current_cwd())
                        .map(|p| p.to_string_lossy().into_owned()),
                },
                PaneNode::Split {
                    dir,
                    ratio,
                    first,
                    second,
                } => SavedPaneNode::Split {
                    dir: *dir,
                    ratio: *ratio,
                    first: Box::new(save_node(first, panes)),
                    second: Box::new(save_node(second, panes)),
                },
            }
        }

        SessionSnapshot {
            active_tab_idx: self.active_tab_idx,
            tabs: self
                .tabs
                .iter()
                .map(|t| SavedTab {
                    custom_title: t.custom_title.clone(),
                    root: save_node(&t.root, &self.panes),
                })
                .collect(),
        }
    }

    fn restore_session(&mut self, snap: &SessionSnapshot, cfg: &Config, gpu: &mut GpuContext) {
        let scale = self.window.scale_factor() as f32;
        let metrics = gpu.text_engine.measure_metrics(cfg, scale);

        fn spawn_node(
            saved: &SavedPaneNode,
            tw: &mut TerminalWindow,
            cfg: &Config,
            metrics: &CellMetrics,
        ) -> Option<PaneNode> {
            match saved {
                SavedPaneNode::Leaf { cwd } => {
                    let pid = tw.alloc_pane_id();
                    let dir = cwd.as_deref().map(PathBuf::from).filter(|p| p.is_dir());
                    let pane = Pane::spawn(
                        pid,
                        80,
                        24,
                        metrics.cell_w,
                        metrics.cell_h,
                        dir.as_deref(),
                        cfg,
                    )
                    .ok()?;
                    tw.panes.insert(pid, pane);
                    Some(PaneNode::Leaf(pid))
                }
                SavedPaneNode::Split {
                    dir,
                    ratio,
                    first,
                    second,
                } => {
                    let f = spawn_node(first, tw, cfg, metrics)?;
                    let s = spawn_node(second, tw, cfg, metrics)?;
                    Some(PaneNode::Split {
                        dir: *dir,
                        ratio: *ratio,
                        first: Box::new(f),
                        second: Box::new(s),
                    })
                }
            }
        }

        for saved_tab in &snap.tabs {
            if let Some(root) = spawn_node(&saved_tab.root, self, cfg, &metrics) {
                let first_pane = root.first_pane();
                let tab_id = self.alloc_tab_id();
                self.tabs.push(Tab {
                    _id: tab_id,
                    custom_title: saved_tab.custom_title.clone(),
                    root,
                    active_pane: first_pane,
                    zoomed_pane: None,
                    sync_input: false,
                });
            }
        }
        if !self.tabs.is_empty() {
            self.active_tab_idx = snap.active_tab_idx.min(self.tabs.len() - 1);
        }
    }
}

fn submit_keyring_password(
    pane: &mut Pane,
    kind: &crate::terminal::PasswordPromptKind,
    ui: &mut UiState,
) {
    let res = match kind {
        crate::terminal::PasswordPromptKind::Sudo => keyring::get_sudo_password(),
        crate::terminal::PasswordPromptKind::Ssh { host_id, .. } => {
            keyring::get_ssh_password(host_id)
        }
    };
    pane.password_prompt = None;
    pane.suppressed_pw_prompt_until_newline = true;
    match res {
        Ok(secret) => {
            let mut payload = Zeroizing::new(Vec::with_capacity(secret.len() + 1));
            payload.extend_from_slice(secret.as_bytes());
            payload.push(b'\n');
            pane.pty.write_bytes(&payload);
        }
        Err(e) => {
            ui.show_toast(format!("Keyring read failed: {e}"));
        }
    }
}

fn is_link_modifier(mods: ModifiersState) -> bool {
    #[cfg(target_os = "macos")]
    {
        mods.super_key() || mods.control_key()
    }
    #[cfg(not(target_os = "macos"))]
    {
        mods.control_key()
    }
}

fn window_chrome_padding(cfg: &Config, tab_count: usize, scale: f32) -> (f32, f32) {
    let pad = ((cfg.inner_padding + cfg.inset_outline_offset + cfg.inset_outline_thickness)
        * scale)
        .round();
    let top_tab_extra = if is_tab_bar_visible(cfg, tab_count) {
        (TAB_BAR_HEIGHT_LOGICAL * scale).round()
    } else {
        0.0
    };
    (pad, top_tab_extra)
}

fn read_clipboard_text(slot: &mut Option<arboard::Clipboard>) -> Option<String> {
    if slot.is_none() {
        *slot = arboard::Clipboard::new().ok();
    }
    if let Some(cb) = slot.as_mut()
        && let Ok(txt) = cb.get_text()
    {
        return Some(txt);
    }
    arboard::Clipboard::new().ok().and_then(|mut cb| cb.get_text().ok())
}

fn write_clipboard_text(slot: &mut Option<arboard::Clipboard>, text: &str) {
    if slot.is_none() {
        *slot = arboard::Clipboard::new().ok();
    }
    if let Some(cb) = slot.as_mut() {
        let _ = cb.set_text(text.to_string());
    }
}

fn paste_to_pane(pane: &mut Pane, text: &str) {
    if pane.has_frosty_view() {
        return;
    }
    let bracketed = pane.term.mode().contains(TermMode::BRACKETED_PASTE);
    if bracketed {
        pane.pty.write_bytes(b"\x1b[200~");
    }
    pane.pty.write_bytes(text.as_bytes());
    if bracketed {
        pane.pty.write_bytes(b"\x1b[201~");
    }
    if pane.can_track_prompt() && !text.contains('\n') {
        pane.typed_line.push_str(text);
    }
}

fn config_file_mtime(path: &std::path::Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn rename_tab_at(tw: &mut TerminalWindow, idx: usize, name: &str) {
    let Some(tab) = tw.tabs.get_mut(idx) else {
        return;
    };
    let trimmed = name.trim();
    if trimmed.is_empty() {
        tab.custom_title = None;
        tw.ui.show_toast("Tab title reset to automatic".to_string());
    } else {
        let next = trimmed.to_string();
        tab.custom_title = Some(next.clone());
        tw.ui.show_toast(format!("Tab renamed to '{next}'"));
    }
}

fn apply_tab_reorder(tabs: &mut Vec<Tab>, active_tab_idx: &mut usize, from: usize, to: usize) {
    if from >= tabs.len() || to >= tabs.len() || from == to {
        return;
    }
    let moved = tabs.remove(from);
    tabs.insert(to, moved);
    if *active_tab_idx == from {
        *active_tab_idx = to;
    } else if from < *active_tab_idx && *active_tab_idx <= to {
        *active_tab_idx -= 1;
    } else if to <= *active_tab_idx && *active_tab_idx < from {
        *active_tab_idx += 1;
    }
}

fn format_dropped_path_paste(path: &std::path::Path) -> String {
    format!("{} ", crate::system::shell_quote(&path.to_string_lossy()))
}

fn toggle_search_state(search: &mut Option<SearchBarState>, rect: &mut Option<egui::Rect>) {
    if search.is_some() {
        *search = None;
        *rect = None;
    } else {
        *search = Some(SearchBarState::default());
    }
}

fn should_dismiss_pill_on_click(pill_rect: Option<egui::Rect>, pos_logical: egui::Pos2) -> bool {
    !pill_rect.is_some_and(|r| r.contains(pos_logical))
}

fn next_search_index(current: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    if forward {
        (current + 1) % total
    } else if current == 0 {
        total - 1
    } else {
        current - 1
    }
}

fn is_command_palette_shortcut(mods: ModifiersState, key: &Key) -> bool {
    let valid_mods = if cfg!(target_os = "macos") {
        mods.super_key() && mods.shift_key() && !mods.control_key() && !mods.alt_key()
    } else {
        mods.control_key() && mods.shift_key() && !mods.alt_key() && !mods.super_key()
    };
    valid_mods && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("p"))
}

fn is_find_shortcut(mods: ModifiersState, key: &Key) -> bool {
    let valid_mods = if cfg!(target_os = "macos") {
        mods.super_key() && !mods.shift_key() && !mods.control_key() && !mods.alt_key()
    } else {
        mods.control_key() && mods.shift_key() && !mods.alt_key() && !mods.super_key()
    };
    valid_mods && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("f"))
}

fn zoom_delta_for_key(mods: ModifiersState, key: &Key) -> Option<Option<f32>> {
    let primary = if cfg!(target_os = "macos") {
        mods.super_key() && !mods.control_key() && !mods.alt_key()
    } else {
        mods.control_key() && !mods.super_key() && !mods.alt_key()
    };
    if !primary {
        return None;
    }
    match key {
        Key::Character(c) if c.as_str() == "=" || c.as_str() == "+" => Some(Some(1.0)),
        Key::Character(c) if c.as_str() == "-" && !mods.shift_key() => Some(Some(-1.0)),
        Key::Character(c) if c.as_str() == "0" && !mods.shift_key() => Some(None),
        _ => None,
    }
}

fn apply_prompt_tracking(pane: &mut Pane, bytes: &[u8], mods: ModifiersState) -> Option<String> {
    if !pane.can_track_prompt() {
        return None;
    }
    if bytes == b"\r" || bytes == b"\n" {
        let cmd_line = pane.typed_line.clone();
        let recorded = (!cmd_line.trim().is_empty()).then(|| {
            if cmd_line.trim_start().starts_with("ssh ") {
                pane.pending_ssh_target = Some(cmd_line.clone());
            }
            cmd_line
        });
        pane.typed_line.clear();
        pane.prompt_idle_cursor = None;
        pane.user_interacted_at_prompt = false;
        pane.stream_pre.clear_plain_tail();
        return recorded;
    }
    if bytes == [0x7f] || bytes == [0x08] {
        pane.typed_line.pop();
        pane.user_interacted_at_prompt = true;
    } else if bytes == [0x17] || bytes == [0x1b, 0x7f] {
        let trimmed = pane.typed_line.trim_end().to_string();
        if let Some(sp) = trimmed.rfind(char::is_whitespace) {
            pane.typed_line.truncate(sp + 1);
        } else {
            pane.typed_line.clear();
        }
        pane.user_interacted_at_prompt = true;
    } else if bytes == [0x03] || bytes == [0x15] || bytes == [0x04] || bytes == [0x0c] {
        pane.typed_line.clear();
        pane.prompt_idle_cursor = None;
        pane.user_interacted_at_prompt = false;
        pane.stream_pre.clear_plain_tail();
    } else {
        pane.user_interacted_at_prompt = true;
        if !mods.control_key()
            && !mods.alt_key()
            && let Ok(s) = std::str::from_utf8(bytes)
            && s.chars().all(|c| !c.is_control())
        {
            pane.typed_line.push_str(s);
        }
    }
    None
}

fn allows_window_position(display_server: DisplayServer) -> bool {
    matches!(display_server, DisplayServer::X11 | DisplayServer::MacOs)
}

fn compute_normal_bounds_update(
    current: Option<NormalWindowBounds>,
    is_normal: bool,
    record_position: bool,
    pos: (i32, i32),
    width: u32,
    height: u32,
) -> Option<NormalWindowBounds> {
    if !is_normal || width < 320 || height < 200 {
        return current;
    }
    let next_pos = if record_position { Some(pos) } else { None };
    Some((next_pos, width, height))
}

fn is_window_rect_visible_on_monitors(
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    monitors: &[(i32, i32, u32, u32)],
    min_visible_px: i32,
) -> bool {
    if w == 0 || h == 0 || monitors.is_empty() {
        return false;
    }
    let wx1 = x as i64;
    let wy1 = y as i64;
    let wx2 = wx1 + w as i64;
    let wy2 = wy1 + h as i64;
    let req_w = (min_visible_px as i64).min(w as i64).max(1);
    let req_h = (min_visible_px as i64).min(h as i64).max(1);

    monitors.iter().any(|&(mx, my, mw, mh)| {
        if mw == 0 || mh == 0 {
            return false;
        }
        let mx1 = mx as i64;
        let my1 = my as i64;
        let mx2 = mx1 + mw as i64;
        let my2 = my1 + mh as i64;
        let overlap_w = wx2.min(mx2) - wx1.max(mx1);
        let overlap_h = wy2.min(my2) - wy1.max(my1);
        overlap_w >= req_w && overlap_h >= req_h
    })
}

fn cascade_position_on_monitor(
    base_x: i32,
    base_y: i32,
    win_w: u32,
    win_h: u32,
    monitor: Option<(i32, i32, u32, u32)>,
) -> (i32, i32) {
    let nx = base_x.saturating_add(28);
    let ny = base_y.saturating_add(28);
    if let Some((mx, my, mw, mh)) = monitor {
        let max_x = mx.saturating_add(mw as i32 - (win_w as i32).min(mw as i32));
        let max_y = my.saturating_add(mh as i32 - (win_h as i32).min(mh as i32));
        (nx.clamp(mx, max_x.max(mx)), ny.clamp(my, max_y.max(my)))
    } else {
        (nx, ny)
    }
}

fn frosty_window_metrics(
    tw: &TerminalWindow,
    cfg: &Config,
) -> (String, (u32, u32), (u32, u32), usize, usize) {
    let display_server = tw.display_server.label().to_string();
    let win_size = tw.window.inner_size();
    let scale = tw.window.scale_factor() as f32;
    let (pad, top_tab_extra) = window_chrome_padding(cfg, tw.tabs.len(), scale);
    let chrome_padding_px = (
        (pad * 2.0).round() as u32,
        (pad * 2.0 + top_tab_extra).round() as u32,
    );
    (
        display_server,
        (win_size.width, win_size.height),
        chrome_padding_px,
        tw.tabs.len(),
        tw.panes.len(),
    )
}

fn logical_window_size_for_resize(phys: PhysicalSize<u32>, scale_factor: f64) -> (u32, u32) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let logical = phys.to_logical::<u32>(scale);
    (logical.width, logical.height)
}

fn key_event_to_ansi_bytes(
    event: &winit::event::KeyEvent,
    mods: ModifiersState,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    let unmod = event.key_without_modifiers();
    key_inputs_to_ansi_bytes(
        &event.logical_key,
        &unmod,
        event.text.as_deref(),
        mods,
        app_cursor,
    )
}

fn key_inputs_to_ansi_bytes(
    logical_key: &Key,
    key_without_mods: &Key,
    text: Option<&str>,
    mods: ModifiersState,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    if mods.super_key() {
        return None;
    }
    let ctrl = mods.control_key();
    let alt = mods.alt_key();
    let shift = mods.shift_key();

    // Modified Ctrl+Letter -> 0x01..0x1A
    if ctrl
        && !alt
        && let Key::Character(s) = logical_key
        && let Some(ch) = s.chars().next()
        && ch.is_ascii()
    {
        let c = ch.to_ascii_lowercase();
        let byte = match c {
            'a'..='z' => (c as u8) - b'a' + 1,
            '@' | ' ' => 0x00,
            '[' => 0x1b,
            '\\' => 0x1c,
            ']' => 0x1d,
            '^' => 0x1e,
            '_' | '/' => 0x1f,
            '?' => 0x7f,
            _ => return None,
        };
        return Some(vec![byte]);
    }

    match logical_key {
        Key::Named(named) => named_key_to_ansi_bytes(*named, ctrl, alt, shift, app_cursor),
        Key::Character(log_s) => {
            if alt && !ctrl {
                if log_s.is_ascii() && !log_s.is_empty() {
                    let mut out = Vec::with_capacity(1 + log_s.len());
                    out.push(0x1b);
                    out.extend_from_slice(log_s.as_bytes());
                    return Some(out);
                }
                if let Key::Character(unmod_s) = key_without_mods
                    && unmod_s.is_ascii()
                    && !unmod_s.is_empty()
                {
                    let mut out = Vec::with_capacity(1 + unmod_s.len());
                    out.push(0x1b);
                    for c in unmod_s.chars() {
                        let mapped = if shift && c.is_ascii_alphabetic() {
                            c.to_ascii_uppercase()
                        } else {
                            c
                        };
                        out.push(mapped as u8);
                    }
                    return Some(out);
                }
            }
            let txt = text?;
            if txt.is_empty() {
                return None;
            }
            if alt && !ctrl {
                let mut out = vec![0x1b];
                out.extend_from_slice(txt.as_bytes());
                Some(out)
            } else {
                Some(txt.as_bytes().to_vec())
            }
        }
        _ => None,
    }
}

fn named_key_to_ansi_bytes(
    named: NamedKey,
    ctrl: bool,
    alt: bool,
    shift: bool,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    let modifier_code = 1
        + if shift { 1 } else { 0 }
        + if alt { 2 } else { 0 }
        + if ctrl { 4 } else { 0 };

    let bytes: Vec<u8> = match named {
        NamedKey::Enter => b"\r".to_vec(),
        NamedKey::Tab => {
            if shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        NamedKey::Backspace => {
            if alt {
                vec![0x1b, 0x7f]
            } else {
                vec![0x7f]
            }
        }
        NamedKey::Escape => vec![0x1b],
        NamedKey::Space => {
            if ctrl && !alt {
                vec![0x00]
            } else if alt {
                b"\x1b ".to_vec()
            } else {
                b" ".to_vec()
            }
        }
        NamedKey::ArrowUp => arrow_seq('A', modifier_code, app_cursor),
        NamedKey::ArrowDown => arrow_seq('B', modifier_code, app_cursor),
        NamedKey::ArrowRight => arrow_seq('C', modifier_code, app_cursor),
        NamedKey::ArrowLeft => arrow_seq('D', modifier_code, app_cursor),
        NamedKey::Home => csi_or_ss3('H', modifier_code, app_cursor),
        NamedKey::End => csi_or_ss3('F', modifier_code, app_cursor),
        NamedKey::Insert => tilde_seq(2, modifier_code),
        NamedKey::Delete => tilde_seq(3, modifier_code),
        NamedKey::PageUp => tilde_seq(5, modifier_code),
        NamedKey::PageDown => tilde_seq(6, modifier_code),
        NamedKey::F1 => ss3_or_csi_fn('P', modifier_code),
        NamedKey::F2 => ss3_or_csi_fn('Q', modifier_code),
        NamedKey::F3 => ss3_or_csi_fn('R', modifier_code),
        NamedKey::F4 => ss3_or_csi_fn('S', modifier_code),
        NamedKey::F5 => tilde_seq(15, modifier_code),
        NamedKey::F6 => tilde_seq(17, modifier_code),
        NamedKey::F7 => tilde_seq(18, modifier_code),
        NamedKey::F8 => tilde_seq(19, modifier_code),
        NamedKey::F9 => tilde_seq(20, modifier_code),
        NamedKey::F10 => tilde_seq(21, modifier_code),
        NamedKey::F11 => tilde_seq(23, modifier_code),
        NamedKey::F12 => tilde_seq(24, modifier_code),
        _ => return None,
    };
    Some(bytes)
}

fn arrow_seq(letter: char, mod_code: u8, app_cursor: bool) -> Vec<u8> {
    if mod_code == 1 {
        if app_cursor {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    } else {
        format!("\x1b[1;{mod_code}{letter}").into_bytes()
    }
}

fn csi_or_ss3(letter: char, mod_code: u8, app_cursor: bool) -> Vec<u8> {
    if mod_code == 1 {
        if app_cursor {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    } else {
        format!("\x1b[1;{mod_code}{letter}").into_bytes()
    }
}

fn ss3_or_csi_fn(letter: char, mod_code: u8) -> Vec<u8> {
    if mod_code == 1 {
        format!("\x1bO{letter}").into_bytes()
    } else {
        format!("\x1b[1;{mod_code}{letter}").into_bytes()
    }
}

fn tilde_seq(num: u8, mod_code: u8) -> Vec<u8> {
    if mod_code == 1 {
        format!("\x1b[{num}~").into_bytes()
    } else {
        format!("\x1b[{num};{mod_code}~").into_bytes()
    }
}

// Keep unused import check clean
const _: fn() -> usize = || std::mem::size_of::<QuadInstance>();
const _: fn() -> usize = || std::mem::size_of::<Column>();
const _: fn() -> usize = || std::mem::size_of::<Point>();

#[cfg(test)]
mod app_tests {
    use super::*;

    #[test]
    fn named_key_maps_ctrl_space_to_nul() {
        assert_eq!(
            named_key_to_ansi_bytes(NamedKey::Space, true, false, false, false),
            Some(vec![0x00])
        );
        assert_eq!(
            named_key_to_ansi_bytes(NamedKey::Space, false, true, false, false),
            Some(b"\x1b ".to_vec())
        );
        assert_eq!(
            named_key_to_ansi_bytes(NamedKey::Tab, false, false, true, false),
            Some(b"\x1b[Z".to_vec())
        );
    }

    #[test]
    fn super_modifier_never_emits_pty_bytes() {
        let k_c = Key::Character("c".into());
        let k_enter = Key::Named(NamedKey::Enter);
        assert_eq!(
            key_inputs_to_ansi_bytes(&k_c, &k_c, Some("c"), ModifiersState::SUPER, false),
            None
        );
        assert_eq!(
            key_inputs_to_ansi_bytes(
                &k_enter,
                &k_enter,
                None,
                ModifiersState::SUPER | ModifiersState::SHIFT,
                false,
            ),
            None
        );
        assert_eq!(
            key_inputs_to_ansi_bytes(&k_c, &k_c, Some("c"), ModifiersState::CONTROL, false),
            Some(vec![0x03])
        );
    }

    #[test]
    fn option_key_emits_esc_plus_ascii_even_when_macos_composes_unicode() {
        // macOS Option+b produces `logical_key = "∫"`, `key_without_modifiers = "b"` -> `\x1bb`
        assert_eq!(
            key_inputs_to_ansi_bytes(
                &Key::Character("∫".into()),
                &Key::Character("b".into()),
                Some("∫"),
                ModifiersState::ALT,
                false,
            ),
            Some(b"\x1bb".to_vec())
        );

        // macOS Option+Shift+B preserves uppercase -> `\x1bB`
        assert_eq!(
            key_inputs_to_ansi_bytes(
                &Key::Character("ı".into()),
                &Key::Character("b".into()),
                Some("ı"),
                ModifiersState::ALT | ModifiersState::SHIFT,
                false,
            ),
            Some(b"\x1bB".to_vec())
        );

        // Linux Alt+b already has ASCII logical_key -> `\x1bb`
        assert_eq!(
            key_inputs_to_ansi_bytes(
                &Key::Character("b".into()),
                &Key::Character("b".into()),
                Some("b"),
                ModifiersState::ALT,
                false,
            ),
            Some(b"\x1bb".to_vec())
        );

        // Linux AltGr (`ctrl && alt`) passes composed Unicode text without stray ESC
        assert_eq!(
            key_inputs_to_ansi_bytes(
                &Key::Character("€".into()),
                &Key::Character("e".into()),
                Some("€"),
                ModifiersState::CONTROL | ModifiersState::ALT,
                false,
            ),
            Some("€".as_bytes().to_vec())
        );
    }

    #[test]
    fn logical_window_size_for_resize_scales_physical_pixels_cleanly() {
        assert_eq!(
            logical_window_size_for_resize(PhysicalSize::new(1080, 680), 1.0),
            (1080, 680)
        );
        assert_eq!(
            logical_window_size_for_resize(PhysicalSize::new(2160, 1360), 2.0),
            (1080, 680)
        );
        assert_eq!(
            logical_window_size_for_resize(PhysicalSize::new(1620, 1020), 1.5),
            (1080, 680)
        );
    }

    #[test]
    fn multi_monitor_visibility_handles_negative_coords_and_disconnected_monitors() {
        let primary = (0, 0, 1920, 1080);
        let left_mon = (-1920, 0, 1920, 1080);
        let top_mon = (0, -1080, 1920, 1080);

        // On-screen primary
        assert!(is_window_rect_visible_on_monitors(
            120, 100, 1060, 660, &[primary], 64
        ));
        // Negative coordinates on left & top secondary monitors
        assert!(is_window_rect_visible_on_monitors(
            -1800, 120, 1060, 660, &[left_mon, primary], 64
        ));
        assert!(is_window_rect_visible_on_monitors(
            200, -900, 1060, 660, &[top_mon, primary], 64
        ));
        // Disconnected right monitor (only primary left) -> rejected
        assert!(!is_window_rect_visible_on_monitors(
            2100, 120, 1060, 660, &[primary], 64
        ));
        // Disconnected left monitor -> rejected
        assert!(!is_window_rect_visible_on_monitors(
            -1800, 120, 1060, 660, &[primary], 64
        ));
        // Barely grazing edge (< 64px overlap) -> rejected
        assert!(!is_window_rect_visible_on_monitors(
            1900, 120, 1060, 660, &[primary], 64
        ));
    }

    #[test]
    fn normal_bounds_preserve_previous_geometry_on_minimized_or_maximized_events() {
        // X11 & macOS record position + size
        let initial = compute_normal_bounds_update(None, true, true, (150, 90), 1200, 740);
        assert_eq!(initial, Some((Some((150, 90)), 1200, 740)));

        // Minimized resize (0x0) must NOT overwrite normal bounds
        let after_min_zero = compute_normal_bounds_update(initial, true, true, (0, 0), 0, 0);
        assert_eq!(after_min_zero, initial);

        // Minimized flag with normal size must NOT overwrite normal bounds
        let after_min_flag =
            compute_normal_bounds_update(initial, false, true, (0, 0), 1200, 740);
        assert_eq!(after_min_flag, initial);

        // Maximized resize must NOT overwrite normal bounds
        let after_max = compute_normal_bounds_update(initial, false, true, (0, 0), 1920, 1080);
        assert_eq!(after_max, initial);

        // Restoring to normal floating state updates cleanly
        let updated = compute_normal_bounds_update(after_max, true, true, (240, 160), 1100, 700);
        assert_eq!(updated, Some((Some((240, 160)), 1100, 700)));

        // Wayland (`record_position = false`) saves size only with position: None
        let wayland = compute_normal_bounds_update(None, true, false, (150, 90), 1300, 800);
        assert_eq!(wayland, Some((None, 1300, 800)));
        assert!(allows_window_position(DisplayServer::X11));
        assert!(allows_window_position(DisplayServer::MacOs));
        assert!(!allows_window_position(DisplayServer::Wayland));
    }

    #[test]
    fn dropped_file_paths_are_shell_quoted_with_trailing_space() {
        assert_eq!(
            format_dropped_path_paste(std::path::Path::new("/tmp/simple.txt")),
            "/tmp/simple.txt "
        );
        assert_eq!(
            format_dropped_path_paste(std::path::Path::new("/tmp/my folder/it's $100.png")),
            "'/tmp/my folder/it'\\''s $100.png' "
        );
    }

    #[test]
    fn tab_reorder_preserves_active_tab_index_across_moves() {
        let mk_tab = |id: u64, title: &str| Tab {
            _id: id,
            custom_title: Some(title.to_string()),
            root: PaneNode::Leaf(id),
            active_pane: id,
            zoomed_pane: None,
            sync_input: false,
        };
        let mut tabs = vec![mk_tab(1, "A"), mk_tab(2, "B"), mk_tab(3, "C")];
        let mut active = 1usize; // "B"

        apply_tab_reorder(&mut tabs, &mut active, 0, 2);
        assert_eq!(
            tabs.iter()
                .map(|t| t.custom_title.as_deref().unwrap())
                .collect::<Vec<_>>(),
            vec!["B", "C", "A"]
        );
        assert_eq!(active, 0);

        apply_tab_reorder(&mut tabs, &mut active, 0, 2);
        assert_eq!(active, 2);
        assert_eq!(tabs[active].custom_title.as_deref(), Some("B"));

        apply_tab_reorder(&mut tabs, &mut active, 1, 0);
        assert_eq!(active, 2);
        assert_eq!(tabs[active].custom_title.as_deref(), Some("B"));
    }

    #[test]
    fn font_zoom_preserves_ctrl_shift_minus_for_terminal_undo() {
        let k_eq = Key::Character("=".into());
        let k_plus = Key::Character("+".into());
        let k_minus = Key::Character("-".into());
        let k_under = Key::Character("_".into());
        let k_zero = Key::Character("0".into());

        let primary = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };

        assert_eq!(zoom_delta_for_key(primary, &k_eq), Some(Some(1.0)));
        assert_eq!(
            zoom_delta_for_key(primary | ModifiersState::SHIFT, &k_plus),
            Some(Some(1.0))
        );
        assert_eq!(zoom_delta_for_key(primary, &k_minus), Some(Some(-1.0)));
        assert_eq!(zoom_delta_for_key(primary, &k_zero), Some(None));
        // Ctrl+Shift+- / _ must remain free for terminal undo (`0x1f`)
        assert_eq!(
            zoom_delta_for_key(ModifiersState::CONTROL | ModifiersState::SHIFT, &k_minus),
            None
        );
        assert_eq!(
            zoom_delta_for_key(ModifiersState::CONTROL | ModifiersState::SHIFT, &k_under),
            None
        );
    }

    #[test]
    fn search_index_steps_and_wraps_cleanly() {
        assert_eq!(next_search_index(0, 0, true), 0);
        assert_eq!(next_search_index(0, 3, true), 1);
        assert_eq!(next_search_index(2, 3, true), 0);
        assert_eq!(next_search_index(0, 3, false), 2);
        assert_eq!(next_search_index(2, 3, false), 1);
    }

    #[test]
    fn pane_zoom_root_split_invariant_clears_on_collapse() {
        let mut root = PaneNode::Leaf(1);
        root.split_leaf(1, SplitDirection::Horizontal, 2);
        assert!(matches!(root, PaneNode::Split { .. }));

        let (remaining, removed) = root.remove_leaf(2);
        assert!(removed);
        let collapsed = remaining.unwrap();
        assert!(!matches!(collapsed, PaneNode::Split { .. }));
    }

    #[test]
    fn find_bar_toggle_opens_closes_and_clears_highlights_and_rect() {
        let mut search: Option<SearchBarState> = None;
        let mut rect: Option<egui::Rect> = None;

        // First toggle opens the Find bar with focus requested
        toggle_search_state(&mut search, &mut rect);
        assert!(search.is_some());
        assert!(search.as_ref().unwrap().needs_focus);

        // Simulate active matches and painted pill bounds
        if let Some(s) = search.as_mut() {
            s.query = "error".to_string();
            s.matches.push(crate::terminal::SearchMatch {
                grid_line: 0,
                start_col: 0,
                end_col_inclusive: 4,
            });
        }
        rect = Some(egui::Rect::from_min_size(
            egui::pos2(100.0, 20.0),
            egui::vec2(520.0, 48.0),
        ));

        // Second toggle (e.g. pressing Ctrl+Shift+F / Cmd+F again) closes and clears highlights
        toggle_search_state(&mut search, &mut rect);
        assert!(search.is_none());
        assert!(rect.is_none());
    }

    #[test]
    fn keyring_and_find_pill_click_outside_behavior_matches() {
        let pill_rect = Some(egui::Rect::from_min_size(
            egui::pos2(380.0, 18.0),
            egui::vec2(520.0, 48.0),
        ));
        // Inside the capsule keeps it active
        assert!(!should_dismiss_pill_on_click(
            pill_rect,
            egui::pos2(640.0, 42.0)
        ));
        // Outside (above, below, left, right, or missing rect) dismisses cleanly
        assert!(should_dismiss_pill_on_click(
            pill_rect,
            egui::pos2(640.0, 120.0)
        ));
        assert!(should_dismiss_pill_on_click(
            pill_rect,
            egui::pos2(100.0, 42.0)
        ));
        assert!(should_dismiss_pill_on_click(None, egui::pos2(640.0, 42.0)));
    }
}
