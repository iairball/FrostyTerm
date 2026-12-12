use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::system::keyring::{SshHost, get_ssh_password};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const LIST_TIMEOUT: Duration = Duration::from_secs(15);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub permissions: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpBatchItem {
    pub name: String,
    pub is_dir: bool,
    pub local_path: PathBuf,
    pub remote_path: String,
}

#[derive(Debug, Clone)]
pub enum SftpWorkerRequest {
    List {
        dir: String,
    },
    UploadBatch {
        items: Vec<SftpBatchItem>,
        remote_dir: String,
    },
    DownloadBatch {
        items: Vec<SftpBatchItem>,
        local_dir: PathBuf,
    },
    Mkdir {
        parent_dir: String,
        folder_name: String,
    },
    DeleteBatch {
        items: Vec<SftpBatchItem>,
        parent_dir: String,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum SftpOpResult {
    ListedRemote {
        host_id: String,
        result: Result<(String, Vec<SftpEntry>), String>,
    },
    Progress {
        host_id: String,
        message: String,
    },
    BatchFinished {
        host_id: String,
        status: Result<String, String>,
        refresh_local: bool,
        refreshed_remote: Option<Result<(String, Vec<SftpEntry>), String>>,
        clear_new_folder: bool,
    },
    LocalFolderPicked(Option<PathBuf>),
}

pub struct SftpSessionHandle {
    req_tx: mpsc::Sender<SftpWorkerRequest>,
}

impl SftpSessionHandle {
    pub fn spawn<T: Copy + Send + 'static>(
        tag: T,
        host: SshHost,
        event_tx: mpsc::Sender<(T, SftpOpResult)>,
    ) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<SftpWorkerRequest>();
        std::thread::spawn(move || {
            run_sftp_worker_loop(tag, host, req_rx, event_tx);
        });
        Self { req_tx }
    }

    pub fn send(&self, req: SftpWorkerRequest) -> Result<(), String> {
        self.req_tx
            .send(req)
            .map_err(|_| "SFTP worker session closed.".to_string())
    }
}

impl Drop for SftpSessionHandle {
    fn drop(&mut self) {
        let _ = self.req_tx.send(SftpWorkerRequest::Shutdown);
    }
}

pub fn is_entry_visible(entry: &SftpEntry, show_hidden: bool) -> bool {
    if entry.name == "." || entry.name == ".." {
        return false;
    }
    show_hidden || !entry.name.starts_with('.')
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn local_parent_path(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("/"),
    }
}

pub fn normalize_remote_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "/".to_string();
    }
    let is_abs = trimmed.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    if is_abs {
        if parts.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", parts.join("/"))
        }
    } else if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

pub fn remote_parent_path(raw: &str) -> String {
    let norm = normalize_remote_path(raw);
    if norm == "/" || norm == "." {
        return norm;
    }
    if let Some((parent, _)) = norm.rsplit_once('/') {
        if parent.is_empty() {
            "/".to_string()
        } else {
            parent.to_string()
        }
    } else {
        "/".to_string()
    }
}

pub fn remote_join_path(dir: &str, name: &str) -> String {
    let clean_name = name.trim().trim_matches('/');
    if clean_name.is_empty() {
        return normalize_remote_path(dir);
    }
    let norm_dir = normalize_remote_path(dir);
    if norm_dir == "/" {
        format!("/{clean_name}")
    } else {
        format!("{}/{}", norm_dir.trim_end_matches('/'), clean_name)
    }
}

