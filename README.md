<h1 align="center">
  <img src="design/icon.png" width="40" height="40" align="top" alt=""> Tokn
</h1>

<p align="center">
  Track <strong>Codex</strong> and <strong>Claude Code</strong> usage from the Windows system tray or macOS menu bar.
</p>

<p align="center">
  <a href="#get-started"><strong>Get started</strong></a> &nbsp;·&nbsp;
  <a href="#dashboard">Dashboard</a> &nbsp;·&nbsp;
  <a href="#device-sync">Device sync</a> &nbsp;·&nbsp;
  <a href="#faq">FAQ</a>
</p>

<p align="center">
  <a href="design/preview.png">
    <picture>
      <source media="(max-width: 640px)" srcset="design/preview.png">
      <img src="design/dashboard.png" width="890" alt="Tokn showing today's tokens, remaining Codex and Claude limits, recent sessions, model share, an activity calendar and a 45-day trend">
    </picture>
  </a>
  <br>
  <sub>Windows dashboard with sample data &nbsp;·&nbsp; <a href="design/preview.png">View the full window</a></sub>
</p>

## Get started

Tokn reads local session logs. You don't need a server or an API key.

**Windows** — Download the [x64 EXE](https://github.com/Kappu12/Tokn/releases/latest/download/tokn-windows-x86_64.exe) or [ARM64 EXE](https://github.com/Kappu12/Tokn/releases/latest/download/tokn-windows-aarch64.exe) and run it from a folder you can write to. Click the Tokn icon near the clock to open the dashboard. It may be under **^**.

**macOS** — Download the [Apple Silicon ZIP](https://github.com/Kappu12/Tokn/releases/latest/download/tokn-macos-aarch64.zip) or [Intel ZIP](https://github.com/Kappu12/Tokn/releases/latest/download/tokn-macos-x86_64.zip). Unzip it, move **Tokn.app** to Applications, and open it. The app is ad-hoc signed and has not been notarized by Apple.

For other platforms, check the [latest release](https://github.com/Kappu12/Tokn/releases/latest) for a matching build or build from source below.

### Build from source

1. [Download the source ZIP](https://github.com/Kappu12/Tokn/archive/refs/heads/main.zip) and extract it, or clone this repository.
2. Install [stable Rust](https://rust-lang.org/tools/install/) and open a terminal in the folder containing `Cargo.toml`.
3. Follow the [Windows](#windows) or [macOS](#macos) instructions below.

### Windows

Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with **Desktop development with C++**.

```powershell
cargo build --release --locked --bin tokn
.\target\release\tokn.exe --show
```

Click the **Tokn** icon near the clock to reopen the dashboard. If it's hidden, click **^** first. Hover over the icon for today's tokens and remaining quota.

### macOS

Install the Xcode Command Line Tools, then run the build script on your Mac.

```sh
sh scripts/build-macos.sh
open dist/Tokn.app
```

The script creates a locally signed menu bar app.

## Dashboard

Tokn indexes local sessions on first launch, including archived and compressed Codex logs. The panel updates as it reads them. Large histories can take a few minutes the first time.

| View | What you can do |
| :--- | :--- |
| **Tokens** | Choose **Day**, **Month** or **Total** to see token counts and estimated API costs. Month starts on the first of the current month. |
| **Limits** | Hover over a quota bar for your pace, reset time and 14 days of usage. |
| **Sessions** | Open **Show all** to filter sessions by date. A ring marks a running session. Hover over a row to see the full title and exact token count. Each row shows the full session total on this device. |
| **Model share** | Select a date in the calendar or chart to see which models used the most tokens that day. |
| **Activity** | Browse the calendar or hover over the 45-day trend to compare daily counts. |

> [!NOTE]
> **Total** includes the logs Tokn has indexed and any usage synced from paired devices. It can be lower than your account lifetime total if you switched computers, deleted logs or worked in the cloud.

<details>
<summary><strong>How to read the quota bars</strong></summary>

The white bar shows the remaining allowance. The blue tick marks the share of time left in the current window. When the bar extends past the tick, you've used less than an even share of the allowance so far.

The forecast starts with your average since reset and gives more weight to recent usage as readings arrive. After a busy first day, a slower pace can put you back on track even if the bar is still behind the tick. If you're likely to run out before reset, the popup shows how much time you have left.

<p align="center">
  <img src="design/quota.png" width="364" alt="Weekly quota example with 44% remaining, a reset forecast and 14 days of observed usage">
</p>

**Quota left** shows the smallest remaining allowance among fresh windows. Hover over the menu bar or tray icon to see the metric names. Choose **Codex quota left** or **Claude quota left** in Settings to track one provider. A fractional reading near empty or full appears as **&lt;1%** or **&gt;99%**.

Tokn reads the windows each agent reports. If concurrent Codex sessions disagree, Tokn briefly filters out lower readings from the same window. A conflicting zero can be ignored for up to 15 minutes or until the earlier reset, whichever comes first. Tokn keeps the original observation time.

After 15 minutes without a fresh reading, the tray marks the value as last known and the Mac menu bar shows a clock. Expired readings disappear from the tray. A new allowance can take until your next message to appear. Gaps in readings can leave days incomplete. Tokn withholds forecasts when readings are stale or there's too little data.

</details>

## Device sync

An optional self-hosted server combines daily totals across computers. Each device sends a random ID and encrypted summaries of token counts by model and estimated costs. Chat text, session titles, paths and quota readings stay on the device.

<details>
<summary><strong>Pair computers on a trusted network</strong></summary>

1. Build the server with `cargo build --release --locked --bin tokn-server`. Linux builds also need a C compiler, pkg-config and OpenSSL development headers.
2. Copy the server from `target/release` to a private, persistent folder. From that folder run `.\tokn-server.exe --lan` on Windows or `./tokn-server --lan` on macOS or Linux.
3. Keep the server running. In each app, open **Settings → Device sync**. Copy the server's private IP and click the **Server address** field to paste it. Copy the pairing secret from the terminal and click the **Pairing key** field.
4. Choose an interval and click **Connect**. Once indexing finishes, Tokn syncs at startup and every 15 minutes by default. Choose 5, 15, 30 or 60 minutes, or click **Sync now**.

**Count each log once.** Devices add their totals together. Indexing the same copied logs on two paired computers counts that usage twice.

**Keep the server private.** It listens on `127.0.0.1:7319` by default. The `--lan` flag binds all IPv4 interfaces. Restrict inbound access to trusted devices. Plain HTTP exposes a reusable authorization header. For remote access, keep the server on loopback behind an HTTPS reverse proxy and paste the full HTTPS origin. Never expose port 7319 directly to the internet.

Set `TOKN_BIND` to change the listening address or `TOKN_SERVER_DATA` to change the data folder (default `./tokn-data`). Reuse that folder on restart. Run `tokn-server --secret` with the same configuration to show the pairing secret again.

**Disconnect** clears the saved connection on that device. The server retains the last snapshot for each device, up to 16 devices. Protect the server folder and paired computers because they hold the shared secret.

</details>

## FAQ

<details>
<summary><strong>Where does Tokn read and store data?</strong></summary>

| Data | Default location |
| --- | --- |
| Codex logs | `~/.codex/sessions` and `~/.codex/archived_sessions` |
| Claude Code logs | `~/.claude/projects` and `~/.claude/transcripts` |
| Tokn on Windows | `%LOCALAPPDATA%\Tokn` |
| Tokn on macOS | `~/Library/Application Support/Tokn` |

Override the log roots with `CODEX_HOME` or `CLAUDE_CONFIG_DIR`. Set `TOKN_DATA` to choose where Tokn stores its settings, SQLite index and any pairing secret.

Tokn reuses its index on later launches and keeps summaries after old logs rotate out. To rebuild from the logs that still exist, quit Tokn and move `usage.sqlite`, `usage.sqlite-wal` and `usage.sqlite-shm` to a backup folder. Keep `device.id` in place to preserve the same sync identity.

</details>

<details>
<summary><strong>Why do I see Claude tokens but no Claude limits?</strong></summary>

Transcripts supply token counts. For account limits, pass the JSON from a [Claude Code status line](https://code.claude.com/docs/en/statusline) to `tokn --claude-status` on standard input.

This shell wrapper also forwards the input to your existing status command. Replace both paths with your own.

```sh
#!/bin/sh
payload=$(cat)
printf '%s' "$payload" | /path/to/Tokn.app/Contents/MacOS/Tokn --claude-status
printf '%s' "$payload" | /path/to/existing-status-command
```

Tokn saves only quota readings from this input and leaves the agent configuration alone.

</details>

<details>
<summary><strong>How does Tokn estimate cost?</strong></summary>

The dollar figure estimates what the recorded tokens would cost at standard short-context API rates. The [local price table](src/pricing.rs) uses [OpenAI pricing](https://developers.openai.com/api/docs/pricing) and [Anthropic pricing](https://platform.claude.com/docs/en/about-claude/pricing). Rates can change.

Tokn includes only usage with a known rate and token breakdown. It hides the estimate if none of the recorded usage can be priced. Subscription fees, special processing tiers and tool charges are excluded.

</details>

<details>
<summary><strong>Can I keep the panel open or launch it at login?</strong></summary>

Open **Settings** with the gear. Enable **Floating window** to keep the panel open when you click away. Choose an opacity from 75% to 100% in 5% steps. Use **Tray tooltip** on Windows or **Menu bar** on macOS to pick the two metrics shown there.

Move the app to its permanent folder before enabling **Start with Windows** or **Start with macOS**. This option saves the current executable path and opens Tokn when you sign in.

Choose **Top line** or **Bottom line**, then pick a metric or **Off**. On macOS, you can also click a row in the menu bar preview to select that line, or click the logo to toggle it. A single visible value appears larger. If both lines are off, the logo stays visible.

</details>

<details>
<summary><strong>How do updates work?</strong></summary>

Choose **Settings → Check for updates** or leave **Check daily** enabled. Tokn queries GitHub Releases without sending account details, usage data or sync credentials.

A dot on the gear signals an available update. Click **Update** to download, verify and restart Tokn. The app folder must be writable. Settings and usage history live separately.

</details>

## Development

Run `cargo test --locked` to check log collection, pricing, quota projections and the two-client relay. See the [implementation notes](PLAN.md) for design decisions and remaining platform checks.

<details>
<summary><strong>Publish a release</strong></summary>

Match the version in [Cargo.toml](Cargo.toml) to a stable tag such as `v1.2.3`. Attach one build per supported architecture.

| Platform | x86-64 | ARM64 |
| --- | --- | --- |
| Windows | `tokn-windows-x86_64.exe` | `tokn-windows-aarch64.exe` |
| macOS | `tokn-macos-x86_64.zip` | `tokn-macos-aarch64.zip` |

To build all four downloads on a Mac, put the LLVM-MinGW `bin` folder on your `PATH` and install the Rust targets. The scripts write the release files to `dist/`.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin aarch64-pc-windows-gnullvm x86_64-pc-windows-gnullvm
for arch in aarch64 x86_64; do
    sh scripts/build-macos.sh "$arch"
    sh scripts/build-windows.sh "$arch"
done
```

Tokn checks the [GitHub asset](https://docs.github.com/en/rest/releases/assets) size and SHA-256 digest before installation. The checksum relies on GitHub and the publishing account. On macOS, Tokn also verifies the bundle signature.

The updater skips prereleases, older versions and releases without a compatible binary and checksum.

</details>
