# Ourio Start-Up Performance Report (OUR-039, Slice 0)

Baseline commit: `98802618cf` (`ouro/main`, `ourio 0.1.1 (rioterm 0.6.0)`) plus Slice 0 `OURIO_STARTUP_TRACE` instrumentation.
Execution host: **the workstation** (AMD Ryzen 9 5950X, 16c/32t, 94 GiB RAM; NVIDIA GeForce RTX 3090, driver `620.73.04`, Linux `6.18.65-1-lts`).
Raw artifacts: kept outside the repository under `<artifacts>/ourio/perf-101/slice0-r3/` (`trace-phases`, `check-quiet`) and `<artifacts>/ourio/perf-101/slice0-r2/` (`cold-warm`, cross-terminal `first-frame`, `t-exit`).

## 1. Method and Environment

- **Compositor:** private headless `sway 1.12` (`WLR_BACKENDS=headless`, `WLR_LIBINPUT_NO_DEVICES=1`, `WLR_RENDERER=vulkan`, `output HEADLESS-1 resolution 1920x1080 scale 1`, `xwayland disable`, `default_border none`) with a private `XDG_RUNTIME_DIR` inside the task directory (validated as a UNIX socket outside `/run/user/`; child envs use an explicit allow-list without `SWAYSOCK`/`DISPLAY`).
- **Pre-seeding:** before timed batches, every terminal ran one clean-exit (`t-exit`) launch in its private home so `sugarloaf-vulkan.cache` and driver caches were equally warm across `ourio-plain`, `ourio-stack`, `kitty`, and `foot`.
- **In-process phase tracing (`OURIO_STARTUP_TRACE=1`) and external compositor first frame (`slice0-r3`):** safe `std::time::Instant` spans in `sugarloaf` (`#[doc(hidden)]`) and `frontends/rioterm` emit `(thread, phase, start_us, wall_us, end_us)` on stderr (`0` stderr bytes verified when unset via `check-quiet`), pinned to the initial window without altering frame pacing or event delivery. The compositor-side first frame (`first_frame_commit_ms`) is observed externally from the first commit of a real rendered buffer on the `xdg_toplevel` surface in `WAYLAND_DEBUG=client`, timestamped on arrival with a monotonic clock (`WAYLAND_DEBUG=client` adds an estimated `~5 ms` perturbation to `trace-phases` timings).
- **Launch-to-shell readiness (`shell_ready_ms`):** during `trace-phases`, the held-open command prints `OURIO_BENCH_PROBE_OK 0123456789` and writes `1\n` to a per-run FIFO watched alongside stderr by `select()` (zero polling). `shell_ready_ms` marks the shell process starting inside the terminal (plain) or inside Zellij's pane (stack), not anything drawn on screen.
- **Cross-terminal real first frame (`first-frame`, `slice0-r2`):** interleaved round-robin (2 warmups + 20 recorded runs) with `WAYLAND_DEBUG=client` lines timestamped on arrival (`time.perf_counter()`). Single-pixel placeholder buffers (`wp_single_pixel_buffer_manager_v1.create_u32_rgba_buffer`) are recorded separately as `first_placeholder_commit_ms` and do not stop the run; each terminal stays alive until its first real rendered buffer (`wl_shm`, `zwp_linux_dmabuf_v1`, or `EGLSurface`) commits on the `xdg_toplevel` surface.
- **Launch-to-exit (`t-exit`, `slice0-r2`) & direct teardown:** `/bin/sh -c ': > marker'` waited via Linux `pidfd_open` + `poll` (20/20 markers per terminal), with `vk_context_drop`, `vk_shared_drop`, and `exiting_teardown` timed directly in Ourio.
- **Cold vs warm (`cold-warm`, `slice0-r2`):** 5 pairs on `ourio-plain`, each deleting a fresh private `HOME`/`XDG_CACHE_HOME`/`__GL_SHADER_DISK_CACHE_PATH`/`MESA_SHADER_CACHE_DIR` before the cold run, then running warm immediately against that populated directory.
- **Calm-host gate, GPU state & measurement precision:** every run checks 1-minute load `<= 12.0` before launching and records per-run `load_1m` and `nvidia-smi --query-gpu=clocks.gr,pstate`. On this shared host, deterministic CPU phases are repeatable to about `±0.3–1.5 ms`, whereas the large Vulkan driver calls (`vk_create_instance`, `vk_create_device`, `vk_create_swapchain`) vary by about `±15–25 ms`; `slice0`, `slice0-r2`, and `slice0-r3` agree within that range (for example, plain `first_frame_present_return` is `245.17 ms` in `slice0-r3` vs `269.17 ms` in `slice0-r2`). Sign convention for paired differences: `(other_terminal - ourio-plain)` and `(cold - warm)`.

## 2. Wall-Clock Phase Breakdown (`OURIO_STARTUP_TRACE=1`, Batch `slice0-r3`)

Interleaved `ourio-plain` and `ourio-stack` (Zellij `0.46.1`, Atuin absent), 2 warmups + 20 recorded runs each, pre-seeded caches, with `WAYLAND_DEBUG=client` enabled to record `first_frame_commit_ms` externally (`~5 ms` estimated logging perturbation).
Conditions: `0/40` recorded runs over load `12.0` (`load_1m` `10.27–10.89`, med `10.46`, `0` calm timeouts; initial load `23.83` waited until calm). Per-run GPU: plain `P0 1695–1725 MHz` (20/20); stack `P0 1695–1725 MHz` (17/20), `P3 1155–1185 MHz` (2/20), `P5 1080 MHz` (1/20).

