use crate::config::Config;
use keyring::Entry;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const KEYRING_SERVICE: &str = "frostyterm";
const SUDO_ACCOUNT: &str = "sudo";
const SUDO_CACHE_TTL: Duration = Duration::from_secs(5);

static SUDO_EXISTS_CACHE: Mutex<Option<(bool, Instant)>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshHost {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identity_file: String,
    pub extra_args: String,
    pub has_saved_password: bool,
}

impl Default for SshHost {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            host: String::new(),
            port: 22,
            user: std::env::var("USER").unwrap_or_else(|_| "root".to_string()),
            identity_file: String::new(),
            extra_args: String::new(),
            has_saved_password: false,
        }
    }
}

impl SshHost {
    pub fn build_command(&self) -> String {
        let mut parts = vec!["ssh".to_string()];
        if self.port != 22 && self.port != 0 {
            parts.push("-p".to_string());
            parts.push(self.port.to_string());
        }
        if !self.identity_file.trim().is_empty() {
            parts.push("-i".to_string());
            parts.push(shell_quote_path(self.identity_file.trim()));
        }
        if !self.extra_args.trim().is_empty() {
            parts.push(self.extra_args.trim().to_string());
        }
        let target_raw = if self.user.trim().is_empty() {
            self.host.trim().to_string()
        } else {
            format!("{}@{}", self.user.trim(), self.host.trim())
        };
        parts.push(shell_quote_arg(&target_raw));
        parts.join(" ")
    }

    pub fn display_target(&self) -> String {
        if self.user.trim().is_empty() {
            self.host.clone()
        } else {
            format!("{}@{}", self.user, self.host)
        }
    }
}

fn shell_quote_arg(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-:".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn shell_quote_path(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("~/") {
        if !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
        {
            return s.to_string();
        }
        return format!("~/'{}'", rest.replace('\'', "'\\''"));
    }
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SshCatalog {
    pub hosts: Vec<SshHost>,
}

impl SshCatalog {
    pub fn path() -> PathBuf {
        Config::data_dir().join("ssh_hosts.toml")
    }

    pub fn load() -> Self {
        let path = Self::path();
        if !path.exists() {
            return Self::default();
        }
        match fs::read_to_string(&path) {
            Ok(raw) => toml::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating dir: {e}"))?;
        }
        let data = toml::to_string_pretty(self).map_err(|e| format!("TOML error: {e}"))?;
        fs::write(&path, data).map_err(|e| format!("Write failed: {e}"))
    }

    pub fn find_matching_host(&self, target_hint: &str) -> Option<&SshHost> {
        let hint = target_hint.trim().to_lowercase();
        if hint.is_empty() {
            return None;
        }
        let tokens: Vec<&str> = hint
            .split_whitespace()
            .map(|t| t.trim_matches(|c| matches!(c, '\'' | '"')))
            .collect();

        // Pass 1: exact string or exact token match for `user@host`, `host`, or `label`
        for h in &self.hosts {
            let host_lc = h.host.trim().to_lowercase();
            if host_lc.is_empty() {
                continue;
            }
            let user_lc = h.user.trim().to_lowercase();
            let user_host = if user_lc.is_empty() {
                host_lc.clone()
            } else {
                format!("{user_lc}@{host_lc}")
            };
            let label_lc = h.label.trim().to_lowercase();

            if hint == user_host || hint == host_lc || (!label_lc.is_empty() && hint == label_lc) {
                return Some(h);
            }
            if tokens.iter().any(|&tok| {
                tok == user_host || tok == host_lc || (!label_lc.is_empty() && tok == label_lc)
            }) {
                return Some(h);
            }
        }

        // Pass 2: if token is `someuser@host` (or `host:port`), match exact host portion
        for h in &self.hosts {
            let host_lc = h.host.trim().to_lowercase();
            if host_lc.is_empty() {
                continue;
            }
            let user_lc = h.user.trim().to_lowercase();
            for &tok in &tokens {
                if tok.starts_with('-') {
                    continue;
                }
                let (tok_user, tok_host_port) = match tok.split_once('@') {
                    Some((u, hp)) => (Some(u), hp),
                    None => (None, tok),
                };
                let tok_host = tok_host_port.split(':').next().unwrap_or(tok_host_port);
                if tok_host == host_lc
                    && (tok_user.is_none() || user_lc.is_empty() || tok_user == Some(user_lc.as_str()))
                {
                    return Some(h);
                }
            }
        }

        None
    }
}

