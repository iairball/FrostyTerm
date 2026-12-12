use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
#[cfg(target_os = "linux")]
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;
use std::sync::Mutex;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const PROC_CACHE_TTL: Duration = Duration::from_millis(500);

fn resolve_initial_shell_label(shell_pid: Option<u32>, fallback_name: &str) -> String {
    if let Some(pid) = shell_pid {
        #[cfg(target_os = "linux")]
        if let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) {
            let name = comm.trim().trim_start_matches('-');
            if !name.is_empty() {
                return name.to_string();
            }
        }
        #[cfg(target_os = "macos")]
        if let Ok(out) = Command::new("ps")
            .args(["-o", "comm=", "-p", &pid.to_string()])
            .output()
            && out.status.success()
        {
            let comm = String::from_utf8_lossy(&out.stdout);
            if let Some(base) = Path::new(comm.trim())
                .file_name()
                .and_then(|n| n.to_str())
            {
                let clean = base.trim_start_matches('-');
                if !clean.is_empty() {
                    return clean.to_string();
                }
            }
        }
    }
    fallback_name.trim_start_matches('-').to_string()
}

#[derive(Default)]
struct PtyProcCache {
    cmdline: Option<(Option<u32>, Instant, Option<String>)>,
    cwd: Option<(Option<u32>, Instant, Option<PathBuf>)>,
}

