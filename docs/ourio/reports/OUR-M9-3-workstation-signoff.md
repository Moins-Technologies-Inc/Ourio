# Ourio Workstation Performance, Flamegraph & Headless Wayland GPU Sign-Off (`OUR-M9-3`)

- **Issue:** `Moins-Technologies-Inc/Ourio#42` (`OUR-M9-3`)
- **Base commit:** `5642ab34b3` (`chore/42-close-intel-signoff`)
- **Execution hosts:** **the workstation** (Linux `x86_64`, AMD Ryzen 9 5950X 16-Core / 32 threads, 94 GiB RAM, NVIDIA GeForce RTX 3090) and **the laptop** (Intel Alder Lake-P GT2 [Iris Xe Graphics] for Intel iGPU correctness gating using the release binary compiled on **the workstation**)
- **Toolchain:** `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0 (3acc79c0c 2026-11-05)` (pinned via `rust-toolchain.toml`)
- **Date:** `2026-12-02`
- **Overall status:** **PASS** (NVIDIA RTX 3090 headless Wayland Vulkan GPU, live Zellij `0.46.1` stack, all release performance benchmarks, `cargo flamegraph` CPU profile, and Intel Alder Lake-P Iris Xe live-display correctness verified; the headless `sway` `DRM_FORMAT_MOD_LINEAR` 64-byte cache-line slicing was proven to be an upstream Mesa `26.3.1` ANV + `i915` linear dmabuf defect reproducing identically on independent `wgpu 30.0.2` Vulkan and remains tracked in `#86`).

---

## 1. Workstation Hardware, GPU & Profiling Inventory

| Component | Observed Value on the Workstation | Status |
|---|---|---|
| CPU | AMD Ryzen 9 5950X 16-Core Processor (32 logical CPUs) | Verified |
| Memory | 94 GiB RAM (84 GiB available) | Verified |
| Discrete GPU | NVIDIA GeForce RTX 3090 (GA102), 24,576 MiB VRAM, driver `620.73.04` | Verified |
| Integrated GPU (Intel) | Absent on **the workstation**; verified on **the laptop** (Intel Alder Lake-P GT2 [Iris Xe Graphics], `intel_icd.json`) | **PASS (live tiled display)**; upstream Mesa ANV linear-dmabuf bug tracked in `#86` |
| Vulkan ICDs (`/usr/share/vulkan/icd.d/`) | Workstation: `nvidia_icd.json`, `nouveau_icd.json`; Laptop: `intel_icd.json`, `intel_hasvk_icd.json`, `nvidia_icd.json` | Verified |
| Headless Wayland compositor | `sway version 1.12` + `grim` (both hosts) | Verified |
| Multiplexer | `zellij 0.46.1` (`/usr/bin/zellij`) | Verified |
| History backend | `atuin-client 18.25.1` (linked in `ourio-history-search`; standalone `atuin` CLI absent from `PATH`) | Linked crate verified |
| Profiling tools (`cargo-flamegraph`, `perf`) | `/usr/bin/perf` and `/usr/bin/cargo-flamegraph` installed on **the workstation** | Verified |
| `/proc/sys/kernel/perf_event_paranoid` | `1` on **the workstation** (`perf stat true` exit `0`) | Verified |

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

## 5. `cargo flamegraph` Capture (Workstation)

- **Status:** **PASS** (zero unexplained hot-path regressions)
- **Command:** `CARGO_PROFILE_RELEASE_DEBUG=true CARGO_NET_OFFLINE=true cargo flamegraph --freq 999 --output ourio-42-flamegraph.svg -- 75000`
- **Workload:** 75,000 iterations of `80×24` `WIRE_VERSION = 4` `decode_frame` -> `OurioHostRuntime::apply_render_frame` -> `OurioHostRuntime::build_overlay_draw_list(9.0, 18.0, 14.0)` (`2,525.05 ms` total, `~33.7 µs/frame`, `5,850,000` text runs, `48,000,000` bg rects).
- **Samples:** `2,498` samples (`0` lost, `10,765,571,812` approx. `cpu/cycles/P` events at `999 Hz`; SVG `28 KiB`, `sha256: bdfaa215e0a1b9845dbe1888f5bfdf98593346be842f024e90e5df7ae0de99da`).

| Self % | Symbol |
|---:|---|
| `42.38%` | `ourio_host::draw_list::build_draw_list_from_state` |
| `31.02%` | `<ourio_renderframe::surface::RenderSurface>::apply` |
| `11.94%` | `ourio_renderframe::frame::decode_frame` |
| `1.60%` | `<alloc::raw_vec::RawVecInner>::finish_grow` |
| `1.06%` | `libc.so.6` `realloc` |
| `0.93%` | `<alloc::raw_vec::RawVecInner<_>>::reserve::do_reserve_and_handle` |

