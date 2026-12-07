use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

pub enum PtyReaderEvent {
    Output(Vec<u8>),
    Closed,
}

pub struct PtyHandle {
    pub master: Box<dyn MasterPty + Send>,
    pub writer: Box<dyn Write + Send>,
    pub shell_pid: Option<u32>,
    shell_name: String,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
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

        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/bin/bash".to_string());
        let shell_name = Path::new(&shell)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("bash")
            .to_string();

        let mut cmd = CommandBuilder::new(&shell);
        // Spawn an interactive shell (`$SHELL -i`) so ~/.bashrc, aliases, and functions like `agy` load automatically.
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
        cmd.env("TERM_PROGRAM", "FrostTerm");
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
            .name("frostterm-pty-read".to_string())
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

        Ok(Self {
            master: pair.master,
            writer,
            shell_pid,
            shell_name,
            child: Some(child),
        })
    }

    pub fn is_bash_shell(&self) -> bool {
        if let Some(pid) = self.shell_pid
            && let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        {
            return comm.trim() == "bash";
        }
        self.shell_name == "bash"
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
        let pid = self.foreground_pgid().or(self.shell_pid)?;
        read_proc_cmdline(pid)
    }

    pub fn current_cwd(&self) -> Option<PathBuf> {
        if let Some(fg) = self.foreground_pgid()
            && let Ok(p) = fs::read_link(format!("/proc/{fg}/cwd"))
        {
            return Some(p);
        }
        let sh = self.shell_pid?;
        fs::read_link(format!("/proc/{sh}/cwd")).ok()
    }
}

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
            match fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(_) => {
                    reaped = true;
                    break;
                }
                Ok(stat) => {
                    let state = stat
                        .rsplit(')')
                        .next()
                        .and_then(|rest| rest.trim_start().chars().next());
                    if state != Some('Z') && state.is_some() {
                        // Process still terminating before waitpid completes
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
        }
        assert!(reaped, "PTY child pid {pid} was not reaped after Drop");
    }
}