pub fn list_local(path: &Path) -> Result<(PathBuf, Vec<SftpEntry>), String> {
    let target = if path.as_os_str().is_empty() {
        PathBuf::from("/")
    } else {
        path.to_path_buf()
    };
    let resolved = fs::canonicalize(&target).unwrap_or(target);
    if !resolved.exists() {
        return Err(format!("Local path does not exist: {}", resolved.display()));
    }
    if !resolved.is_dir() {
        return Err(format!("Not a directory: {}", resolved.display()));
    }

    let rd = fs::read_dir(&resolved)
        .map_err(|e| format!("Failed to read {}: {e}", resolved.display()))?;
    let mut entries = Vec::new();
    for item in rd {
        let entry = match item {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "." || name == ".." {
            continue;
        }
        let sym_meta = fs::symlink_metadata(entry.path());
        let is_symlink = sym_meta
            .as_ref()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let meta = fs::metadata(entry.path()).or(sym_meta);
        let (is_dir, size) = match meta {
            Ok(m) => (m.is_dir(), if m.is_dir() { 0 } else { m.len() }),
            Err(_) => (false, 0),
        };
        entries.push(SftpEntry {
            name,
            is_dir,
            is_symlink,
            size,
            permissions: if is_dir {
                "dir".to_string()
            } else if is_symlink {
                "link".to_string()
            } else {
                "file".to_string()
            },
        });
    }

    sort_entries(&mut entries);
    Ok((resolved, entries))
}

fn sort_entries(entries: &mut [SftpEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn validate_no_control_breaks(s: &str, label: &str) -> Result<(), String> {
    if s.contains('\n') || s.contains('\r') || s.contains('\0') {
        return Err(format!("{label} contains invalid line break characters"));
    }
    Ok(())
}

fn sftp_quote_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for ch in path.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub fn build_sftp_command_args(host: &SshHost, use_password_auth: bool) -> Result<Vec<String>, String> {
    if host.host.trim().is_empty() {
        return Err("SSH host address is empty.".to_string());
    }

    let mut host_args = host.sftp_args();
    let target = host_args
        .pop()
        .ok_or_else(|| "Missing SFTP host target.".to_string())?;

    let mut args = vec![
        "-o".to_string(),
        "ConnectTimeout=10".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
    ];

    if use_password_auth {
        args.extend([
            "-o".to_string(),
            "NumberOfPasswordPrompts=1".to_string(),
        ]);
    } else {
        args.extend(["-o".to_string(), "BatchMode=yes".to_string()]);
    }

    args.extend(host_args);
    args.push(target);
    Ok(args)
}

pub fn strip_ansi_and_cr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            continue;
        }
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        out.push(ch);
    }
    out
}

pub fn detect_password_prompt(text: &str) -> bool {
    let cleaned = strip_ansi_and_cr(text);
    let tail = cleaned
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim_end();
    let lc = tail.to_ascii_lowercase();
    lc.ends_with("password:")
        || lc.ends_with("verification code:")
        || lc.contains("password:")
}

pub fn detect_host_key_failure(text: &str) -> bool {
    let cleaned = strip_ansi_and_cr(text);
    cleaned.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
        || cleaned.contains("Host key verification failed")
}

pub fn find_sftp_prompt_offset(text: &str) -> Option<(usize, usize)> {
    let mut offset = 0usize;
    for segment in text.split_inclusive('\n') {
        let trimmed_start = segment.trim_start();
        let trimmed = trimmed_start.trim_end_matches(['\n', ' ']);
        if trimmed == "sftp>" {
            return Some((offset, offset + segment.len()));
        }
        offset += segment.len();
    }
    None
}

pub fn extract_ssh_error_message(raw: &str) -> String {
    let cleaned = strip_ansi_and_cr(raw);
    let lines: Vec<&str> = cleaned
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && *l != "sftp>"
                && !l.starts_with("sftp> ")
                && !l.starts_with("Connected to ")
                && !l.starts_with("Warning: Permanently added ")
        })
        .collect();

    const PRIORITY_PATTERNS: &[&str] = &[
        "Host key verification failed",
        "REMOTE HOST IDENTIFICATION HAS CHANGED",
        "Permission denied",
        "Authentication failed",
        "Connection refused",
        "No route to host",
        "Could not resolve hostname",
        "Connection timed out",
        "Operation timed out",
        "kex_exchange_identification",
        "Too many authentication failures",
    ];

    for pat in PRIORITY_PATTERNS {
        if let Some(line) = lines.iter().rfind(|l| l.contains(pat)) {
            return (*line).to_string();
        }
    }

    if let Some(non_generic) = lines
        .iter()
        .rfind(|l| !l.starts_with("Connection closed"))
    {
        return (*non_generic).to_string();
    }

    lines
        .last()
        .copied()
        .unwrap_or("SFTP connection closed")
        .to_string()
}

fn extract_sftp_command_error(segment: &str) -> Option<String> {
    const ERROR_PREFIXES: &[&str] = &[
        "Couldn't ",
        "stat ",
        "remote ",
        "Invalid ",
        "Cannot ",
        "File ",
        "mkdir ",
        "rmdir ",
        "rm ",
        "put ",
        "get ",
        "Permission denied",
        "No such file",
        "Failure",
    ];

    for line in segment.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains("No such file or directory")
            || trimmed.contains("Permission denied")
            || trimmed.contains("Failure")
            || trimmed.contains("not found")
            || trimmed.contains("is a directory")
            || trimmed.contains("not a directory")
            || ERROR_PREFIXES.iter().any(|p| trimmed.starts_with(p))
        {
            return Some(trimmed.to_string());
        }
    }
    None
}

