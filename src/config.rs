//! AiChat configuration (TOML-subset, no external crates).

pub const CONFIG_FILE: &str = "ai_chat.toml";

#[derive(Clone, Debug)]
pub struct Config {
    // general
    pub enabled: bool,
    pub bot_name: String,
    pub wake_aliases: Vec<String>,
    pub admins: Vec<String>,
    pub op_permission_level: u8,

    // snapshot
    pub snapshot_max_distance: f64,
    pub horizontal_fov: f64,
    pub vertical_fov: f64,
    pub ray_columns: u32,
    pub ray_rows: u32,
    pub max_entities: usize,
    pub max_blocks: usize,
    pub max_transparent_blocks: usize,
    pub include_other_players: bool,
    pub include_transparent_blocks: bool,

    // actionbar
    pub actionbar_enabled: bool,
    pub actionbar_frame_ticks: u64,
    pub actionbar_done_hold_ticks: u64,
    pub busy_frames: Vec<String>,
    pub tool_frames: Vec<String>,
    pub answering_frames: Vec<String>,
    pub done_text: String,

    // bridge / queue
    pub request_poll_ticks: u64,
    pub request_timeout_seconds: u64,
    pub max_message_chars: usize,
    pub cooldown_seconds: u64,
    pub max_reply_lines: usize,
    pub max_reply_chars_per_line: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            bot_name: "豆包".to_string(),
            wake_aliases: vec!["豆包".to_string(), "doubao".to_string()],
            admins: Vec::new(),
            op_permission_level: 2,
            snapshot_max_distance: 24.0,
            horizontal_fov: 70.0,
            vertical_fov: 44.0,
            ray_columns: 16,
            ray_rows: 9,
            max_entities: 16,
            max_blocks: 32,
            max_transparent_blocks: 12,
            include_other_players: true,
            include_transparent_blocks: true,
            actionbar_enabled: true,
            actionbar_frame_ticks: 2,
            actionbar_done_hold_ticks: 60,
            busy_frames: vec![
                "思考中 /".into(),
                "思考中 —".into(),
                "思考中 \\".into(),
                "思考中 |".into(),
            ],
            tool_frames: vec![
                "查阅世界中 /".into(),
                "查阅世界中 —".into(),
                "查阅世界中 \\".into(),
                "查阅世界中 |".into(),
            ],
            answering_frames: vec![
                "回答中 /".into(),
                "回答中 —".into(),
                "回答中 \\".into(),
                "回答中 |".into(),
            ],
            done_text: "✅ 已回答".to_string(),
            request_poll_ticks: 2,
            request_timeout_seconds: 120,
            max_message_chars: 500,
            cooldown_seconds: 2,
            max_reply_lines: 6,
            max_reply_chars_per_line: 240,
        }
    }
}

impl Config {
    pub fn timeout_ticks(&self) -> u64 {
        self.request_timeout_seconds.saturating_mul(20)
    }

    pub fn cooldown_ticks(&self) -> u64 {
        self.cooldown_seconds.saturating_mul(20)
    }

    pub fn is_admin_name(&self, name: &str) -> bool {
        self.admins.iter().any(|a| a.eq_ignore_ascii_case(name))
    }
}

pub fn default_config_text() -> &'static str {
    r#"# AiChat - in-game AI chat bridge for Horizon
# File: config/ai_chat.toml

[general]
enabled = true
bot_name = "豆包"
# Public chat is triggered by @<alias>; private chat by /msg <alias> ... (/tell /w too).
wake_aliases = ["豆包", "doubao"]
# Extra players trusted to use Horizon MCP tools even without an OP permission level.
admins = []
# Vanilla permission level needed to be treated as an OP (2 = normal operator).
op_permission_level = 2

[snapshot]
# First-person view-frustum scan made when a player wakes the bot.
snapshot_max_distance = 24.0
horizontal_fov = 70.0
vertical_fov = 44.0
ray_columns = 16
ray_rows = 9
max_entities = 16
max_blocks = 32
max_transparent_blocks = 12
include_other_players = true
include_transparent_blocks = true

[actionbar]
enabled = true
# Advance animation frame every N server ticks (2 = 10 frames/second).
actionbar_frame_ticks = 2
# Keep "answered" on the action bar for this many ticks.
actionbar_done_hold_ticks = 60
busy_frames = ["思考中 /", "思考中 —", "思考中 \\", "思考中 |"]
tool_frames = ["查阅世界中 /", "查阅世界中 —", "查阅世界中 \\", "查阅世界中 |"]
answering_frames = ["回答中 /", "回答中 —", "回答中 \\", "回答中 |"]
done_text = "✅ 已回答"

[bridge]
# How often the mod polls for status/reply files, in ticks.
request_poll_ticks = 2
# Drop an in-flight request if the bridge has not answered in this many seconds.
request_timeout_seconds = 120
max_message_chars = 500
cooldown_seconds = 2
max_reply_lines = 6
max_reply_chars_per_line = 240
"#
}