pub fn keyring_available() -> bool {
    Entry::store_status().is_ok()
}

pub fn set_sudo_password(password: &str) -> Result<(), String> {
    let entry = Entry::new(KEYRING_SERVICE, SUDO_ACCOUNT).map_err(|e| format!("{e}"))?;
    entry.set_password(password).map_err(|e| format!("{e}"))?;
    *SUDO_EXISTS_CACHE.lock() = Some((!password.is_empty(), Instant::now()));
    Ok(())
}

pub fn get_sudo_password() -> Result<Zeroizing<String>, String> {
    let entry = Entry::new(KEYRING_SERVICE, SUDO_ACCOUNT).map_err(|e| format!("{e}"))?;
    entry
        .get_password()
        .map(Zeroizing::new)
        .map_err(|e| format!("{e}"))
}

pub fn has_sudo_password() -> bool {
    {
        let guard = SUDO_EXISTS_CACHE.lock();
        if let Some((known, ts)) = *guard
            && ts.elapsed() < SUDO_CACHE_TTL
        {
            return known;
        }
    }
    let has = Entry::new(KEYRING_SERVICE, SUDO_ACCOUNT)
        .and_then(|e| e.get_password())
        .map(|p| {
            let p = Zeroizing::new(p);
            !p.is_empty()
        })
        .unwrap_or(false);
    *SUDO_EXISTS_CACHE.lock() = Some((has, Instant::now()));
    has
}

pub fn delete_sudo_password() -> Result<(), String> {
    let entry = Entry::new(KEYRING_SERVICE, SUDO_ACCOUNT).map_err(|e| format!("{e}"))?;
    let res = match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("{e}")),
    };
    if res.is_ok() {
        *SUDO_EXISTS_CACHE.lock() = Some((false, Instant::now()));
    }
    res
}

fn ssh_account_key(host_id: &str) -> String {
    format!("ssh:{host_id}")
}

pub fn set_ssh_password(host_id: &str, password: &str) -> Result<(), String> {
    let entry =
        Entry::new(KEYRING_SERVICE, &ssh_account_key(host_id)).map_err(|e| format!("{e}"))?;
    entry.set_password(password).map_err(|e| format!("{e}"))
}

pub fn get_ssh_password(host_id: &str) -> Result<Zeroizing<String>, String> {
    let entry =
        Entry::new(KEYRING_SERVICE, &ssh_account_key(host_id)).map_err(|e| format!("{e}"))?;
    entry
        .get_password()
        .map(Zeroizing::new)
        .map_err(|e| format!("{e}"))
}

pub fn delete_ssh_password(host_id: &str) -> Result<(), String> {
    let entry =
        Entry::new(KEYRING_SERVICE, &ssh_account_key(host_id)).map_err(|e| format!("{e}"))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("{e}")),
    }
}

pub fn generate_host_id(label_or_host: &str) -> String {
    let slug: String = label_or_host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{}-{}", slug.trim_matches('-'), ts % 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_build_command_quotes_metacharacters() {
        let host = SshHost {
            id: "1".into(),
            label: "prod".into(),
            host: "10.0.0.5;id".into(),
            port: 22,
            user: "alice bob".into(),
            identity_file: "~/my keys/id_ed25519".into(),
            extra_args: String::new(),
            has_saved_password: false,
        };
        let cmd = host.build_command();
        assert!(cmd.contains("'alice bob@10.0.0.5;id'"));
        assert!(cmd.contains("~/'my keys/id_ed25519'"));
    }

    #[test]
    fn ssh_host_matching_avoids_prefix_collisions() {
        let cat = SshCatalog {
            hosts: vec![
                SshHost {
                    id: "h1".into(),
                    label: "gateway".into(),
                    host: "10.0.0.1".into(),
                    port: 22,
                    user: "ubuntu".into(),
                    identity_file: String::new(),
                    extra_args: String::new(),
                    has_saved_password: true,
                },
                SshHost {
                    id: "h2".into(),
                    label: "worker".into(),
                    host: "10.0.0.10".into(),
                    port: 22,
                    user: "ubuntu".into(),
                    identity_file: String::new(),
                    extra_args: String::new(),
                    has_saved_password: true,
                },
            ],
        };

        assert_eq!(cat.find_matching_host("ubuntu@10.0.0.10").unwrap().id, "h2");
        assert_eq!(cat.find_matching_host("ssh -p 2222 ubuntu@10.0.0.10").unwrap().id, "h2");
        assert!(cat.find_matching_host("ubuntu@10.0.0.19").is_none());
    }
}