| Phase | Plain med (ms) | Plain min | Plain IQR | Stack med (ms) | Stack min | Stack IQR |
|---|---:|---:|---:|---:|---:|---:|
| `cli_parse` | 0.07 | 0.07 | 0.01 | 0.07 | 0.06 | 0.01 |
| `config_load` | 7.17 | 6.93 | 0.33 | 7.26 | 6.86 | 0.51 |
| `logger_setup` | 0.02 | 0.01 | 0.00 | 0.02 | 0.01 | 0.00 |
| `ourio_host_init` | 0.04 | 0.03 | 0.01 | 0.23 | 0.20 | 0.04 |
| `env_setup` | 0.03 | 0.03 | 0.00 | 0.04 | 0.03 | 0.01 |
| `event_loop_build` | 0.81 | 0.65 | 0.12 | 0.81 | 0.67 | 0.13 |
| `clipboard_new` | 0.06 | 0.04 | 0.02 | 0.06 | 0.04 | 0.01 |
| `font_library_new` | 11.17 | 9.64 | 1.78 | 11.42 | 10.06 | 1.67 |
| `create_window` | 0.27 | 0.22 | 0.09 | 0.29 | 0.21 | 0.09 |
| `vk_entry_load` | 0.18 | 0.14 | 0.08 | 0.18 | 0.14 | 0.08 |
| `vk_create_instance` | **95.01** | 85.24 | 25.29 | **93.51** | 84.38 | 13.43 |
| `vk_create_surface` | 0.01 | 0.00 | 0.01 | 0.01 | 0.00 | 0.01 |
| `vk_pick_physical_device` | 1.68 | 1.33 | 0.19 | 1.62 | 1.30 | 0.38 |
| `vk_create_device` | **64.02** | 59.25 | 3.44 | **64.24** | 58.16 | 3.90 |
| `vk_create_pipeline_cache` | 0.06 | 0.05 | 0.01 | 0.07 | 0.04 | 0.01 |
| `vk_create_swapchain` | **44.11** | 28.68 | 11.19 | **44.96** | 28.91 | 13.90 |
| `vk_create_frames` | 0.92 | 0.89 | 0.02 | 0.93 | 0.91 | 0.03 |
| `renderer_new` | 3.23 | 2.92 | 0.65 | 3.28 | 2.70 | 0.90 |
| `context_manager_start` | 4.15 | 3.41 | 0.49 | 4.10 | 3.61 | 0.81 |
| `vk_recreate_swapchain` | 1.88 | 1.62 | 0.23 | 1.92 | 1.66 | 0.34 |
| `first_render` | 5.18 | 4.67 | 0.60 | 5.00 | 4.37 | 0.78 |
| *unaccounted to present* | 0.92 | 0.83 | 0.10 | 0.92 | 0.79 | 0.10 |
| **`first_frame_present_return` (in-process)** | **245.17** | **222.36** | **28.87** | **244.06** | **226.69** | **20.93** |
| *present-return stderr arrival* | 249.73 | 226.57 | 28.56 | 248.39 | 231.27 | 21.39 |
| **`first_frame_commit_ms` (external)** | **248.32** | **225.38** | **28.83** | **247.17** | **229.79** | **21.00** |
| **`shell_ready_ms` (FIFO)** | **241.84** | **218.41** | **30.07** | **444.01** | **422.95** | **21.01** |

- **Vulkan share (per-run medians):** `vk_create_instance + vk_create_device + vk_create_swapchain` is **84.35%** (IQR `1.17%`) of `first_frame_present_return` in plain and **83.71%** (IQR `1.42%`) in stack; full `sugarloaf_new` (`213.54 ms` plain / `210.55 ms` stack) is **87.06%** (plain) / **86.54%** (stack).
- **Equal-cache parity & shell-start offset:** with both homes pre-seeded (`vk_create_pipeline_cache` `0.06–0.07 ms`, `renderer_new` `3.23` vs `3.28 ms`), paired `(ourio-stack - ourio-plain)` `first_frame_commit_ms` is **-4.48 ms** (IQR `28.43 ms` — statistically zero difference for frame 0). In plain mode, `shell_ready_ms` precedes `first_frame_commit_ms` by **-6.53 ms** paired (min `-18.38`, IQR `0.98 ms`); in stack mode, `shell_ready_ms` trails `first_frame_commit_ms` by **+200.41 ms** paired (min `+185.72`, IQR `13.36 ms`; `+185.0 ms` paired in `slice0-r2`), and paired `(ourio-stack - ourio-plain)` `shell_ready_ms` is **+197.57 ms** (min `+165.23`, IQR `28.34 ms`).
- **Main-thread CPU vs wall at `first_frame_present_return` (`/proc/<pid>/task`, quantised to `10 ms` at `CLK_TCK=100`):**
  - `ourio-plain`: main-thread CPU med `200.0 ms` (`utime 40.0`, `stime 150.0`, IQR `22.5 ms`); per-run `(wall - main_cpu)` off-CPU wait med **49.72 ms** (min `32.36`, IQR `18.60 ms`).
  - `ourio-stack`: main-thread CPU med `190.0 ms` (`utime 45.0`, `stime 150.0`, IQR `12.5 ms`); per-run off-CPU wait med **53.99 ms** (min `36.69`, IQR `11.45 ms`, `rio` process only).

## 3. Cold vs Warm Shader/Pipeline Cache (`ourio-plain`, 5 pairs, Batch `slice0-r2`)

