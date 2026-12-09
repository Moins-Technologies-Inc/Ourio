//! Linux-only Ourio start-up trace bridge for `frontends/rioterm`.
//!
//! Tracks the one-shot `first_resize`, `first_render`, and
//! `first_frame_present_return` milestones pinned to the initial window, plus
//! the OUR-040 child marks `pty_child_spawned`, `first_child_damage_handled`
//! and `first_present_with_child_output`.
//!
//! - When `OURIO_STARTUP_TRACE` is unset or falsy, every hook returns after a
//!   single `is_enabled()` load with zero calls into renderer/screen/scrollbar
//!   state, zero `Instant::now()` calls, zero locks, and zero allocations.
//! - When enabled, tracing never requests compositor frame callbacks or alters
//!   frame pacing or event delivery; compositor-side first-frame timing is
//!   observed externally by the benchmark harness.
//! - Non-Vulkan backends (`Cpu`, `Wgpu`) and X11 record no `first_render` or
//!   `first_frame_present_return` phase.
//!
//! What the child marks measure:
//!
//! - `pty_child_spawned`: the first PTY child of the process was created.
//! - `first_child_damage_handled`: the main thread handled the first
//!   `TerminalDamaged` event of the process. It is not pinned to a window or
//!   a context: with one start-up window this is that window's first child.
//! - `first_present_with_child_output`: the end of the first redraw of the
//!   first window that began after that damage was handled and during which
//!   the swapchain accepted a Vulkan present. A redraw that presents nothing
//!   does not count. Non-Vulkan backends never record it.

pub(crate) use rio_backend::sugarloaf::startup_trace::{
    first_present_completed, init_from_env, is_enabled, is_vulkan_active, mark,
    present_counter, span_once, PhaseCursor,
};

use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use rio_window::window::{Window, WindowId};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

static FIRST_RESIZE_DONE: AtomicBool = AtomicBool::new(false);
static FIRST_FRAME_DONE: AtomicBool = AtomicBool::new(false);
static TRACKER: Mutex<FirstFrameTracker<WindowId>> = Mutex::new(FirstFrameTracker::new());
static PTY_CHILD_SPAWNED: AtomicBool = AtomicBool::new(false);
static CHILD_PRESENT_DONE: AtomicBool = AtomicBool::new(false);
static CHILD_OUTPUT: Mutex<ChildOutputTracker<WindowId>> =
    Mutex::new(ChildOutputTracker::new());

/// Pure one-shot gate: `true` exactly once, and only while tracing is enabled.
///
/// When `enabled` is `false` the gate is neither read nor written.
#[inline]
pub(crate) fn fire_once(enabled: bool, gate: &AtomicBool) -> bool {
    enabled && !gate.swap(true, Ordering::Relaxed)
}

/// Pure one-shot state for `first_child_damage_handled` and
/// `first_present_with_child_output`, pinned to the first window that redraws.
///
/// A redraw counts as "with child output" only when it started after the
/// first child damage was handled and the count of accepted Vulkan presents
/// changed between its start and its end. The damage itself is not tied to a
/// window: any context's first damage arms the first window.
pub(crate) struct ChildOutputTracker<Id: Copy + Eq> {
    first_window: Option<Id>,
    damage_seen: bool,
    armed: bool,
    presents_at_arm: u64,
    done: bool,
}

impl<Id: Copy + Eq> ChildOutputTracker<Id> {
    pub(crate) const fn new() -> Self {
        Self {
            first_window: None,
            damage_seen: false,
            armed: false,
            presents_at_arm: 0,
            done: false,
        }
    }

    /// Record a handled child damage; `true` only for the first one.
    pub(crate) fn damage_handled(&mut self) -> bool {
        !std::mem::replace(&mut self.damage_seen, true)
    }

    /// Arm the next `after_redraw` when child damage was handled before this redraw;
    /// `presents` is the count of accepted presents at the start of the redraw.
    pub(crate) fn before_redraw(&mut self, window_id: Id, presents: u64) {
        let first_id = *self.first_window.get_or_insert(window_id);
        self.armed = !self.done && self.damage_seen && window_id == first_id;
        self.presents_at_arm = presents;
    }

    /// Return `true` once: the first armed redraw of the first window during which
    /// the count of accepted presents moved on from the value seen at its start.
    pub(crate) fn after_redraw(&mut self, window_id: Id, presents: u64) -> bool {
        let presented = presents != self.presents_at_arm;
        let armed = std::mem::replace(&mut self.armed, false);
        if !armed || self.first_window != Some(window_id) || !presented {
            return false;
        }
        self.done = true;
        true
    }
}

/// Arm `tracker` for one redraw of `window_id` unless the mark was already written.
pub(crate) fn child_redraw_begin<Id: Copy + Eq>(
    done: &AtomicBool,
    tracker: &Mutex<ChildOutputTracker<Id>>,
    window_id: Id,
    presents: &AtomicU64,
) {
    if done.load(Ordering::Acquire) {
        return;
    }
    if let Ok(mut guard) = tracker.lock() {
        guard.before_redraw(window_id, presents.load(Ordering::Relaxed));
    }
}

