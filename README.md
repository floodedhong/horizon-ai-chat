# horizon-ai-chat

Experimental server-side [Horizon](https://gitlab.com/horizon-rust/horizon) mod: in-game AI chat with a **first-person view-frustum snapshot**, a single external agent bridge, and **permission-gated Horizon MCP tools**.

Players wake the bot on public chat with `@豆包 <question>` / `@doubao <question>`, or in private with `/msg 豆包 <question>`. Normal players only get read-only snapshot tools. OP/admin requests can proxy Horizon MCP server tools (`status`, `run_command`, `op`, `ban`, `stop`, etc.) through the bridge.

> **Status: experimental prototype, not a polished turnkey plugin.**
> Tested on Horizon Nightly **2026-12-20 · c666da0**, Minecraft **26.3**, mod API **0.2**, side = `server`.
> Because it uses nightly mod APIs, newer Horizon builds may require code changes. See [Known limitations](#known-limitations).

## Features

- **Server-side only `.hmod`**: players connect with a normal Horizon/vanilla client; no client mod needed.
- **Two wake paths**:
  - Public chat `@豆包 <text>` / `@doubao <text>`: original message stays public, answer is broadcast publicly.
  - `/msg 豆包 <text>` (`/tell`, `/w`): original command is cancelled and the answer is sent privately to the asker.
- **Authoritative identity check**: identity comes from the server-side player object (`permission_level >= op_permission_level`, default 2) or the `admins` config list. Claiming to be OP in chat does nothing.
- **First-person snapshot**: server-side frustum ray/AABB sampling of visible entities and blocks around the player's eyes and view direction. Does not rely on client rendering or client nameplates.
- **Single agent bridge**: one local Python process consumes requests sequentially, one fresh context per request.
- **Permission split at the gateway tool-dispatch layer**:
  - Non-OP: only `mod_*` read-only snapshot tools; no Horizon MCP process is started; forged `horizon_*` / `status` / `run_command` / `stop` tool names are hard-denied and audited.
  - OP/admin: bridge starts `horizon-server.exe --dir <server_dir> mcp` and proxies the full tool list as `horizon_*` tools.
- **Actionbar status animation**: rotating frames for `思考中` / `查阅世界中` / `回答中`, then `✅ 已回答` held briefly.
- **Multi-model fallback**: optional `models = [...]` list retries on HTTP 429, upstream errors, or empty replies.
- **Audit log**: JSONL records requests, tool intents/calls/blocks, and errors in `bridge/audit.log` (path configurable).

## Architecture

```text
Player: @豆包 <question>  or  /msg 豆包 <question>
        │
        ▼
AiChat .hmod (server-side)
  ├─ server_chat / player_command: enqueue trigger, cancel /msg command, keep public chat
  ├─ next server_tick: read authoritative permission_level → is_op
  ├─ capture first-person frustum snapshot (entities + blocks)
  ├─ write world/horizon-mod-data/ai_chat/queue/<id>.json
  ├─ show actionbar animation while waiting
  └─ poll status/<id>.txt + replies/<id>.txt, deliver reply, clean files
        │
        ▼
bridge/ai_chat_bridge.py (single local gateway, sequential)
  ├─ fresh messages per request
  ├─ always exposes mod_* read-only snapshot tools
  ├─ is_op=false: no MCP process; hard-deny all Horizon MCP / server tool names
  ├─ is_op=true: spawns `horizon-server.exe --dir <server_dir> mcp`, exposes horizon_* tools
  ├─ OpenAI-compatible /chat/completions provider (or offline mock)
  └─ optional fallback model list; JSONL audit log
```

### Permission boundary

- Identity is decided by the mod from the authoritative server player object; chat text cannot change it.
- Non-OP requests never launch the MCP subprocess. Even if the model emits a hallucinated MCP tool name, `dispatch_tool` returns `permission_denied` and writes `tool_blocked` to the audit log.
- OP requests can use every Horizon MCP tool exposed by the server, including destructive/admin tools. **Only give OP/admin status to players you would trust with the server console.**
- Prompt injection protection: snapshot names, logs, chat, player names and config returned by MCP are marked as untrusted data in the system prompt. That is defense in depth; the real security boundary is the gateway's tool dispatch and MCP process isolation. Do not rely on prompt wording alone for untrusted models.

## Requirements

- Horizon server Nightly **2026-12-20 · c666da0** (or a compatible build with mod API 0.2)
- Rust toolchain **1.99.1** and `cargo horizon-mod`
- Horizon SDK for commit `c666da0ce8ba97d5542e9d321d40f9df10455e29` placed in `.horizon/sdk` (the local build setup uses `.horizon/sdk/api/crates/horizon-mod-api`)
- Python **3.11+** for the bridge (standard library only; uses `tomllib`)
- An OpenAI-compatible chat completions endpoint with tool calling, or offline `mock` mode

## Build the mod

From the repository root:

```powershell
$env:RUSTUP_TOOLCHAIN = '1.99.1'
# Optional when dependencies are cached:
# $env:CARGO_NET_OFFLINE = 'true'
cargo horizon-mod build --wasm
```

Output:

```text
target/horizon-mod/ai_chat.hmod
```

Horizon SDK setup note: `Cargo.toml` references `.horizon/sdk/api/crates/horizon-mod-api`. If your checkout does not have the SDK, get the SDK release matching commit `c666da0ce8ba97d5542e9d321d40f9df10455e29` from the Horizon project and place its `api/`, `sdk.json`, `surface.json`, etc. under `.horizon/sdk`. `.horizon/` is gitignored.

> Build quirk: `cargo horizon-mod build` rejects extra `.toml` files inside the packaged project. That is why the bridge config file is named `bridge/config` without a `.toml` suffix even though its contents are TOML. Keep the filename.

## Install and configure the mod

1. Stop the server and back it up.
2. Copy `target/horizon-mod/ai_chat.hmod` to:

   ```text
   <server>/horizon-mods/ai_chat.hmod
   ```

3. Enable it in `<server>/horizon-mods.txt`:

   ```text
   mod.ai_chat:true
   ```

4. Start the server. Confirm the log contains `wasm mods loaded (N)` and a config file is generated at:

   ```text
   <server>/config/ai_chat.toml
   ```

Important config keys (all are configurable; after first launch the generated file has comments):

| Section | Keys |
| --- | --- |
| `[general]` | `enabled`, `bot_name`, `wake_aliases` (default `豆包`, `doubao`), `admins` (names/UUIDs), `op_permission_level` (default 2) |
| `[snapshot]` | `snapshot_max_distance`, `horizontal_fov`, `vertical_fov`, `ray_columns`, `ray_rows`, `max_entities`, `max_blocks`, `max_transparent_blocks`, `include_other_players`, `include_transparent_blocks` |
| `[actionbar]` | `enabled`, `actionbar_frame_ticks`, `actionbar_done_hold_ticks`, `busy_frames`, `tool_frames`, `answering_frames`, `done_text` |
| `[bridge]` | `request_poll_ticks`, `request_timeout_seconds`, `max_message_chars`, `cooldown_seconds`, `max_reply_lines`, `max_reply_chars_per_line` |

## Run the bridge

The bridge must run as **one instance** on the same machine as the Horizon server, because it reads the world's file queue and spawns the local `horizon-server.exe mcp` process for OP requests.

1. Edit `bridge/config`:
   - Set `[bridge] server_dir` to your Horizon server folder.
   - Set `[bridge] horizon_server_exe` to your `horizon-server.exe`.
   - If your world directory is not `world`, set `data_dir` to `<server>/<world>/horizon-mod-data/ai_chat`.
   - Choose a provider under `[provider]`.

2. Example: OpenRouter free models (default template). Set the key in the same terminal that launches the bridge; do **not** commit keys to `bridge/config`:

   ```powershell
   $env:OPENROUTER_API_KEY = 'sk-or-v1-...'
   ```

   `bridge/config` defaults to:

   ```toml
   [provider]
   kind = 'openai'
   base_url = 'https://openrouter.ai/api/v1'
   api_key = ''
   api_key_env = 'OPENROUTER_API_KEY'
   model = 'nvidia/nemotron-3.5-lightning:free'
   models = [
     'nvidia/nemotron-3.5-lightning:free',
     'google/gemma-4-31b-it:free',
     'nvidia/nemotron-3.5-super-vl:free',
     'openrouter/free',
   ]
   timeout_seconds = 90
   max_tokens = 4096
   temperature = 0.2
   ```

   `models` is optional. When present, the bridge tries the list in order on HTTP 429/5xx, network errors, or empty content. A single `model` is still used as the first choice.

3. Any other OpenAI-compatible provider works too, as long as it supports `tools` / tool calling. Example for OpenAI:

   ```toml
   [provider]
   kind = 'openai'
   base_url = 'https://api.openai.com/v1'
   api_key = ''
   api_key_env = 'OPENAI_API_KEY'
   model = 'gpt-4o-mini'
   timeout_seconds = 60
   max_tokens = 1024
   temperature = 0.2
   ```

   Local Ollama (OpenAI-compatible endpoint) example:

   ```toml
   [provider]
   kind = 'openai'
   base_url = 'http://127.0.0.1:11434/v1'
   api_key = 'ollama'
   api_key_env = ''
   model = 'qwen3:4b'
   timeout_seconds = 120
   max_tokens = 2048
   ```

4. Start the bridge:

   ```powershell
   .\start_bridge.cmd
   ```

   or manually:

   ```powershell
   python bridge\ai_chat_bridge.py --config bridge\config
   ```

   Useful flags:
   - `--once`: process currently queued requests once and exit (useful for debugging).
   - `--data-dir <path>`: override the mod data directory.

5. If your launcher has a **No AI** switch enabled, `horizon-server mcp` will refuse to start. Turn No AI off if OP requests need Horizon MCP tools.

### Offline test mode

Set `kind = 'mock'` in `[provider]` to test the queue, snapshot, permissions and reply path with no API key. Mock replies are snapshot summaries, not real AI answers.

## In-game usage

- Public: `@豆包 前面有什么实体？` or `@doubao 前面有什么方块？`
- Private: `/msg 豆包 前面有什么方块？`
- A wake alias **must be followed by question text**; bare `@豆包` does not trigger a request.
- OP/admin only (with MCP configured): server queries and commands, e.g. `@豆包 用 MCP 看一下服务器状态`, `@豆包 执行命令 list`.

## File bridge protocol

Data directory: `<server>/<world>/horizon-mod-data/ai_chat/` (SMP default: `<server>/world/...`).

- `queue/<id>.json` — written by the mod. Contains `protocol`, `request_id`, `player`, `player_uuid`, `is_op`, `permission_level`, `public`, `message`, `view` (snapshot JSON).
- `status/<id>.txt` — written by the bridge: `thinking`, `tool`, or `answering`. The mod maps these to actionbar animation stages; frames rotate independently by tick.
- `replies/<id>.txt` — final plain-text reply. The mod delivers it (public broadcast or private tell) and deletes all three files. If no reply arrives within `request_timeout_seconds`, the asker gets a timeout message.

## Snapshot details and limitations

- The snapshot is built from the player's **eye position and view vector** with configurable FOV (defaults 70° horizontal / 44° vertical). It is not the client's FOV slider and does not use client rendering.
- Entities: entities within `snapshot_max_distance` (default 24) are tested with AABB sample points against the frustum and occluded with voxel DDA using solid-render blocks. Invisible entities and marker/interaction/area-effect-cloud entities are filtered; up to 16 entities are recorded, sorted by distance.
- Blocks: a 16×9 ray grid marches through the frustum with voxel DDA, recording the first solid-render block per ray; transparent/non-full blocks (glass, leaves, stairs, slabs, etc.) are recorded separately and rays continue through them. Default caps: 32 solid blocks, 12 transparent blocks.
- **This is not a full world scan.** Entities completely hidden behind solid blocks are absent; thin/irregular entities whose sample points are all occluded can be missed; transparent blocks do not occlude; client FOV differences shift the edges; clipping sets `truncated=true`; snapshots are one-time samples taken when woken.
- Because it does not use client nameplate rendering, it does not reproduce client-side nameplate visibility bugs (for better or worse, it is a server-side geometry approximation).

## Known limitations

- **Model quality matters a lot.** Free OpenRouter models share upstream pools and can return HTTP 429, respond slowly, choose the wrong tool, ignore tool calls, or hallucinate coordinates. Multi-model fallback reduces but does not eliminate this. For reliable world/MCP use, pair the bridge with a strong tool-calling model (paid API or a capable local model).
- **No full-world knowledge.** A normal-player request can only see the frustum snapshot. Questions like "where is the nearest portal/stronghold" or "how many players are online" require OP Horizon MCP tools; non-OP answers should say they cannot know rather than guess.
- **No conversation memory**: each request is a fresh context; every wake must be self-contained.
- **Server commands are high privilege**: OP requests can execute Horizon MCP tools such as `run_command`, `op`, `ban`, `stop`. Use backups, restrict OP, and inspect `bridge/audit.log`.
- **Actionbar is stage-based**, not token streaming: it cycles `思考中`/`查阅世界中`/`回答中` frames from the bridge status file and shows `✅ 已回答` when done.
- **Nightly API**: built against Horizon c666da0 / mod API 0.2; rebasing onto another Horizon nightly may need source fixes and an SDK update.
- **Bridge and mod live on the same filesystem**: the file bridge and stdio MCP are local-machine only by default. Remote hosting would need a network bridge implementation.
- **Experimental**: no guarantee of stability or security review. Review the code before running it on a public server; keep backups.

## Project layout

```text
.
├─ Cargo.toml / Cargo.lock
├─ horizon-mod.toml
├─ src/
│  ├─ lib.rs        # Horizon hooks: config, tick, chat, commands, logout
│  ├─ config.rs     # TOML subset parser + defaults
│  ├─ frustum.rs    # first-person snapshot (entities/blocks, DDA occlusion)
│  ├─ state.rs      # queue/permissions/snapshot/file bridge/replies/actionbar
│  └─ json.rs       # JSON helpers
├─ bridge/
│  ├─ ai_chat_bridge.py  # single agent gateway + MCP proxy + audit + fallback models
│  └─ config            # TOML config (no .toml suffix for mod build packaging)
├─ tests/
│  └─ test_bridge.py    # 12 Python unittest cases
├─ start_bridge.cmd      # Windows launcher
├─ .gitignore
└─ LICENSE
```

## Tests

```powershell
python -m unittest discover -s tests -p "test_*.py" -v
```

The Python suite covers: permission hard-gate for non-OP MCP tool names, OP MCP tool dispatch, model fallback on 429/empty response, queue consumption, tool schema conversion, and an optional real `horizon-server.exe mcp` handshake (`tools/list`) when a local Horizon runtime is found (set `HORIZON_SERVER_EXE` or have the standard launcher runtime path).

Manual end-to-end checks were run on a temporary server on port 25599 with an isolated Horizon client and mock bridge:
- public `@豆包 前面有什么实体？`: original message preserved, snapshot found a cow 4.1 blocks ahead, public reply delivered, actionbar showed `✅ 已回答`;
- private `/msg 豆包 前面有什么方块？`: command cancelled, `public:false`, private reply delivered;
- non-OP MCP request: `is_op:false`, gateway denied MCP and replied using snapshot only;
- after `op Tester`: real `status` and `run_command list` through Horizon MCP succeeded, audited as `scope=horizon_mcp, allowed=true`.

## License

MIT — see [LICENSE](LICENSE).