pub fn extract_command_body_lines(segment: &str, cmd: &str) -> String {
    let cmd_trimmed = cmd.trim();
    let mut lines = segment.lines();
    let mut out = Vec::new();
    if let Some(first) = lines.next() {
        let ft = first.trim();
        if !ft.is_empty() && !ft.contains(cmd_trimmed) && !ft.starts_with("sftp>") {
            out.push(first);
        }
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "sftp>" || trimmed.starts_with("sftp> ") {
            continue;
        }
        out.push(line);
    }
    out.join("\n")
}

enum SessionExecError {
    Disconnected(String),
    CommandFailed(String),
}

struct LiveSftpPty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    rx: mpsc::Receiver<Vec<u8>>,
    raw_buf: String,
}

impl LiveSftpPty {
    fn connect(host: &SshHost) -> Result<Self, String> {
        let saved_pw = if host.has_saved_password {
            if host.id.trim().is_empty() {
                return Err("Saved password is enabled, but SSH host ID is missing.".to_string());
            }
            Some(
                get_ssh_password(&host.id).map_err(|e| {
                    format!("Failed to read saved SSH password from OS Keyring: {e}")
                })?,
            )
        } else {
            None
        };

        let args = build_sftp_command_args(host, saved_pw.is_some())?;
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 48,
                cols: 240,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to allocate PTY for `sftp`: {e}"))?;

        let mut cmd = CommandBuilder::new("sftp");
        cmd.args(&args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("LC_ALL", "C");

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to launch `sftp`: {e}"))?;
        drop(pair.slave);

        let mut writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("Failed to open PTY writer for `sftp`: {e}"))?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("Failed to open PTY reader for `sftp`: {e}"))?;

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let deadline = Instant::now() + CONNECT_TIMEOUT;
        let mut raw_buf = String::new();
        let mut scan_pos = 0usize;
        let mut sent_password = false;

        loop {
            if let Some((_, prompt_end)) = find_sftp_prompt_offset(&raw_buf[scan_pos..]) {
                raw_buf.drain(..scan_pos + prompt_end);
                return Ok(Self {
                    master: pair.master,
                    writer,
                    child,
                    rx,
                    raw_buf,
                });
            }

            if detect_host_key_failure(&raw_buf) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(extract_ssh_error_message(&raw_buf));
            }

            if detect_password_prompt(&raw_buf[scan_pos..]) {
                if let Some(ref pw) = saved_pw {
                    if sent_password {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(
                            "Authentication failed — check saved SSH password in /ssh."
                                .to_string(),
                        );
                    }
                    writer
                        .write_all(pw.as_bytes())
                        .and_then(|()| writer.write_all(b"\n"))
                        .and_then(|()| writer.flush())
                        .map_err(|e| format!("Failed to send password to `sftp`: {e}"))?;
                    sent_password = true;
                    scan_pos = raw_buf.len();
                } else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(
                        "Password required — save password in /ssh Keyring or configure an SSH key"
                            .to_string(),
                    );
                }
            }

            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Timed out waiting for SFTP connection.".to_string());
            };

            match rx.recv_timeout(remaining.min(Duration::from_millis(80))) {
                Ok(chunk) => {
                    let text = strip_ansi_and_cr(&String::from_utf8_lossy(&chunk));
                    raw_buf.push_str(&text);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = child.wait();
                    return Err(extract_ssh_error_message(&raw_buf));
                }
            }
        }
    }

    fn exec(&mut self, command: &str, timeout: Duration) -> Result<String, SessionExecError> {
        self.raw_buf.clear();
        if let Err(e) = self
            .writer
            .write_all(command.as_bytes())
            .and_then(|()| self.writer.write_all(b"\n"))
            .and_then(|()| self.writer.flush())
        {
            return Err(SessionExecError::Disconnected(format!(
                "SFTP connection closed ({e})"
            )));
        }

        let deadline = Instant::now() + timeout;
        loop {
            if let Some((prompt_start, prompt_end)) = find_sftp_prompt_offset(&self.raw_buf) {
                let segment = self.raw_buf[..prompt_start].to_string();
                self.raw_buf.drain(..prompt_end);
                return Ok(segment);
            }

            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return Err(SessionExecError::Disconnected(format!(
                    "Timed out running SFTP command: {command}"
                )));
            };

            match self.rx.recv_timeout(remaining.min(Duration::from_millis(80))) {
                Ok(chunk) => {
                    let text = strip_ansi_and_cr(&String::from_utf8_lossy(&chunk));
                    self.raw_buf.push_str(&text);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = self.child.wait();
                    return Err(SessionExecError::Disconnected(extract_ssh_error_message(
                        &self.raw_buf,
                    )));
                }
            }
        }
    }

    fn exec_checked(&mut self, command: &str, timeout: Duration) -> Result<String, SessionExecError> {
        let seg = self.exec(command, timeout)?;
        if let Some(err) = extract_sftp_command_error(&seg) {
            return Err(SessionExecError::CommandFailed(err));
        }
        Ok(seg)
    }

    fn close(mut self) {
        let _ = self.writer.write_all(b"bye\n");
        let _ = self.writer.flush();
        drop(self.writer);
        drop(self.master);
        let wait_deadline = Instant::now() + Duration::from_millis(250);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < wait_deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return;
                }
            }
        }
    }
}

