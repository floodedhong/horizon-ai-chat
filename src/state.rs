//! Runtime state: config, tick clock, trigger queue, file-bridge pending requests,
//! actionbar animation and reply delivery.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};

use mod_api::{
    ConfigPath, PlayerCommandEvent, PlayerRef, ServerChatEvent, ServerHost, Text,
};

use crate::config::{self, Config};
use crate::frustum;
use crate::json::{push_json_number, push_json_string};

static CONFIG: OnceLock<RwLock<Arc<Config>>> = OnceLock::new();
static CLOCK: AtomicU64 = AtomicU64::new(0);
static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);
static TRIGGERS: OnceLock<Mutex<VecDeque<Trigger>>> = OnceLock::new();
static PENDING: OnceLock<Mutex<HashMap<u128, Pending>>> = OnceLock::new();
static LAST_REQUEST: OnceLock<Mutex<HashMap<u128, u64>>> = OnceLock::new();

pub fn config() -> Arc<Config> {
    let lock = CONFIG.get_or_init(|| RwLock::new(Arc::new(Config::default())));
    match lock.read() {
        Ok(g) => g.clone(),
        Err(poison) => poison.into_inner().clone(),
    }
}

pub fn set_config(cfg: Config) {
    let lock = CONFIG.get_or_init(|| RwLock::new(Arc::new(Config::default())));
    match lock.write() {
        Ok(mut g) => *g = Arc::new(cfg),
        Err(poison) => *poison.into_inner() = Arc::new(cfg),
    }
}

pub fn apply_config_text(text: &str, _is_reload: bool) {
    if let Ok(cfg) = config::parse(text) {
        set_config(cfg);
    }
}

pub fn now_tick() -> u64 {
    CLOCK.load(Ordering::Relaxed)
}

