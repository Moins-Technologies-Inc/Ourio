# OUR-M5-1 Spike: Direct Zellij `contract_version_1` `RenderFrame` IPC & Off-Screen Streaming (`OD-1`)

**Issue:** `Moins-Technologies-Inc/Ourio#24` (`OUR-M5-1`)
**Date:** 2026-12-01
**Execution host:** the workstation (Linux x86_64, Rust `1.100.0` Edition 2024, stock `/usr/bin/zellij` `0.46.1`, isolated `ZELLIJ_SOCKET_DIR` / `XDG_*` dirs; zero runs on the laptop)
**Verdict:** **VALIDATED** (direct `RenderFrame` IPC + `RenderFrameAck` pacing works cleanly against stock Zellij `v0.46.1` at `1.77 µs` p50 decode latency; furthermore, stock `v0.46.1` already ships `PaneMirror`, which streams live `WIRE_VERSION = 4` structured `RenderFrame`s and interactive input for **off-screen / unfocused-tab terminal panes**, eliminating any fork requirement for `OUR-M5` text/cell rendering)

---

## 1. Environment & Upstream Source Citations

- **Runtime verified on the workstation:**
  - `zellij --version`: `zellij 0.46.1` (`/usr/bin/zellij`)
  - `rustc +1.100.0 --version`: `rustc 1.100.0 (0ef1bc386 2026-11-09)`
  - `cargo +1.100.0 --version`: `cargo 1.100.0 (3acc79c0c 2026-11-05)`
- **Exact upstream `zellij-org/zellij` `v0.46.1` sources verified (inspected 2026-12-01):**
  - `https://raw.githubusercontent.com/zellij-org/zellij/v0.46.1/zellij-utils/src/ipc.rs`
  - `https://raw.githubusercontent.com/zellij-org/zellij/v0.46.1/zellij-utils/assets/prost_ipc/client_server_contract.rs`
  - `https://raw.githubusercontent.com/zellij-org/zellij/v0.46.1/zellij-utils/src/structured_render.rs`
  - `https://raw.githubusercontent.com/zellij-org/zellij/v0.46.1/zellij-utils/src/pane_mirror.rs`
  - `https://raw.githubusercontent.com/zellij-org/zellij/v0.46.1/zellij-server/src/pane_mirror/source.rs`
  - `https://raw.githubusercontent.com/zellij-org/zellij/v0.46.1/zellij-server/src/lib.rs`
  - `https://raw.githubusercontent.com/zellij-org/zellij/v0.46.1/zellij-server/src/route.rs`

---

## 2. Verified Zellij `v0.46.1` Wire Schema

### 2.1 Socket Path & Transport Framing (`ipc.rs`, `consts.rs`)

- **Socket path:** `<ZELLIJ_SOCKET_DIR>/contract_version_1/<session_id>` where `CLIENT_SERVER_CONTRACT_VERSION = 1` and `<session_id>` is a 12-hex-char generated ID (`SESSION_ID_LENGTH = 12`). Keep `ZELLIJ_SOCKET_DIR` short (e.g. `<= 40` bytes) so `sun_path <= 107` bytes on Linux.
- **Framing:** Every IPC message in both directions is a **4-byte little-endian `u32` byte length** followed by that exact number of protobuf3-encoded bytes (`write_protobuf_message` / `read_protobuf_message` in `ipc.rs`).

### 2.2 Protobuf3 Envelope Tags (`client_server_contract.rs`)

#### `ClientToServerMsg` (`oneof message`, wire type 2 length-delimited)