/// Close one redraw of `window_id`; `true` once, when the mark is to be written.
pub(crate) fn child_redraw_end<Id: Copy + Eq>(
    done: &AtomicBool,
    tracker: &Mutex<ChildOutputTracker<Id>>,
    window_id: Id,
    presents: &AtomicU64,
) -> bool {
    if done.load(Ordering::Acquire)
        || !tracker.lock().is_ok_and(|mut guard| {
            guard.after_redraw(window_id, presents.load(Ordering::Relaxed))
        })
    {
        return false;
    }
    done.store(true, Ordering::Release);
    true
}

/// Mark the first PTY child spawn (single enabled-flag load when off).
#[inline]
pub(crate) fn on_pty_child_spawned() {
    if fire_once(is_enabled(), &PTY_CHILD_SPAWNED) {
        mark("pty_child_spawned");
    }
}

/// Mark the first handled child damage (single enabled-flag load when off).
///
/// Called for every `TerminalDamaged` event, whichever window or context it
/// belongs to; only the first one of the process is marked.
#[inline]
pub(crate) fn on_child_damage_handled() {
    if !is_enabled() || CHILD_PRESENT_DONE.load(Ordering::Acquire) {
        return;
    }
    if CHILD_OUTPUT
        .lock()
        .is_ok_and(|mut guard| guard.damage_handled())
    {
        mark("first_child_damage_handled");
    }
}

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
///
/// Also arms `first_present_with_child_output` for this redraw.
#[inline]
#[must_use]
pub(crate) fn on_before_redraw(window: &Window) -> PhaseCursor {
    if !is_enabled() {
        return PhaseCursor::inactive();
    }
    child_redraw_begin(
        &CHILD_PRESENT_DONE,
        &CHILD_OUTPUT,
        window.id(),
        present_counter(),
    );
    if FIRST_FRAME_DONE.load(Ordering::Acquire) {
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
    if !is_enabled() {
        return;
    }
    if cursor.is_active() {
        let presented = match TRACKER.lock() {
            Ok(mut guard) => {
                guard.after_redraw(true, window.id(), first_present_completed())
            }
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
    if child_redraw_end(
        &CHILD_PRESENT_DONE,
        &CHILD_OUTPUT,
        window.id(),
        present_counter(),
    ) {
        mark("first_present_with_child_output");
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

    #[test]
    fn fire_once_fires_exactly_once_when_enabled() {
        let gate = AtomicBool::new(false);
        assert!(fire_once(true, &gate));
        assert!(gate.load(Ordering::Relaxed));
        assert!(!fire_once(true, &gate));
        assert!(!fire_once(true, &gate));
    }

    #[test]
    fn fire_once_disabled_leaves_gate_untouched() {
        let gate = AtomicBool::new(false);
        assert!(!fire_once(false, &gate));
        assert!(!gate.load(Ordering::Relaxed));
        assert!(fire_once(true, &gate));
    }

    #[test]
    fn disabled_child_hooks_change_no_state() {
        assert!(!is_enabled());
        on_pty_child_spawned();
        on_child_damage_handled();
        assert!(!PTY_CHILD_SPAWNED.load(Ordering::Relaxed));
        assert!(!CHILD_PRESENT_DONE.load(Ordering::Relaxed));
        let guard = CHILD_OUTPUT.lock().expect("tracker lock");
        assert!(!guard.damage_seen);
        assert!(!guard.armed);
        assert!(!guard.done);
        assert_eq!(guard.presents_at_arm, 0);
        assert_eq!(guard.first_window, None);
    }

    #[test]
    fn child_damage_is_reported_once() {
        let mut t = ChildOutputTracker::<u32>::new();
        assert!(t.damage_handled());
        assert!(!t.damage_handled());
        assert!(!t.damage_handled());
    }

    #[test]
    fn child_output_damage_before_redraw_marks_that_present_once() {
        let mut t = ChildOutputTracker::new();
        assert!(t.damage_handled());
        t.before_redraw(1u32, 1);
        assert!(t.after_redraw(1u32, 2));
        assert!(t.done);

        t.before_redraw(1u32, 2);
        assert!(!t.after_redraw(1u32, 3));
    }

    #[test]
    fn child_output_redraw_without_damage_marks_nothing() {
        let mut t = ChildOutputTracker::new();
        t.before_redraw(1u32, 0);
        assert!(!t.after_redraw(1u32, 1));
        assert!(!t.done);
    }

    #[test]
    fn child_output_damage_during_redraw_waits_for_next_redraw() {
        let mut t = ChildOutputTracker::new();
        t.before_redraw(1u32, 0);
        assert!(t.damage_handled());
        assert!(!t.after_redraw(1u32, 1));
        assert!(!t.done);

        t.before_redraw(1u32, 1);
        assert!(t.after_redraw(1u32, 2));
    }

    #[test]
    fn child_output_redraw_without_a_new_present_marks_nothing() {
        // Frame 0 was presented long ago (count 5); this redraw presents nothing.
        let mut t = ChildOutputTracker::new();
        assert!(t.damage_handled());
        t.before_redraw(1u32, 5);
        assert!(!t.after_redraw(1u32, 5));
        assert!(!t.done);

        t.before_redraw(1u32, 5);
        assert!(t.after_redraw(1u32, 6));
        assert!(t.done);
    }

    #[test]
    fn child_output_present_before_the_redraw_does_not_count() {
        let mut t = ChildOutputTracker::new();
        assert!(t.damage_handled());
        t.before_redraw(1u32, 0);
        assert!(!t.after_redraw(1u32, 0));
        // A present between two redraws belongs to neither.
        t.before_redraw(1u32, 9);
        assert!(!t.after_redraw(1u32, 9));
        assert!(!t.done);
    }

    #[test]
    fn child_output_arm_does_not_outlive_its_redraw() {
        let mut t = ChildOutputTracker::new();
        assert!(t.damage_handled());
        t.before_redraw(1u32, 3);
        assert!(!t.after_redraw(1u32, 3));
        assert!(!t.after_redraw(1u32, 4));
        assert!(!t.done);
    }

    #[test]
    fn child_output_redraw_of_another_window_does_not_arm() {
        let mut t = ChildOutputTracker::new();
        t.before_redraw(1u32, 0);
        assert!(!t.after_redraw(1u32, 1));
        assert!(t.damage_handled());

        t.before_redraw(2u32, 1);
        assert!(!t.after_redraw(1u32, 2));
        assert!(!t.done);
    }

    #[test]
    fn child_output_second_window_marks_nothing() {
        let mut t = ChildOutputTracker::new();
        t.before_redraw(1u32, 0);
        assert!(!t.after_redraw(1u32, 1));
        assert!(t.damage_handled());

        t.before_redraw(2u32, 1);
        assert!(!t.after_redraw(2u32, 2));
        assert!(!t.done);

        t.before_redraw(1u32, 2);
        assert!(!t.after_redraw(2u32, 3));
        assert!(!t.done);

        t.before_redraw(1u32, 3);
        assert!(t.after_redraw(1u32, 4));
    }

    #[test]
    fn child_redraw_glue_reads_the_present_counter_per_redraw() {
        let done = AtomicBool::new(false);
        let tracker = Mutex::new(ChildOutputTracker::new());
        let presents = AtomicU64::new(7);
        assert!(tracker.lock().expect("tracker lock").damage_handled());

        // Redraw that presents nothing: no mark, although frames were presented before.
        child_redraw_begin(&done, &tracker, 1u32, &presents);
        assert!(!child_redraw_end(&done, &tracker, 1u32, &presents));
        assert!(!done.load(Ordering::Relaxed));

        // Redraw during which one present is accepted: the mark, once.
        child_redraw_begin(&done, &tracker, 1u32, &presents);
        presents.fetch_add(1, Ordering::Relaxed);
        assert!(child_redraw_end(&done, &tracker, 1u32, &presents));
        assert!(done.load(Ordering::Relaxed));

        child_redraw_begin(&done, &tracker, 1u32, &presents);
        presents.fetch_add(1, Ordering::Relaxed);
        assert!(!child_redraw_end(&done, &tracker, 1u32, &presents));
    }

    #[test]
    fn child_redraw_glue_does_nothing_once_done() {
        let done = AtomicBool::new(true);
        let tracker = Mutex::new(ChildOutputTracker::new());
        let presents = AtomicU64::new(0);
        assert!(tracker.lock().expect("tracker lock").damage_handled());
        child_redraw_begin(&done, &tracker, 1u32, &presents);
        presents.fetch_add(1, Ordering::Relaxed);
        assert!(!child_redraw_end(&done, &tracker, 1u32, &presents));
        let guard = tracker.lock().expect("tracker lock");
        assert!(!guard.armed);
        assert_eq!(guard.first_window, None);
    }

    #[test]
    fn child_redraw_end_leaves_the_tracker_alone_once_done() {
        let done = AtomicBool::new(true);
        let tracker = Mutex::new(ChildOutputTracker::new());
        let presents = AtomicU64::new(0);
        {
            let mut guard = tracker.lock().expect("tracker lock");
            assert!(guard.damage_handled());
            guard.before_redraw(1u32, 0);
            assert!(guard.armed);
        }
        presents.fetch_add(1, Ordering::Relaxed);
        assert!(!child_redraw_end(&done, &tracker, 1u32, &presents));
        let guard = tracker.lock().expect("tracker lock");
        assert!(guard.armed);
        assert!(!guard.done);
    }

    #[test]
    fn present_counter_counts_only_while_enabled() {
        use rio_backend::sugarloaf::startup_trace::{count_if, note_present};
        let counter = AtomicU64::new(0);
        count_if(false, &counter);
        assert_eq!(counter.load(Ordering::Relaxed), 0);
        count_if(true, &counter);
        count_if(true, &counter);
        assert_eq!(counter.load(Ordering::Relaxed), 2);

        assert!(!is_enabled());
        note_present();
        assert_eq!(present_counter().load(Ordering::Relaxed), 0);
    }
}