fn list_on_conn(
    conn: &mut LiveSftpPty,
    remote_dir: &str,
) -> Result<(String, Vec<SftpEntry>), SessionExecError> {
    let dir_arg = if remote_dir.trim().is_empty() {
        "/".to_string()
    } else {
        normalize_remote_path(remote_dir)
    };
    validate_no_control_breaks(&dir_arg, "Remote directory")
        .map_err(SessionExecError::CommandFailed)?;

    conn.exec_checked(&format!("cd {}", sftp_quote_path(&dir_arg)), LIST_TIMEOUT)?;
    let pwd_out = conn.exec("pwd", LIST_TIMEOUT)?;
    let ls_out = conn.exec("ls -la", LIST_TIMEOUT)?;

    let mut resolved_dir = dir_arg;
    for line in pwd_out.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Remote working directory:") {
            let p = rest.trim();
            if !p.is_empty() {
                resolved_dir = normalize_remote_path(p);
            }
        }
    }

    let ls_body = extract_command_body_lines(&ls_out, "ls -la");
    let entries = parse_sftp_ls_output(&ls_body);
    Ok((resolved_dir, entries))
}

fn ensure_connected<'a>(
    conn: &'a mut Option<LiveSftpPty>,
    host: &SshHost,
) -> Result<&'a mut LiveSftpPty, String> {
    if conn.is_none() {
        *conn = Some(LiveSftpPty::connect(host)?);
    }
    Ok(conn.as_mut().expect("connection initialized"))
}

fn refresh_after_op(
    conn: &mut Option<LiveSftpPty>,
    dir: &str,
) -> Option<Result<(String, Vec<SftpEntry>), String>> {
    let c = conn.as_mut()?;
    match list_on_conn(c, dir) {
        Ok(res) => Some(Ok(res)),
        Err(SessionExecError::Disconnected(msg)) => {
            *conn = None;
            Some(Err(msg))
        }
        Err(SessionExecError::CommandFailed(msg)) => Some(Err(msg)),
    }
}

fn run_sftp_worker_loop<T: Copy + Send + 'static>(
    tag: T,
    host: SshHost,
    req_rx: mpsc::Receiver<SftpWorkerRequest>,
    event_tx: mpsc::Sender<(T, SftpOpResult)>,
) {
    let mut conn: Option<LiveSftpPty> = None;
    let host_id = host.id.clone();

    while let Ok(req) = req_rx.recv() {
        match req {
            SftpWorkerRequest::Shutdown => break,
            SftpWorkerRequest::List { dir } => {
                let result = match ensure_connected(&mut conn, &host) {
                    Ok(c) => match list_on_conn(c, &dir) {
                        Ok(res) => Ok(res),
                        Err(SessionExecError::Disconnected(msg)) => {
                            conn = None;
                            Err(format!("{msg} — click Refresh to reconnect"))
                        }
                        Err(SessionExecError::CommandFailed(msg)) => Err(msg),
                    },
                    Err(e) => Err(e),
                };
                if event_tx
                    .send((
                        tag,
                        SftpOpResult::ListedRemote {
                            host_id: host_id.clone(),
                            result,
                        },
                    ))
                    .is_err()
                {
                    break;
                }
            }
            SftpWorkerRequest::UploadBatch { items, remote_dir } => {
                let status = run_upload_batch(
                    tag,
                    &host,
                    &mut conn,
                    &items,
                    &remote_dir,
                    &event_tx,
                );
                let refreshed_remote = if status.is_ok() {
                    refresh_after_op(&mut conn, &remote_dir)
                } else {
                    None
                };
                if event_tx
                    .send((
                        tag,
                        SftpOpResult::BatchFinished {
                            host_id: host_id.clone(),
                            status,
                            refresh_local: false,
                            refreshed_remote,
                            clear_new_folder: false,
                        },
                    ))
                    .is_err()
                {
                    break;
                }
            }
            SftpWorkerRequest::DownloadBatch { items, local_dir } => {
                let status = run_download_batch(
                    tag,
                    &host,
                    &mut conn,
                    &items,
                    &local_dir,
                    &event_tx,
                );
                if event_tx
                    .send((
                        tag,
                        SftpOpResult::BatchFinished {
                            host_id: host_id.clone(),
                            status,
                            refresh_local: true,
                            refreshed_remote: None,
                            clear_new_folder: false,
                        },
                    ))
                    .is_err()
                {
                    break;
                }
            }
            SftpWorkerRequest::Mkdir {
                parent_dir,
                folder_name,
            } => {
                let status = run_mkdir(&host, &mut conn, &parent_dir, &folder_name);
                let clear_new_folder = status.is_ok();
                let refreshed_remote = if status.is_ok() {
                    refresh_after_op(&mut conn, &parent_dir)
                } else {
                    None
                };
                if event_tx
                    .send((
                        tag,
                        SftpOpResult::BatchFinished {
                            host_id: host_id.clone(),
                            status,
                            refresh_local: false,
                            refreshed_remote,
                            clear_new_folder,
                        },
                    ))
                    .is_err()
                {
                    break;
                }
            }
            SftpWorkerRequest::DeleteBatch { items, parent_dir } => {
                let status = run_delete_batch(
                    tag,
                    &host,
                    &mut conn,
                    &items,
                    &event_tx,
                );
                let refreshed_remote = if status.is_ok() {
                    refresh_after_op(&mut conn, &parent_dir)
                } else {
                    None
                };
                if event_tx
                    .send((
                        tag,
                        SftpOpResult::BatchFinished {
                            host_id: host_id.clone(),
                            status,
                            refresh_local: false,
                            refreshed_remote,
                            clear_new_folder: false,
                        },
                    ))
                    .is_err()
                {
                    break;
                }
            }
        }
    }

    if let Some(c) = conn.take() {
        c.close();
    }
}