| Tag | Variant | Inner Message Fields |
|---:|---|---|
| `7` | `FirstClientConnected` | `1: CliAssets`, `2: bool is_web_client` |
| `8` | `AttachClient` | `1: CliAssets`, `2: optional uint32 tab_position_to_focus`, `3: optional PaneReference`, `4: bool is_web_client` |
| `11` | `ClientExited` | empty |
| `12` | `KillSession` | empty |
| `16` | `AttachWatcherClient` | `1: Size terminal_size`, `2: bool is_web_client` |
| `17` | `SubscribeToPaneRenders` | `1: repeated PaneId pane_ids`, `2: optional uint32 scrollback`, `3: bool ansi` |
| `23` | `KittyGraphicsSupport` | `1: bool supported`, `2: bool local_media` |
| `24` | `SixelSupport` | `1: bool supported` |
| `28` | `KittyZlibSupport` | `1: bool supported` |
| `29` | `StructuredRenderSupport` | `1: bool supported`, `2: bool row_shifts` |
| `30` | `RenderFrameAck` | `1: uint64 seq` |
| `35` | `PaneMirror` | `1: bytes payload` (`PaneMirrorViewerMessage`; **must be the first message on a dedicated socket** — ignored on attached client sockets per `route.rs:3860`) |
| `38` | `SubscribeToEvents` | `1: repeated string event_types`, `2: repeated PaneId pane_ids`, `3: repeated uint32 tab_ids`, `4: bool initial_state` |

Supporting sub-messages:
- `Size`: `1: uint32 cols`, `2: uint32 rows`.
- `CliAssets`: `6: optional Size terminal_window_size` (sufficient alone for `AttachClient`).
- `PaneId` (`oneof pane_type`): `1: uint32 terminal`, `2: uint32 plugin`.

#### `ServerToClientMsg` (`oneof message`, wire type 2 length-delimited)

| Tag | Variant | Inner Message Fields |
|---:|---|---|
| `1` | `Render` | `1: string content` (legacy ANSI path) |
| `3` | `Exit` | `1: ExitReason exit_reason`, `2: optional string payload` |
| `4` | `Connected` | empty |
| `14` | `PaneRenderUpdate` | `1: PaneId pane_id`, `2: repeated string viewport`, `3: repeated string scrollback`, `4: bool has_scrollback`, `5: bool is_initial` |
| `15` | `SubscribedPaneClosed` | `1: PaneId pane_id` |
| `20` | `RenderFrame` | `1: bytes frame` (binary `structured_render` payload) |
| `26` | `PaneMirror` | `1: bytes payload` (`PaneMirrorSourceMessage`) |
| `28` | `SessionEvent` | `1: string json` |

#### `PaneMirror` Inner Messages (`pane_mirror.rs`, `PANE_MIRROR_VERSION = 1`, `MAX_UNACKED_FRAMES = 2`)

- **`PaneMirrorViewerMessage` (`oneof message`):**
  - `1: Attach(MirrorAttachMsg)` — `1: uint32 version`, `2: repeated string capabilities` (`["structured-frame","key","bytes","paste","mouse","pin"]`), `3: PaneId target_pane_id`, `4: Size viewer_size`, `5: bool focused`, `6: bool resize_allowed`, `7: bool view_only`, `8: repeated string viewer_sessions`.
  - `2: Input(MirrorInputMsg)` — `oneof input`: `1: MirrorKeyInput`, `2: bytes bytes`, `3: bytes paste`, `4: MouseEvent`.
  - `3: Resize(MirrorResizeMsg)` — `1: Size size`, `2: bool focused`, `3: bool resize_allowed`.
  - `4: FrameAck(MirrorFrameAckMsg)` — `1: uint64 seq`.
  - `5: Detach`, `6: Park`, `7: Unpark { 1: bool resize_allowed }`.
- **`PaneMirrorSourceMessage` (`oneof message`):**
  - `1: Attached(MirrorAttachedMsg)` — `1: uint32 version`, `2: repeated string capabilities`, `3: Size pane_size`.
  - `2: Frame(MirrorFrameMsg)` — `1: bytes frame` (exact same `structured_render` `WIRE_VERSION = 4` binary format), `2: bool alternate_screen`.
  - `3: Closed(MirrorClosedMsg)` — `1: MirrorCloseReason reason`, `2: string detail`.
  - `4: PinState(MirrorPinStateMsg)` — `1: bool pinned`, `2: Size pane_size`.

### 2.3 Binary `RenderFrame` Layout (`structured_render.rs`, `WIRE_VERSION = 4`)

