# Tokn implementation notes

## Desktop

The Windows tray and AppKit menu bar share a Rust panel and preferences. The dashboard hides on loss of focus unless floating mode is enabled. Device sync stays open while users copy their pairing details. The combined quota uses the smallest remaining percentage among fresh windows, falling back to unexpired last-known readings. The dashboard keeps provider windows separate. Both platforms check time-dependent values every 15 seconds even while the panel is hidden.

## Collection

On startup, scan local active and archived files, reuse cached summaries and queue changed files. Live events use a separate worker so the archive backlog can progress without blocking a new session. Save file offsets only for complete records. Prefer per-response Codex usage over matching cumulative echoes. Deduplicate Claude message fragments and include cache tokens. Keep active session markers short-lived.

Local history groups recognized copies of a session by identity. The index stores usage, file metadata, local labels and IDs. Session rows show lifetime totals. The calendar and trend use daily totals across all connected devices. Each device assigns dates in its own local time zone.

## Quotas

Codex sometimes emits conflicting readings across concurrent sessions. Match equal-duration windows with reset times up to three seconds apart. Ignore a lower reading in the same window for up to 30 seconds and a conflicting zero for up to 15 minutes. Stop at reset and never advance the observation time of a retained value. Empty events do not clear a valid reading.

Only display supplied quota windows. Use the rate since reset for the first observation. For later readings, weight interval rates by elapsed time and give more weight to recent activity. The weights halve every fourteenth of the window, capped at 12 hours. Withhold forecasts when the latest reading is stale. Use only samples from the same agent and reset window. Daily bars use changes in observed usage. Never infer account allowances from token counts.

## Sync

One shared secret pairs a small group of trusted devices. Each device uploads only its own aggregate snapshot. Later writes replace it, so retries do not add usage. Never upload merged peer totals. Sync runs on demand and at a configurable interval. The local index continues to work without a server.

## Remaining release checks

- Exercise the native menu bar, click-away, scaling, reduced motion and day rollover on macOS hardware.
- Verify Claude quota updates with a signed-in Claude Code installation using the optional status input.
- Check pairing and reconnection on separate physical computers, including when a laptop sleeps through several sync intervals.
- Review price coverage and provider log changes before distributing a release.