fn run_upload_batch<T: Copy + Send + 'static>(
    tag: T,
    host: &SshHost,
    conn: &mut Option<LiveSftpPty>,
    items: &[SftpBatchItem],
    remote_dir: &str,
    event_tx: &mpsc::Sender<(T, SftpOpResult)>,
) -> Result<String, String> {
    if items.is_empty() {
        return Err("Nothing selected to upload.".to_string());
    }
    let norm_remote = normalize_remote_path(remote_dir);
    validate_no_control_breaks(&norm_remote, "Remote directory")?;

    let c = ensure_connected(conn, host)?;
    match c.exec_checked(&format!("cd {}", sftp_quote_path(&norm_remote)), LIST_TIMEOUT) {
        Ok(_) => {}
        Err(SessionExecError::Disconnected(msg)) => {
            *conn = None;
            return Err(msg);
        }
        Err(SessionExecError::CommandFailed(msg)) => return Err(msg),
    }

    let total = items.len();
    for (idx, item) in items.iter().enumerate() {
        if !item.local_path.exists() {
            return Err(format!("Local path not found: {}", item.local_path.display()));
        }
        let local_str = item.local_path.to_string_lossy();
        validate_no_control_breaks(&local_str, "Local path")?;
        let _ = event_tx.send((
            tag,
            SftpOpResult::Progress {
                host_id: host.id.clone(),
                message: if total == 1 {
                    format!("Uploading {}...", item.name)
                } else {
                    format!("Uploading {}/{}: {}...", idx + 1, total, item.name)
                },
            },
        ));
        let cmd = format!(
            "{} {}",
            if item.is_dir { "put -r" } else { "put" },
            sftp_quote_path(&local_str),
        );
        match c.exec_checked(&cmd, TRANSFER_TIMEOUT) {
            Ok(_) => {}
            Err(SessionExecError::Disconnected(msg)) => {
                *conn = None;
                return Err(msg);
            }
            Err(SessionExecError::CommandFailed(msg)) => return Err(msg),
        }
    }

    if total == 1 {
        Ok(format!("Uploaded {} to {norm_remote}.", items[0].name))
    } else {
        Ok(format!("Uploaded {total} items to {norm_remote}."))
    }
}