pub fn advance_clock() -> u64 {
    CLOCK.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

fn triggers() -> MutexGuard<'static, VecDeque<Trigger>> {
    TRIGGERS
        .get_or_init(|| Mutex::new(VecDeque::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn pending_map() -> MutexGuard<'static, HashMap<u128, Pending>> {
    PENDING
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn last_request_map() -> MutexGuard<'static, HashMap<u128, u64>> {
    LAST_REQUEST
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

#[derive(Clone, Debug)]
struct Trigger {
    uuid: u128,
    name: String,
    message: String,
    public: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusKind {
    Thinking,
    Tool,
    Answering,
}

impl StatusKind {
    fn parse(line: &str) -> Self {
        let word = line.trim().split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        match word.as_str() {
            "tool" | "tool_call" | "tool_calls" | "calling_tool" => Self::Tool,
            "answering" | "answer" | "replying" | "streaming" => Self::Answering,
            _ => Self::Thinking,
        }
    }
}

struct Pending {
    id: String,
    public: bool,
    started_tick: u64,
    status: StatusKind,
    done_until: Option<u64>,
}

// ---------------------------------------------------------------------------
// Chat / command hook entry points (these only enqueue; all world access
// happens in server_tick where the full ServerHost is available).
// ---------------------------------------------------------------------------

pub fn on_server_chat(event: &mut ServerChatEvent<'_>) {
    let cfg = config();
    if !cfg.enabled {
        return;
    }
    let raw = event.raw_text.trim();
    let Some(message) = extract_public_wake(raw, &cfg.wake_aliases) else {
        return;
    };
    triggers().push_back(Trigger {
        uuid: event.player,
        name: event.username.to_string(),
        message: message.to_string(),
        public: true,
    });
}

pub fn on_player_command(event: &mut PlayerCommandEvent<'_>) -> bool {
    let cfg = config();
    if !cfg.enabled {
        return false;
    }
    let command = event.command.trim().trim_start_matches('/');
    let Some((cmd, rest)) = split_once_ws(command) else {
        return false;
    };
    let cmd = cmd.to_ascii_lowercase();
    if !matches!(
        cmd.as_str(),
        "msg" | "tell" | "w" | "minecraft:msg" | "minecraft:tell" | "minecraft:w"
    ) {
        return false;
    }
    let Some((target, message)) = split_once_ws(rest) else {
        return false;
    };
    let target = target.trim();
    if !matches_alias_exact(target, &cfg.wake_aliases) {
        return false;
    }
    let message = message.trim();
    if message.is_empty() {
        event.replies.push(Text::literal(format!(
            "[{}] 用法：/msg {} <问题>",
            cfg.bot_name, target
        )));
        event.cancelled = true;
        return true;
    }
    triggers().push_back(Trigger {
        uuid: event.player,
        name: event.name.to_string(),
        message: message.to_string(),
        public: false,
    });
    // Cancel the original /msg so the bot's target never receives it as a normal PM.
    event.cancelled = true;
    true
}

pub fn on_player_left(host: &mut dyn ServerHost, uuid: u128) {
    let removed = pending_map().remove(&uuid);
    if let Some(p) = removed {
        cleanup_files(host, &p.id);
    }
    if let Ok(mut last) = LAST_REQUEST.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        last.remove(&uuid);
    }
}

// ---------------------------------------------------------------------------
// Server tick: consume triggers, poll files, render actionbar, deliver replies.
// ---------------------------------------------------------------------------

pub fn on_server_tick(host: &mut dyn ServerHost) {
    let cfg = config();
    let now = now_tick();
    process_triggers(host, &cfg, now);
    poll_pending(host, &cfg, now);
}

fn process_triggers(host: &mut dyn ServerHost, cfg: &Config, now: u64) {
    let mut queued: Vec<Trigger> = Vec::new();
    {
        let mut q = triggers();
        while let Some(t) = q.pop_front() {
            queued.push(t);
        }
    }
    for trigger in queued {
        if !cfg.enabled {
            break;
        }
        let Some(player) = host.player(trigger.uuid) else {
            continue;
        };
        let player_name = player.name(host).unwrap_or(trigger.name);
        let message = trigger.message.trim();
        if message.is_empty() {
            let _ = player.tell(
                host,
                Text::literal(format!("[{}] 请在 {} 后面输入问题，例如 @{} 现在看到什么？", cfg.bot_name, cfg.bot_name, cfg.wake_aliases.first().map(String::as_str).unwrap_or("豆包"))),
            );
            continue;
        }
        let msg_chars = message.chars().count();
        if msg_chars > cfg.max_message_chars {
            let _ = player.tell(
                host,
                Text::literal(format!(
                    "[{}] 问题太长（{} 字，上限 {} 字），请精简后再问。",
                    cfg.bot_name, msg_chars, cfg.max_message_chars
                )),
            );
            continue;
        }

        // Busy check: a pending request that has not finished yet.
        {
            let mut pm = pending_map();
            if let Some(existing) = pm.get(&trigger.uuid) {
                if existing.done_until.is_none() {
                    drop(pm);
                    let _ = player.tell(
                        host,
                        Text::literal(format!("[{}] 上一个问题还在处理中，请稍等…", cfg.bot_name)),
                    );
                    continue;
                }
                // Previous answer is only showing the "done" animation; replace it.
                pm.remove(&trigger.uuid);
            }
        }
        // Cooldown.
        {
            let last = last_request_map();
            if let Some(prev) = last.get(&trigger.uuid) {
                if now.saturating_sub(*prev) < cfg.cooldown_ticks() {
                    drop(last);
                    let _ = player.tell(
                        host,
                        Text::literal(format!("[{}] 请求太频繁，请稍后再试。", cfg.bot_name)),
                    );
                    continue;
                }
            }
        }

        let permission_level = player.permission_level(host).unwrap_or(0);
        let uuid_text = uuid_hyphenated(trigger.uuid);
        let is_op = permission_level >= cfg.op_permission_level
            || cfg.is_admin_name(&player_name)
            || cfg.is_admin_name(&uuid_text)
            || cfg.is_admin_name(&format!("{:032x}", trigger.uuid));

        let snapshot = frustum::capture(host, player, trigger.uuid, cfg);
        let id = next_request_id(now);
        let request_json = build_request_json(
            &id,
            &player_name,
            &uuid_text,
            is_op,
            permission_level,
            trigger.public,
            message,
            &snapshot,
        );
        let queue_path = format!("queue/{id}.json");
        if let Err(err) = write_world_file(host, &queue_path, request_json.as_bytes()) {
            let _ = player.tell(
                host,
                Text::literal(format!("[{}] 写入 AI 请求失败：{}", cfg.bot_name, err)),
            );
            continue;
        }

        pending_map().insert(
            trigger.uuid,
            Pending {
                id,
                public: trigger.public,
                started_tick: now,
                status: StatusKind::Thinking,
                done_until: None,
            },
        );
        last_request_map().insert(trigger.uuid, now);
    }
}

fn poll_pending(host: &mut dyn ServerHost, cfg: &Config, now: u64) {
    let uuids: Vec<u128> = pending_map().keys().copied().collect();
    for uuid in uuids {
        let Some(player) = host.player(uuid) else {
            if let Some(p) = pending_map().remove(&uuid) {
                cleanup_files(host, &p.id);
            }
            continue;
        };

        let mut remove_after = false;
        let mut completed: Option<(String, bool, String)> = None;
        let mut timed_out = false;
        let mut actionbar_text: Option<String> = None;
        let mut clear_done = false;

        {
            let mut pm = pending_map();
            let Some(p) = pm.get_mut(&uuid) else {
                continue;
            };

            if let Some(done_until) = p.done_until {
                if now >= done_until {
                    clear_done = true;
                    remove_after = true;
                } else if cfg.actionbar_enabled && now % cfg.actionbar_frame_ticks.max(1) == 0 {
                    actionbar_text = Some(cfg.done_text.clone());
                }
            } else {
                // Poll reply / status files at the configured cadence.
                if now % cfg.request_poll_ticks.max(1) == 0 {
                    let reply_path = format!("replies/{}.txt", p.id);
                    if let Ok(bytes) = read_world_file(host, &reply_path) {
                        let raw = String::from_utf8_lossy(&bytes).to_string();
                        let lines = format_reply(&raw, cfg);
                        completed = Some((p.id.clone(), p.public, lines.join("\n")));
                        // If actionbar is disabled or hold is zero, finish now.
                        if !cfg.actionbar_enabled || cfg.actionbar_done_hold_ticks == 0 {
                            remove_after = true;
                        } else {
                            p.done_until = Some(now.saturating_add(cfg.actionbar_done_hold_ticks));
                            actionbar_text = Some(cfg.done_text.clone());
                        }
                        cleanup_files(host, &p.id);
                    } else if now.saturating_sub(p.started_tick) >= cfg.timeout_ticks() {
                        timed_out = true;
                        cleanup_files(host, &p.id);
                        remove_after = true;
                    } else {
                        let status_path = format!("status/{}.txt", p.id);
                        if let Ok(bytes) = read_world_file(host, &status_path) {
                            let raw = String::from_utf8_lossy(&bytes).to_string();
                            p.status = StatusKind::parse(raw.lines().next().unwrap_or(""));
                        }
                    }
                }

                if !timed_out && p.done_until.is_none() {
                    if cfg.actionbar_enabled && now % cfg.actionbar_frame_ticks.max(1) == 0 {
                        actionbar_text = Some(render_busy_frame(cfg, p.status, now));
                    }
                }
            }
        }

        if let Some((id, public, text)) = completed {
            let lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
            deliver_reply(host, player, public, &lines, cfg);
            let _ = id;
        }
        if timed_out {
            let _ = player.tell(
                host,
                Text::literal(format!(
                    "[{}] 响应超时（{} 秒），网关可能未运行，请稍后再试。",
                    cfg.bot_name, cfg.request_timeout_seconds
                )),
            );
        }
        if clear_done && cfg.actionbar_enabled {
            let _ = player.action_bar(host, Text::literal(""));
        } else if let Some(text) = actionbar_text {
            if cfg.actionbar_enabled {
                let _ = player.action_bar(host, Text::literal(text));
            }
        }
        if remove_after {
            pending_map().remove(&uuid);
        }
    }
}

fn render_busy_frame(cfg: &Config, status: StatusKind, now: u64) -> String {
    let frames = match status {
        StatusKind::Thinking => &cfg.busy_frames,
        StatusKind::Tool => &cfg.tool_frames,
        StatusKind::Answering => &cfg.answering_frames,
    };
    if frames.is_empty() {
        return "思考中…".to_string();
    }
    let step = (now / cfg.actionbar_frame_ticks.max(1)) as usize;
    frames[step % frames.len()].clone()
}

fn format_reply(raw: &str, cfg: &Config) -> Vec<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for line in normalized.split('\n') {
        let cleaned = clean_text(line);
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push(truncate_chars(trimmed, cfg.max_reply_chars_per_line));
        if out.len() >= cfg.max_reply_lines {
            break;
        }
    }
    if out.is_empty() {
        out.push("（AI 没有返回内容）".to_string());
    }
    out
}

fn clean_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut skip_section = false;
    for ch in input.chars() {
        if skip_section {
            skip_section = false;
            continue;
        }
        if ch == '§' {
            skip_section = true;
            continue;
        }
        if ch == '\t' {
            out.push(' ');
            continue;
        }
        if ch.is_control() {
            continue;
        }
        out.push(ch);
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn deliver_reply(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    public: bool,
    lines: &[String],
    cfg: &Config,
) {
    for line in lines {
        let text = format!("[{}] {}", cfg.bot_name, line);
        if public {
            let _ = host.messages().broadcast(Text::literal(text));
        } else {
            let _ = player.tell(host, Text::literal(text));
        }
    }
}

// ---------------------------------------------------------------------------
// File bridge helpers (world/horizon-mod-data/ai_chat/...)
// ---------------------------------------------------------------------------

fn data_path(rel: &str) -> Result<ConfigPath, String> {
    ConfigPath::new(rel).map_err(|e| e.to_string())
}

fn write_world_file(host: &mut dyn ServerHost, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let path = data_path(rel)?;
    host.world_data_files()
        .write(&path, bytes)
        .map_err(|e| e.to_string())
}

fn read_world_file(host: &mut dyn ServerHost, rel: &str) -> Result<Vec<u8>, String> {
    let path = data_path(rel)?;
    host.world_data_files()
        .read(&path)
        .map_err(|e| e.to_string())
}

fn delete_world_file(host: &mut dyn ServerHost, rel: &str) {
    if let Ok(path) = data_path(rel) {
        let _ = host.world_data_files().delete(&path);
    }
}

fn cleanup_files(host: &mut dyn ServerHost, id: &str) {
    delete_world_file(host, &format!("queue/{id}.json"));
    delete_world_file(host, &format!("status/{id}.txt"));
    delete_world_file(host, &format!("replies/{id}.txt"));
}

// ---------------------------------------------------------------------------
// Aliases / request JSON / ids
// ---------------------------------------------------------------------------

fn extract_public_wake<'a>(text: &'a str, aliases: &[String]) -> Option<&'a str> {
    let after_at = text.strip_prefix('@')?.trim_start();
    let mut best: Option<(&str, usize)> = None;
    for alias in aliases {
        if alias.is_empty() {
            continue;
        }
        if let Some(rest) = match_alias_with_rest(after_at, alias) {
            let len = alias.len();
            if best.map(|(_, l)| len > l).unwrap_or(true) {
                best = Some((rest, len));
            }
        }
    }
    let (rest, _) = best?;
    let rest = rest.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, ':' | '：' | ',' | '，' | '、' | '。')
    });
    Some(rest.trim())
}