All multi-byte integers are little-endian. Accepted versions: `OLDEST_WIRE_VERSION = 2` through `WIRE_VERSION = 4` (scroll records require `>= 3`; grapheme cluster records require `>= 4`).

#### `FrameHeader` (48 bytes, offsets `0..48`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| `0` | 1 | `version: u8` | `4` in `v0.46.1` |
| `1` | 1 | `flags: u8` | `1<<0 = FLAG_FULL_REPAINT`, `1<<1 = FLAG_CLEAR` |
| `2` | 2 | `cols: u16` | Viewport columns |
| `4` | 2 | `rows: u16` | Viewport rows |
| `6` | 8 | `seq: u64` | Monotonic frame sequence (echoed in `RenderFrameAck`) |
| `14` | 2 | `cursor_x: u16` | 0-based cursor column |
| `16` | 2 | `cursor_y: u16` | 0-based cursor row |
| `18` | 1 | `cursor_shape: u8` | Bits `0..=6`: `0=Block`, `1=Underline`, `2=Beam`, `3=Default`; bit `7`: `CURSOR_BLINKING` |
| `19` | 1 | `cursor_visible: u8` | Non-zero = visible |
| `20` | 4 | `row_record_count: u32` | Number of 8-byte `RowRecord` entries starting at offset `48` |
| `24` | 4 | `cells_offset: u32` | 4-byte aligned start of `WireCell` array |
| `28` | 4 | `cells_len: u32` | Byte length (`cells_len % 20 == 0`, count must equal sum of `RowRecord.len`) |
| `32` | 4 | `graphics_offset: u32` | 4-byte aligned start of typed record stream |
| `36` | 4 | `graphics_len: u32` | Byte length of typed record stream |
| `40` | 4 | `sideband_offset: u32` | Start of raw ANSI/OSC sideband bytes |
| `44` | 4 | `sideband_len: u32` | Byte length of sideband |

#### `RowRecord` (8 bytes) & `WireCell` (20 bytes, `#[repr(C)]`, align 4)

- **`RowRecord`:** `y: u16` (0), `x0: u16` (2), `len: u16` (4), `pad: u16` (6).
- **`WireCell`:** `ch: u32` (0..4; `>= 0x110000` indexes `ClusterRecord` as `ch - 0x110000`), `fg: u32` (4..8), `bg: u32` (8..12), `underline_color: u32` (12..16), `attrs: u16` (16..18: `BOLD=1<<0` .. `FAST_BLINK=1<<7`, `UNDERLINE` bits `8..=10`, `ATTR_GROUP_CONTINUE=1<<11`), `width: u8` (18), `link: u8` (19; `0 = LINK_NONE`).
- **`WireColor` packing (`u32`):** high byte `0 = Default`, `1 = Named(low u8)`, `2 = Indexed(low u8)`, `3 = Rgb(r, g, b)` in bits `16..24`, `8..16`, `0..8`.

#### Typed Records in `graphics` Section (8-byte header: `kind: u8`, `medium: u8`, `pad: u16`, `payload_len: u32`; 4-byte padded)