fn run_download_batch<T: Copy + Send + 'static>(
    tag: T,
    host: &SshHost,
    conn: &mut Option<LiveSftpPty>,
    items: &[SftpBatchItem],
    local_dir: &Path,
    event_tx: &mpsc::Sender<(T, SftpOpResult)>,
) -> Result<String, String> {
    if items.is_empty() {
        return Err("Nothing selected to download.".to_string());
    }
    if !local_dir.is_dir() {
        return Err(format!(
            "Local destination is not a directory: {}",
            local_dir.display()
        ));
    }
    let local_str = local_dir.to_string_lossy();
    validate_no_control_breaks(&local_str, "Local directory")?;

    let c = ensure_connected(conn, host)?;
    match c.exec_checked(&format!("lcd {}", sftp_quote_path(&local_str)), LIST_TIMEOUT) {
        Ok(_) => {}
        Err(SessionExecError::Disconnected(msg)) => {
            *conn = None;
            return Err(msg);
        }
        Err(SessionExecError::CommandFailed(msg)) => return Err(msg),
    }

    let total = items.len();
    for (idx, item) in items.iter().enumerate() {
        let norm_remote = normalize_remote_path(&item.remote_path);
        validate_no_control_breaks(&norm_remote, "Remote path")?;
        let _ = event_tx.send((
            tag,
            SftpOpResult::Progress {
                host_id: host.id.clone(),
                message: if total == 1 {
                    format!("Downloading {}...", item.name)
                } else {
                    format!("Downloading {}/{}: {}...", idx + 1, total, item.name)
                },
            },
        ));
        let cmd = format!(
            "{} {}",
            if item.is_dir { "get -r" } else { "get" },
            sftp_quote_path(&norm_remote),
        );
        match c.exec_checked(&cmd, TRANSFER_TIMEOUT) {
            Ok(_) => {}
            Err(SessionExecError::Disconnected(msg)) => {
                *conn = None;
                return Err(msg);
            }
            Err(SessionExecError::CommandFailed(msg)) => return Err(msg),
        }
    }

    if total == 1 {
        Ok(format!(
            "Downloaded {} to {}.",
            items[0].name,
            local_dir.display()
        ))
    } else {
        Ok(format!(
            "Downloaded {total} items to {}.",
            local_dir.display()
        ))
    }
}

fn run_mkdir(
    host: &SshHost,
    conn: &mut Option<LiveSftpPty>,
    parent_dir: &str,
    folder_name: &str,
) -> Result<String, String> {
    let trimmed = folder_name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('/') {
        return Err("Enter a valid folder name without '/'.".to_string());
    }
    validate_no_control_breaks(trimmed, "Folder name")?;
    let target = remote_join_path(parent_dir, trimmed);
    validate_no_control_breaks(&target, "Remote directory")?;

    let c = ensure_connected(conn, host)?;
    match c.exec_checked(&format!("mkdir {}", sftp_quote_path(&target)), LIST_TIMEOUT) {
        Ok(_) => Ok(format!("Created {target}.")),
        Err(SessionExecError::Disconnected(msg)) => {
            *conn = None;
            Err(msg)
        }
        Err(SessionExecError::CommandFailed(msg)) => Err(msg),
    }
}

fn run_delete_batch<T: Copy + Send + 'static>(
    tag: T,
    host: &SshHost,
    conn: &mut Option<LiveSftpPty>,
    items: &[SftpBatchItem],
    event_tx: &mpsc::Sender<(T, SftpOpResult)>,
) -> Result<String, String> {
    if items.is_empty() {
        return Err("Nothing selected to delete.".to_string());
    }
    let c = ensure_connected(conn, host)?;
    let total = items.len();
    for (idx, item) in items.iter().enumerate() {
        let norm_remote = normalize_remote_path(&item.remote_path);
        if norm_remote == "/" {
            return Err("Refusing to delete '/'.".to_string());
        }
        validate_no_control_breaks(&norm_remote, "Remote path")?;
        let _ = event_tx.send((
            tag,
            SftpOpResult::Progress {
                host_id: host.id.clone(),
                message: if total == 1 {
                    format!("Deleting {}...", item.name)
                } else {
                    format!("Deleting {}/{}: {}...", idx + 1, total, item.name)
                },
            },
        ));
        let cmd = format!(
            "{} {}",
            if item.is_dir { "rmdir" } else { "rm" },
            sftp_quote_path(&norm_remote)
        );
        match c.exec_checked(&cmd, LIST_TIMEOUT) {
            Ok(_) => {}
            Err(SessionExecError::Disconnected(msg)) => {
                *conn = None;
                return Err(msg);
            }
            Err(SessionExecError::CommandFailed(msg)) => return Err(msg),
        }
    }

    if total == 1 {
        Ok(format!("Deleted {}.", items[0].name))
    } else {
        Ok(format!("Deleted {total} items."))
    }
}

pub fn parse_sftp_ls_output(stdout: &str) -> Vec<SftpEntry> {
    let mut entries = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with("sftp>")
            || trimmed.starts_with("Connected to ")
            || trimmed.starts_with("Remote working directory:")
            || trimmed.starts_with("total ")
        {
            continue;
        }
        if let Some(entry) = parse_ls_la_line(trimmed) {
            if entry.name == "." || entry.name == ".." {
                continue;
            }
            entries.push(entry);
        }
    }
    sort_entries(&mut entries);
    entries
}