Conditions: `0/5` cold and `0/5` warm runs over load `12.0` (`load_1m` `9.76–11.59`). Per-run GPU: cold `P0 1695–1965 MHz`, warm `P0 1695–1965 MHz`. Two cold runs (`r2, r3`) had transient host stalls pushing whole-startup completion to `798–843 ms`; the isolated pipeline sum `renderer_new + first_render` separates the cache effect cleanly.

| Metric | Cold med (ms) | Cold min | Cold IQR | Warm med (ms) | Warm min | Warm IQR | Paired `(cold - warm)` med |
|---|---:|---:|---:|---:|---:|---:|---:|
| Whole start-up to frame 0 (`slice0-r2`) | 392.67 | 329.49 | 412.57 | 314.38 | 251.06 | 58.05 | +126.22 ms (IQR 239.32) |
| `renderer_new + first_render` | **101.05** | 95.78 | 163.31 | **22.56** | 17.46 | 9.36 | **+83.51 ms** (min +75.66) |
| `renderer_new` | 54.04 | 52.50 | 85.85 | 11.16 | 8.38 | 3.14 | — |
| `first_render` | 47.01 | 43.28 | 47.99 | 10.88 | 8.91 | 4.24 | — |

Held-open runs exit via `SIGTERM`, so `sugarloaf-vulkan.cache` is absent in both cold and warm runs here; the `+83.51 ms` paired penalty isolates NVIDIA's driver `GLCache`.

## 4. Cross-Terminal Comparison (Interleaved, 20 Runs Each, Pre-Seeded, Batch `slice0-r2`)

**Real first rendered frame (`WAYLAND_DEBUG=client` on `xdg_toplevel`):**
Conditions: `load_1m` `9.34–13.56` (med `10.47–10.87`; `5/80` runs exceeded `12.0`: 1 each for plain/stack/kitty, 2 for foot). Per-run GPU: `P0 1695–1965 MHz` (plain/stack/kitty), plus `P5 285–1695 MHz` on foot.

| Terminal | Real rendered commit event | All med (ms) | Calm `<=12` med | Min (ms) | IQR (ms) | Max (ms) | Paired `(term - plain)` med |
|---|---|---:|---:|---:|---:|---:|---:|
| Foot `1.28.0` | `700x494` `wl_shm` CPU glyph buffer (pre-tile) | **22.93** | 22.84 (n=18) | 21.79 | 0.87 | 30.74 | -268.11 ms |
| Kitty `0.51.1` | `1920x1080` `EGLSurface` / dmabuf * | **185.69** | 185.32 (n=19) | 158.74 | 32.91 | 589.69 | -101.92 ms |
| Ourio `--plain` | `800x490` Vulkan glyph frame (pre-tile) | **290.22** | 293.33 (n=19) | 211.27 | 44.36 | 575.15 | — |
| Ourio stack (Zellij) | `800x490` Vulkan blank frame (pre-tile, pre-Zellij UI) | **285.77** | 294.38 (n=19) | 216.40 | 72.27 | 498.15 | -12.65 ms |

*\*Kitty placeholder commit and unequal window size:* Kitty commits a `wp_single_pixel_buffer_manager_v1` 1x1 black placeholder at med **94.80 ms** (min `92.46`, IQR `10.82 ms`) before EGL init; that early placeholder maps the window so Sway tiles Kitty to `1920x1080` before its first real rendered commit, whereas Foot (`700x494`) and Ourio (`800x490`) commit before tiling. The comparison is therefore not at equal window size, and this bias favours Ourio, so Kitty's `-101.92 ms` lead is if anything understated.

**Launch-to-exit (`t-exit`, `pidfd` wait, Batch `slice0-r2`) & direct Vulkan teardown:**
Conditions: `0/20` runs over load `12.0` across all 4 terminals (`load_1m` `9.23–11.85`, med `10.45–10.71`, `0` calm timeouts). Per-run GPU: `P0 1695–1965 MHz` (plain/stack/kitty), plus `P5 930 MHz` on foot. `20/20` markers verified per terminal.

| Terminal | Med (ms) | Min (ms) | IQR (ms) | Max (ms) | Paired `(term - plain)` med | Direct teardown (`vk_context_drop` + `vk_shared_drop`) |
|---|---:|---:|---:|---:|---:|---|
| Foot `1.28.0` | **25.07** | 23.81 | 1.60 | 80.97 | -297.31 ms | — |
| Kitty `0.51.1` | **249.40** | 218.83 | 48.33 | 683.87 | -78.03 ms | — |
| Ourio `--plain` | **333.27** | 258.39 | 111.21 | 503.12 | — | `2.56` + **`41.17`** = **44.79 ms** med (`min 37.38`, `exiting_teardown 0.00 ms`) |
| Ourio stack (Zellij) | **567.02** | 480.05 | 61.17 | 1093.29 | +220.17 ms | `2.79` + **`42.23`** = **44.97 ms** med (`min 38.71`, `exiting_teardown 0.00 ms`) |

`vk_shared_drop` (`device_wait_idle` + `vkDestroyDevice` + `vkDestroyInstance`; unloading the Vulkan loader runs just after this span and is not included) alone takes **41.17 ms** (min `34.86`, IQR `47.10`) in `--plain` and **42.23 ms** (min `36.08`, IQR `22.65`) in stack mode, executing synchronously when `self.router.routes.remove(&window_id)` drops the last route (`exiting_teardown` inside `Application::exiting()` is `0.00 ms`).

## 5. Candidate Gate Evaluation (H1–H3)

