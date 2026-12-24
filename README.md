# Tokn

Tokn tracks Codex and Claude Code usage from local logs. Open it from the Windows notification area or the macOS menu bar. A server is optional.

## Start here

**Windows** — Run `Tokn.exe`. Find the Tokn icon under **^** by the clock and click it. Click away to hide the dashboard. Use `Tokn.exe --show` to start with the window open. To build from source, install stable Rust and the MSVC C++ build tools, then run `cargo build --release --locked --bins`. The binaries are in `target/release`.

**macOS** — With stable Rust and the Xcode command line tools installed, run the following in the source directory on your Mac.

```sh
sh scripts/build-macos.sh
open dist/Tokn.app
```

This creates a locally signed menu bar app. The Apple Silicon target has been type-checked on Windows. The app still needs testing on a Mac.

## History and live usage

Tokn indexes existing sessions on first launch, including archived and compressed Codex logs. Large histories can take a few minutes. The panel updates as files are indexed. Later launches reuse the local SQLite index and pick up new records.

- Choose **Sessions → History → Total** to browse earlier sessions on this computer. Day and Month filter by dates with activity. Each row shows the full session total, model, last activity and a local title or identifier.
- Choose **Day**, **Month** or **Total** at the top to change the headline and API estimate. Month starts on the first of this calendar month. Select an activity date to inspect that day's models.
- Hover over a quota bar for pace, reset time, recorded remaining allowance and daily usage over the last 14 days. Tokn shows the windows the agent reports. Gaps in the readings limit how much usage can be assigned to a particular day.
- Open **Settings** with the gear. Set opacity, floating mode, icon visibility and launch at login. Enable login after moving the app to its permanent location. The registration points to the current executable.
- On macOS, click the logo in the menu bar preview to toggle it. Select the top or bottom number to pick a metric or hide the value. Click the row label to restore a hidden number. A single number appears larger and centered. The logo remains available if both values are hidden. On Windows the tray tooltip shows quota and daily tokens.

The history view lists usage summaries. Tokn cannot retrieve chats that only exist in the cloud. Codex sources are `sessions` and `archived_sessions` under `CODEX_HOME` (default `~/.codex`). Claude Code sources are `projects` and `transcripts` under `CLAUDE_CONFIG_DIR` (default `~/.claude`).

Claude token counts come from transcripts. For Claude account limits, pass the JSON from a [Claude Code status line](https://code.claude.com/docs/en/statusline) to `tokn --claude-status` on standard input. For example, a shell wrapper can forward that same input to an existing status command. Replace the two paths with your own.

```sh
#!/bin/sh
payload=$(cat)
printf '%s' "$payload" | /path/to/Tokn.app/Contents/MacOS/Tokn --claude-status
printf '%s' "$payload" | /path/to/existing-status-command
```

Tokn saves only quota readings from that input. It leaves agent configuration alone.

Dollar values estimate standard short-context API usage using a [local price table](src/pricing.rs) based on [OpenAI pricing](https://developers.openai.com/api/docs/pricing) and [Anthropic pricing](https://platform.claude.com/docs/en/about-claude/pricing). Rates can change. Estimates exclude subscription fees, special processing tiers and tool charges. The dollar figure includes only usage with a known rate and token breakdown. It is hidden when no recorded usage can be priced.

## App updates

In Settings, choose **Check for updates** or leave **Check daily** enabled. Checks use the public GitHub Releases endpoint with no account, usage data or sync credentials. When a newer stable build is ready, the gear shows a dot. Select **Update** to download, verify and restart Tokn. The app folder must be writable. Settings and usage history live separately.

For maintainers, match the package version in `Cargo.toml` to a stable release tag such as `v1.2.3`. Attach the release build for each supported architecture. On Windows, name the executable `tokn-windows-x86_64.exe` or `tokn-windows-aarch64.exe`. The macOS build script creates `dist/tokn-macos-aarch64.zip` or `dist/tokn-macos-x86_64.zip` for the host architecture. Tokn checks the [GitHub release asset](https://docs.github.com/en/rest/releases/assets) size and SHA-256 digest before installation. It skips source-only releases, missing checksums, prereleases and older versions. The checksum relies on the publishing account and GitHub. On macOS, Tokn also verifies the bundle signature.

## Optional device sync

1. On a computer you trust, open a terminal in a persistent, private directory. Run `.\tokn-server.exe --lan` on Windows or `./tokn-server --lan` on macOS or Linux. To build just the server, run `cargo build --release --locked --bin tokn-server`. Linux builds need a C compiler, pkg-config and OpenSSL development headers.
2. Keep the server running. In each app, open **Settings → Device sync**. Copy the server's private IP (for example `192.168.1.20`) and click **Paste address**. Copy the pairing secret printed in the terminal and click **Paste secret**.
3. Pick an interval and click **Connect**. Repeat on the other device with the same address and secret. Click **Sync now** to refresh on demand. **Disconnect** stops syncing that device and clears its saved connection.

After the local index is ready, paired devices sync on startup and every 15 minutes by default. Choose 5, 15, 30 or 60 minutes. The app skips unchanged uploads during a run. It sends a random device ID and encrypted summaries of daily model counts and API estimates. Sessions, chat text, titles, file paths and quota readings stay local. Devices add their totals together. Indexing the same copied logs on two devices will count that usage twice.

The server listens on `127.0.0.1:7319` by default. `--lan` binds all IPv4 interfaces. Use it only on a trusted private network and restrict inbound access to your devices. HTTP exposes the reusable authorization header to anyone who can intercept traffic. For remote use, keep the server on loopback behind an HTTPS reverse proxy and paste the full HTTPS origin. Do not expose port 7319 to the internet.

Set `TOKN_BIND` to override the listener or `TOKN_SERVER_DATA` to set the storage directory (default `./tokn-data`). Reuse the same directory on restart. Run `tokn-server --secret` in that directory's parent to display the key again. Protect the server directory and paired computers. They hold the shared secret. The server keeps one snapshot per device, up to 16. Disconnecting leaves earlier snapshots on the server.

## Local storage and checks

Settings, the usage index and any pairing secret live in `%LOCALAPPDATA%\Tokn` on Windows or `~/Library/Application Support/Tokn` on macOS. Set `TOKN_DATA` to override. The index retains summaries after source logs rotate. To rebuild from only currently available files, quit Tokn and move `usage.sqlite` and its `-wal` and `-shm` companions out of that directory. Keep `device.id` to preserve the same sync identity.

Run `cargo test --locked` to check collection, pricing, quota projections and the two-client relay. See [the implementation notes](PLAN.md) for design decisions and remaining checks.
