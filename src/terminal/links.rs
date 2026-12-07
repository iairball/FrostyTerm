use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    File(PathBuf),
}

#[derive(Debug, Clone)]
pub struct DetectedLink {
    pub row_viewport: usize,
    pub start_col: usize,
    pub end_col_inclusive: usize,
    pub target: LinkTarget,
}

/// Scans a single displayed terminal line (chars indexed by column) for URLs or existing local file paths.
pub fn find_link_at(
    line_chars: &[char],
    row_viewport: usize,
    col: usize,
    cwd: Option<&Path>,
    osc8_uri: Option<&str>,
) -> Option<DetectedLink> {
    if let Some(uri) = osc8_uri {
        let target = if let Some(path) = uri.strip_prefix("file://") {
            let p = path.split_once('/').map(|(_, rest)| format!("/{rest}")).unwrap_or_else(|| path.to_string());
            LinkTarget::File(PathBuf::from(p))
        } else {
            LinkTarget::Url(uri.to_string())
        };
        return Some(DetectedLink {
            row_viewport,
            start_col: col,
            end_col_inclusive: col,
            target,
        });
    }

    if col >= line_chars.len() || line_chars[col].is_whitespace() {
        return None;
    }

    // Expand token around `col` delimited by whitespace or common surrounding quotes/brackets.
    let is_delim = |c: char| {
        c.is_whitespace()
            || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | '`')
    };

    if is_delim(line_chars[col]) {
        return None;
    }

    let mut start = col;
    while start > 0 && !is_delim(line_chars[start - 1]) {
        start -= 1;
    }
    let mut end = col;
    while end + 1 < line_chars.len() && !is_delim(line_chars[end + 1]) {
        end += 1;
    }

    // Trim trailing punctuation like '.', ',', ';', ':'
    while end > start && matches!(line_chars[end], '.' | ',' | ';' | ':') {
        end -= 1;
    }

    let token: String = line_chars[start..=end].iter().collect();
    if token.is_empty() {
        return None;
    }

    if token.starts_with("https://")
        || token.starts_with("http://")
        || token.starts_with("file://")
    {
        let target = if let Some(rest) = token.strip_prefix("file://") {
            let path = rest.split_once('/').map(|(_, p)| format!("/{p}")).unwrap_or_else(|| rest.to_string());
            LinkTarget::File(PathBuf::from(path))
        } else {
            LinkTarget::Url(token)
        };
        return Some(DetectedLink {
            row_viewport,
            start_col: start,
            end_col_inclusive: end,
            target,
        });
    }

    // Check file path (strip optional `:line` or `:line:col` suffix)
    let path_candidate = strip_line_col_suffix(&token);
    if let Some(resolved) = resolve_existing_path(path_candidate, cwd) {
        return Some(DetectedLink {
            row_viewport,
            start_col: start,
            end_col_inclusive: end,
            target: LinkTarget::File(resolved),
        });
    }

    None
}

fn strip_line_col_suffix(s: &str) -> &str {
    // Handles `src/main.rs:42` or `src/main.rs:42:10`
    if let Some((head, tail)) = s.rsplit_once(':')
        && !tail.is_empty()
        && tail.chars().all(|c| c.is_ascii_digit())
    {
        if let Some((head2, tail2)) = head.rsplit_once(':')
            && !tail2.is_empty()
            && tail2.chars().all(|c| c.is_ascii_digit())
        {
            return head2;
        }
        return head;
    }
    s
}

fn resolve_existing_path(candidate: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if candidate.len() < 2 {
        return None;
    }
    if let Some(stripped) = candidate.strip_prefix("~/") {
        let home = std::env::var("HOME").ok()?;
        let p = PathBuf::from(home).join(stripped);
        if p.exists() {
            return Some(p);
        }
        return None;
    }
    let p = Path::new(candidate);
    if p.is_absolute() {
        if p.exists() {
            return Some(p.to_path_buf());
        }
        return None;
    }
    // Only treat relative tokens containing '/' or '.' as potential file paths
    if (candidate.contains('/') || candidate.contains('.'))
        && let Some(base) = cwd
    {
        let joined = base.join(p);
        if joined.exists() {
            return Some(joined);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_http_url() {
        let line: Vec<char> = "Visit https://example.com/docs?q=1 today.".chars().collect();
        let found = find_link_at(&line, 2, 10, None, None).unwrap();
        assert_eq!(
            found.target,
            LinkTarget::Url("https://example.com/docs?q=1".to_string())
        );
        assert_eq!(found.start_col, 6);
        assert_eq!(found.end_col_inclusive, 33);
    }

    #[test]
    fn strips_line_and_col_suffix() {
        assert_eq!(strip_line_col_suffix("src/main.rs:42:9"), "src/main.rs");
        assert_eq!(strip_line_col_suffix("Cargo.toml:12"), "Cargo.toml");
    }
}

