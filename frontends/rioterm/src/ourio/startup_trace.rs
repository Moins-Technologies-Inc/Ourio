//! Linux-only Ourio start-up trace bridge for `frontends/rioterm`.
//!
//! Tracks the one-shot `first_resize`, `first_render`, and
//! `first_frame_present_return` milestones pinned to the initial window.
//!
//! - When `OURIO_STARTUP_TRACE` is unset or falsy, every hook returns after a
//!   single `is_enabled()` load with zero calls into renderer/screen/scrollbar
//!   state, zero `Instant::now()` calls, zero locks, and zero allocations.
//! - When enabled, tracing never requests compositor frame callbacks or alters
//!   frame pacing or event delivery; compositor-side first-frame timing is
//!   observed externally by the benchmark harness.
//! - Non-Vulkan backends (`Cpu`, `Wgpu`) and X11 record no `first_render` or
//!   `first_frame_present_return` phase.

pub(crate) use rio_backend::sugarloaf::startup_trace::{
    first_present_completed, init_from_env, is_enabled, is_vulkan_active, mark,
    span_once, PhaseCursor,
};

use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use rio_window::window::{Window, WindowId};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static FIRST_RESIZE_DONE: AtomicBool = AtomicBool::new(false);
static FIRST_FRAME_DONE: AtomicBool = AtomicBool::new(false);
static TRACKER: Mutex<FirstFrameTracker<WindowId>> = Mutex::new(FirstFrameTracker::new());

/// Pure, testable one-shot guard pinning first-frame tracking to one window.
///
/// Only Wayland + native Vulkan windows record `first_render` and
/// `first_frame_present_return`; non-Vulkan backends and X11 record nothing.
pub(crate) struct FirstFrameTracker<Id: Copy + Eq> {
    first_window: Option<Id>,
    done: bool,
}

impl<Id: Copy + Eq> FirstFrameTracker<Id> {
    pub(crate) const fn new() -> Self {
        Self {
            first_window: None,
            done: false,
        }
    }

    /// Return `true` when this redraw should be timed as a candidate `first_render`.
    pub(crate) fn before_redraw(
        &mut self,
        enabled: bool,
        window_id: Id,
        is_wayland: bool,
        is_vulkan: bool,
    ) -> bool {
        if !enabled || self.done {
            return false;
        }
        let first_id = *self.first_window.get_or_insert(window_id);
        if window_id != first_id {
            return false;
        }
        is_wayland && is_vulkan
    }

    /// Return `true` when this redraw actually presented frame 0 and should emit
    /// `first_render` and `first_frame_present_return`.
    ///
    /// If `vulkan_presented` is `false`, the one-shot remains unarmed so the
    /// next presenting redraw of the first window is recorded.
    pub(crate) fn after_redraw(
        &mut self,
        enabled: bool,
        window_id: Id,
        vulkan_presented: bool,
    ) -> bool {
        if !enabled
            || self.done
            || self.first_window != Some(window_id)
            || !vulkan_presented
        {
            return false;
        }
        self.done = true;
        true
    }
}

/// Trace the first `WindowEvent::Resized` handling (no-op when disabled or after first resize).
#[inline]
#[must_use]
pub(crate) fn span_first_resize() -> PhaseCursor {
    span_once(&FIRST_RESIZE_DONE, "first_resize")
}

/// Return whether `window` is backed by a Wayland display handle.
#[inline]
fn is_wayland_window(window: &Window) -> bool {
    window
        .display_handle()
        .map(|h| matches!(h.as_raw(), RawDisplayHandle::Wayland(_)))
        .unwrap_or(false)
}

/// Run at the start of `WindowEvent::RedrawRequested` (single enabled-flag load when off).
#[inline]
#[must_use]
pub(crate) fn on_before_redraw(window: &Window) -> PhaseCursor {
    if !is_enabled() || FIRST_FRAME_DONE.load(Ordering::Acquire) {
        return PhaseCursor::inactive();
    }
    let should_trace = match TRACKER.lock() {
        Ok(mut guard) => guard.before_redraw(
            true,
            window.id(),
            is_wayland_window(window),
            is_vulkan_active(),
        ),
        Err(_) => false,
    };
    if should_trace {
        PhaseCursor::start("first_render")
    } else {
        PhaseCursor::inactive()
    }
}