The three core hot-path functions account for `85.34%` of all self samples, with standard `Vec` growth/reallocation accounting for the remainder.

---

## 6. Intel iGPU Headless Wayland Correctness Gate (**the laptop**)

Executed strictly inside an isolated private `sway 1.12` + `grim` session on **the laptop** (Intel Alder Lake-P GT2 [Iris Xe Graphics], `VK_LOADER_DRIVERS_SELECT=intel_icd*`) using the exact `target/release/rio` binary built on **the workstation** (`sha256: a12c43d135fd4b1b6de7e404283161ab38ead13dbf44f550c0f6eccb8dba2916`; zero compilation on **the laptop**).

| Run | Compositor Renderer | Mode | `grim` Capture (`1920x1080`) | Visual Inspection Result |
|---|---|---|---|---|
| Intel Test A | `WLR_RENDERER=vulkan` | `rio --plain` (3-line fish greeting) | `24,717 B` PNG, `761` unique colors | Clean text; no horizontal slicing |
| Intel Test B | `WLR_RENDERER=vulkan` | `rio` (default Ourio stack, Zellij `0.46.1`) | `91,702 B` PNG, `2,193` unique colors | **FAIL** — severe horizontal scanline slicing, ghosted rows, and broken borders across the Vulkan client surface |
| Intel Test C | `WLR_RENDERER=gles2` | `rio` (default Ourio stack, Zellij `0.46.1`) | `1920x1080` PNG | **FAIL** — same horizontal scanline slicing across the Vulkan client surface while compositor chrome stays crisp |

- **Root cause (proven in `#86`):** **Not a Sugarloaf / Ourio renderer bug.** Pixel-level inspection and A/B testing proved an upstream **Mesa `26.3.1-3` ANV + `i915` (kernel `7.3.6-arch1-2`) linear dmabuf cache-coherency defect** triggered by headless `sway 1.12` / `wlroots 0.20` only advertising `DRM_FORMAT_MOD_LINEAR` (`0,0`):
  - Corrupted captures alternate the `#0f0d0e` clear color with `#000000` in **exact 16-pixel (64-byte) horizontal runs aligned to `x % 16 == 0`** relative to the client surface origin (1–2 CPU/GPU cache lines).
  - Rebuilding `rioterm` with `--features wgpu` on **the workstation** and running `wgpu 30.0.2`'s independent `wgpu-hal` Vulkan backend reproduces the exact same horizontal scanline slicing and 64-byte `#000000` background streaking (`5/5` runs corrupted, `60–76 KiB` PNGs vs `~25 KiB` clean).
  - Reproduces even with `vkWaitForFences` before `vkQueuePresentKHR` (`8/10` runs corrupted), `INTEL_DEBUG=noccs` on both `sway` and `rio`, `INTEL_DEBUG=sync`, `ANV_QUEUE_THREAD_DISABLE=1`, `MESA_VK_WSI_PRESENT_MODE=fifo`, `MESA_VK_WSI_DEBUG=sync`/`linear`, `anv_external_memory_implicit_sync=true`, and both `WLR_RENDERER=vulkan` and `WLR_RENDERER=gles2`.
  - Control checks: OpenGL/EGL (`kitty`) on the exact same headless `sway` is 100% clean, and the exact same workstation-built `target/release/rio` binary is 100% clean on NVIDIA RTX 3090 (`nvidia_icd*`, driver `620.73.04`).
- **Owner live-display verification & disposition:** Verified clean on **the laptop**'s live tiled Wayland compositor (tiled modifier path). `#42` (`OUR-M9-3`) passes and closes; `#86` remains open as a `P2` upstream Mesa ANV / `i915` linear-dmabuf tracker.

---

## 7. Explicit Remaining Notes

1. **Upstream Intel ANV linear-dmabuf quirk (`#86`, open `P2`):** Headless `sway` (`DRM_FORMAT_MOD_LINEAR`) triggers Mesa `26.3.1` ANV + `i915` 64-byte cache-line dropouts across independent Vulkan engines (`sugarloaf` native Vulkan and `wgpu 30.0.2` Vulkan). Tracked in `#86` until resolved upstream in Mesa/kernel.
2. **Multi-frame GPU timestamp / NVIDIA P-state drop profiling (`NOT VERIFIED`):** Headless capture verified live rendering, `swaymsg` surface mapping, and `P0` Vulkan allocation on RTX 3090; per-100-frame GPU encoder timestamps (`TIMESTAMP_QUERY`) were not instrumented in this sign-off run.