| `kind` | Record Type | Payload Layout |
|---:|---|---|
| `0` | `GraphicsRecord::Residency` | `id: u64`, `w/h/fmt/byte_len/data_len/pad: u32×6`, `data: [u8; data_len]`; `medium`: `0=Inline`, `1=SharedFile` (`/dev/shm` path); `fmt=0` (`RGBA8`) |
| `1` | `GraphicsRecord::Placement` | `image_id: u64`, `placement_id: u64`, `cell_x/y`, `offset_x/y`, `source_x/y/w/h` (`u32×8`), `z: i32`, `pad: u32` (56 B) |
| `2` | `GraphicsRecord::DeleteImage` | `id: u64` |
| `3` | `GraphicsRecord::DeletePlacement` | `image_id: u64`, `placement_id: u64` |
| `4` | `GraphicsRecord::Clear` | empty |
| `5` | `GraphicsRecord::SixelChunk` | `cell_x/y`, `pixel_x/y/w/h`, `payload_len`, `pad` (`u32×8`), `payload` |
| `6` | `GeometryRecord` | `count: u16`, `entry_len: u16 (>=16)`, `pad: u32`, repeated 16B `PaneRect` (`x/y/cols/rows: u16×4`, `top/bottom/left/right: u8×4`, `flags: u8`, `pad: [u8;3]`; flags: `FRAMED=1<<0`, `FOCUSED=1<<1`, `WANTS_MOUSE=1<<2`, `SELECTABLE=1<<3`, `FLOATING=1<<4`, `POPUP=1<<5`, `PLUGIN_UI=1<<6`, `UNDER_FLOATING=1<<7`) |
| `7` | `LinkRecord` | `count: u16`, `entry_hdr_len: u16 (>=4)`, `pad: u32`, repeated `{ id: u8, pad: u8, uri_len: u16, uri: [u8] }` (`MAX_LINK_URI_LEN = 2048`) |
| `8` | `ScrollRecord` | `count: u16`, `entry_len: u16 (>=4)`, `pad: u32`, repeated `{ pane: u16, lines: i16 }` |
| `9` | `ClusterRecord` | `count: u16`, `entry_hdr_len: u16 (>=6)`, `pad: u32`, repeated `{ id: u16, pad: u16, text_len: u16, utf8 }` (`MAX_CLUSTER_ENTRY_LEN = 4 KiB`, `MAX_CLUSTER_RECORD_LEN = 1 MiB`) |
| `10` | `ShiftRecord` | `count: u16`, `entry_len: u16 (>=10)`, `pad: u32`, repeated `{ x/y/cols/rows/lines: u16×5 }` |

---

## 3. Live Workstation Measurements (`zellij 0.46.1`, Rust `1.100.0`)

A standalone zero-dependency Rust 2024 spike binary was compiled (`cargo build --release`) and executed on the workstation against a live isolated `/usr/bin/zellij` `0.46.1` server (`bare.kdl` with 2 tabs: `tab0` holding `terminal_0` [active] and `tab1` holding `terminal_1` [unfocused/off-screen]; `ZELLIJ_SOCKET_DIR=<work-dir>/s`, resolved socket path length `52` bytes).

### 3.1 Test 1: Direct `RenderFrame` Client + `RenderFrameAck` Flow Control

Connected to `<work-dir>/s/contract_version_1/<session-id>`, sent `AttachClient(120×40)` + `StructuredRenderSupport { supported: true, row_shifts: true }` + `KittyGraphicsSupport { supported: true, local_media: true }`, drove 60 rapid truecolor output bursts in `tab0`, and acknowledged every `RenderFrame` with `RenderFrameAck { seq }`:

| Metric | Measured Value |
|---|---|
| Live `RenderFrame`s received & acked | **64** (`seq = 0..=63`, zero disconnects) |
| First frame header | `version=4`, `flags=3` (`FULL_REPAINT \| CLEAR`), `dims=120×40`, `row_records=24`, `wire_cells=1920`, `pane_rects=1` (`focused=1`), `sideband=0` |
| Total decoded across 64 frames | `84,160` `WireCell`s, `1` `GeometryRecord` `PaneRect`, `1` `GraphicsRecord` (`Clear`), `69` non-frame control messages |
| Frame payload size | **26,480 B avg** / **38,680 B max** (single reusable `65,536 B` buffer) |
| **Decode latency (`N = 64`)** | **min `0.30 µs`** · **p50 `1.77 µs`** · **p95 `2.31 µs`** · **p99 `3.48 µs`** · **max `4.14 µs`** |
| Peak process RSS (`VmHWM`) | **`2,472 KiB` (~2.41 MiB)** |

*Observation:* Because the host PTY client in `tab0` was `80×24`, `tab0`'s pane grid was clamped to `80×24` (`1,920` cells) inside the `120×40` viewport — confirming Zellij's same-tab `min(rows, cols)` clamping behavior.

### 3.2 Test 2: Live `PaneMirror` on an Off-Screen Pane (`tab1` while `tab0` is Active)

Opened a second Unix socket to the same `contract_version_1` socket and sent `ClientToServerMsg::PaneMirror` wrapping `ViewerMessage::Attach { version: 1, target_pane_id: Terminal(1), viewer_size: 120×40 }`:

| Step | Observed Wire Result |
|---|---|
| Handshake | `SourceMessage::Attached { version: 1, pane_size: 80×24 }` |
| Initial off-screen snapshot | `SourceMessage::Frame { seq: 0, version: 4, dims: 80×24, wire_cells: 1920, pane_rects: 1, alternate_screen: false }` (full shell prompt decoded from unfocused `tab1`) |
| Pin state | `SourceMessage::PinState { pinned: false }` |
| Interactive input to off-screen pane | Sent `ViewerMessage::FrameAck { seq: 0 }` + `ViewerMessage::Input(MirrorInput::Bytes("echo OFFSCREEN_OK\r"))` |
| Incremental off-screen frames | `seq: 1` (`17` cells: `echo OFFSCREEN_OK`), `seq: 2` (`12` cells: `OFFSCREEN_OK`), `CLOSED = None` |
| **Mirror decode latency (`N = 3`)** | **min `0.40 µs`** · **p50 `0.48 µs`** · **max `2.40 µs`** |

### 3.3 Test 3: `SubscribeToPaneRenders` on Off-Screen `tab1`

Sent `ClientToServerMsg::SubscribeToPaneRenders { pane_ids: [Terminal(1)], ansi: true }` on a third socket; immediately received `ServerToClientMsg::PaneRenderUpdate { is_initial: true, viewport: 5 lines }`. Useful for plain/ANSI snapshots + scrollback lines, but lacks structured `WireCell` attributes, geometry, input routing, and ack pacing.

---

## 4. `prost` vs Zero-Dep Protobuf3 Wire Codec Evaluation

Measured directly on the workstation (`rustc 1.100.0`, Edition 2024, `.cargo/config.toml` `global-min-publish-age = "7 days"`):

| Criterion | `prost` (`0.14.6`) | Zero-Dep Hand-Rolled Wire Codec (Recommended) |
|---|---|---|
| License | `Apache-2.0` (compatible with MIT) | MIT (first-party) |
| Maintenance | Actively maintained (`tokio-rs/prost`) | First-party (~150 LOC protobuf3 wire helpers) |
| Transitive crates (`cargo tree`) | **10 external crates** (`prost`, `bytes`, `prost-derive` [proc-macro], `syn`, `quote`, `proc-macro2`, `unicode-ident`, `itertools`, `either`, `anyhow`) | **0 external crates** (`std` only) |
| Clean `cargo build --release` | **5.40 s** | **0.98 s** (5.5× faster) |
| Stripped binary size | `342.7 KiB` (3-struct stub only, no IPC/decoder) | `418.4 KiB` (full IPC client + `WIRE_VERSION = 4` decoder + `PaneMirror` + `Subscribe`) |
| Schema surface needed by Ourio | Only ~12 tags across `ClientToServerMsg`, `ServerToClientMsg`, and `PaneMirror` | Exact ~12 tags; binary `RenderFrame` itself is **not** protobuf |

**Recommendation:** Use a **zero-dependency hand-rolled protobuf3 wire codec** for `OUR-M5`. The hot path (`RenderFrame`) is already a flat binary format (`structured_render.rs`), and the protobuf wrapper only carries a tiny fixed set of tags (`AttachClient`, `StructuredRenderSupport`, `RenderFrame`, `RenderFrameAck`, `PaneMirror`, `KittyGraphicsSupport`, `SixelSupport`, `TerminalResize`, `Key`, `ClientExited`). Avoiding `prost` keeps 10 crates and a `syn` proc-macro chain out of Ourio's dependency graph while compiling 5.5× faster. Only adopt `prost` if Ourio later needs full `client_server_contract.proto` codegen.

---

## 5. `OD-1` Assessment: Off-Screen / Per-Pane Streaming (Upstream PR vs Narrow Fork)

### Key Discovery