pub fn parse(text: &str) -> Result<Config, String> {
    let mut cfg = Config::default();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "enabled" => cfg.enabled = parse_bool(value).ok_or_else(|| bad(key, value))?,
            "bot_name" => {
                let s = parse_string(value).ok_or_else(|| bad(key, value))?;
                cfg.bot_name = if s.trim().is_empty() { "豆包".into() } else { s };
            }
            "wake_aliases" => {
                cfg.wake_aliases = parse_string_array(value).ok_or_else(|| bad(key, value))?;
                cfg.wake_aliases.retain(|s| !s.trim().is_empty());
            }
            "admins" => {
                cfg.admins = parse_string_array(value).ok_or_else(|| bad(key, value))?;
                cfg.admins.retain(|s| !s.trim().is_empty());
            }
            "op_permission_level" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.op_permission_level = n.clamp(1, 4) as u8;
            }
            "snapshot_max_distance" => {
                let n = parse_f64(value).ok_or_else(|| bad(key, value))?;
                cfg.snapshot_max_distance = n.clamp(4.0, 64.0);
            }
            "horizontal_fov" => {
                let n = parse_f64(value).ok_or_else(|| bad(key, value))?;
                cfg.horizontal_fov = n.clamp(10.0, 170.0);
            }
            "vertical_fov" => {
                let n = parse_f64(value).ok_or_else(|| bad(key, value))?;
                cfg.vertical_fov = n.clamp(10.0, 170.0);
            }
            "ray_columns" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.ray_columns = n.clamp(1, 64) as u32;
            }
            "ray_rows" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.ray_rows = n.clamp(1, 64) as u32;
            }
            "max_entities" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.max_entities = n.clamp(1, 64) as usize;
            }
            "max_blocks" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.max_blocks = n.clamp(1, 128) as usize;
            }
            "max_transparent_blocks" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.max_transparent_blocks = n.clamp(0, 64) as usize;
            }
            "include_other_players" => {
                cfg.include_other_players = parse_bool(value).ok_or_else(|| bad(key, value))?
            }
            "include_transparent_blocks" => {
                cfg.include_transparent_blocks =
                    parse_bool(value).ok_or_else(|| bad(key, value))?
            }
            "actionbar_enabled" => {
                cfg.actionbar_enabled = parse_bool(value).ok_or_else(|| bad(key, value))?
            }
            "actionbar_frame_ticks" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.actionbar_frame_ticks = n.clamp(1, 20);
            }
            "actionbar_done_hold_ticks" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.actionbar_done_hold_ticks = n.min(1200);
            }
            "busy_frames" => {
                let a = parse_string_array(value).ok_or_else(|| bad(key, value))?;
                if !a.is_empty() {
                    cfg.busy_frames = a;
                }
            }
            "tool_frames" => {
                let a = parse_string_array(value).ok_or_else(|| bad(key, value))?;
                if !a.is_empty() {
                    cfg.tool_frames = a;
                }
            }
            "answering_frames" => {
                let a = parse_string_array(value).ok_or_else(|| bad(key, value))?;
                if !a.is_empty() {
                    cfg.answering_frames = a;
                }
            }
            "done_text" => {
                cfg.done_text = parse_string(value).ok_or_else(|| bad(key, value))?;
            }
            "request_poll_ticks" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.request_poll_ticks = n.clamp(1, 20);
            }
            "request_timeout_seconds" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.request_timeout_seconds = n.clamp(5, 900);
            }
            "max_message_chars" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.max_message_chars = n.clamp(1, 2000) as usize;
            }
            "cooldown_seconds" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.cooldown_seconds = n.min(300);
            }
            "max_reply_lines" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.max_reply_lines = n.clamp(1, 20) as usize;
            }
            "max_reply_chars_per_line" => {
                let n = parse_u64(value).ok_or_else(|| bad(key, value))?;
                cfg.max_reply_chars_per_line = n.clamp(32, 500) as usize;
            }
            _ => {}
        }
    }
    Ok(cfg)
}

fn bad(key: &str, value: &str) -> String {
    format!("invalid value for {key}: {value}")
}

fn strip_comment(raw: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (i, ch) in raw.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        } else if ch == '#' {
            return &raw[..i];
        }
    }
    raw
}

fn parse_bool(s: &str) -> Option<bool> {
    match s {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn parse_u64(s: &str) -> Option<u64> {
    s.parse::<u64>().ok()
}

fn parse_f64(s: &str) -> Option<f64> {
    let v = s.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

/// Parse one double-quoted string at the start, returning (value, rest).
fn parse_one_string(s: &str) -> Option<(String, &str)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1).peekable();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn parse_string(s: &str) -> Option<String> {
    let (out, rest) = parse_one_string(s.trim())?;
    rest.trim().is_empty().then_some(out)
}

fn parse_string_array(s: &str) -> Option<Vec<String>> {
    let mut rest = s.trim();
    if !rest.starts_with('[') || !rest.ends_with(']') {
        return None;
    }
    rest = rest[1..rest.len() - 1].trim();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (item, tail) = parse_one_string(rest)?;
        out.push(item);
        rest = tail.trim_start();
        if rest.is_empty() {
            break;
        }
        rest = rest.strip_prefix(',')?.trim_start();
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_text_roundtrip() {
        let cfg = parse(default_config_text()).unwrap();
        let d = Config::default();
        assert_eq!(cfg.enabled, d.enabled);
        assert_eq!(cfg.wake_aliases, d.wake_aliases);
        assert_eq!(cfg.busy_frames, d.busy_frames);
        assert_eq!(cfg.vertical_fov, d.vertical_fov);
        assert_eq!(cfg.timeout_ticks(), 2400);
    }

    #[test]
    fn parses_overrides() {
        let cfg = parse(
            r#"
[general]
enabled = false
admins = ["Steve", "Alex"]
wake_aliases = ["豆包", "bot#1"]
[snapshot]
horizontal_fov = 90.0
ray_columns = 999
[actionbar]
done_text = "done # ok"
"#,
        )
        .unwrap();
        assert!(!cfg.enabled);
        assert_eq!(cfg.admins, vec!["Steve", "Alex"]);
        assert_eq!(cfg.wake_aliases, vec!["豆包", "bot#1"]);
        assert_eq!(cfg.horizontal_fov, 90.0);
        assert_eq!(cfg.ray_columns, 64);
        assert_eq!(cfg.done_text, "done # ok");
    }

    #[test]
    fn rejects_bad_known_value() {
        assert!(parse("[general]\nenabled = maybe\n").is_err());
    }
}
