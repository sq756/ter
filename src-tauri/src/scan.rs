//! Streaming inspection of terminal output: control sequences for the UI and AI-reply capture.
//! Both work on arbitrary chunk boundaries and cost one substring search on ordinary output.

use regex::{bytes, Regex};
use serde::Serialize;
use serde_json::Value;
use std::{borrow::Cow, fs, path::PathBuf, sync::LazyLock, time::Duration, time::Instant};

const PREFIX: &[u8] = b"[TER_";
const MAX_COMMAND: usize = 64 * 1024;

static ACTION: LazyLock<bytes::Regex> = LazyLock::new(|| {
    bytes::Regex::new(r#"^\[TER_ACTION:\s*(click|type)\((\d+)(?:,\s*"((?:[^"\\]|\\.)*)")?\)\]"#).unwrap()
});

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
pub enum Signal {
    Rpc(Value),
    Action { act: String, id: u32, text: String },
    Auth,
}

enum Parsed {
    Command(usize, Signal),
    Incomplete,
    Text,
}

fn parse(s: &[u8]) -> Parsed {
    if s.starts_with(b"[TER_AUTH]") {
        return Parsed::Command(10, Signal::Auth);
    }
    if let Some(body) = s.strip_prefix(b"[TER_RPC]") {
        let gap = body.len() - body.trim_ascii_start().len();
        if body[..gap].contains(&b'\n') {
            return Parsed::Text; // the JSON must start on the same line
        }
        let mut json = serde_json::Deserializer::from_slice(body).into_iter::<Value>();
        return match json.next() {
            Some(Ok(v)) if v.is_object() => Parsed::Command(9 + json.byte_offset(), Signal::Rpc(v)),
            Some(Err(e)) if e.is_eof() => Parsed::Incomplete,
            None => Parsed::Incomplete,
            _ => Parsed::Text,
        };
    }
    if let Some(m) = ACTION.captures(s) {
        let text = |i| m.get(i).map_or("".into(), |g| String::from_utf8_lossy(g.as_bytes()));
        let quoted = format!("\"{}\"", text(3));
        return Parsed::Command(
            m[0].len(),
            Signal::Action {
                act: text(1).into(),
                id: text(2).parse().unwrap_or(0),
                text: serde_json::from_str(&quoted).unwrap_or_else(|_| text(3).into()),
            },
        );
    }
    let tags: [&[u8]; 3] = [b"[TER_AUTH]", b"[TER_RPC]", b"[TER_ACTION:"];
    let possible = tags.iter().any(|t| t.starts_with(s)) || (s.starts_with(tags[2]) && !s.contains(&b'\n'));
    if possible { Parsed::Incomplete } else { Parsed::Text }
}

/// Removes `[TER_*]` commands from a byte stream and reports them.
#[derive(Default)]
pub struct Scanner {
    held: Vec<u8>,
}

impl Scanner {
    pub fn feed<'a>(&mut self, data: &'a [u8], mut on: impl FnMut(Signal)) -> Cow<'a, [u8]> {
        if self.held.is_empty() && find(data).is_none() {
            return Cow::Borrowed(data);
        }
        let mut input = std::mem::take(&mut self.held);
        input.extend_from_slice(data);
        let (mut out, mut rest) = (Vec::with_capacity(input.len()), &input[..]);
        while let Some(at) = find(rest) {
            out.extend_from_slice(&rest[..at]);
            rest = &rest[at..];
            match parse(rest) {
                Parsed::Command(len, signal) => {
                    on(signal);
                    rest = &rest[len..];
                }
                Parsed::Incomplete if rest.len() < MAX_COMMAND => {
                    self.held = rest.to_vec();
                    return Cow::Owned(out);
                }
                _ => {
                    out.push(rest[0]);
                    rest = &rest[1..];
                }
            }
        }
        out.extend_from_slice(rest);
        Cow::Owned(out)
    }

    /// How long held-back bytes may wait for the rest of a command before being shown as text.
    pub fn patience(&self) -> Option<Duration> {
        match self.held.len() {
            0 => None,
            n if n <= PREFIX.len() => Some(Duration::from_millis(15)),
            _ => Some(Duration::from_secs(1)),
        }
    }

    pub fn release(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }
}

/// Offset of the first `[TER_`, or of a partial one at the very end of the chunk.
fn find(s: &[u8]) -> Option<usize> {
    memchr::memmem::find(s, PREFIX).or_else(|| {
        let tail = s.len().saturating_sub(PREFIX.len() - 1);
        let at = tail + s[tail..].iter().position(|b| *b == b'[')?;
        let is_escape = at > 0 && s[at - 1] == 0x1b;
        (!is_escape && PREFIX.starts_with(&s[at..])).then_some(at)
    })
}

static OPENING: LazyLock<bytes::Regex> =
    LazyLock::new(|| bytes::Regex::new(r"(?i-u)(?:I will|Then, I'll|Finally, I'll)\s+(\w+)?").unwrap());
static PROMPT: LazyLock<bytes::Regex> = LazyLock::new(|| bytes::Regex::new(r"(?-u)(?:^|[\r\n])[^\r\n]*[$#%>] $").unwrap());
static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[PX^_][^\x1b]*\x1b\\|[()][A-Z0-9]|[@-Z\\-_=>])").unwrap()
});
static CHROME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^.*(?:[▀▄█▌▐░▒▓]{3,}|auto edit|Type your message|Connected to).*$\n?").unwrap()
});

