# Ourio Workstation Performance, Flamegraph & Headless Wayland GPU Sign-Off (`OUR-M9-3`)

- **Issue:** `Moins-Technologies-Inc/Ourio#42` (`OUR-M9-3`)
- **Base commit:** `06181bcc2b` (`chore/42-workstation-perf-gpu-signoff`)
- **Execution host:** **the workstation** (Linux `x86_64`, AMD Ryzen 9 5950X 16-Core / 32 threads, 94 GiB RAM)
- **Toolchain:** `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0 (3acc79c0c 2026-11-05)` (pinned via `rust-toolchain.toml`)
- **Date:** `2026-12-02`
- **Overall status:** **PASS WITH EXPLICIT `NOT VERIFIED` GAPS** (NVIDIA headless Wayland Vulkan GPU, live Zellij `0.46.1` stack, and all release performance benchmarks passed; Intel iGPU and `cargo flamegraph`/`perf` are `NOT VERIFIED` due to workstation hardware/kernel environment).

---

## 1. Workstation Hardware, GPU & Profiling Inventory

| Component | Observed Value on the Workstation | Status |
|---|---|---|
| CPU | AMD Ryzen 9 5950X 16-Core Processor (32 logical CPUs) | Verified |
| Memory | 94 GiB RAM (84 GiB available) | Verified |
| Discrete GPU | NVIDIA GeForce RTX 3090 (GA102), 24,576 MiB VRAM, driver `620.73.04` | Verified |
| Integrated GPU (Intel) | Not present (`lspci` lists only NVIDIA GA102) | `NOT VERIFIED` |
| Vulkan ICDs (`/usr/share/vulkan/icd.d/`) | `nvidia_icd.json`, `nouveau_icd.json` (no `intel_icd*.json`) | NVIDIA only |
| Headless Wayland compositor | `sway version 1.12` + `grim` | Verified |
| Multiplexer | `zellij 0.46.1` (`/usr/bin/zellij`) | Verified |
| History backend | `atuin-client 18.25.1` (linked in `ourio-history-search`; standalone `atuin` CLI absent from `PATH`) | Linked crate verified |
| Profiling tools (`cargo-flamegraph`, `perf`) | Neither `cargo-flamegraph` nor `perf` installed on `PATH` | `NOT VERIFIED` |
| `/proc/sys/kernel/perf_event_paranoid` | `2` (blocks unprivileged `perf_event_open` sampling) | `NOT VERIFIED` |

---

## 2. Release Build Verification

Built on **the workstation** under the 5-slot `heavy` semaphore with `RUSTC_WRAPPER=""`, `CARGO_BUILD_JOBS=8`, `nice -n 10`:

| Command | Exit Code | Artifact | Build Time |
|---|---:|---|---:|
| `cargo build -p rioterm --locked --release` | `0` | `target/release/rio` (`20 MiB`) | `4m 57s` |

All Ourio crates (`ourio-renderframe`, `ourio-host`, `ourio-renderframe-input`, `ourio-history-search`, etc.) compiled with zero warnings; only pre-existing upstream Rio warnings (`teletypewriter`, `rio-window`, `rioterm` manifest `wgpu`) appeared.

---

## 3. Private Headless Wayland GPU Sign-Off (`sway` + `grim`)

Executed strictly inside an isolated private `sway 1.12` session (`XDG_RUNTIME_DIR=/tmp/ourio-42-wl-<pid>`, `chmod 700`; `DISPLAY`, `WAYLAND_DISPLAY`, `SWAYSOCK`, `HYPRLAND_INSTANCE_SIGNATURE` unset; `xwayland disable`; `output HEADLESS-1 resolution 1920x1080 scale 1`). The live compositor session was never touched.

- **Compositor backend & renderer:** `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=vulkan` succeeded directly on NVIDIA driver `620.73.04` (no fallback to `gles2` required).
- **Client Vulkan ICD selection:** `VK_LOADER_DRIVERS_SELECT=nvidia_icd*` with isolated `HOME`, `XDG_CONFIG_HOME` (pre-seeded empty `rio/config.toml` to skip the first-run welcome splash), `XDG_DATA_HOME`, `XDG_CACHE_HOME`, and short `ZELLIJ_SOCKET_DIR=/tmp/ourio-42-zj-<pid>`.

