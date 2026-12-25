# rust-winlinux — `win-agent-sandbox`

A production-grade, headless **Rust** daemon that runs Windows `.exe` applications
inside isolated Linux virtual displays and exposes deterministic observation and
action tools to AI agents through the **Model Context Protocol (MCP)**.

```text
AI agent ──stdio / HTTP──▶ win-agent-sandbox
                              │
                              ├── create_session ─▶ Xvfb :100 + openbox
                              │                     CoW WINEPREFIX (/opt/wine-base → /tmp/sessions/<uuid>)
                              │                     wine app.exe
                              ├── observe_screen ──▶ MIT-SHM GetImage ─▶ JPEG/PNG + BLAKE3 frame hash
                              ├── execute_action ──▶ XTEST mouse/keyboard ─▶ settle ─▶ screenshot
                              └── destroy_session ─▶ wineserver -k + SIGKILL process group + rm -rf prefix
```

---

## 1. Why this design

| Requirement | Implementation |
| --- | --- |
| Zero zombie processes | `PR_SET_PDEATHSIG(SIGKILL)` + per-session process groups + RAII guards |
| Fast session boot (< 500 ms) | `cp --reflink=auto -a` from a pre-warmed golden `WINEPREFIX` |
| Correct focus & dialogs | `openbox` inside every Xvfb, auto-maximise policy |
| Fast capture (< 5 ms) | `x11rb` MIT-SHM `ShmGetImage`, no external CLI tools |
| Deterministic input | `x11rb` XTEST on the session's own `DISPLAY` only |
| No wasted tokens | BLAKE3 frame-diff settle detection before every screenshot |
| Clean teardown | `wineserver -k` → `SIGKILL` process group → `rm -rf` prefix |
| Untrusted input isolation | Rootless container: `--network=none --cap-drop=ALL --memory=4g --cpus=2` |

---

## 2. Repository layout

```
├── Cargo.toml
├── Dockerfile                     # multi-stage build (rust:1.85 → debian:bookworm-slim)
├── configs/
│   ├── openbox/rc.xml             # auto-maximise, no animations, single desktop
│   └── win-agent-sandbox.toml.example
├── scripts/
│   ├── build-wine-base.sh         # one-time golden prefix pre-warm
│   └── entrypoint.sh
├── deploy/
│   ├── systemd/win-agent-sandbox.service
│   └── podman/run.sh
└── src/
    ├── main.rs                    # CLI, logging, signal handling, transport select
    ├── lib.rs
    ├── config.rs                  # TOML + env configuration
    ├── error.rs                   # thiserror error tree
    ├── logging.rs                 # tracing JSON subscriber
    ├── util/
    │   ├── locks.rs               # cross-process display allocation
    │   └── settle.rs              # frame-diff settle detection
    ├── sandbox/
    │   ├── display.rs             # Xvfb + window manager lifecycle (RAII)
    │   ├── wine.rs                # CoW WINEPREFIX + supervised wine process
    │   └── session.rs             # Session, SessionManager, TTL reaper
    ├── x11/
    │   ├── conn.rs                # RustConnection + SHM segment + GC
    │   ├── capture.rs             # ShmGetImage → RGBA → JPEG/PNG + hash
    │   ├── input.rs               # XTEST mouse/keyboard injection
    │   ├── keymap.rs              # keysym ↔ keycode/shift translation
    │   └── window.rs              # _NET_ACTIVE_WINDOW / _NET_WM_NAME
    └── mcp/
        ├── types.rs               # JSON-RPC 2.0 envelope
        ├── tools.rs               # tool schemas + action payload types
        ├── server.rs              # dispatcher + tool implementations
        └── transport.rs           # stdio and HTTP/SSE
```

---

## 3. Build

```bash
# Host
rustup default 1.85
cargo build --release

# Container
docker build -t win-agent-sandbox:latest .
```

Runtime system packages (Debian 12 / Ubuntu 24.04):

```bash
apt-get install -y wine64 xvfb openbox winetricks x11-utils \
    libgl1 libegl1 libgtk-3-0 fonts-liberation fonts-dejavu-core cabextract
```

Arch/CachyOS: `sudo pacman -S wine xorg-server-xvfb openbox winetricks xorg-xwininfo`.

---

## 4. Pre-warm the golden prefix (do this once)

A cold Wine prefix takes 10–15 s and pops up Mono/Gecko installer dialogs. Build
the golden prefix once, then let the daemon clone it per session:

```bash
sudo WINEPREFIX=/opt/wine-base scripts/build-wine-base.sh
```

This installs `corefonts`, `vcrun2022`, `dotnet48`, disables `winedbg`, and shuts
`wineserver` down cleanly. At runtime each session gets an isolated registry and
filesystem via `cp --reflink=auto -a`.

---

## 5. Run

```bash
# stdio (recommended)
./target/release/win-agent-sandbox --stdio

# HTTP/SSE
WIN_AGENT_STDIO=false WIN_AGENT_HTTP_BIND=0.0.0.0:8080 ./target/release/win-agent-sandbox

# With a config file
./target/release/win-agent-sandbox --config configs/win-agent-sandbox.toml.example
```

Rootless container:

```bash
./deploy/podman/run.sh
```

Systemd:

```bash
sudo cp deploy/systemd/win-agent-sandbox.service /etc/systemd/system/
sudo systemctl enable --now win-agent-sandbox
```

---

## 6. MCP interface

Protocol: JSON-RPC 2.0 over stdio (newline-delimited) or `POST /mcp`.

### `create_session`

```json
{
  "exe_path": "C:\\path\\to\\app.exe",
  "args": ["--flag"],
  "resolution": {"width": 1280, "height": 720, "depth": 24},
  "env_vars": {"MY_VAR": "value"},
  "cwd": "C:\\path\\to",
  "settle": true
}
```

Returns session metadata including the allocated `id` and display number.

### `observe_screen`

```json
{"session_id": "<id>", "format": "jpeg", "scale": 0.5, "settle": true}
```

Returns an MCP image content block (`base64` data + `image/jpeg` or `image/png`)
and a caption containing `size`, `frame hash` and the active window title.

### `execute_action`

```json
{
  "session_id": "<id>",
  "action": {"type": "mouse_click", "x": 640, "y": 360, "button": 1},
  "settle": true
}
```

Supported actions:

| `type` | Fields |
| --- | --- |
| `mouse_move` | `x`, `y` |
| `mouse_click` | `x`, `y`, `button` (1/2/3), `double` |
| `mouse_drag` | `x1`, `y1`, `x2`, `y2`, `button`, `steps` |
| `key_press` | `key` (e.g. `enter`, `escape`, `ctrl+s`, `F5`) |
| `type_text` | `text` (Unicode) |
| `wait_idle` | `timeout_ms` |

Returns a screenshot of the result (`screenshot_after`).

### `destroy_session` / `list_sessions` / `get_session_info`

```json
{"session_id": "<id>"}
```

`destroy_session` returns `{"cleaned_up": true}` after `wineserver -k`, process
group `SIGKILL`, Xvfb termination and prefix deletion.

### MCP handshake

```json
{"jsonrpc":"2.0","id":1,"method":"initialize"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"create_session","arguments":{...}}}
```

---

## 7. Production checklist

1. **Golden prefix** — pre-warm `/opt/wine-base` with `build-wine-base.sh`.
2. **Window manager** — always run `openbox` (or `fluxbox`) inside Xvfb.
3. **No orphaned wineserver** — `WineProcess::drop` runs `wineserver -k` then
   `SIGKILL`s the process group.
4. **Settle detection** — `observe_screen` / `execute_action` wait for two
   identical BLAKE3 frame hashes (default 100 ms poll, 2000 ms timeout).
5. **Hardened deployment** — rootless Podman/Docker with `--network=none`,
   `--cap-drop=ALL`, `--memory=4g`, `--cpus=2`, or the provided systemd unit.

### Operational notes

* **Display allocation** — `:100`–`:199` by default; coordinated across daemon
  processes with `/tmp/win-agent-sandbox/X<n>.lock` (stale-lock aware).
* **TTL reaper** — idle sessions are destroyed after `session_ttl_secs`
  (default 15 min) by a background task, preventing RAM exhaustion.
* **Concurrency cap** — `max_sessions` (default 8) rejects new sessions instead
  of overcommitting memory.
* **Logging** — structured JSON on stderr (`WIN_AGENT_LOG_LEVEL`, `RUST_LOG`).
* **Cleanup on crash** — `PR_SET_PDEATHSIG(SIGKILL)` kills Xvfb/wine if the
  daemon dies; systemd `Restart=on-failure` brings the daemon back.

---

## 8. Safety

Windows binaries driven by autonomous agents are untrusted. The daemon never
runs them on the host display, never grants them network access in the reference
deployment, and confines all child processes to their own process groups and
X11 displays. Treat `create_session` as the trust boundary.