/// Alias must be the whole string (used for the `/msg <target>` target).
fn matches_alias_exact(target: &str, aliases: &[String]) -> bool {
    aliases.iter().any(|alias| {
        !alias.is_empty()
            && target.len() == alias.len()
            && target.eq_ignore_ascii_case(alias)
    })
}

/// Match an alias at the start of `s`; ASCII aliases require a non-identifier
/// boundary so `@gpt123` does not trigger `gpt`.
fn match_alias_with_rest<'a>(s: &'a str, alias: &str) -> Option<&'a str> {
    let prefix = s.get(..alias.len())?;
    if !prefix.eq_ignore_ascii_case(alias) {
        return None;
    }
    let rest = &s[alias.len()..];
    if alias.is_ascii() {
        if let Some(next) = rest.chars().next() {
            if next.is_ascii_alphanumeric() || next == '_' {
                return None;
            }
        }
    }
    Some(rest)
}

fn split_once_ws(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    match s.find(char::is_whitespace) {
        Some(i) => Some((&s[..i], &s[i..])),
        None => Some((s, "")),
    }
}

fn next_request_id(now: u64) -> String {
    let n = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("r{:010}_{:04x}", now, (n & 0xffff) as u16)
}

fn uuid_hyphenated(uuid: u128) -> String {
    let b = uuid.to_be_bytes();
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn build_request_json(
    id: &str,
    player_name: &str,
    player_uuid: &str,
    is_op: bool,
    permission_level: u8,
    public: bool,
    message: &str,
    snapshot: &frustum::FrustumSnapshot,
) -> String {
    let mut out = String::with_capacity(1024);
    out.push_str("{\u005c"protocol\u005c":1,\u005c"request_id\u005c":");
    push_json_string(&mut out, id);
    out.push_str(",\u005c"player\u005c":");
    push_json_string(&mut out, player_name);
    out.push_str(",\u005c"player_uuid\u005c":");
    push_json_string(&mut out, player_uuid);
    out.push_str(",\u005c"is_op\u005c":");
    out.push_str(if is_op { "true" } else { "false" });
    out.push_str(",\u005c"permission_level\u005c":");
    let _ = write!(out, "{}", permission_level);
    out.push_str(",\u005c"public\u005c":");
    out.push_str(if public { "true" } else { "false" });
    out.push_str(",\u005c"message\u005c":");
    push_json_string(&mut out, message);
    out.push_str(",\u005c"view\u005c":");
    out.push_str(&snapshot.to_json());
    // Extra numeric mirror for potential gateway-side inspection.
    out.push_str(",\u005c"view_max_distance\u005c":");
    push_json_number(&mut out, snapshot.max_distance);
    out.push('}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aliases() -> Vec<String> {
        vec!["豆包".to_string(), "gpt".to_string()]
    }

    #[test]
    fn public_wake_parsing() {
        let a = aliases();
        assert_eq!(extract_public_wake("@豆包 你好", &a), Some("你好"));
        assert_eq!(extract_public_wake("@豆包你好", &a), Some("你好"));
        assert_eq!(extract_public_wake("@豆包：看前面", &a), Some("看前面"));
        assert_eq!(extract_public_wake("@GPT, hi", &a), Some("hi"));
        assert_eq!(extract_public_wake("@gpt123 hi", &a), None);
        assert_eq!(extract_public_wake("hi @豆包", &a), None);
        assert_eq!(extract_public_wake("@豆包", &a), Some(""));
    }

    #[test]
    fn private_command_parsing() {
        let a = aliases();
        assert!(matches_alias_exact("豆包", &a));
        assert!(matches_alias_exact("GPT", &a));
        assert!(!matches_alias_exact("豆包2", &a));
        assert_eq!(split_once_ws("msg 豆包 你好").unwrap().0, "msg");
        assert_eq!(split_once_ws("msg 豆包 你好").unwrap().1, " 豆包 你好");
    }

    #[test]
    fn reply_cleanup() {
        let cfg = Config::default();
        let lines = format_reply("§a第一行\r\n\r\n第二行\n第三行\n", &cfg);
        assert_eq!(lines, vec!["第一行", "第二行", "第三行"]);
        let long = "a".repeat(400);
        let lines = format_reply(&long, &cfg);
        assert_eq!(lines[0].chars().count(), cfg.max_reply_chars_per_line);
        assert!(lines[0].ends_with('…'));
        assert_eq!(format_reply("   \n ", &cfg), vec!["（AI 没有返回内容）"]);
    }

    #[test]
    fn busy_frames_cycle() {
        let cfg = Config::default();
        let f0 = render_busy_frame(&cfg, StatusKind::Thinking, 0);
        let f1 = render_busy_frame(&cfg, StatusKind::Thinking, 2);
        let f2 = render_busy_frame(&cfg, StatusKind::Thinking, 4);
        assert_eq!(f0, "思考中 /");
        assert_eq!(f1, "思考中 —");
        assert_eq!(f2, "思考中 \\");
    }

    #[test]
    fn request_json_shape() {
        let cfg = Config::default();
        let snap = frustum::FrustumSnapshot::unavailable(&cfg, "test");
        let json = build_request_json(
            "r1",
            "Steve",
            "00000000-0000-0000-0000-000000000001",
            true,
            2,
            true,
            "hi \"there\"\nline2",
            &snap,
        );
        assert!(json.contains("\"is_op\":true"));
        assert!(json.contains("\"permission_level\":2"));
        assert!(json.contains("\"message\":\"hi \\\"there\\\"\\nline2\""));
        assert!(json.contains("\"view\":{"));
    }
}