/// Saves AI replies ("I will …" up to the next prompt) as Markdown, one file per reply.
pub struct Capture {
    tab: String,
    text: Option<Vec<u8>>,
    last: Instant,
}

impl Capture {
    const LIMIT: usize = 4 << 20;
    const IDLE: Duration = Duration::from_secs(10);

    pub fn new(tab: &str) -> Self {
        Self { tab: safe_name(tab), text: None, last: Instant::now() }
    }

    pub fn feed(&mut self, data: &[u8]) {
        if self.text.is_none() && OPENING.is_match(data) {
            self.text = Some(Vec::new());
        }
        let Some(text) = &mut self.text else { return };
        self.last = Instant::now();
        text.extend_from_slice(data);
        let tail = &text[text.len().saturating_sub(512)..];
        let plain = ANSI.replace_all(&String::from_utf8_lossy(tail), "").into_owned();
        if text.len() > Self::LIMIT || PROMPT.is_match(plain.as_bytes()) {
            self.finish();
        }
    }

    pub fn finish_if_idle(&mut self) {
        if self.last.elapsed() > Self::IDLE {
            self.finish();
        }
    }

    pub fn finish(&mut self) {
        let Some(raw) = self.text.take() else { return };
        let tab = self.tab.clone();
        std::thread::spawn(move || {
            let word = OPENING.captures(&raw).and_then(|m| m.get(1).map(|w| w.as_bytes().to_vec()));
            let word = word.map_or("AI_INTERACTION".into(), |w| String::from_utf8_lossy(&w).to_uppercase());
            let text = clean(&raw);
            if text.trim().is_empty() {
                return;
            }
            let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            for name in [format!("{stamp}_{tab}_{word}.md"), latest(&tab)] {
                if let Err(e) = fs::write(vault_dir().join(name), &text) {
                    log::warn!("AI archive not saved: {e}");
                }
            }
        });
    }
}

pub fn clean(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let text = ANSI.replace_all(&text, "");
    let text = CHROME.replace_all(&text, "");
    text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

fn latest(tab: &str) -> String {
    format!("{}_latest.md", safe_name(tab))
}

fn vault_dir() -> PathBuf {
    crate::ter_dir("archives")
}

pub fn vault_list() -> Vec<String> {
    let entries = fs::read_dir(vault_dir()).into_iter().flatten().flatten();
    let mut names: Vec<_> = entries.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.retain(|n| n.ends_with(".md") && !n.ends_with("_latest.md"));
    names.sort_unstable_by(|a, b| b.cmp(a));
    names
}

pub fn vault_read(name: &str) -> anyhow::Result<String> {
    anyhow::ensure!(!name.contains(['/', '\\']) && name.ends_with(".md"), "invalid archive name");
    Ok(fs::read_to_string(vault_dir().join(name))?)
}

pub fn vault_latest(tab: &str) -> anyhow::Result<String> {
    vault_read(&latest(tab)).map_err(|_| anyhow::anyhow!("No AI reply captured in this tab yet (replies start with \"I will …\")"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(chunks: &[&[u8]]) -> (String, Vec<Signal>) {
        let (mut s, mut out, mut signals) = (Scanner::default(), Vec::new(), Vec::new());
        for c in chunks {
            out.extend_from_slice(&s.feed(c, |x| signals.push(x)));
        }
        out.extend(s.release());
        (String::from_utf8(out).unwrap(), signals)
    }

    #[test]
    fn commands_survive_every_split_point() {
        let src = "a [x] \u{1b}[31m中文 [TER_RPC] {\"action\":\"chart\",\"data\":{\"cpu\":45}}|[TER_AUTH]|[TER_ACTION: type(3, \"a \\\"b\\\" ]\")] z".as_bytes();
        let want = vec![
            Signal::Rpc(json!({"action": "chart", "data": {"cpu": 45}})),
            Signal::Auth,
            Signal::Action { act: "type".into(), id: 3, text: "a \"b\" ]".into() },
        ];
        for i in 0..=src.len() {
            let (text, signals) = run(&[&src[..i], &src[i..]]);
            assert_eq!(text, "a [x] \u{1b}[31m中文 || z", "split at {i}");
            assert_eq!(signals, want, "split at {i}");
        }
        let bytes: Vec<&[u8]> = src.chunks(1).collect();
        assert_eq!(run(&bytes).1, want);
    }

    #[test]
    fn lookalikes_are_left_alone() {
        for s in ["[TER_RPC] not json", "[TER_RPC]\n{}", "[TER_FOO]", "[TER_ACTION: drop(1)]\n", "[[[", "[TER"] {
            assert_eq!(run(&[s.as_bytes()]), (s.to_string(), vec![]), "{s}");
        }
    }

    #[test]
    fn cleaning_keeps_unicode_and_drops_escapes() {
        assert_eq!(clean("\x1b[1;32mI will 修复，好吗？\x1b[0m\r\n▀▀▀▀ box\n\x1b]0;t\x07ok".as_bytes()), "I will 修复，好吗？\nok");
        assert!(vault_read("../secret.md").is_err());
    }
}
