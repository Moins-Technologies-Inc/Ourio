//! Minimal Linux-only start-up phase clock shared between `sugarloaf` and `rioterm`.
//!
//! Disabled by default: when `OURIO_STARTUP_TRACE` is unset or falsy, every
//! function returns after a single `OnceLock::get()` check with zero
//! allocations, zero syscalls, and zero stderr writes.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// Environment variable that enables opt-in start-up phase tracing.
pub const ENV_VAR: &str = "OURIO_STARTUP_TRACE";

static ORIGIN: OnceLock<Instant> = OnceLock::new();
static VULKAN_ACTIVE: AtomicBool = AtomicBool::new(false);
static FIRST_PRESENT_STARTED: AtomicBool = AtomicBool::new(false);
static FIRST_PRESENT_COMPLETED: AtomicBool = AtomicBool::new(false);
static FIRST_RECREATE_STARTED: AtomicBool = AtomicBool::new(false);
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// Parse an environment variable value without allocating.
#[inline]
#[must_use]
pub fn parse_env_value(val: Option<&str>) -> bool {
    let Some(raw) = val else {
        return false;
    };
    let trimmed = raw.trim();
    trimmed == "1"
        || trimmed.eq_ignore_ascii_case("true")
        || trimmed.eq_ignore_ascii_case("yes")
}

/// Initialise the shared start-up clock once from `OURIO_STARTUP_TRACE`.
pub fn init_from_env() {
    let raw = std::env::var_os(ENV_VAR);
    if parse_env_value(raw.as_deref().and_then(|s| s.to_str()))
        && ORIGIN.set(Instant::now()).is_ok()
    {
        mark("main_start");
    }
}

/// Return whether process-global start-up tracing is active.
#[inline]
#[must_use]
pub fn is_enabled() -> bool {
    ORIGIN.get().is_some()
}

/// Write one structured trace line to `writer`.
pub fn write_record<W: Write>(
    writer: &mut W,
    origin: Instant,
    thread: &'static str,
    phase: &'static str,
    start: Instant,
    end: Instant,
) {
    let start_us = start.saturating_duration_since(origin).as_micros();
    let wall_us = end.saturating_duration_since(start).as_micros();
    let end_us = end.saturating_duration_since(origin).as_micros();
    let _ = writeln!(
        writer,
        "ourio_startup_trace thread={thread} phase={phase} start_us={start_us} wall_us={wall_us} end_us={end_us}"
    );
}

/// Emit a zero-duration mark on `"main"` (no-op when disabled).
#[inline]
pub fn mark(phase: &'static str) {
    let Some(&origin) = ORIGIN.get() else {
        return;
    };
    let now = Instant::now();
    let mut stderr = std::io::stderr().lock();
    write_record(&mut stderr, origin, "main", phase, now, now);
}

/// Sequential phase cursor for pure-insertion instrumentation between statements.
pub struct PhaseCursor {
    active: Option<ActiveSpan>,
}

struct ActiveSpan {
    origin: Instant,
    start: Instant,
    thread: &'static str,
    phase: &'static str,
    on_drop_flag: Option<&'static AtomicBool>,
}

impl PhaseCursor {
    /// Construct an inactive cursor (zero work on drop).
    #[inline]
    #[must_use]
    pub const fn inactive() -> Self {
        Self { active: None }
    }

    /// Return whether this cursor is actively timing a phase.
    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Start a scoped phase on `"main"` (no-op when disabled).
    #[inline]
    #[must_use]
    pub fn start(phase: &'static str) -> Self {
        Self::start_on("main", phase)
    }

    /// Start a scoped phase on an explicit static thread label.
    #[inline]
    #[must_use]
    pub fn start_on(thread: &'static str, phase: &'static str) -> Self {
        let Some(&origin) = ORIGIN.get() else {
            return Self::inactive();
        };
        Self {
            active: Some(ActiveSpan {
                origin,
                start: Instant::now(),
                thread,
                phase,
                on_drop_flag: None,
            }),
        }
    }