| Candidate | Plan Gate (`OUR-039`) | Measured Result (`slice0-r3`) | Verdict |
|---|---|---|---|
| **H1:** Overlap PTY + shell/Zellij launch with Vulkan init | Wall time from launch to first shell/Zellij prompt; promote to Slice 2b if `Sugarloaf::new` + `ContextManager::start` serialization adds `>= 25 ms` | `sugarloaf_new` (`213.54` plain / `210.55 ms` stack) serializes before `context_manager_start` (`4.15` / `4.10 ms`). `shell_ready_ms` marks shell process start (not drawn output): in plain mode it precedes frame 0 (`-6.53 ms` paired); in stack mode it trails frame 0 by **`+200.41 ms`** paired (`+185.0 ms` paired in `slice0-r2`) | **GATE MET** — largest user-visible gain is `~185–200 ms` in stack mode and none in plain mode for a fast shell; Zellij's own draw time after shell start is unmeasured |
| **H2 / Slice 2:** Overlapped Vulkan instance bootstrap | Promote Slice 2 only if `EventLoop::build` + `Clipboard::new` + `FontLibrary::new` + `create_window` `>= 10 ms`; `AC-2` requires `>= 10 ms` `t_first_frame` median improvement over `>= 20` runs | **12.28 ms** med (min `10.64`, IQR `2.03 ms`) plain; **12.56 ms** med (min `11.03`, IQR `1.88 ms`) stack (`font_library_new` is `11.17 / 11.42 ms`) | **STRUCTURAL GATE MET, AC-2 UNDECIDABLE AT MEASURED NOISE** — `~12.3–12.6 ms` ceiling is below `first_frame_commit_ms` IQR (`21–29 ms`) and `±15–25 ms` Vulkan driver variance |
| **H3:** Deferred initial swapchain on tiling compositors | Promote only if `vk_recreate_swapchain` `>= 5 ms` | **1.88 ms** med (min `1.62`, IQR `0.23 ms`) plain; **1.92 ms** med (min `1.66`, IQR `0.34 ms`) stack | **GATE NOT MET** — skip H3 |

## 6. Options That Could Change the Order of Magnitude

Evidence-graded options for attacking the `~203–214 ms` Vulkan init floor (no recommendation; strictly what current evidence supports):

- **`SUPPORTED BY DATA` — Overlap PTY + shell/Zellij spawn with `Sugarloaf::new` (`H1`):** `sugarloaf_new` blocks `context_manager_start` for `211–214 ms` while stack `shell_ready_ms` trails frame 0 by `+200.41 ms` paired (`+185.0 ms` in `slice0-r2`). Cannot lower cold window frame-0 below `~245 ms`, and gives no visible gain in plain mode for a fast shell, but directly targets stack-mode time-to-shell.
- **`SUPPORTED BY DATA` — Implicit `libVkLayer_MESA_device_select.so` (`OD-2`, incremental only):** `#96` DWARF profiles attributed `9.05–9.34%` of startup CPU (`~18–20 ms`) to Mesa's implicit layer; bounded to `~18–20 ms` (cannot change order of magnitude).
- **`SUPPORTED BY DATA` (ceiling) / `HYPOTHESIS` (architecture) — Warm resident process / single-instance window creation (`OUR-023`/`OUR-026`) if `VkShared` (`Entry` + `Instance` + `Device`) is shared across windows:** `vk_create_instance` (`95.0 ms`) + `vk_create_device` (`64.0 ms`) + `font_library_new` (`11.2 ms`) + `config_load` (`7.2 ms`) = **`~177 ms`** is one-time per-process work; today `Router::create_window` re-runs `VulkanContext::new` per window (`vk_create_swapchain` `44.1 ms` would still run per surface).
- **`HYPOTHESIS` — Render frame 0 with existing `CpuContext` (`softbuffer` `wl_shm` + `tiny-skia`) while initializing `VulkanContext` on a background thread, then hot-swap:** Foot's `22.9 ms` `wl_shm` commit plus Ourio's pre-Vulkan phases (`~19.6 ms`) suggest a `~25–35 ms` frame-0 ceiling in principle if `softbuffer` -> `VkSurfaceKHR` handoff works cleanly without surface-role conflicts. Unmeasured in Ourio.
- **`HYPOTHESIS` — OpenGL/EGL backend (`sugarloaf/wgpu` `WGPU_BACKEND=gl` or native EGL/GLES3):** Kitty (`EGLSurface` on the same RTX 3090, at `1920x1080`) achieves `185.7 ms` real first frame (`158.7 ms` min) and `#96` Alacritty achieved `189 ms` `t-exit` (`164 ms` min), roughly `~80–105 ms` faster than Ourio's Vulkan path, not a `25 ms` CPU-SHM path; `wgpu` GL overhead in Ourio is unmeasured.
- **`SPECULATION` — Trimming `vkCreateInstance` / `vkCreateDevice` / `vkCreateSwapchainKHR` flags or extensions:** `vulkan.rs` already requests minimal Vulkan 1.3 structs and extensions with `VK_LOADER_DRIVERS_SELECT=nvidia_icd*`; changing present mode or swapchain image count to reduce `vk_create_swapchain`'s `44–45 ms` wait is unmeasured speculation.

## 7. Limits and Unverified Items

- **Alacritty and WezTerm:** not installed on the workstation; not done.
- **Atuin:** absent on the workstation; stack mode ran as Ourio + Zellij only.
- **`perf` DWARF capture:** not done in Slice 0 (used `/proc/<pid>/task` `10 ms`-quantised CPU snapshots + `#96` DWARF profiles).
- **Immediate `grim` captures in `slice0-r2`:** removing the `0.4 s` post-commit sleep caused `grim` to fire immediately on client commit arrival before Sway composited the buffer (`6,121 B` each); non-blank glyph rendering was visually verified in `slice0/` screenshots.
- **`cold-warm` `sugarloaf-vulkan.cache` (`slice0-r2`):** held-open runs exit via `SIGTERM`, so `cold-warm` isolates NVIDIA's driver `GLCache` only (`sugarloaf-vulkan.cache` adds `~8 ms` separately).

