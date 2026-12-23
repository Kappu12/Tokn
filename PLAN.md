# Tokn implementation plan

Open the tray to see what’s running, how usage has changed and whether the current allowance will last until reset.

## The panel

Use one compact native Windows panel. White represents both agents. Pale blue identifies activity, focus and time markers. Keep charts and type crisp at different display scales. Fit to the monitor’s work area.

- **Show only connected agents.** Start with data from the selected devices. Show Codex alone, Claude Code alone or both. Never reserve a slot for an absent agent. Retain the last reading with a stale label during outages. If there are no sources, show one setup action.
- **Today.** Show tokens across the selected devices and compare with the same time yesterday. Omit the change if the baseline is missing or zero.
- **Limits.** Show the reported short and weekly windows, remaining percentages and a tick for even usage. Account quotas remain account-wide when changing devices. Hover over the entire bar or use keyboard focus for pace and reset information. No click required.
- **Live sessions.** Use one line per session with an animated ring, title or short ID, current model and whole-session token count. Put the device and full title in the hover detail. Running sessions come first. Use a paused indicator for waiting and a quiet clock for recent sessions. Stop motion when hidden, idle or reduced motion is enabled.
- **Model share.** Rank models by the selected day’s token count and show their percentages. Attribute each turn to the model that processed it. Keep the sessions and headline live when inspecting a historical day.
- **Activity.** A rolling 12-month calendar heatmap shows token intensity and active days. Start at the most recent weeks. Provide earlier and later navigation, keyboard access, hover values and day selection. Distinguish zero usage from missing data.
- **Trend.** Below the heatmap, draw a 45-day token line with subtle shading, dates and a peak label. Hover to inspect a point, select to update model share and return to today in one action. Both charts and the headline use the same live value for today.
- **Tray.** Put launch at login, sync setup, refresh and quit in the tray menu. Keep the window lightweight and release chart resources when hidden.

## Quota pace

For a fixed window, the marker shows the fraction of time remaining. If 40% of the window has elapsed and 32% of the quota has been used, the average rate projects 80% used at reset. Show “On track · About 20% left at reset” and the reset countdown. When usage is fast, estimate how soon the allowance runs out.

- Show measured values immediately. Wait for 5% of the window before estimating. Treat a projection within two percentage points of 100% as close.
- Give exhausted and unused windows explicit states. Suppress projections for stale, rolling or unknown windows. Fetch again at reset.
- Never estimate a provider’s allowance from token totals. Account limits can include usage from outside the connected devices.

## Local collection

Build independent Rust adapters for Codex and Claude Code. Each adapter discovers local sources, reads changes, reports activity and optionally fetches account limits. Keep the collector portable and the UI independent from provider-specific fields.

1. Stream the most recent records first. Watch changes and resume at the last complete record. Handle file rotation, partial writes, archived logs, sleep and restarts. Store normalized counts, session state and cursors in SQLite.
2. Deduplicate repeated Codex usage checkpoints. Cached input and reasoning are subsets of input and output respectively. Count Claude Code responses once across resumed sessions and multiple content blocks, including cache reads and creation where separately reported.
3. Preserve historical totals when source files disappear. Associate subagents with their parent when available. Count each turn once. Track model changes and midnight boundaries.
4. Distinguish confirmed activity from a file being open. Expire live indicators for disconnected devices. Retain recent sessions without implying that they are still active.
5. Check available account data with signed-in test accounts for both providers. Poll quotas independently with backoff and manual refresh. Continue collecting local usage when a provider is unavailable.

## Optional self-hosted sync

Run one Rust service with SQLite on a persistent volume. Provide a standalone binary and a Docker Compose example. Devices make outbound HTTPS connections to the same server and can work offline.

- Pair through a short-lived single-use code and issue a revocable credential per device. Keep credentials in the OS credential store.
- Send only normalized usage, opaque identifiers, timestamps, model names, quota readings and session state. Session titles stay local unless explicitly enabled. Exclude prompts, responses, file paths, emails and provider credentials.
- Queue local changes until acknowledged. Use stable event identities to avoid duplicating retries or copied logs. Preserve device attribution. Store UTC timestamps and agree on a reporting time zone.
- Merge quotas using the freshest reading for each provider, account and window. Never add percentages. Keep identities separate if the account match is uncertain.
- Send lightweight change notifications and fetch missed updates by cursor. Reconcile from a snapshot when necessary. Use heartbeats for live sessions and mark offline devices visibly.

## Delivery order

1. **Data accuracy.** Test quota calculations, usage adapters, archive deduplication and daily totals with synthetic fixtures. Confirm what both providers expose before relying on live reset data.
2. **Native tray.** Implement the compact panel, hover behavior, keyboard navigation and animations. Check scaling and reduced motion. Verify that chart selection never changes live session totals.
3. **Server and pairing.** Test two devices with the same account, disconnect one, restart the server and reconnect. Verify exact totals, no abandoned live sessions and no private text in payloads.
4. **Packaging and profiling.** Test restore from backup, device revocation and upgrades. Measure cold import separately from idle and active usage.

Provisional goals are below 30 MiB private working set and 0.1% average total CPU over 15 idle minutes with the tray closed, below 50 MiB resident memory on an idle two-device server, and updates within two seconds locally and five seconds remotely on a healthy network. These are targets awaiting measurement.
