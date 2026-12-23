# Tokn

A compact desktop monitor for Codex and Claude Code. Check live sessions, daily model usage and how long your quota is likely to last.

**Early prototype.** This repository contains an interactive design with sample data and a tested Rust library for quota pacing. The native tray app, live agent adapters and self-hosted sync server are planned.

<img src="design/preview.png" width="390" alt="Tokn showing Codex limits, compact sessions, model share, a calendar heatmap and a 45-day trend">

## Try the design

Open [design/index.html](design/index.html) locally in a browser. The preview runs offline and uses a fictional two-device setup with Codex only.

- Hover over either limit bar to see the projected pace and reset time.
- Select a day in the heatmap or trend to see its model share. Choose **Today** to return.
- Switch between Desktop and Laptop to filter activity. Limits stay shared across devices.
- Running sessions use a rotating ring that respects reduced motion.

## Run the Rust tests

With a recent Rust toolchain installed, run the following from the repository root.

```sh
cargo test --locked
```

The [Rust library](src/lib.rs) uses a fixed window’s duration, time remaining and reported usage to estimate whether the allowance will last. It suppresses projections when data is stale or the reset is unknown. The browser preview is standalone and uses illustrative readings.

See the [implementation plan](PLAN.md) for collection, optional self-hosted sync and release checks.
