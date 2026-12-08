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