## 8. What This Means for the Next Slices

1. **84% of warm time to first presented frame is three Vulkan driver calls** (`vk_create_instance` `95.0 ms`, `vk_create_device` `64.0 ms`, `vk_create_swapchain` `44.1 ms`), including **~50–54 ms of per-run off-CPU wait** on the main thread.
2. **Slice 1 (hex colour parser)** remains a clean, zero-`unsafe` win on `config_load` (`7.17 ms`, IQR `0.33 ms`, `~5–6 ms` realistic gain).
3. **H1 is the highest-leverage next slice for stack mode:** overlapping `ContextManager::start` with `Sugarloaf::new` targets `~185–200 ms` of stack-mode shell-start delay (none in plain mode for a fast shell; Zellij's draw time after shell start unmeasured).
4. **Defer Slice 2 (H2) and skip H3:** H2's `12.3–12.6 ms` ceiling is undecidable against `21–29 ms` `first_frame_commit_ms` IQR and `±15–25 ms` Vulkan variance (and does not justify `unsafe` FFI + 2 reviewers); H3 (`1.88–1.92 ms`) fails its `5 ms` gate.
5. **For owner decision `OD-1` (Slice 3):** `OD-1` would skip only `vk_shared_drop` (about **41–42 ms** at exit, `min 34.9 ms`), and it is **not user-visible** because the window is unmapped before that teardown work runs inside `routes.remove(&window_id)` (`Application::exiting()` is `0.00 ms`).

## 9. Zellij Start-Up Decomposition (OUR-040, Slice 0, AC-0)

Plan: `plans/ouro-terminal/OUR-040-parallel-shell-start.md` in the hub (sections 1.9 and 7). Base: `bc6ee0a571` (`ourio-v0.1.2`) plus the Slice 0 trace points; no start-up order was changed.
Execution host: **the workstation** (hardware as in the header; Linux `6.18.65-1-lts`), Zellij `0.46.1`, Python `3.14.10`, sway `1.12` (trace run only).
Raw data, kept outside the repository: `<artifacts>/ourio/perf-101/our040-s0/` (`probe-r1` to `probe-r8`, one `probe_runs.json` per batch; `trace/trace_phases.json`; `evidence/`; `analyse.py` and `analyse_review.py` recompute every figure of this section from those files; `SCRUB-NOTE.md` lists the path replacements made in the logs).

### 9.1 Method

- **Probe:** `scripts/ourio-zellij-start-probe.py` starts `zellij --config-dir <dir>` (the managed default configuration) in a bare PTY: no compositor, no Ourio. Home, configuration, data, cache and socket directories are private; the private home is kept between runs, so the plug-in cache is warm (2 warm-up rounds, as in section 2).
- **Replies:** the probe classifies each query Zellij writes and answers from a fixed table in the forms Ourio's terminal core uses (foreground `#123456`, background `#abcdef`, cell 9 x 20 px, 88 x 24 cells, after the resize 213 x 54). These sizes are synthetic, not Ourio's.
- **Arms:** `immediate` (AC-0 item 1); `today` (immediate replies and a resize 4 ms after spawn; the product's own first resize ends 2.46 ms after spawn, 9.7); `212`, `500`, `1000`, `2000`: every reply from the first main-thread-only query on is held until T ms after spawn, then released in order, then one resize (0.05 ms later, median).
- **Pane's shell:** a helper that writes to a FIFO at once (shell-start time, the method of `shell_ready_ms`), then reads its input until T + 2 s (nobody types, so every byte is a stray), then asks Zellij for colours and sizes and reads the size of its own PTY.
- **Controls** (5 runs each per batch): `typed` (the probe types 3 bytes; the counter reports 3 in 15 of 15), `never` (no reply at all; colours and pixel size wrong in 15 of 15), `1000-noresize` (late replies without a resize), `background` (server only).
- **Stored:** labels, counts and numbers only; no bytes read from the PTY. Every started process was killed and checked after each run: 0 left over in 1,138 runs (all batches).
- **Load gate:** 1-minute load at most 12, 30 minutes of waiting per batch, then the batch goes on. Three AC-0 batches were recorded because the host was busy with other work: `r1` (45 of 140 recorded runs inside the gate, load 6.88 to 69.86), `r2` (104 of 140, 4.66 to 31.80), `r5` (140 of 140, 2.77 to 9.11). The batch with the most runs inside the gate is the primary one (`r5`); the others are shown after it. No run was removed.

### 9.2 AC-0 Results

Batch `r5`, 2 warm-ups and 20 recorded runs per arm, arms interleaved, load 2.77 to 9.11 (0 of 140 over 12). Slow-down = paired per round, arm minus `immediate`.

| Arm | Shell start med (ms) | Min | IQR | Max | Slow-down med (IQR; min to max) | Stray bytes in pane | Colours right [a] | Pixel size right | Pane left at old size |
|---|---:|---:|---:|---:|---|---:|---:|---:|---:|
| `immediate` | 213.40 | 205.07 | 8.85 | 230.33 | reference | 0 | 20/20 | 20/20 | no resize |
| `today` | 211.61 | 200.68 | 12.59 | 290.84 | -0.81 (15.26; -23.83 to +77.88) | 0 | 20/20 | 20/20 | 0/20 |
| `212` | 212.39 | 204.64 | 6.19 | 248.37 | **+0.30** (10.00; -18.96 to +37.99) | **0** | 20/20 | 20/20 | **1/20** |
| `500` | 210.71 | 201.82 | 9.36 | 234.97 | -2.20 (12.31; -14.03 to +27.33) | **0** | 20/20 | 20/20 | 0/20 |
| `1000` | 212.05 | 201.22 | 13.63 | 265.70 | -0.56 (8.99; -22.38 to +57.38) | **0** | 20/20 | 20/20 | 0/20 |
| `2000` | 214.05 | 204.57 | 12.70 | 238.87 | -0.28 (16.37; -20.94 to +32.18) | **0** | 20/20 | 20/20 | 0/20 |

[a] In the held arms this column cannot fail: Zellij forwards the pane's colour queries to the outer terminal (9.3) and the probe answers them fresh, after the release. It can fail only when the terminal does not answer at all (the `never` control).

Replies were really held in 20 of 20 runs of each held arm (9 replies per run, released at T + 0.08 ms, median; at most T + 0.48 ms).

Earlier batches (same arms, 20 recorded runs each; most runs outside the gate):

| Batch | Runs inside gate | `212` shell med (ms) | `212` slow-down med (IQR) | Stray bytes, any held arm | Colours and pixel size right | Pane left at old size (`212` / `500` / `1000` / `2000`) |
|---|---:|---:|---|---:|---|---|
| `r1` | 45/140 | 224.18 | +1.91 (37.27) | 0 | 80/80 | 2/20, 1/20, 0/20, 0/20 |
| `r2` | 104/140 | 223.97 | +1.25 (48.18) | 0 | 80/80 | 5/20, 1/20, 0/20, 0/20 |

In `r1` and `r2` the replies were really held in 19, 20, 19, 19 and in 18, 20, 20, 20 of the 20 runs (`212`, `500`, `1000`, `2000`); in the others Zellij's queries came after T. Of the 7 runs left at the old size in the `212` arm of these two batches, 3 were such not-held runs (1 in `r1`, 2 in `r2`), which is case 1 of 9.5.

"Pane left at old size" is not one of the three checks AC-0 names; see 9.5.

### 9.3 What Zellij Writes and What It Waits For

- **Queries, in wire order** (the same in 1,123 of 1,123 runs): colour scheme, **text-area size in pixels** (main-thread-only), cell size in pixels, background colour, foreground colour, mode 2026, two graphics queries, program status, mode 2027, primary device attributes. All arrive in one write, 92.61 ms after spawn (median, `immediate`; min 87.65). The fence therefore goes up with Zellij's first query and holds all 9 answers.
- **Bytes before the first reply:** 323 (min 281, max 333) with immediate replies. With held replies Zellij does not wait: it had written 6,618 to 7,777 bytes (medians, `500` to `2000`) and started the shell before any answer came. The plan's 1 MiB read buffer is far from a limit.
- **Late replies are used, not typed:** no byte reached the pane's shell in any of the 418 recorded runs with held replies (T from 100 to 2000 ms and never, all batches). In `1000-noresize` the pane's PTY carries the right pixel size afterwards (15 of 15); in `never` it carries 0 x 0.
- **Plan hypothesis 16 is false for 0.46.1:** Zellij does not answer a pane's colour and pixel queries from stored values. It forwards each one to the outer terminal, followed by a device-attributes query, and passes the answer back (for the text area: the whole terminal's, not the pane's). So the colour check can only fail when the terminal does not answer at that moment. What Zellij stores is the pixel size it writes into the pane's PTY; "pixel size right" above includes that value.
- After a resize Zellij asks for the text-area and cell pixel sizes again.

### 9.4 Server Start Versus Client Attach

| Step (batch `r5`, `immediate`, n = 20) | Median (ms) | Min | IQR |
|---|---:|---:|---:|
| Spawn to server socket present | 91.01 | 86.24 | 4.70 |
| Spawn to first byte from the client (the queries follow 1.15 ms later, paired median) | 91.24 | 86.53 | 4.45 |
| Server socket present to shell start | 120.57 | 114.27 | 6.20 |
| Spawn to shell start | 213.40 | 205.07 | 8.85 |
| Server only (`attach --create-background`, n = 5): spawn to shell start | 212.10 | 196.44 | 4.25 |

The shell starts as late with no client and no terminal at all as with one. The time after our spawn is the server's own (about 91 ms until it listens, about 121 ms more until the shell runs); the client and the terminal's answers are not on that path. This agrees with the 0 ms slow-down of 9.2.

### 9.5 Finding Outside the AC-0 Rule: a Resize During Zellij's Start Can Be Lost

In some runs the pane stayed at the size from before the resize (88 x 22 cells in a 213 x 54 terminal) until the end of the run, 2 s later. Two separate cases:

1. **Immediate replies, resize only** (`r3`, `r4`, `r6`, `r7`; 460 recorded runs, resize from 10 to 400 ms after spawn, load 0.12 to 9.35). A resize shortly before the client's first output is lost: 116 of 116 between 30 and 0 ms before it, 20 of 50 between 40 and 30 ms before, 3 of 9 up to 5 ms after. Further away: 1 of 85 earlier, 0 of 200 later. By time after spawn on this host: 50 ms 0/20, 55 ms 9/20, 60 ms 17/20, 65 to 85 ms 100/100, 90 ms 14/20, 100 ms 0/20. In these runs Zellij did not ask for the pixel sizes again (0 of 140 lost runs). The 10 lost runs of the held arms in which nothing was held belong here too (0 of 10 asked again; 9 of them within 27 ms before to 2 ms after the first output, one 92 ms before it on the busy host).
2. **Held replies released together with the resize** (`r1`, `r2`, `r5`, `r6`, `r8`; 388 recorded runs in which replies were really held). Here Zellij did ask for the pixel sizes again (102 of 103 lost runs) and received the new ones, and the pane still kept the old size. What decides is T relative to Zellij's shell start:

   | T (release and resize) relative to Zellij's shell start | Pane left at old size |
   |---|---:|
   | more than 100 ms before | 3/27 |
   | 20 to 100 ms before | **100/112** |
   | 0 to 20 ms before | 0/50 |
   | after | 0/199 |

   The first loss lies 24.9 ms before shell start; between 25 and 80 ms before, 98 of 100 runs lost the resize. By T on a calm host, held runs only (`r5`, `r6`, load 2.77 to 9.11): 100 ms 0/15, 150 ms 17/19, 175 ms 19/20, 190 ms 9/20, 212 ms 1/20. (At 100 ms the 5 runs where the queries came after T all lost the resize: case 1.) The same resize with immediate replies was never lost at 175 and 190 ms (0 of 40).
3. **Order at T does not matter** (`r8`, resize first, replies 0.04 ms later, load 7.15 to 11.95; held runs only): 150 ms 19/20, 175 ms 19/19, 190 ms 12/20, 212 ms 1/20.

**What this means for design A.** Figures from the trace of 9.7 (stack mode, n = 20):

- **Today's order is safe.** The first resize starts 0.71 ms and ends 2.46 ms after the spawn (medians; latest end 9.13 ms). In the probe a resize 4 ms after spawn was never lost (0 of 60), nor one at 10 to 40 ms (0 of 80).
- **Design A puts the resize next to the cliff.** With the spawn moved to the start of `sugarloaf_new`, the first resize would start about 224 ms after the spawn (median; minimum 196), and the held replies are released at about the same moment. Zellij's shell starts about 210 ms after the spawn (median; 187 to 220). At the median that is about 13 ms on the safe side and about 33 ms from the band above. Paired per run: in 5 of the 20 traced runs the resize would already come before the shell start (by up to 14.1 ms), 11 ms from the first loss observed.
- **A slip of about 35 ms moves the typical start into the band where almost every run lost the resize.** Things that shift the two times against each other: CPU contention between Zellij and Vulkan set-up (not measured here), a busy host, a cold cache, a faster GPU set-up. The probe shows the effect of a busy host alone at T = 212 ms: 1/20 held runs lost on the calm host, 1/19 and 3/18 on the busy one.
- **Spawning after device selection would be worse.** That window is about 118 ms (115 ms in plain mode); the resize would start about 123 ms after the spawn (minimum 101), about 86 ms before the shell start: inside the band in 16 of the 20 traced runs (2 earlier still, 2 within 20 ms of the shell start).
- Not shown by the probe: Ourio's real order and spacing of release and resize, and whether releasing the replies well before the resize avoids case 2 (not tried).

### 9.6 AC-0 Verdict

- **Predicted gain** (212 ms minus the paired slow-down of the `212` arm, batch `r5`, n = 20): median **211.70 ms**, quartiles 207.30 to 217.30, min 174.01, max 230.96. Other batches: `r2` 210.75 (quartiles 175.67 to 223.85, min -130.02, max 245.82), `r1` 210.09 (189.69 to 226.96, min -1.52, max 376.58).
- **Stop conditions as written** (a reply byte in the pane's shell, or colours or pixel size wrong, in an arm up to 1000 ms): none, in all three batches. The `2000` arm is clean too. The colour check has no force in the held arms (note [a] of 9.2).
- **Verdict: no named stop condition; owner decision (9.5).** The rule's three checks pass and the gain is above 100 ms, but this is not recorded as a Go: design A as planned places the resize and the release about 13 ms from a timing band in which Zellij 0.46.1 lost the resize in 100 of 112 runs, and the rule does not name that fault. In the affected runs every value Zellij reports is consistent, but for the old size. If "pixel size wrong" is read to include it, the `212` arm fails in all three batches (1, 2 and 5 of 20) and `500` in two (1 of 20 each), and the rule says Stop. The plan treats the subject under AC-5 and owner brief OD-P4, which was not asked. The probe's `summary` command still prints `go`: it implements the rule as written and nothing more.
- Not covered, as the plan says: CPU contention between Zellij and Vulkan set-up (AC-2 only).

### 9.7 New Trace Points in Ourio

Release build in the private headless compositor of section 1, 2 warm-ups and 20 recorded runs per mode, `WAYLAND_DEBUG=client` on, load 7.50 to 11.74 (0 of 40 over 12). In-process times from `main_start`; `shell_ready_ms` is the external clock from launch.

| Mark or difference | Plain med (ms) | Min | IQR | Stack med (ms) | Min | IQR |
|---|---:|---:|---:|---:|---:|---:|
| `sugarloaf_new` start | 13.72 | 12.89 | 0.96 | 13.88 | 12.04 | 0.38 |
| `context_manager_start` start | 231.19 | 209.77 | 31.85 | 233.77 | 205.92 | 18.82 |
| Window between the two (what the spawn could move) | 217.57 | 196.18 | 30.07 | 219.51 | 191.99 | 18.44 |
| `pty_child_spawned` (new) | 234.88 | 213.09 | 32.03 | 237.17 | 209.31 | 18.92 |
| `first_frame_present_return` | 243.20 | 220.61 | 31.85 | 244.32 | 216.55 | 18.86 |
| `first_child_damage_handled` (new) | 243.23 | 220.65 | 31.83 | 320.24 | 288.73 | 25.68 |
| `first_present_with_child_output` (new; earlier definition [b]) | 244.23 | 221.64 | 31.66 | 321.20 | 289.48 | 26.10 |
| `first_child_damage_handled` minus `pty_child_spawned` | 7.56 | 6.91 | 0.20 | 83.18 | 67.78 | 5.74 |
| `shell_ready_ms` minus `pty_child_spawned` (two clocks) | 3.81 | 3.50 | 0.21 | 210.41 | 187.26 | 9.51 |
| `shell_ready_ms` | 238.67 | 217.22 | 31.61 | 448.28 | 408.82 | 25.30 |

- Each new mark appears once in 40 of 40 runs (the third under the earlier definition [b]). With `OURIO_STARTUP_TRACE` unset the same binary writes 0 stderr bytes (`check-quiet`).
- The first resize (`first_resize`) starts 0.71 ms and ends 2.46 ms after `pty_child_spawned` in stack mode (medians, n = 20; min 0.66 and 1.75, max 1.03 and 9.13).
- `first_child_damage_handled` is the first `TerminalDamaged` event of the process, whichever window or context it belongs to; with one start-up window that is the first child's.
- [b] `first_present_with_child_output` was corrected after this run. Then it was written at the end of the first redraw that began after the child damage once any frame had been presented, even if that redraw presented nothing. Now it needs a Vulkan present accepted by the swapchain during that redraw (`sugarloaf/src/context/vulkan.rs`, one inserted line). The row above is the earlier definition and was not measured again in stack mode (no new Zellij runs). Check of the corrected mark, plain mode, same private compositor, terminal left running 4 s: each of the three new marks once in 10 of 10 runs, the present 0.94 to 4.64 ms after the damage (median 1.13; load 28 at the start, outside the gate, so no timing claim). Under the benchmark, on a busy host (load 44 to 45, gate timed out), the corrected mark appeared in 3 of the 15 runs that reached the damage mark: the benchmark stops the terminal as soon as it has the first frame and the shell start, which can come before the mark. Changing that belongs to `scripts/ourio-startup-bench.py` and was not done. The row is not a baseline for later slices; the mark must be measured again in stack mode, with a benchmark that waits for it, before any figure cites it.
- Zellij needs the same time under Ourio as in the bare PTY: 210.41 ms from spawn to shell start here, 213.40 ms in 9.2.
- The window is 219.51 ms at this commit (the plan's 212 ms was read from the older raw data). The predicted gain keeps the plan's 212 ms.

### 9.8 Limits and Unverified Items

- **`pty_first_event` is dropped, pending a plan amendment.** The plan places it in "the frontend's event-listener implementation" without editing `rio-vt`. The only implementation the frontend uses is `EventProxy` in `rio-vt/src/event/mod.rs`, and that crate has no access to the tracer without a new feature link. What it was to show is covered by `first_child_damage_handled` minus `pty_child_spawned` (9.7) and by the probe's time of the first output (9.4).
- **One hook sits in `sugarloaf`, which the plan's non-goal excludes.** The corrected `first_present_with_child_output` mark needs to know that a present was accepted, so one line was inserted in the present call (`sugarloaf/src/context/vulkan.rs`) with a counter in `sugarloaf/src/startup_trace.rs`. With tracing off it costs one enabled-flag load per present and changes no behaviour. The plan records this as an exception.
- In the probe the held answers carry the size from before the resize, and the two events of instant T are 0.05 ms apart. Ourio's real order and spacing are not verified. Not tried: replies released well before the resize.
- The reason for either lost-resize case inside Zellij is not established; only the timing is measured. Other Zellij versions were not tested.
- The tracer records no sizes: that the resize ending 2.46 ms after the spawn is the one carrying the tiled size is not verified.
- "Synchronized output in use" was seen in every run with a redraw after the replies (360 of 360 in the six arms of the three AC-0 batches); in `1000-noresize` nothing is redrawn after the release, so it cannot be seen there.
- Timings under load (`r1`, `r2`) are noisy: single runs up to 5,392 ms. Medians and paired differences are used throughout.
- The probe gained fields and arm names between batches (`r1` has no `resize_applied` field; `analyse.py` derives it from the stored PTY size). The run logic did not change.
- Not measured: Intel GPU, a machine with few cores, Atuin (absent on the workstation).

## 10. Vulkan Startup Note: Mesa Implicit Device-Select Layer (`E613` / `OD-2`)

On Linux systems where Mesa is installed alongside another Vulkan driver (such as NVIDIA), the Vulkan loader implicitly loads `libVkLayer_MESA_device_select.so` during `vkCreateInstance`. In `#96` startup profiles, that implicit layer accounted for roughly `~18–20 ms` (`9.05–9.34%` of startup CPU samples).

Per owner decision `E613` (`OD-2`), Ourio **intentionally leaves Mesa's implicit Vulkan device-selection layer under user/system control**:

- Ourio does **not** set `NODEVICE_SELECT=1` or `VK_LOADER_LAYERS_DISABLE` itself, does not mutate its process environment for the Vulkan loader, and does not add an Ourio config key to suppress the layer.
- Leaving loader selection under user/system control preserves standard same-type multi-GPU selection and `MESA_VK_DEVICE_SELECT_FORCE_DEFAULT_DEVICE=1` behaviour, and avoids leaking loader environment variables into child shells.
- Users on single-GPU or hybrid setups who want to test bypassing Mesa's implicit device-select layer can set `NODEVICE_SELECT=1` (or `VK_LOADER_LAYERS_DISABLE=*device_select*`) in their own environment when launching Ourio, for example:

```sh
NODEVICE_SELECT=1 ourio
```