fn parse_ls_la_line(line: &str) -> Option<SftpEntry> {
    let mut tokens: Vec<(usize, usize)> = Vec::with_capacity(9);
    let mut in_word = false;
    let mut word_start = 0usize;

    for (idx, ch) in line.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                tokens.push((word_start, idx));
                in_word = false;
                if tokens.len() == 8 {
                    let rest = line[idx..].trim_start();
                    if rest.is_empty() {
                        return None;
                    }
                    return build_entry_from_tokens(line, &tokens, rest);
                }
            }
        } else if !in_word {
            in_word = true;
            word_start = idx;
        }
    }

    None
}

fn build_entry_from_tokens(
    line: &str,
    tokens: &[(usize, usize)],
    rest_name: &str,
) -> Option<SftpEntry> {
    let perms = &line[tokens[0].0..tokens[0].1];
    let first = perms.chars().next()?;
    if !matches!(first, '-' | 'd' | 'l' | 'b' | 'c' | 'p' | 's') {
        return None;
    }

    // Standard OpenSSH `ls -la`: perms links owner group size month day time_or_year name
    let size = line[tokens[4].0..tokens[4].1].parse::<u64>().unwrap_or(0);
    let is_symlink = first == 'l';
    let is_dir = first == 'd';

    let name = if is_symlink {
        rest_name
            .split(" -> ")
            .next()
            .unwrap_or(rest_name)
            .to_string()
    } else {
        rest_name.to_string()
    };

    Some(SftpEntry {
        name,
        is_dir,
        is_symlink,
        size,
        permissions: perms.to_string(),
    })
}