fn cache_entry_valid<T: Clone>(
    slot: &Option<(Option<u32>, Instant, Option<T>)>,
    fg_pgid: Option<u32>,
    now: Instant,
    ttl: Duration,
) -> Option<Option<T>> {
    let (cached_pgid, ts, val) = slot.as_ref()?;
    if *cached_pgid == fg_pgid && now.saturating_duration_since(*ts) < ttl {
        Some(val.clone())
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Bash,
    Zsh,
    Other,
}

impl ShellKind {
    fn from_name(name: &str) -> Self {
        let base = Path::new(name.trim())
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(name.trim())
            .trim_start_matches('-');
        match base {
            "bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            _ => ShellKind::Other,
        }
    }
}

pub enum PtyReaderEvent {
    Output(Vec<u8>),
    Closed,
}

pub struct PtyHandle {
    pub master: Box<dyn MasterPty + Send>,
    pub writer: Box<dyn Write + Send>,
    pub shell_pid: Option<u32>,
    cached_shell_label: String,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    proc_cache: Mutex<PtyProcCache>,
}

impl Drop for PtyHandle {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = child.kill();
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        // Reap off the UI thread so dropping a pane never blocks shutdown or tab close.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

impl PtyHandle {
    pub fn spawn(
        rows: u16,
        cols: u16,
        pixel_width: u16,
        pixel_height: u16,
        working_dir: Option<&Path>,
        tx: Sender<PtyReaderEvent>,
    ) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(2),
                cols: cols.max(2),
                pixel_width,
                pixel_height,
            })
            .map_err(|e| format!("Failed to open PTY: {e}"))?;

        let default_shell = if cfg!(target_os = "macos") {
            "/bin/zsh"
        } else {
            "/bin/bash"
        };
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| default_shell.to_string());
        let shell_name = Path::new(&shell)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(if cfg!(target_os = "macos") { "zsh" } else { "bash" })
            .to_string();

        let mut cmd = CommandBuilder::new(&shell);
        // Spawn an interactive shell (`$SHELL -i`) so rc files, aliases, and functions load automatically.
        cmd.arg("-i");

        if let Some(dir) = working_dir
            && dir.is_dir()
        {
            cmd.cwd(dir);
        } else if let Ok(home) = std::env::var("HOME") {
            cmd.cwd(home);
        }

        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "FrostyTerm");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to spawn shell '{shell} -i': {e}"))?;
        let shell_pid = child.process_id();
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("Failed cloning PTY reader: {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("Failed taking PTY writer: {e}"))?;

        std::thread::Builder::new()
            .name("frostyterm-pty-read".to_string())
            .spawn(move || {
                let mut buf = [0u8; 32 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            let _ = tx.send(PtyReaderEvent::Closed);
                            break;
                        }
                        Ok(n) => {
                            if tx.send(PtyReaderEvent::Output(buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed spawning reader thread: {e}"))?;

        let cached_shell_label = resolve_initial_shell_label(shell_pid, &shell_name);

        Ok(Self {
            master: pair.master,
            writer,
            shell_pid,
            cached_shell_label,
            child: Some(child),
            proc_cache: Mutex::new(PtyProcCache::default()),
        })
    }

    /// Returns the short executable name of the active shell (e.g. `"bash"`, `"zsh"`).
    pub fn shell_label(&self) -> String {
        self.cached_shell_label.clone()
    }

    pub fn shell_kind(&self) -> ShellKind {
        ShellKind::from_name(&self.shell_label())
    }

    pub fn shell_rc_reload(&self) -> Option<(&'static [u8], &'static str)> {
        match self.shell_kind() {
            ShellKind::Bash => Some((b"source ~/.bashrc\n", "~/.bashrc")),
            ShellKind::Zsh => Some((b"source ~/.zshrc\n", "~/.zshrc")),
            ShellKind::Other => None,
        }
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
    }

    pub fn resize(&self, rows: u16, cols: u16, pixel_width: u16, pixel_height: u16) {
        let _ = self.master.resize(PtySize {
            rows: rows.max(2),
            cols: cols.max(2),
            pixel_width,
            pixel_height,
        });
    }

    pub fn foreground_pgid(&self) -> Option<u32> {
        self.master
            .process_group_leader()
            .and_then(|p| u32::try_from(p).ok())
    }

    pub fn is_foreground_busy(&self) -> bool {
        match (self.shell_pid, self.foreground_pgid()) {
            (Some(sh), Some(fg)) => fg != sh,
            _ => false,
        }
    }

    pub fn is_echo_enabled(&self) -> bool {
        #[cfg(unix)]
        {
            if let Some(fd) = self.master.as_raw_fd() {
                unsafe {
                    let mut termios: libc::termios = std::mem::zeroed();
                    if libc::tcgetattr(fd, &mut termios) == 0 {
                        return (termios.c_lflag & libc::ECHO) != 0;
                    }
                }
            }
        }
        true
    }

    pub fn foreground_cmdline(&self) -> Option<String> {
        let fg_pgid = self.foreground_pgid();
        let now = Instant::now();
        if let Ok(guard) = self.proc_cache.lock()
            && let Some(hit) = cache_entry_valid(&guard.cmdline, fg_pgid, now, PROC_CACHE_TTL)
        {
            return hit;
        }
        let pid = fg_pgid.or(self.shell_pid)?;
        let res = read_proc_cmdline(pid);
        if let Ok(mut guard) = self.proc_cache.lock() {
            guard.cmdline = Some((fg_pgid, Instant::now(), res.clone()));
        }
        res
    }

    /// Returns true when the active foreground process (other than the login shell) is `ssh`.
    pub fn is_foreground_ssh(&self) -> bool {
        self.is_foreground_busy()
            && self
                .foreground_cmdline()
                .as_deref()
                .is_some_and(is_ssh_cmdline)
    }

    pub fn current_cwd(&self) -> Option<PathBuf> {
        let fg_pgid = self.foreground_pgid();
        let now = Instant::now();
        if let Ok(guard) = self.proc_cache.lock()
            && let Some(hit) = cache_entry_valid(&guard.cwd, fg_pgid, now, PROC_CACHE_TTL)
        {
            return hit;
        }

        let res = {
            #[cfg(target_os = "linux")]
            {
                fg_pgid
                    .and_then(|fg| fs::read_link(format!("/proc/{fg}/cwd")).ok())
                    .or_else(|| {
                        self.shell_pid
                            .and_then(|sh| fs::read_link(format!("/proc/{sh}/cwd")).ok())
                    })
            }
            #[cfg(target_os = "macos")]
            {
                fg_pgid
                    .and_then(read_macos_cwd)
                    .or_else(|| self.shell_pid.and_then(read_macos_cwd))
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            {
                None
            }
        };

        if let Ok(mut guard) = self.proc_cache.lock() {
            guard.cwd = Some((fg_pgid, Instant::now(), res.clone()));
        }
        res
    }
}

#[cfg(target_os = "linux")]
fn read_proc_cmdline(pid: u32) -> Option<String> {
    let bytes = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let parts: Vec<String> = bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

#[cfg(target_os = "macos")]
fn read_proc_cmdline(pid: u32) -> Option<String> {
    let out = Command::new("ps")
        .args(["-o", "args=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

#[cfg(target_os = "macos")]
fn read_macos_cwd(pid: u32) -> Option<PathBuf> {
    let out = Command::new("lsof")
        .args(["-a", "-d", "cwd", "-p", &pid.to_string(), "-Fn"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    for line in txt.lines() {
        if let Some(path) = line.strip_prefix('n') {
            let p = PathBuf::from(path.trim());
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read_proc_cmdline(_pid: u32) -> Option<String> {
    None
}

fn is_ssh_cmdline(cmdline: &str) -> bool {
    let Some(first_token) = cmdline.split_whitespace().next() else {
        return false;
    };
    std::path::Path::new(first_token)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("ssh"))
}

#[cfg(test)]
mod pty_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn drop_reaps_child_process() {
        let (tx, _rx) = mpsc::channel();
        let pty = PtyHandle::spawn(24, 80, 800, 600, None, tx).expect("spawn test pty");
        let pid = pty.shell_pid.expect("shell_pid should be present");
        drop(pty);

        // Background reaper should finish within a short window without leaving a zombie.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut reaped = false;
        while Instant::now() < deadline {
            #[cfg(target_os = "linux")]
            match fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(_) => {
                    reaped = true;
                    break;
                }
                Ok(_) => std::thread::sleep(Duration::from_millis(15)),
            }
            #[cfg(not(target_os = "linux"))]
            {
                let alive = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
                if !alive {
                    reaped = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        assert!(reaped, "PTY child pid {pid} was not reaped after Drop");
    }

    #[test]
    fn is_ssh_cmdline_matches_only_ssh_executable() {
        assert!(is_ssh_cmdline("ssh user@host"));
        assert!(is_ssh_cmdline("/usr/bin/ssh -p 2222 user@example.com"));
        assert!(is_ssh_cmdline("/opt/homebrew/bin/ssh prod-box"));
        assert!(is_ssh_cmdline("  ssh"));

        assert!(!is_ssh_cmdline(""));
        assert!(!is_ssh_cmdline("   "));
        assert!(!is_ssh_cmdline("vim /etc/ssh/sshd_config"));
        assert!(!is_ssh_cmdline("sshd -D"));
        assert!(!is_ssh_cmdline("sshfs user@host:/ /mnt/remote"));
        assert!(!is_ssh_cmdline("ssh-agent -s"));
        assert!(!is_ssh_cmdline("bash -l"));
    }

    #[test]
    fn proc_cache_hits_within_ttl_and_invalidates_on_pgid_change() {
        let ttl = Duration::from_millis(500);
        let t0 = Instant::now();
        let slot = Some((Some(100), t0, Some(PathBuf::from("/tmp/a"))));

        // Within TTL and same pgid -> cache hit
        assert_eq!(
            cache_entry_valid(&slot, Some(100), t0 + Duration::from_millis(100), ttl),
            Some(Some(PathBuf::from("/tmp/a")))
        );
        // Different pgid -> immediate invalidation
        assert_eq!(
            cache_entry_valid(&slot, Some(200), t0 + Duration::from_millis(50), ttl),
            None
        );
        // Expired TTL -> invalidated
        assert_eq!(
            cache_entry_valid(&slot, Some(100), t0 + Duration::from_millis(600), ttl),
            None
        );
    }
}
