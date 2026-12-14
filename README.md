# AI Usage

[![CI](https://github.com/juan-silveira/ai-usage/actions/workflows/ci.yml/badge.svg)](https://github.com/juan-silveira/ai-usage/actions/workflows/ci.yml)

A system-tray monitor for Claude Code and OpenAI Codex on **Linux, Windows and macOS**. It shows:

- **Usage limits**: the same numbers as Claude Code's `/usage` — the 5-hour
  window, the weekly (or, on Codex Free, monthly) limit, per-model limits, and
  when each one resets.
- **Live sessions** from agent hooks and the native ChatGPT app on Linux and macOS. See whether
  each Claude Code or Codex session is working, done or **waiting for you** — with a desktop
  notification right away and a reminder every 2 minutes until you answer.

![System tray](docs/screenshots/tray.png)

<table>
  <tr>
    <td align="center"><img src="docs/screenshots/main.png" width="300" alt="Main window: sessions and limits" /><br /><sub>Sessions and limits</sub></td>
    <td align="center"><img src="docs/screenshots/settings-1.png" width="300" alt="Preferences: Claude and Codex connections" /><br /><sub>Connections</sub></td>
  </tr>
</table>

<p align="center"><img src="docs/screenshots/widget.png" alt="Floating widget" /><br /><sub>Floating widget (directly draggable, always on top)</sub></p>


It needs no password or account of its own: it reads credentials stored by
the official CLIs. Usage checks are **read-only** and never refresh or rewrite
tokens. Codex sign-ins use separate profiles managed through Connections.

## Languages

The interface is available in 15 languages — English, Português (Brasil),
Español, Français, Deutsch, Italiano, Русский, Polski, Türkçe, 简体中文, 日本語,
한국어, हिन्दी, Bahasa Indonesia and Tiếng Việt. It follows the system language
or the one chosen in Preferences → General.

Translations live in [`crates/core/locales/`](crates/core/locales), one JSON
file per language, with `en.json` as the reference. A test checks that every
locale has every key and the same `{placeholders}`, so adding a language is
one file plus one line in `crates/core/src/i18n.rs`.

## Install

Download the installer for your system from
[Releases](https://github.com/juan-silveira/ai-usage/releases):
`.deb`/`.rpm`/`.AppImage` (Linux), `.msi`/`-setup.exe` (Windows) or `.dmg`
(macOS — `aarch64` for Apple Silicon, `x64` for Intel). On Windows the
installer isn't signed: "More info" → "Run anyway".

### macOS

The app is signed ad hoc, not with an Apple Developer ID, so the first launch
needs one extra step:

1. Open the `.dmg` and drag **AI Usage** to **Applications**.
2. Open it. macOS says it can't verify the developer — click **Done**.
3. Go to **System Settings → Privacy & Security**, scroll down and click
   **Open Anyway** next to "AI Usage was blocked", then confirm.

Or, in Terminal: `xattr -dr com.apple.quarantine "/Applications/AI Usage.app"`.

If macOS instead says the app **"is damaged and can't be opened"**, you have
a version before 0.3.5 (unsigned bundle): update, or run the `xattr` command
above.

When the app first reads Claude Code's sign-in from the Keychain, macOS asks
for permission: choose **Always Allow** — with "Allow" it asks again on every
check.

AI Usage lives in the menu bar (no Dock icon).

On **Linux Mint / Cinnamon, use the `.deb`**: the usage text in the panel
comes from the system's libxapp, which the AppImage can't load (it bundles an
older GLib), so the AppImage shows only the icon there.

## Features

### System tray

One item per provider, like a weather applet: logo + usage (e.g. `✳ 7/17%`).
In the preferences you choose the number (highest usage, 5h session,
session + weekly, or just the app icon), whether to show when the window ends
(time left or time of day) and, per provider, whether to show the item, the
logo and a custom name. When a session is waiting for you the item gets `⚠1`.

Left-click toggles the window; right-click opens the menu (refresh now,
quit). Closing the window keeps the app in the tray.

On Cinnamon (Linux Mint) the app uses the native XApp status icon (through
libxapp), because `xapp-sn-watcher` drops the text of AppIndicator icons —
with the `.deb` install; inside the AppImage, libxapp can't load against the
bundled GLib and only the icon is shown. On
macOS the text is shown next to the icon; Windows trays only show the icon and
a tooltip.

### Connections

Preferences → Connections shows each provider's status (connected + plan,
sign-in expired, not connected) with:

- **Connect / Reconnect**: runs the CLI's official sign-in (`claude auth
  login`, `codex login`), which opens the browser; if it doesn't, the app
  shows the link and a field to paste the code if the CLI asks for one.
  Without the CLI installed, it shows the install command. The CLIs are found
  even outside the desktop's PATH (asdf, nvm, volta, global npm).
- **Disconnect**: runs `claude auth logout` / `codex logout` after a
  confirmation. Claude shares the CLI's credentials, so it also signs out in
  the terminal. Codex disconnects only the selected usage profile.
  Disconnect keeps the profile, its name and its display preferences.
- **Remove account** is available for additional profiles, even after
  disconnecting. Confirm the displayed profile name to remove its local login,
  AI Usage hooks, preferences and widget entry. Your online account and chats
  are preserved. The original Claude and Codex profiles can only be disconnected.
- **Codex percentage** in General defaults to **Remaining** for all Codex
  accounts. Select **Used** to display consumption instead. The widget, usage
  cards and menu bar follow this setting. Peak still selects the most used
  window. Alerts, warning colors and the local API always use consumption.
- **All Codex profiles**, including Codex 1, use independent logins under the
  app's `codex-accounts` directory. Existing saved accounts and custom names
  are preserved. Sign in to each new account once through Connections;
  switching accounts in Codex does not change the widget’s saved accounts.
  Versions that followed the active Codex login for Codex 1 require connecting
  that profile once after updating. Live session and question detection still
  follows the active Codex sessions.
- A new installation starts with one unnamed profile for each provider.
  Use **Add Claude / Add Codex** as often as needed. Edit **Name** under
  **Connections** even if the profile is hidden in the menu bar. Each profile has
  its own sign-in, usage and live-session settings. Use **Copy** next to
  **Terminal command** to launch that profile outside the app.
- Connected profiles appear in the floating widget by default with their
  custom name or a numbered provider icon. You can choose which profiles to
  display under **Widget**. Scroll to see more accounts in long lists.
- **Live sessions**: installs or removes the hooks. They call the app's own
  executable (`ai-usage-app hook claude`), so the `ai-usage` CLI isn't needed.
  On Linux and macOS, open local Codex chats in the ChatGPT app appear automatically under
  their matching Codex profile. Hooks also report blocking questions and permission requests.

### Alerts

Usage levels, separate for the 5-hour session and the weekly/monthly window
(e.g. session `80, 95`, weekly `90`): each level notifies once per window,
with its own sound, and sets the colours — green below the first level,
yellow from it and red only at 100%.

In **Alerts**, choose a separate sound for questions, permission requests,
main task completions, Codex subagent completions and usage levels. Each
has a switch and five tones to preview, with a shared volume. Codex subagent
completions are silent by default. This leaves notifications and the local
API unchanged. Sessions without a parent or subagent marker use the main
completion setting. For questions only, enable just the first switch.

**Focus mode** mutes notifications and sounds for 30 minutes, 1 or 2 hours,
until tomorrow morning or until you turn it off — from the preferences or the
tray menu ("Mute alerts for 1 hour"). While it's on, the tray shows 🔕 and the
window a banner to undo it. Alerts that happen meanwhile are dropped, not
queued.

### Floating widget

An optional transparent window that stays on top. Drag anywhere on it to
move it; the position saves automatically relative to that monitor.
If a monitor is disconnected, the widget returns to an available screen.
The position follows its monitor when the screen arrangement or scale changes.
The widget also uses the custom provider names from the tray preferences.
Use **Bring to main screen** in preferences to recover it at any time.
You can pick which providers it shows, the
background colour and opacity (the text follows the colour's brightness), and
whether sessions appear as a summary ("2 working"), one per line (project,
state and time, most urgent first) or not at all.

This customized `-widget` build disables official in-place updates to keep its
local changes. Integrate future upstream changes in the source and rebuild
instead of replacing it with an official release.

### Local API

Optional (Preferences → Local API, off by default), read-only, on
`127.0.0.1` only — for scripts, status bars (polybar, waybar, SwiftBar…),
Raycast, Stream Deck or a small display:

```sh
curl http://127.0.0.1:47821/v1/status      # usage + sessions + focus mode
curl http://127.0.0.1:47821/v1/usage       # same JSON as `ai-usage --json`
curl http://127.0.0.1:47821/v1/sessions
curl -N http://127.0.0.1:47821/v1/events   # Server-Sent Events
```

`/v1/events` sends the current state on connect and then every change, so a
client never needs to poll. Requests whose `Host` isn't a loopback name are
refused, so web pages can't reach it through DNS rebinding.

When a Codex question with choices becomes pending, the stream sends
`event: codex_question` with `provider`, `session_id`, `project`, `request_id` and
`requested_at`. Use `(provider, session_id, request_id)` to deduplicate actions. The
`sessions` snapshot also includes `pending_questions` while a request is
open, so a reconnect can recover the current state. The question text,
options and answers stay out of the API.

Enable live sessions for Codex under **Preferences → Connections**.
The app tracks blocking questions through the Codex tool hooks and accepted
async questions through recent local Codex session logs. An async question
stays pending until its reply arrives, you dismiss it in AI Usage, or it
expires after 12 hours.

#### Turn on a lamp with Alexa or Home Assistant

If the plug already appears in Alexa, keep it paired there. Enable
[Voice Monkey](https://voicemonkey.io/docs/getting-started/enable-skill), create
a [Routine Trigger](https://voicemonkey.io/docs/getting-started/add-device#add-a-routine-trigger),
and set up an Alexa routine whose action turns on the plug. Then create a
[Voice Monkey inbound webhook](https://voicemonkey.io/docs/webhooks) that runs
that trigger and copy its URL.

With Home Assistant, create an automation with a **Webhook** trigger (POST,
local only) and a **Switch: Turn on** action for the plug.

Keep the webhook URL private. On the Mac, run the following from this
checkout. In zsh, the first line prompts for the URL without echoing it.

```sh
read -rs 'lamp_url?URL do webhook: '
AI_USAGE_LAMP_WEBHOOK="$lamp_url" python3 integrations/codex-lamp.py
unset lamp_url
```

Use `python3 integrations/codex-lamp.py --dry-run` to check question detection
before connecting the lamp. Leave the listener running while you want the
automation active. A question already open when the listener connects also
turns on the lamp. The listener sends an empty POST to the configured webhook.

For a one-time test, run `python3 integrations/codex-lamp.py --once`.
It prompts privately for the webhook URL if needed and waits up to three
minutes for a new question. Existing pending questions are ignored.
`--once --dry-run` tests detection without a webhook.

To start the bridge automatically when you sign in to macOS, run
`python3 integrations/install-codex-lamp.py` once and paste the Voice Monkey
webhook at the hidden prompt. The bridge runs as a per-user launch agent.
Keep the AI Usage local API enabled and AI Usage set to start at login.
The routine only turns the plug on.

### Updates

The app checks GitHub releases at startup and every 12 hours and announces
new versions (banner + notification). **Install and restart** downloads the
signed update, verifies it and relaunches — on Windows, macOS and the Linux
AppImage. `.deb`/`.rpm` installs open the download page instead.

### Everything else

- Live sessions can be removed from the list with the × that appears on
  hover — for one stuck as "working" after its agent was closed (otherwise
  it goes away after 12 hours without events).
- Starts with the system (on by default on the first run, straight to the
  tray), with a light/dark/follow-the-system theme for the window and widget.
- The usage endpoints are rate limited: limits are checked every 5 minutes by
  default (configurable). On HTTP 429 the app honours `Retry-After` (1–30 min,
  with exponential backoff) and keeps showing the last data, marked as stale.
  The state is cached on disk and shared by the app and the CLI, so restarting
  the app doesn't cause extra requests.

## Providers

| Provider | Credentials read | Endpoint |
|---|---|---|
| Claude | `~/.claude/.credentials.json` (or `$CLAUDE_CONFIG_DIR`); on macOS, Keychain `Claude Code-credentials` | `GET api.anthropic.com/api/oauth/usage` |
| Codex | Independent `codex-accounts/<profile-id>/auth.json` under the AI Usage state directory | `GET chatgpt.com/backend-api/wham/usage` |

The endpoints are internal and may change. Usage windows are classified by
their length. Codex Free has a 30-day window, and Plus and Pro have 5-hour
and weekly windows. Additional desktop profiles use separate directories
under the app's local state directory. The standalone CLI checks the primary
Claude and Codex profiles.

## Sessions

The widget summary counts sessions that are working, need attention, or have
finished a turn. The list shows the project first, followed by the chat title
for native ChatGPT chats when available.

On Linux and macOS, AI Usage reads the local rollouts held open by the ChatGPT app server,
including chats resumed from the editor or terminal. Turn events and accepted
async questions are read locally. For blocking questions and permission requests,
enable Codex hooks under **Preferences → Connections**.

`ai-usage hook <profile>` is registered as a hook of the agents. On each
event (prompt sent, tool used, permission request, turn finished, session
ended) it writes a small JSON file per session to
`~/.local/state/ai-usage/sessions/` (Linux),
`~/Library/Application Support/ai-usage/sessions/` (macOS) or
`%LOCALAPPDATA%\ai-usage\sessions\` (Windows). The app reads that folder every
2 seconds; the hook never fails or prints anything, so it can't get in the
agent's way, even with the app closed.

| Agent event | State |
|---|---|
| `SessionStart` | idle |
| `UserPromptSubmit`, `PreToolUse`, `PostToolUse` | working |
| `Notification` (permission/question), `PermissionRequest` | **needs you** → alert + reminder every 2 min (max. 5) |
| `Stop` | done → alert (🎉 if the turn took ≥ 5 min) |
| `SessionEnd` | removed |

Clicking a "needs you" session in the window silences its reminders.

```sh
cargo install --path crates/cli   # installs ~/.cargo/bin/ai-usage
ai-usage hooks install            # Claude (~/.claude/settings.json) and Codex (~/.codex/hooks.json)
ai-usage hooks install claude     # a single provider
ai-usage hooks status
ai-usage sessions                 # list sessions in the terminal
ai-usage hooks uninstall          # removes only ai-usage's entries
```

Installing merges with what is already there (other hooks and settings are
left alone), is idempotent and keeps a `*.ai-usage.bak` backup of the
original file.

## Development

```
crates/core      Rust library: providers, data model, HTTP, translations
crates/cli       `ai-usage` — prints usage in the terminal or as JSON
app/src-tauri    desktop app (Tauri 2): tray + floating windows
app/ui           static frontend (HTML/CSS/JS, no build step)
```

### CLI

```sh
cargo run -p ai-usage-cli              # table
cargo run -p ai-usage-cli -- --json    # JSON (scripts, status bars, displays)
cargo run -p ai-usage-cli -- --watch 60
```

The CLI follows `LANG`/`LC_ALL` (e.g. `LC_ALL=ja_JP.UTF-8 ai-usage`).

### Desktop app

Requirements: a recent stable Rust ([rustup](https://rustup.rs)) and the
[Tauri dependencies](https://v2.tauri.app/start/prerequisites/) for your OS.
On Ubuntu/Debian:

```sh
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
```

```sh
cargo run -p ai-usage-app                 # development
cargo install tauri-cli --version '^2'    # once
cd app/src-tauri && cargo tauri build     # installers (.deb/.AppImage, .msi, .dmg)
```

### CI and releases

- `.github/workflows/ci.yml` — on every push/PR: `cargo fmt --check`,
  `clippy -D warnings` and tests on Linux; build + tests on Windows and macOS.
- `.github/workflows/release.yml` — pushing a `vX.Y.Z` tag (matching the
  workspace `version` in `Cargo.toml`) builds the installers for the three
  systems, signs the update bundles and creates a **draft** release with them
  and `latest.json`. Review it and click "Publish": the app only sees
  published releases.

Update bundles are signed with a minisign key whose public half is in
`tauri.conf.json`; the private key and its password are the repository
secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
Losing the private key means existing installs can't verify future updates.

```sh
# after updating version in Cargo.toml and tauri.conf.json
git tag v0.2.0 && git push origin v0.2.0
```

## Roadmap

- [x] Live session state through hooks, with alerts and reminders
- [x] Usage in the system tray with provider logo and custom name
- [x] Sound alerts
- [x] Usage alert levels per window
- [x] Transparent, click-through floating widget
- [x] New version notice (GitHub Releases)
- [x] Start with the system
- [x] Connect/disconnect (official CLI sign-in) and hooks from the app
- [x] Light/dark theme
- [x] CI with builds for the three OSes
- [x] Interface in 15 languages
- [x] Focus mode (mute alerts), choice of tones and volume
- [x] Local API (HTTP + Server-Sent Events) for external widgets and displays
- [x] In-place updates (tauri-plugin-updater, signed in CI)
- [ ] Clicking the notification focuses the session's terminal
- [ ] Code signing (macOS notarization, Windows Authenticode)

## References

Projects that helped discover the endpoints:
[CodexBar](https://github.com/steipete/CodexBar),
[Win-CodexBar](https://github.com/nesszer/Win-CodexBar),
[Claude-Code-Usage-Monitor](https://github.com/CodeZeno/Claude-Code-Usage-Monitor).

## Credits

Claude and OpenAI logos: [Simple Icons](https://simpleicons.org) (CC0).
Trademarks belong to their respective owners.

## License

MIT