pub fn pick_local_folder_native(initial: Option<&Path>) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let _ = initial;
        let out = Command::new("osascript")
            .args([
                "-e",
                r#"POSIX path of (choose folder with prompt "Select Local SFTP Folder")"#,
            ])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(PathBuf::from(s))
        }
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("zenity");
        cmd.args([
            "--file-selection",
            "--directory",
            "--title=Select Local SFTP Folder",
        ]);
        if let Some(dir) = initial
            && dir.is_dir()
        {
            cmd.arg(format!("--filename={}/", dir.display()));
        }
        if let Ok(out) = cmd.output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }

        let start = initial
            .filter(|d| d.is_dir())
            .map(|d| d.to_string_lossy().to_string())
            .unwrap_or_else(|| "/".to_string());
        if let Ok(out) = Command::new("kdialog")
            .args(["--getexistingdirectory", &start])
            .output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = initial;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_path_navigation_and_joining() {
        assert_eq!(normalize_remote_path(""), "/");
        assert_eq!(normalize_remote_path("/var//log/./nginx/"), "/var/log/nginx");
        assert_eq!(normalize_remote_path("/var/log/../www"), "/var/www");
        assert_eq!(normalize_remote_path("/../.."), "/");

        assert_eq!(remote_parent_path("/"), "/");
        assert_eq!(remote_parent_path("/etc"), "/");
        assert_eq!(remote_parent_path("/var/log/nginx/"), "/var/log");

        assert_eq!(remote_join_path("/", "etc"), "/etc");
        assert_eq!(remote_join_path("/var/log", "syslog"), "/var/log/syslog");
    }

    #[test]
    fn local_parent_and_list_local_work() {
        assert_eq!(local_parent_path(Path::new("/")), PathBuf::from("/"));
        assert_eq!(local_parent_path(Path::new("/tmp")), PathBuf::from("/"));
        assert_eq!(
            local_parent_path(Path::new("/tmp/foo/bar")),
            PathBuf::from("/tmp/foo")
        );

        let dir = std::env::temp_dir().join(format!("frosty_sftp_test_{}", std::process::id()));
        let sub = dir.join("subdir");
        let file = dir.join("alpha.txt");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&sub).unwrap();
        fs::write(&file, b"hello").unwrap();

        let (resolved, entries) = list_local(&dir).unwrap();
        assert!(resolved.is_dir());
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "subdir");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].name, "alpha.txt");
        assert!(!entries[1].is_dir);
        assert_eq!(entries[1].size, 5);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dotfile_filter_hides_and_shows_dotfiles_while_excluding_dot_and_dotdot() {
        let entries = [
            SftpEntry {
                name: ".".into(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                permissions: "dir".into(),
            },
            SftpEntry {
                name: "..".into(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                permissions: "dir".into(),
            },
            SftpEntry {
                name: ".cache".into(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                permissions: "dir".into(),
            },
            SftpEntry {
                name: ".bashrc".into(),
                is_dir: false,
                is_symlink: false,
                size: 120,
                permissions: "file".into(),
            },
            SftpEntry {
                name: "Documents".into(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                permissions: "dir".into(),
            },
        ];

        let hidden_off: Vec<&str> = entries
            .iter()
            .filter(|e| is_entry_visible(e, false))
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(hidden_off, vec!["Documents"]);

        let hidden_on: Vec<&str> = entries
            .iter()
            .filter(|e| is_entry_visible(e, true))
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(hidden_on, vec![".cache", ".bashrc", "Documents"]);
    }

    #[test]
    fn parse_sftp_ls_output_sorts_and_handles_spaces_and_symlinks() {
        let sample = "\
Connected to 10.0.0.5.
sftp> cd /srv
sftp> pwd
Remote working directory: /srv
sftp> ls -la
total 42
drwxr-xr-x    2 root     root         4096 Dec 10 10:00 .
drwxr-xr-x   20 root     root         4096 Dec 10 09:00 ..
-rw-r--r--    1 deploy   deploy       2048 Dec 10 10:05 my notes.txt
drwxr-xr-x    4 deploy   deploy       4096 Dec 10 10:01 releases
lrwxrwxrwx    1 deploy   deploy         11 Dec 10 10:02 current -> releases/v2
";
        let entries = parse_sftp_ls_output(sample);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "releases");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].name, "current");
        assert!(entries[1].is_symlink);
        assert!(!entries[1].is_dir);
        assert_eq!(entries[2].name, "my notes.txt");
        assert_eq!(entries[2].size, 2048);
    }

    #[test]
    fn sftp_command_args_respect_password_auth_and_custom_port() {
        let host = SshHost {
            id: "prod".into(),
            label: "Prod".into(),
            host: "10.0.0.5".into(),
            port: 2222,
            user: "deploy".into(),
            identity_file: String::new(),
            extra_args: String::new(),
            has_saved_password: true,
            sftp_remote_dir: String::new(),
        };

        let pw_args = build_sftp_command_args(&host, true).unwrap();
        assert!(
            !pw_args.windows(2).any(|w| w == ["-b", "-"]),
            "PTY mode must not pass -b - which forces batch mode"
        );
        assert!(
            !pw_args.windows(2).any(|w| w == ["-o", "BatchMode=yes"]),
            "BatchMode=yes must not be passed when using keyring password auth"
        );
        assert!(pw_args.windows(2).any(|w| w == ["-o", "StrictHostKeyChecking=accept-new"]));
        assert!(pw_args.windows(2).any(|w| w == ["-P", "2222"]));
        assert_eq!(pw_args.last().map(String::as_str), Some("deploy@10.0.0.5"));

        let key_args = build_sftp_command_args(&host, false).unwrap();
        assert!(key_args.windows(2).any(|w| w == ["-o", "BatchMode=yes"]));
        assert!(key_args.windows(2).any(|w| w == ["-P", "2222"]));
    }

    #[test]
    fn strip_ansi_and_extract_ls_between_sftp_prompts() {
        let raw = "\x1b[?2004lls -la\r\n\
total 12\r\n\
drwxr-xr-x    2 deploy   deploy       4096 Dec 10 10:01 \x1b[01;34mreleases\x1b[0m\r\n\
-rw-r--r--    1 deploy   deploy        512 Dec 10 10:05 readme.md\r\n\
sftp> ";
        let cleaned = strip_ansi_and_cr(raw);
        let (prompt_start, _) = find_sftp_prompt_offset(&cleaned).unwrap();
        let body = extract_command_body_lines(&cleaned[..prompt_start], "ls -la");
        let entries = parse_sftp_ls_output(&body);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "releases");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].name, "readme.md");
        assert_eq!(entries[1].size, 512);
    }

    #[test]
    fn extract_ssh_error_prefers_diagnostic_over_connection_closed() {
        let perm_err = "\
Connected to 10.0.0.5.\r\n\
Permission denied (publickey,password).\r\n\
Connection closed\r\n";
        assert_eq!(
            extract_ssh_error_message(perm_err),
            "Permission denied (publickey,password)."
        );

        let host_key_err = "\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
Host key verification failed.\r\n\
Connection closed\r\n";
        assert_eq!(
            extract_ssh_error_message(host_key_err),
            "Host key verification failed."
        );
    }

    #[test]
    fn detect_password_and_sftp_prompts_in_streamed_pty_output() {
        assert!(detect_password_prompt("deploy@10.0.0.5's password: "));
        assert!(detect_password_prompt("Password:"));
        assert!(detect_password_prompt("Verification code: "));
        assert!(!detect_password_prompt("Connected to 10.0.0.5.\nsftp> "));

        assert!(find_sftp_prompt_offset("Connected to 10.0.0.5.\nsftp> ").is_some());
        assert!(find_sftp_prompt_offset("deploy@10.0.0.5's password: ").is_none());
    }
}