| Run | Mode / Command | Window (`swaymsg -t get_tree`) | `grim` Capture (`1920x1080`) | Pixel Analysis | Result |
|---|---|---|---|---|---|
| Test A | `target/release/rio --plain` | `app_id="rio"`, title `"bash"`, `1920x1080`, alive | `12,516 B` PNG | RGB extrema `((15, 255), (13, 255), (14, 255))`, `232` unique colors, `2,073,600 / 2,073,600` non-black pixels | **PASS** |
| Test B | `target/release/rio` (default Ourio stack) | `app_id="rio"`, title `"glowing-pigeon \| Release Notes 0.46.1"`, `1920x1080`, alive | `69,642 B` PNG | RGB extrema `((11, 255), (11, 255), (11, 255))`, `1,694` unique colors, `2,073,600 / 2,073,600` non-black pixels | **PASS** |

### GPU & Session Telemetry (Test B)

- **Live Zellij session:** `zellij list-sessions` confirmed active isolated session (`glowing-pigeon`) running Zellij `0.46.1`.
- **`nvidia-smi` during active render:**
  - Idle baseline before launch: `P8`, `210 MHz`, `65 MiB` VRAM used.
  - Active `rio` (Ourio stack): `P0`, `1695 MHz`, `169–173 MiB` VRAM used (real NVIDIA Vulkan GPU allocation and presentation confirmed).
- **Visual inspection (Test B `grim` PNG):** Confirmed full-screen `1920x1080` Ourio window displaying the Zellij `0.46.1` top tab bar (`Tab #1`, `+`, `[ 1 running ]`), underlying shell pane prompt, centered `Release Notes 0.46.1` floating pane with intact lime-green box-drawing borders, colored text/highlights, and bottom keybinding powerline bar. Zero tearing, clipping, missing glyphs, or framebuffer corruption.
- **Note on first-run splash (initial run before pre-seeding `config.toml`):** Confirmed Rio's clean first-run welcome screen (`press enter` + Rio eyes graphic) rendered cleanly over Vulkan headless sway (`11,779 B` PNG, `191` unique colors, `9,916` non-black pixels) with live Zellij attached behind it.

---

## 4. Workstation Performance Benchmarks (`--release`)

### 4.1 Release Test Suites & Latency Budgets

| Benchmark / Suite | Exact Command | Exit Code | Executed / Ignored / Skipped | Measured Result | Budget / Verdict |
|---|---|---:|---|---|---|
| `ourio-host` (unit + integration + live Zellij `0.46.1` transport) | `cargo test -p ourio-host --locked --release --all-targets --no-fail-fast -- --nocapture` | `0` | `16` passed (`0` unit, `9` `host_integration`, `7` `live_transport`), `0` failed, `0` ignored, `0` skipped | All 16 passed (`live_transport` in `0.66s`, including `live_zellij_transport_connects_wakes_drains_resizes_and_disconnects`) | **PASS** |
| `ourio-renderframe-input` (50k dispatch latency + zero-alloc) | `cargo test --manifest-path ourio/ourio-renderframe-input/Cargo.toml --locked --release --test input_latency_bench --test zero_alloc_hot_path -- --nocapture` | `0` | `2` passed, `0` failed, `0` ignored, `0` skipped | 50,000 interleaved Kitty key + SGR mouse events dispatched in `< 0.01s` total; zero heap allocations on hot path (`stats_alloc`) | `< 8 ms` p95 budget & `0` allocs — **PASS** |
| `ourio-history-search` (100k-row stock Atuin `18.25.1` latency) | `cargo test --manifest-path ourio/ourio-history-search/Cargo.toml --locked --release --test latency_100k -- --nocapture` | `0` | `1` passed, `0` failed, `0` ignored, `0` skipped | 30 iters over 100k rows: dense scoped `p95 = 143.009 µs`, dense combined `p95 = 101.659 µs`, selective scoped `p95 = 50.48 µs`, selective combined `p95 = 205.498 µs` (`0.70s` total) | `< 15 ms` p95 budget (`> 73×` headroom) — **PASS** |