Prior research (`docs/ourio/RESEARCH.md`) noted no `PaneId`-tagged `WireCell` streaming for off-screen tabs. Live inspection and testing of `v0.46.1` reveals that **stock Zellij `v0.46.1` already implements `PaneMirror`** (`zellij-utils/src/pane_mirror.rs`, `zellij-server/src/pane_mirror/source.rs`), which:
- Accepts external Unix socket connections on `contract_version_1` with `ClientToServerMsg::PaneMirror` as the first message.
- Streams live, paced (`MAX_UNACKED_FRAMES = 2`) `WIRE_VERSION = 4` structured `RenderFrame`s for **any terminal pane on any unfocused/off-screen tab**, without switching tabs or clamping other clients.
- Accepts `Key`, `Bytes`, `Paste`, `Mouse`, `Resize`, `Park`, `Unpark`, and `Detach` directly per pane.

### Remaining `PaneMirror` Gaps (Source-Verified in `pane_mirror.rs` & `source.rs`)

1. **No `GraphicsRecord` (Kitty/Sixel), `ShiftRecord`, or `ScrollRecord`:** `MirrorFrameEncoder` emits `WireCell`, `ClusterRecord`, `LinkRecord`, `GeometryRecord` (mouse flag), `CursorState`, and `alternate_screen`, but omits Kitty/Sixel graphics and shift/scroll records.
2. **Terminal panes only:** `serve_mirror_connection` explicitly rejects `PaneId::Plugin(_)` with `MirrorClosedReason::Rejected`.
3. **One socket per mirrored pane:** Each `PaneMirror` targets a single `PaneId` (fine for 1–16 visible Ourio splits; heavy only if mirroring dozens of hidden panes simultaneously).

### Decision Matrix for `OD-1`

| Option | Scope | Pros | Cons | Verdict |
|---|---|---|---|---|
| **A. Stock `v0.46.1` (`RenderFrame` + `PaneMirror`)** | Zero Zellij changes | Ships immediately against system `/usr/bin/zellij`; zero maintenance burden; full `WIRE_VERSION = 4` cells/links/clusters/input for off-screen terminal panes | Off-screen mirrored panes lack Kitty/Sixel graphics and `ShiftRecord`; 1 socket per mirrored pane | **Recommended baseline for `OUR-M5`** |
| **B. Targeted Upstream PR to `zellij-org/zellij`** | Extend `MirrorFrameEncoder` to forward `GraphicsRecord` + `ShiftRecord` (and optional multi-pane multiplexing) | Benefits upstream; preserves stock `zellij` packaging and WASM plugin version compatibility | Upstream review lead time | **Recommended follow-up for off-screen Kitty/Sixel parity** |
| **C. Narrow Fork of `zellij-server`** | Custom `PaneId`-tagged `RenderFrame` stream | Full control | High rebase cost (`contract_version_1` still allows breaking changes per #4896); breaks system `zellij` binary + WASM plugin exact-version check | **Not recommended** unless upstream explicitly declines Option B |

---

## 6. Limits, Gaps & Explicit `NOT TESTED` / `NOT VERIFIED` Items

- **NOT TESTED (live Kitty `Residency`/`Placement`):** In Test 1, `GraphicsRecord::Clear` (`kind = 4`, `gfx = 1`) was received and decoded, while Kitty `Residency`/`Placement` (`kind = 0`/`1`) was `0` because the spike did not send `TerminalPixelDimensions` before the APC sequence (Zellij requires non-zero cell pixel dimensions to place Kitty images). Decode logic for kinds `0..=5` was verified against `structured_render.rs` source only.
- **NOT TESTED (live rare records):** `SixelChunk` (`kind = 5`), `LinkRecord` (`kind = 7`), `ScrollRecord` (`kind = 8`), `ClusterRecord` (`kind = 9`), and `ShiftRecord` (`kind = 10`) were schema-verified against `structured_render.rs` `v0.46.1` but not individually triggered in the 64-frame burst.
- **NOT VERIFIED (scaling & resize interaction):** Concurrent `PaneMirror` scaling at `>= 20` simultaneous off-screen panes and `MirrorResize { resize_allowed: true }` interaction with `Screen::recompute_tab_size` on shared tabs were not benchmarked.
