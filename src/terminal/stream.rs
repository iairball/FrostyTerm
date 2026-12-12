const MAX_GFX_BUFFER: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc133Mark {
    PromptStart,
    PromptEnd,
    CommandStart,
    CommandFinished(Option<i32>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamChunk {
    TerminalBytes(Vec<u8>),
    KittyApc(String),
    SixelDcs(Vec<u8>),
    Osc7Cwd(String),
    Osc133(Osc133Mark),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessResult {
    pub chunks: Vec<StreamChunk>,
    pub pw_match: Option<PasswordPromptMatch>,
    pub saw_newline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordPromptMatch {
    Sudo,
    Ssh { hint: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParserState {
    Normal,
    Esc,
    KittyApc,
    KittyEsc,
    DcsHeader,
    DcsEsc,
    Sixel,
    SixelEsc,
    Osc,
    OscEsc,
}

pub struct PtyStreamPreprocessor {
    state: ParserState,
    buffer: Vec<u8>,
    plain_tail: String,
    ansi_skip: AnsiSkip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnsiSkip {
    None,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

impl Default for PtyStreamPreprocessor {
    fn default() -> Self {
        Self {
            state: ParserState::Normal,
            buffer: Vec::new(),
            plain_tail: String::new(),
            ansi_skip: AnsiSkip::None,
        }
    }
}

impl PtyStreamPreprocessor {
    pub fn process(&mut self, input: &[u8]) -> ProcessResult {
        let mut chunks: Vec<StreamChunk> = Vec::new();
        let mut normal_bytes: Vec<u8> = Vec::new();
        let mut saw_newline = false;

        let flush_normal = |chunks: &mut Vec<StreamChunk>, buf: &mut Vec<u8>| {
            if !buf.is_empty() {
                chunks.push(StreamChunk::TerminalBytes(std::mem::take(buf)));
            }
        };

        for &b in input {
            match self.state {
                ParserState::Normal => {
                    if b == 0x1b {
                        self.state = ParserState::Esc;
                    } else {
                        if b == b'\n' {
                            saw_newline = true;
                        }
                        normal_bytes.push(b);
                        self.push_plain_filter(b);
                    }
                }
                ParserState::Esc => match b {
                    b'_' => {
                        self.state = ParserState::KittyApc;
                        self.buffer.clear();
                    }
                    b'P' => {
                        self.state = ParserState::DcsHeader;
                        self.buffer.clear();
                        self.buffer.extend_from_slice(b"\x1bP");
                    }
                    b']' => {
                        normal_bytes.extend_from_slice(b"\x1b]");
                        self.state = ParserState::Osc;
                        self.buffer.clear();
                    }
                    _ => {
                        normal_bytes.push(0x1b);
                        normal_bytes.push(b);
                        self.push_plain_filter(0x1b);
                        self.push_plain_filter(b);
                        self.state = ParserState::Normal;
                    }
                },
                ParserState::KittyApc => {
                    if b == 0x1b {
                        self.state = ParserState::KittyEsc;
                    } else if b == 0x07 {
                        self.emit_kitty(&mut chunks, &mut normal_bytes, flush_normal);
                        self.state = ParserState::Normal;
                    } else {
                        self.buffer.push(b);
                        if self.buffer.len() >= MAX_GFX_BUFFER {
                            self.buffer.clear();
                            self.state = ParserState::Normal;
                        }
                    }
                }
                ParserState::KittyEsc => {
                    if b == b'\\' {
                        self.emit_kitty(&mut chunks, &mut normal_bytes, flush_normal);
                        self.state = ParserState::Normal;
                    } else {
                        self.buffer.push(0x1b);
                        self.buffer.push(b);
                        if self.buffer.len() >= MAX_GFX_BUFFER {
                            self.buffer.clear();
                            self.state = ParserState::Normal;
                        } else {
                            self.state = ParserState::KittyApc;
                        }
                    }
                }
                ParserState::DcsHeader => {
                    if b == b'q' {
                        let valid_sixel_params = self
                            .buffer
                            .get(2..)
                            .is_some_and(|p| p.iter().all(|c| c.is_ascii_digit() || *c == b';'));
                        self.buffer.push(b);
                        if valid_sixel_params {
                            self.state = ParserState::Sixel;
                        } else {
                            // Not a Sixel DCS header (e.g. DECRQSS / XTGETTCAP); forward raw bytes
                            normal_bytes.extend_from_slice(&self.buffer);
                            self.buffer.clear();
                            self.state = ParserState::Normal;
                        }
                    } else if b == 0x1b {
                        self.buffer.push(b);
                        self.state = ParserState::DcsEsc;
                    } else if !(b.is_ascii_digit() || b == b';') || self.buffer.len() > 256 {
                        self.buffer.push(b);
                        normal_bytes.extend_from_slice(&self.buffer);
                        self.buffer.clear();
                        self.state = ParserState::Normal;
                    } else {
                        self.buffer.push(b);
                    }
                }
                ParserState::DcsEsc => {
                    self.buffer.push(b);
                    if b == b'\\' {
                        normal_bytes.extend_from_slice(&self.buffer);
                        self.buffer.clear();
                        self.state = ParserState::Normal;
                    } else {
                        self.state = ParserState::DcsHeader;
                    }
                }
                ParserState::Sixel => {
                    if b == 0x1b {
                        self.state = ParserState::SixelEsc;
                    } else {
                        self.buffer.push(b);
                        if self.buffer.len() >= MAX_GFX_BUFFER {
                            self.buffer.clear();
                            self.state = ParserState::Normal;
                        }
                    }
                }
                ParserState::SixelEsc => {
                    if b == b'\\' {
                        self.buffer.extend_from_slice(b"\x1b\\");
                        flush_normal(&mut chunks, &mut normal_bytes);
                        chunks.push(StreamChunk::SixelDcs(std::mem::take(&mut self.buffer)));
                        self.state = ParserState::Normal;
                    } else {
                        self.buffer.push(0x1b);
                        self.buffer.push(b);
                        if self.buffer.len() >= MAX_GFX_BUFFER {
                            self.buffer.clear();
                            self.state = ParserState::Normal;
                        } else {
                            self.state = ParserState::Sixel;
                        }
                    }
                }
                ParserState::Osc => {
                    normal_bytes.push(b);
                    if b == 0x07 {
                        self.maybe_emit_osc(&mut chunks);
                        self.state = ParserState::Normal;
                    } else if b == 0x1b {
                        self.state = ParserState::OscEsc;
                    } else if self.buffer.len() < 4096 {
                        self.buffer.push(b);
                    }
                }
                ParserState::OscEsc => {
                    normal_bytes.push(b);
                    if b == b'\\' {
                        self.maybe_emit_osc(&mut chunks);
                        self.state = ParserState::Normal;
                    } else {
                        self.buffer.push(0x1b);
                        self.buffer.push(b);
                        self.state = ParserState::Osc;
                    }
                }
            }
        }

        flush_normal(&mut chunks, &mut normal_bytes);
        let pw_match = self.detect_password_prompt();
        ProcessResult {
            chunks,
            pw_match,
            saw_newline,
        }
    }

    pub fn clear_plain_tail(&mut self) {
        self.plain_tail.clear();
    }

    fn emit_kitty(
        &mut self,
        chunks: &mut Vec<StreamChunk>,
        normal_bytes: &mut Vec<u8>,
        flush_normal: impl Fn(&mut Vec<StreamChunk>, &mut Vec<u8>),
    ) {
        if self.buffer.starts_with(b"G") {
            flush_normal(chunks, normal_bytes);
            let body = String::from_utf8_lossy(&self.buffer[1..]).into_owned();
            chunks.push(StreamChunk::KittyApc(body));
            self.buffer.clear();
        } else {
            normal_bytes.extend_from_slice(b"\x1b_");
            normal_bytes.extend_from_slice(&self.buffer);
            normal_bytes.extend_from_slice(b"\x1b\\");
            self.buffer.clear();
        }
    }

    fn maybe_emit_osc(&mut self, chunks: &mut Vec<StreamChunk>) {
        let s = String::from_utf8_lossy(&self.buffer);
        if let Some(rest) = s.strip_prefix("7;") {
            // Format: file://hostname/path
            if let Some(after_scheme) = rest.strip_prefix("file://")
                && let Some(slash_idx) = after_scheme.find('/')
            {
                let path = percent_decode(&after_scheme[slash_idx..]);
                chunks.push(StreamChunk::Osc7Cwd(path));
            }
        } else if let Some(rest) = s.strip_prefix("133;") {
            let mut parts = rest.split(';');
            let kind = parts.next().unwrap_or("");
            match kind {
                "A" => chunks.push(StreamChunk::Osc133(Osc133Mark::PromptStart)),
                "B" => chunks.push(StreamChunk::Osc133(Osc133Mark::PromptEnd)),
                "C" => chunks.push(StreamChunk::Osc133(Osc133Mark::CommandStart)),
                "D" => {
                    let exit_code = parts
                        .next()
                        .filter(|p| !p.is_empty() && !p.contains('='))
                        .and_then(|p| p.parse::<i32>().ok());
                    chunks.push(StreamChunk::Osc133(Osc133Mark::CommandFinished(exit_code)));
                }
                _ => {}
            }
        }
        self.buffer.clear();
    }

    fn push_plain_filter(&mut self, b: u8) {
        match self.ansi_skip {
            AnsiSkip::None => {
                if b == 0x1b {
                    self.ansi_skip = AnsiSkip::Esc;
                } else if b == b'\n' || b == b'\r' {
                    self.plain_tail.push('\n');
                } else if b == 0x08 {
                    self.plain_tail.pop();
                } else if (0x20..0x7f).contains(&b) {
                    self.plain_tail.push(b as char);
                }
            }
            AnsiSkip::Esc => match b {
                b'[' => self.ansi_skip = AnsiSkip::Csi,
                b']' => self.ansi_skip = AnsiSkip::Osc,
                _ => self.ansi_skip = AnsiSkip::None,
            },
            AnsiSkip::Csi => {
                if (0x40..=0x7e).contains(&b) {
                    self.ansi_skip = AnsiSkip::None;
                }
            }
            AnsiSkip::Osc => {
                if b == 0x07 {
                    self.ansi_skip = AnsiSkip::None;
                } else if b == 0x1b {
                    self.ansi_skip = AnsiSkip::OscEsc;
                }
            }
            AnsiSkip::OscEsc => {
                if b == b'\\' {
                    self.ansi_skip = AnsiSkip::None;
                } else {
                    self.ansi_skip = AnsiSkip::Osc;
                }
            }
        }
        if self.plain_tail.len() > 512 {
            let mut cut = self.plain_tail.len().saturating_sub(256);
            while cut < self.plain_tail.len() && !self.plain_tail.is_char_boundary(cut) {
                cut += 1;
            }
            self.plain_tail.drain(..cut);
        }
    }

    fn detect_password_prompt(&self) -> Option<PasswordPromptMatch> {
        // Inspect only the current (final) line so completed lines ending in '\n' never re-trigger.
        let last_line = self.plain_tail.rsplit('\n').next().unwrap_or("").trim();
        if last_line.is_empty() {
            return None;
        }
        let lower = last_line.to_lowercase();
        if lower.starts_with("[sudo]") && lower.contains("password") && last_line.ends_with(':') {
            return Some(PasswordPromptMatch::Sudo);
        }
        if lower.ends_with("'s password:") {
            let prefix = last_line
                .rsplit_once('\'')
                .map(|(p, _)| p)
                .unwrap_or("")
                .trim();
            return Some(PasswordPromptMatch::Ssh {
                hint: prefix.to_string(),
            });
        }
        if lower == "password:" || lower.ends_with("password:") {
            // Let caller disambiguate sudo vs ssh using active foreground command
            return Some(PasswordPromptMatch::Ssh {
                hint: String::new(),
            });
        }
        None
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(val) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_kitty_and_sixel_across_chunks() {
        let mut pre = PtyStreamPreprocessor::default();
        let r1 = pre.process(b"hello \x1b_Ga=q,i=42;");
        assert_eq!(
            r1.chunks,
            vec![StreamChunk::TerminalBytes(b"hello ".to_vec())]
        );

        let r2 = pre.process(b"AAAA\x1b\\ world\x1bPq#0;2;100;0;0#0~-\x1b\\!");
        assert_eq!(
            r2.chunks,
            vec![
                StreamChunk::KittyApc("a=q,i=42;AAAA".to_string()),
                StreamChunk::TerminalBytes(b" world".to_vec()),
                StreamChunk::SixelDcs(b"\x1bPq#0;2;100;0;0#0~-\x1b\\".to_vec()),
                StreamChunk::TerminalBytes(b"!".to_vec()),
            ]
        );
    }

    #[test]
    fn passes_through_non_sixel_dcs_sequences() {
        let mut pre = PtyStreamPreprocessor::default();
        let decrqss = b"\x1bP$qm\x1b\\";
        let xtgettcap = b"\x1bP+q544e\x1b\\";
        let r1 = pre.process(decrqss);
        assert_eq!(
            r1.chunks,
            vec![StreamChunk::TerminalBytes(decrqss.to_vec())]
        );
        let r2 = pre.process(xtgettcap);
        assert_eq!(
            r2.chunks,
            vec![StreamChunk::TerminalBytes(xtgettcap.to_vec())]
        );

        // Parameterized Sixel DCS with digits and semicolons must still be captured as SixelDcs.
        let sixel = b"\x1bP0;1;0q#0~\x1b\\";
        let r3 = pre.process(sixel);
        assert_eq!(r3.chunks, vec![StreamChunk::SixelDcs(sixel.to_vec())]);
    }

    #[test]
    fn recovers_from_runaway_kitty_and_sixel_buffers() {
        let mut pre = PtyStreamPreprocessor::default();
        let mut junk = b"\x1b_G".to_vec();
        junk.resize(2 + MAX_GFX_BUFFER, b'A');
        junk.extend_from_slice(b"recovered");
        let r1 = pre.process(&junk);
        assert_eq!(
            r1.chunks,
            vec![StreamChunk::TerminalBytes(b"recovered".to_vec())]
        );

        let mut sixel_junk = b"\x1bPq".to_vec();
        sixel_junk.resize(MAX_GFX_BUFFER, b'#');
        sixel_junk.extend_from_slice(b"ok");
        let r2 = pre.process(&sixel_junk);
        assert_eq!(
            r2.chunks,
            vec![StreamChunk::TerminalBytes(b"ok".to_vec())]
        );
    }

    #[test]
    fn detects_sudo_and_ssh_password_prompts() {
        let mut pre = PtyStreamPreprocessor::default();
        let r1 = pre.process(b"[sudo] password for ayaan: ");
        assert_eq!(r1.pw_match, Some(PasswordPromptMatch::Sudo));
        assert!(!r1.saw_newline);

        // A trailing newline ends the prompt line so subsequent ticks don't false-trigger,
        // while a new retry line reports saw_newline + the fresh prompt match.
        let r_nl = pre.process(b"\n");
        assert!(r_nl.saw_newline);
        assert_eq!(r_nl.pw_match, None);

        let r_retry = pre.process(b"Sorry, try again.\n[sudo] password for ayaan: ");
        assert!(r_retry.saw_newline);
        assert_eq!(r_retry.pw_match, Some(PasswordPromptMatch::Sudo));

        pre.clear_plain_tail();
        let r2 = pre.process(b"\x1b[32mubuntu@10.0.0.5's password:\x1b[0m ");
        assert_eq!(
            r2.pw_match,
            Some(PasswordPromptMatch::Ssh {
                hint: "ubuntu@10.0.0.5".to_string()
            })
        );
    }

    #[test]
    fn plain_tail_truncation_respects_utf8_boundaries() {
        let mut pre = PtyStreamPreprocessor {
            plain_tail: "é".repeat(300), // 600 bytes of 2-byte UTF-8
            ..Default::default()
        };
        pre.push_plain_filter(b'x');
        assert!(pre.plain_tail.len() <= 260);
        assert!(pre.plain_tail.ends_with('x'));
    }

    #[test]
    fn parses_osc133_prompt_marks_and_exit_codes() {
        let mut pre = PtyStreamPreprocessor::default();
        let seq = concat!(
            "\x1b]133;A\x07user@host:~$ \x1b]133;B;aid=7\x1b\\",
            "ls /nope\r\n",
            "\x1b]133;C\x07err\r\n",
            "\x1b]133;D;2;err=1\x07",
            "\x1b]133;D\x1b\\",
        );
        let res = pre.process(seq.as_bytes());
        let marks: Vec<Osc133Mark> = res
            .chunks
            .into_iter()
            .filter_map(|c| match c {
                StreamChunk::Osc133(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(
            marks,
            vec![
                Osc133Mark::PromptStart,
                Osc133Mark::PromptEnd,
                Osc133Mark::CommandStart,
                Osc133Mark::CommandFinished(Some(2)),
                Osc133Mark::CommandFinished(None),
            ]
        );
    }
}