### 4.2 Sustained `WIRE_VERSION = 4` `RenderFrame` Throughput & Peak RSS Probe

Measured in `--release` on **the workstation** using a worst-case full-repaint `WIRE_VERSION = 4` binary frame (unique per-cell RGB foreground/background and periodic bold attributes, plus `CursorState` and `GeometryRecord`) after 200 warmup iterations:

| Workload | Frame Size | Iterations | Pipeline Stage | p50 (µs/frame) | p95 (µs/frame) | p99 (µs/frame) | Throughput (MiB/s) | Rate (frames/s) |
|---|---:|---:|---|---:|---:|---:|---:|---:|
| `80×24` full-repaint | `38,672 B` | `10,000` | `decode_frame` + `RenderSurface::apply` | `9.24` | `9.30` | `9.38` | `3,953.1` | `107,186` |
| `80×24` full-repaint | `38,672 B` | `10,000` | `decode_frame` + `OurioHostRuntime::apply_render_frame` + `build_overlay_draw_list` (`1,920` runs, `1,920` rects) | `91.78` | `95.80` | `103.42` | `318.4` | `8,632` |
| `200×60` full-repaint | `240,560 B` | `2,000` | `decode_frame` + `RenderSurface::apply` | `56.65` | `56.94` | `62.77` | `4,032.1` | `17,575` |
| `200×60` full-repaint | `240,560 B` | `2,000` | `decode_frame` + `OurioHostRuntime::apply_render_frame` + `build_overlay_draw_list` (`12,000` runs, `12,000` rects) | `868.74` | `879.51` | `889.93` | `219.7` | `957` |

- **Peak RSS (`/proc/self/status` `VmHWM`):** `7,324 KiB` (`7.15 MiB`) across both `80×24` and `200×60` sustained runs.
- **120 Hz frame budget headroom (`8,333 µs`):** Even at worst-case `200×60` full-repaint with `12,000` uncoalesced text runs and `12,000` background rects per frame, `p99 = 889.93 µs` uses `10.7%` of a `120 Hz` frame budget (`5.3%` of a `60 Hz` frame budget).

---

## 5. `cargo flamegraph` Capture

- **Status:** **`NOT VERIFIED`**
- **Exact workstation diagnostic:**
  - `which cargo-flamegraph` -> not found in `PATH`
  - `which perf` -> not found in `PATH`
  - `cat /proc/sys/kernel/perf_event_paranoid` -> `2`
- **Action required from the owner to close this gap:** Install `perf` (matching kernel) and `cargo-flamegraph` on **the workstation** and permit unprivileged profiling (`kernel.perf_event_paranoid <= 1`), then re-run `cargo flamegraph` against the `ourio-renderframe` / `ourio-host` hot path.

---

## 6. Explicit `NOT VERIFIED` & Limit Summary

1. **Intel iGPU headless Wayland GPU sign-off (`NOT VERIFIED`):** **The workstation** has only an NVIDIA GeForce RTX 3090 (`nvidia_icd.json`, `nouveau_icd.json`); no Intel iGPU hardware or `intel_icd*.json` is present. Must be executed on an Intel iGPU host (e.g., **the laptop** in a private headless `sway` session with `VK_LOADER_DRIVERS_SELECT=intel_icd*`).
2. **`cargo flamegraph` CPU profile (`NOT VERIFIED`):** `cargo-flamegraph` and `perf` are absent on **the workstation**, and `/proc/sys/kernel/perf_event_paranoid` is `2`.
3. **Multi-frame GPU timestamp / NVIDIA P-state drop profiling (`NOT VERIFIED`):** Headless capture verified live rendering, `swaymsg` surface mapping, and `P0` Vulkan allocation on RTX 3090; per-100-frame GPU encoder timestamps (`TIMESTAMP_QUERY`) were not instrumented in this sign-off run.