    /// Close the current phase (if any) without starting a new one.
    #[inline]
    pub fn pause(&mut self) {
        if let Some(span) = self.active.take() {
            finish_span(span);
        }
    }

    /// Close the current phase (if any) and immediately start `phase` on `"main"`.
    #[inline]
    pub fn next(&mut self, phase: &'static str) {
        self.pause();
        if let Some(&origin) = ORIGIN.get() {
            self.active = Some(ActiveSpan {
                origin,
                start: Instant::now(),
                thread: "main",
                phase,
                on_drop_flag: None,
            });
        }
    }

    /// Explicitly close this cursor.
    #[inline]
    pub fn end(self) {
        drop(self);
    }

    /// Discard this cursor without emitting a trace record.
    #[inline]
    pub fn cancel(mut self) {
        self.active = None;
    }
}

impl Drop for PhaseCursor {
    fn drop(&mut self) {
        self.pause();
    }
}

fn finish_span(span: ActiveSpan) {
    let end = Instant::now();
    if let Some(flag) = span.on_drop_flag {
        flag.store(true, Ordering::Release);
    }
    let mut stderr = std::io::stderr().lock();
    write_record(
        &mut stderr,
        span.origin,
        span.thread,
        span.phase,
        span.start,
        end,
    );
}

/// Start a one-shot phase guarded by `gate` (no-op when disabled or already fired).
#[inline]
#[must_use]
pub fn span_once(gate: &AtomicBool, phase: &'static str) -> PhaseCursor {
    if !is_enabled() || gate.swap(true, Ordering::Relaxed) {
        return PhaseCursor::inactive();
    }
    PhaseCursor::start(phase)
}

/// Record that the native Vulkan backend was initialised for this process.
#[inline]
pub fn mark_vulkan_active() {
    VULKAN_ACTIVE.store(true, Ordering::Release);
}

/// Return whether the native Vulkan backend was initialised.
#[inline]
#[must_use]
pub fn is_vulkan_active() -> bool {
    VULKAN_ACTIVE.load(Ordering::Acquire)
}

/// Guard the first Vulkan `present_frame`; sets `first_present_completed()` on drop.
#[inline]
#[must_use]
pub fn span_first_present() -> PhaseCursor {
    let Some(&origin) = ORIGIN.get() else {
        return PhaseCursor::inactive();
    };
    if FIRST_PRESENT_STARTED.swap(true, Ordering::Relaxed) {
        return PhaseCursor::inactive();
    }
    PhaseCursor {
        active: Some(ActiveSpan {
            origin,
            start: Instant::now(),
            thread: "main",
            phase: "vk_first_present",
            on_drop_flag: Some(&FIRST_PRESENT_COMPLETED),
        }),
    }
}

/// Return whether the first Vulkan `present_frame` completed.
#[inline]
#[must_use]
pub fn first_present_completed() -> bool {
    FIRST_PRESENT_COMPLETED.load(Ordering::Acquire)
}

/// Pure counting step: add one to `counter` only while tracing is enabled.
///
/// When `enabled` is `false` the counter is neither read nor written.
#[inline]
pub fn count_if(enabled: bool, counter: &AtomicU64) {
    if enabled {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// Count one Vulkan present the swapchain accepted (single enabled-flag load when off).
#[inline]
pub fn note_present() {
    count_if(is_enabled(), &PRESENTS);
}

/// Counter of accepted Vulkan presents since tracing was enabled (stays 0 when off).
#[inline]
#[must_use]
pub fn present_counter() -> &'static AtomicU64 {
    &PRESENTS
}

/// Guard the first Vulkan `recreate_swapchain` call.
#[inline]
#[must_use]
pub fn span_first_recreate_swapchain() -> PhaseCursor {
    span_once(&FIRST_RECREATE_STARTED, "vk_recreate_swapchain")
}