/// Run right after `screen.render()` inside `WindowEvent::RedrawRequested`.
#[inline]
pub(crate) fn on_after_redraw(window: &Window, cursor: PhaseCursor) {
    if !is_enabled() || !cursor.is_active() {
        return;
    }
    let presented = match TRACKER.lock() {
        Ok(mut guard) => guard.after_redraw(true, window.id(), first_present_completed()),
        Err(_) => false,
    };
    if presented {
        FIRST_FRAME_DONE.store(true, Ordering::Release);
        cursor.end();
        mark("first_frame_present_return");
    } else {
        cursor.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rio_backend::sugarloaf::startup_trace::{parse_env_value, write_record};
    use std::time::{Duration, Instant};

    fn parse_line(line: &str) -> Option<(String, String, u128, u128, u128)> {
        let mut parts = line.split_whitespace();
        if parts.next()? != "ourio_startup_trace" {
            return None;
        }
        let (mut thread, mut phase, mut start_us, mut wall_us, mut end_us) =
            (None, None, None, None, None);
        for part in parts {
            let (k, v) = part.split_once('=')?;
            match k {
                "thread" => thread = Some(v.to_string()),
                "phase" => phase = Some(v.to_string()),
                "start_us" => start_us = v.parse().ok(),
                "wall_us" => wall_us = v.parse().ok(),
                "end_us" => end_us = v.parse().ok(),
                _ => return None,
            }
        }
        Some((thread?, phase?, start_us?, wall_us?, end_us?))
    }

    #[test]
    fn parse_env_flag_accepts_only_truthy_values() {
        assert!(parse_env_value(Some("1")));
        assert!(parse_env_value(Some("true")));
        assert!(parse_env_value(Some("TRUE")));
        assert!(parse_env_value(Some("yes")));
        assert!(!parse_env_value(Some("0")));
        assert!(!parse_env_value(Some("false")));
        assert!(!parse_env_value(Some("")));
        assert!(!parse_env_value(None));
    }

    #[test]
    fn write_record_emits_monotonic_wall_us_and_worker_label() {
        let origin = Instant::now();
        let mut buf = Vec::new();
        let t0 = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        let t1 = Instant::now();
        write_record(&mut buf, origin, "main", "phase_a", t0, t1);
        std::thread::sleep(Duration::from_millis(2));
        let t2 = Instant::now();
        write_record(&mut buf, origin, "worker", "vk_bootstrap", t1, t2);

        let text = String::from_utf8(buf).expect("valid utf8");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let r0 = parse_line(lines[0]).expect("line 0");
        let r1 = parse_line(lines[1]).expect("line 1");
        assert_eq!(r0.0, "main");
        assert_eq!(r0.1, "phase_a");
        assert!(r0.3 >= 1_000);
        assert_eq!(r1.0, "worker");
        assert_eq!(r1.1, "vk_bootstrap");
        assert!(r1.2 >= r0.4);
        assert!(r1.4 >= r0.4);
    }

    #[test]
    fn disabled_hooks_do_nothing_without_state_change() {
        assert!(!is_enabled());
        let gate = AtomicBool::new(false);
        let cursor = span_once(&gate, "disabled_phase");
        assert!(!cursor.is_active());
        assert!(!gate.load(Ordering::Relaxed));
        cursor.end();

        let started = PhaseCursor::start("disabled_phase");
        assert!(!started.is_active());
        started.end();
        mark("disabled_mark");

        let mut t = FirstFrameTracker::new();
        assert!(!t.before_redraw(false, 1u32, true, true));
        assert_eq!(t.first_window, None);
        assert!(!t.done);
        assert!(!t.after_redraw(false, 1u32, true));
        assert_eq!(t.first_window, None);
        assert!(!t.done);
    }

    #[test]
    fn tracker_wayland_vulkan_happy_path_runs_once() {
        let mut t = FirstFrameTracker::new();
        assert!(t.before_redraw(true, 1u32, true, true));
        assert!(t.after_redraw(true, 1u32, true));
        assert!(t.done);

        assert!(!t.before_redraw(true, 1u32, true, true));
        assert!(!t.after_redraw(true, 1u32, true));
    }

    #[test]
    fn tracker_non_presenting_redraw_leaves_oneshot_unarmed() {
        let mut t = FirstFrameTracker::new();
        assert!(t.before_redraw(true, 1u32, true, true));
        assert!(!t.after_redraw(true, 1u32, false));
        assert!(!t.done);

        assert!(t.before_redraw(true, 1u32, true, true));
        assert!(t.after_redraw(true, 1u32, true));
        assert!(t.done);

        assert!(!t.before_redraw(true, 1u32, true, true));
    }

    #[test]
    fn tracker_second_window_records_nothing() {
        let mut t = FirstFrameTracker::new();
        assert!(t.before_redraw(true, 1u32, true, true));
        assert!(!t.after_redraw(true, 1u32, false));

        assert!(!t.before_redraw(true, 2u32, true, true));
        assert!(!t.after_redraw(true, 2u32, true));
        assert!(!t.done);

        assert!(t.before_redraw(true, 1u32, true, true));
        assert!(t.after_redraw(true, 1u32, true));
        assert!(t.done);

        assert!(!t.before_redraw(true, 2u32, true, true));
        assert!(!t.after_redraw(true, 2u32, true));
    }

    #[test]
    fn tracker_non_vulkan_and_x11_record_no_first_present() {
        let mut t_cpu = FirstFrameTracker::new();
        assert!(!t_cpu.before_redraw(true, 1u32, true, false));
        assert!(!t_cpu.after_redraw(true, 1u32, false));

        let mut t_x11 = FirstFrameTracker::new();
        assert!(!t_x11.before_redraw(true, 1u32, false, true));
        assert!(!t_x11.done);
    }
}
