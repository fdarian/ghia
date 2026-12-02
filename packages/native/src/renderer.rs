//! GPUIX retained renderer for napi desktop hosts and GPUI's browser platform.
//!
//! Mutation-based API: React's reconciler sends individual mutations
//! (createElement, appendChild, setStyle, etc.) instead of a full JSON tree.
//! Rust maintains a RetainedTree and rebuilds GPUI elements from it each frame.
//!
//! Desktop lifecycle:
//!   const renderer = new GpuixRenderer(eventCallback)
//!   renderer.init({ title: 'My App', width: 800, height: 600 })
//!   renderer.applyBatch(bytes)            // one atomic React commit, a wire-format Uint8Array
//!   startFrameLoop(renderer)             // macOS wakes on vsync; Win/Linux polls UI thread
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use futures::channel::oneshot;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
use futures::{channel::mpsc, StreamExt as _};
use gpui::AppContext as _;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use napi::bindgen_prelude::*;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use napi::JsDeferred;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use napi_derive::napi;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use wasm_bindgen::JsCast as _;

use crate::accessibility::{apply_a11y_click, apply_accessibility};
use crate::batch::BatchOp;
use crate::css::length::LengthContext;
use crate::custom_elements::{CustomElementRegistry, CustomRenderContext};
use crate::events::app_region::AppRegion;
use crate::element_tree::EventPayload;
use crate::retained_tree::{Dirty, InternedStyle, RetainedTree, StyleTable};
use crate::style::StyleDesc;
use crate::text::font_family::Fonts;
use crate::text::white_space::StyledWhiteSpace as _;
use crate::text::{selectable_text, selection_frame_reset, SharedSelection};
use crate::theme::Theme;
use crate::window_map::WindowMap;

/// The Window menu items act on the focused window, and the root element is the
/// only place in GPUIX that has one. `crate::app_menu` owns everything else.
#[cfg(target_os = "macos")]
fn with_window_menu_actions(root: gpui::Div) -> gpui::Div {
    use crate::app_menu::{CloseWindow, MinimizeWindow, ZoomWindow};
    use gpui::prelude::*;

    root.on_action(|_: &MinimizeWindow, window, _cx| window.minimize_window())
        .on_action(|_: &ZoomWindow, window, _cx| window.zoom_window())
        .on_action(|_: &CloseWindow, window, _cx| window.remove_window())
}

#[cfg(not(target_os = "macos"))]
fn with_window_menu_actions(root: gpui::Div) -> gpui::Div {
    root
}

pub(crate) fn parse_font_style(value: &str) -> Option<gpui::FontStyle> {
    match value.trim().to_ascii_lowercase().as_str() {
        "normal" => Some(gpui::FontStyle::Normal),
        "italic" => Some(gpui::FontStyle::Italic),
        "oblique" => Some(gpui::FontStyle::Oblique),
        _ => None,
    }
}

/// Parse a CSS font-weight value (string or number) into a GPUI FontWeight.
/// Accepts named keywords ("bold", "semibold"), numeric strings ("700"),
/// and raw numbers (700). Falls back to 400 (normal) for unrecognized values.
pub(crate) fn parse_font_weight(value: &crate::style::FontWeightValue) -> gpui::FontWeight {
    match value {
        crate::style::FontWeightValue::Num(n) => gpui::FontWeight((*n as f32).clamp(1.0, 1000.0)),
        crate::style::FontWeightValue::Str(s) => {
            let lower = s.trim().to_ascii_lowercase();
            match lower.as_str() {
                "100" | "thin" => gpui::FontWeight(100.0),
                "200" | "extralight" | "extra-light" => gpui::FontWeight(200.0),
                "300" | "light" => gpui::FontWeight(300.0),
                "400" | "normal" => gpui::FontWeight(400.0),
                "500" | "medium" => gpui::FontWeight(500.0),
                "600" | "semibold" | "semi-bold" => gpui::FontWeight(600.0),
                "700" | "bold" => gpui::FontWeight(700.0),
                "800" | "extrabold" | "extra-bold" => gpui::FontWeight(800.0),
                "900" | "black" => gpui::FontWeight(900.0),
                _ => lower
                    .parse::<f32>()
                    .map(|n| gpui::FontWeight(n.clamp(1.0, 1000.0)))
                    .unwrap_or(gpui::FontWeight(400.0)),
            }
        }
    }
}

/// Abstracted event callback shared by desktop, browser, and test renderers.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) type EventCallback = Arc<dyn Fn(EventPayload) + Send + Sync>;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) type EventCallback = Rc<dyn Fn(EventPayload)>;

fn raw_dimension_u32(value: f64, label: &str) -> std::result::Result<u32, String> {
    if !value.is_finite() || value <= 0.0 || value.fract() != 0.0 || value > u32::MAX as f64 {
        return Err(format!(
            "Image {label} must be a positive integer, got {value}"
        ));
    }
    Ok(value as u32)
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn dimension_u32(value: f64, label: &str) -> Result<u32> {
    raw_dimension_u32(value, label).map_err(Error::from_reason)
}

pub(crate) fn raw_element_id(id: f64) -> std::result::Result<u64, String> {
    if !id.is_finite() || id < 0.0 || id.fract() != 0.0 || id > 9_007_199_254_740_991.0 {
        return Err(format!("Invalid element id: {id}"));
    }
    Ok(id as u64)
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn to_element_id(id: f64) -> Result<u64> {
    raw_element_id(id).map_err(Error::from_reason)
}

thread_local! {
    #[cfg(target_os = "macos")]
    static MAC_PLATFORM: RefCell<Option<Rc<gpui_macos::MacPlatform>>> = const { RefCell::new(None) };
    #[cfg(target_os = "macos")]
    pub(crate) static GPUI_APP: RefCell<Option<gpui::ApplicationHandle>> = const { RefCell::new(None) };
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    static WEB_APP: RefCell<Option<gpui::ApplicationHandle>> = const { RefCell::new(None) };
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    static WEB_WINDOW: RefCell<Option<gpui::WindowHandle<GpuixView>>> = const { RefCell::new(None) };
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    static PENDING_DEBUG_OVERLAY: RefCell<Option<gpui::DebugFrameOverlayMode>> =
        const { RefCell::new(None) };
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    static PENDING_WINDOW_KEY_EVENTS: RefCell<Option<(bool, bool, u64)>> =
        const { RefCell::new(None) };
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    static PENDING_WINDOW_SELECTION_CHANGE: RefCell<Option<(bool, u64)>> =
        const { RefCell::new(None) };
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    static PENDING_WINDOW_APPEARANCE_CHANGE: RefCell<Option<(bool, u64)>> =
        const { RefCell::new(None) };
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    static PENDING_FOCUS_ELEMENT: RefCell<Option<u64>> = const { RefCell::new(None) };
    /// Shared scroll handles — GpuixView writes here during render(),
    /// platform-local handlers read from here for programmatic scroll control.
    /// ScrollHandle is Rc<RefCell<...>> so its methods (set_offset, offset,
    /// scroll_to_item) work without an App context.
    ///
    /// Per window: host ids are allocated by each renderer, so two windows have an element with the
    /// same id.
    static SCROLL_HANDLES: RefCell<WindowMap<gpui::ScrollHandle>> = RefCell::new(WindowMap::default());
    static VIRTUAL_LIST_STATES: RefCell<WindowMap<gpui::ListState>> = RefCell::new(WindowMap::default());
    /// The `visibleRange` reporters of the lists in `VIRTUAL_LIST_STATES`, for a write that moves one.
    static VIRTUAL_LIST_REPORTERS: RefCell<WindowMap<Rc<crate::visible_range::RangeReporter>>> = RefCell::new(WindowMap::default());
    /// `SCROLL_HANDLES` and `VIRTUAL_LIST_STATES` as the last forced pass of a read left them: a frame that
    /// skips the content it forced drops the scrollers in it from both, see [`keep_scroll_state`].
    static KEPT_SCROLL_HANDLES: RefCell<WindowMap<gpui::ScrollHandle>> = RefCell::new(WindowMap::default());
    static KEPT_VIRTUAL_LIST_STATES: RefCell<WindowMap<gpui::ListState>> = RefCell::new(WindowMap::default());
    /// Virtual-list scrolls queued for the next `GpuixView::render`, applied
    /// AFTER `VirtualListEntry::sync` splices that frame's child changes.
    ///
    /// Never applied eagerly: JS computes row indices against the child list it
    /// just committed, but that commit only reaches `gpui::ListState` when the
    /// next render splices it in. An eager `scroll_to` would be shifted a
    /// second time by `splice_focusable` and land on the wrong row.
    static PENDING_VIRTUAL_LIST_SCROLLS: RefCell<WindowMap<gpui::ListOffset>> =
        RefCell::new(WindowMap::default());
}

/// Drops what the scroll mirrors hold for a window that closed.
pub(crate) fn forget_scroll_state(window: gpui::WindowId) {
    SCROLL_HANDLES.with(|cell| cell.borrow_mut().forget(window));
    VIRTUAL_LIST_STATES.with(|cell| cell.borrow_mut().forget(window));
    VIRTUAL_LIST_REPORTERS.with(|cell| cell.borrow_mut().forget(window));
    KEPT_SCROLL_HANDLES.with(|cell| cell.borrow_mut().forget(window));
    KEPT_VIRTUAL_LIST_STATES.with(|cell| cell.borrow_mut().forget(window));
    PENDING_VIRTUAL_LIST_SCROLLS.with(|cell| cell.borrow_mut().forget(window));
}

const SELECTION_SCROLL_TICK_MS: u64 = 24;
const SELECTION_SCROLL_EDGE_PX: f32 = 36.0;
const SELECTION_SCROLL_MAX_STEP_PX: f32 = 24.0;

/// Signed list scroll step for a pointer near a viewport edge.
fn selection_scroll_step(
    bounds: gpui::Bounds<gpui::Pixels>,
    position: gpui::Point<gpui::Pixels>,
) -> f32 {
    let height = f32::from(bounds.size.height);
    if height <= 0.0 {
        return 0.0;
    }
    let edge = SELECTION_SCROLL_EDGE_PX.min(height / 6.0);
    if edge <= 0.0 {
        return 0.0;
    }
    let y = f32::from(position.y);
    let top = f32::from(bounds.top());
    let bottom = f32::from(bounds.bottom());
    let scaled = |penetration: f32| {
        let progress = (penetration / edge).clamp(0.0, 1.0);
        SELECTION_SCROLL_MAX_STEP_PX * progress * progress
    };
    if y < top + edge {
        -scaled(top + edge - y)
    } else if y > bottom - edge {
        scaled(y - (bottom - edge))
    } else {
        0.0
    }
}

/// The window point `position` in the space the list `list_id` lays out in. `None` where the
/// list has no box or a transform flattens it.
fn list_local_pointer(
    window: gpui::WindowId,
    list_id: u64,
    position: gpui::Point<gpui::Pixels>,
) -> Option<gpui::Point<gpui::Pixels>> {
    crate::automation::get_bounds(window, list_id)?.to_local_point(position)
}

/// Queue a virtual-list scroll for the next render. `offset_in_item` may be
/// negative: gpui then anchors the viewport top above the item, which is what
/// keeps a row pixel-stable while unmeasured rows are spliced in above it.
pub(crate) fn queue_virtual_list_scroll(window: gpui::WindowId, id: u64, index: usize, offset_in_item: f32) {
    crate::scroll_write::forget_list_write(window, id);
    PENDING_VIRTUAL_LIST_SCROLLS.with(|cell| {
        cell.borrow_mut().insert(
            window,
            id,
            gpui::ListOffset {
                item_ix: index,
                offset_in_item: gpui::px(offset_in_item),
            },
        );
    });
}

/// A pixel write to the list `id` supersedes the scroll to a row queued before it.
pub(crate) fn cancel_queued_list_scroll(window: gpui::WindowId, id: u64) {
    PENDING_VIRTUAL_LIST_SCROLLS.with(|cell| cell.borrow_mut().remove(window, id));
}

/// The DOM scroll position `[scrollLeft, scrollTop]` of the virtual list or scroll container
/// `id`, or `None` for anything else.
fn scroll_element_position(window: gpui::WindowId, id: u64) -> Option<[f64; 2]> {
    VIRTUAL_LIST_STATES
        .with(|cell| cell.borrow().get(window, id).map(crate::scroll::list_position))
        .or_else(|| SCROLL_HANDLES.with(|cell| cell.borrow().get(window, id).map(crate::scroll::handle_position)))
}

/// Scrolls the virtual list or scroll container `id` to the DOM scroll position `left`, `top`, an
/// axis left out staying where it is. See `scroll_write` for what range a write is held to, which
/// `metrics_current` says. Returns whether it moved or will (a smooth scroll); the caller
/// invalidates the window with [`invalidate_after_scroll`] then and does nothing for a write that
/// leaves the scroller where it is, as a browser's setter does.
fn scroll_element_to(
    window: gpui::WindowId,
    metrics_current: bool,
    id: u64,
    left: Option<f64>,
    top: Option<f64>,
    behavior: crate::scroll::Behavior,
) -> bool {
    let list = VIRTUAL_LIST_STATES.with(|cell| {
        cell.borrow().get(window, id).map(|state| {
            VIRTUAL_LIST_REPORTERS.with(|reporters| {
                let reporters = reporters.borrow();
                let reporter = reporters.get(window, id).map(|reporter| reporter.as_ref());
                crate::scroll_write::write_list(window, metrics_current, id, state, reporter, top)
            })
        })
    });
    if let Some(moved) = list {
        return moved;
    }
    SCROLL_HANDLES.with(|cell| {
        cell.borrow()
            .get(window, id)
            .is_some_and(|handle| crate::scroll_write::write_container(window, metrics_current, id, handle, left, top, behavior))
    })
}

fn scroll_write_lays_out_first(
    window: gpui::WindowId,
    metrics_current: bool,
    id: u64,
    top: Option<f64>,
    behavior: crate::scroll::Behavior,
) -> bool {
    use crate::scroll_write::ScrollerState;
    let is_list = VIRTUAL_LIST_STATES.with(|cell| cell.borrow().contains(window, id));
    SCROLL_HANDLES.with(|cell| {
        let handles = cell.borrow();
        let state = match handles.get(window, id) {
            _ if is_list => ScrollerState::List,
            Some(handle) => ScrollerState::Container(handle),
            None => ScrollerState::Unbuilt,
        };
        crate::scroll_write::lays_out_first(window, metrics_current, id, state, top, behavior)
    })
}

/// Makes the scroll writes recorded since the last render, before it builds (see `scroll_write`).
pub(crate) fn settle_scroll_writes(window: gpui::WindowId) {
    SCROLL_HANDLES.with(|cell| crate::scroll_write::settle_containers(window, cell.borrow().of(window)));
}

/// The room `id` reserves for classic scrollbars as of its last layout: the width on its right and
/// the height at its bottom. Nothing for an element that does not scroll.
pub(crate) fn reserved_scrollbar(window: gpui::WindowId, id: u64) -> (f32, f32) {
    SCROLL_HANDLES.with(|cell| {
        cell.borrow().get(window, id).map_or((0.0, 0.0), |handle| {
            let bars = handle.scrollbar_size();
            (f32::from(bars.width), f32::from(bars.height))
        })
    })
}

/// `Element.scrollTop` and friends, from the last layout. See `scroll::metrics`.
///
/// Callers draw pending changes first (`draw_pending_changes`, or `draw_if_dirty` inside a
/// window command) so the layout is never older than the tree.
pub(crate) fn scroll_metrics(window: gpui::WindowId, id: u64) -> Option<[f64; 6]> {
    let kept = crate::automation::is_reading_kept();
    let list = VIRTUAL_LIST_STATES
        .with(|cell| cell.borrow().get(window, id).map(|state| state.dom_scroll()))
        .or_else(|| kept.then(|| KEPT_VIRTUAL_LIST_STATES.with(|cell| cell.borrow().get(window, id).map(|state| state.dom_scroll()))).flatten());
    if let Some(list) = list {
        return crate::scroll::list_metrics(list);
    }
    let painted = crate::automation::get_bounds(window, id);
    let handle = SCROLL_HANDLES
        .with(|cell| cell.borrow().get(window, id).cloned())
        .or_else(|| kept.then(|| KEPT_SCROLL_HANDLES.with(|cell| cell.borrow().get(window, id).cloned())).flatten());
    crate::scroll::metrics(handle.as_ref(), painted)
}

/// Notes the scrollers of `window` as the forced pass that just ran left them, for a read that shares the pass
/// (`automation::reading_kept`): the frames after it skip the content and do not have them.
pub(crate) fn keep_scroll_state(window: gpui::WindowId) {
    SCROLL_HANDLES.with(|cell| KEPT_SCROLL_HANDLES.with(|kept| kept.borrow_mut().copy_window_from(window, &cell.borrow())));
    VIRTUAL_LIST_STATES.with(|cell| KEPT_VIRTUAL_LIST_STATES.with(|kept| kept.borrow_mut().copy_window_from(window, &cell.borrow())));
}

fn parse_debug_frame_overlay_mode_str(
    mode: &str,
) -> std::result::Result<gpui::DebugFrameOverlayMode, String> {
    match mode {
        "hidden" => Ok(gpui::DebugFrameOverlayMode::Hidden),
        "minimal" => Ok(gpui::DebugFrameOverlayMode::Minimal),
        "full" => Ok(gpui::DebugFrameOverlayMode::Full),
        other => Err(format!(
            "Unknown debug frame overlay mode {other:?}. Use hidden, minimal, or full."
        )),
    }
}

#[cfg(test)]
mod selection_scroll_tests {
    use super::*;

    #[test]
    fn selection_scroll_ramps_at_viewport_edges() {
        let bounds = gpui::Bounds::new(
            gpui::point(gpui::px(10.0), gpui::px(20.0)),
            gpui::size(gpui::px(300.0), gpui::px(200.0)),
        );
        assert_eq!(
            selection_scroll_step(bounds, gpui::point(gpui::px(20.0), gpui::px(120.0))),
            0.0
        );
        assert!(selection_scroll_step(bounds, gpui::point(gpui::px(20.0), gpui::px(20.0))) < 0.0);
        assert!(selection_scroll_step(bounds, gpui::point(gpui::px(20.0), gpui::px(220.0))) > 0.0);
        assert!(
            selection_scroll_step(bounds, gpui::point(gpui::px(20.0), gpui::px(220.0)))
                > selection_scroll_step(bounds, gpui::point(gpui::px(20.0), gpui::px(200.0)))
        );
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn parse_debug_frame_overlay_mode(mode: &str) -> Result<gpui::DebugFrameOverlayMode> {
    parse_debug_frame_overlay_mode_str(mode).map_err(Error::from_reason)
}

pub(crate) fn debug_frame_overlay_mode_name(mode: gpui::DebugFrameOverlayMode) -> &'static str {
    match mode {
        gpui::DebugFrameOverlayMode::Hidden => "hidden",
        gpui::DebugFrameOverlayMode::Minimal => "minimal",
        gpui::DebugFrameOverlayMode::Full => "full",
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn debug_frame_overlay_stats_js(
    stats: gpui::DebugFrameOverlayStats,
) -> DebugFrameOverlayStats {
    DebugFrameOverlayStats {
        current_ms: stats.current_ms.map(|ms| ms as f64),
        p90_ms: stats.p90_ms.map(|ms| ms as f64),
        p99_ms: stats.p99_ms.map(|ms| ms as f64),
        max_ms: stats.max_ms.map(|ms| ms as f64),
        frames: stats.frames as f64,
        samples: stats.samples as f64,
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
fn recv_ui_response<T>(receiver: std::sync::mpsc::Receiver<T>, operation: &str) -> Result<T> {
    match receiver.recv_timeout(Duration::from_secs(2)) {
        Ok(response) => Ok(response),
        Err(RecvTimeoutError::Timeout) => Err(Error::from_reason(format!(
            "Timed out after 2 seconds waiting for {operation}"
        ))),
        Err(RecvTimeoutError::Disconnected) => Err(Error::from_reason(format!(
            "The GPUI UI thread stopped during {operation}"
        ))),
    }
}

/// What a window of a renderer is opened from.
#[cfg(target_os = "macos")]
pub(crate) struct WindowRequest {
    width: f64,
    height: f64,
    title: String,
    window_options: WindowOptions,
    window_kind: gpui::WindowKind,
    displays: Vec<crate::screen::Display>,
    tree: Arc<Mutex<RetainedTree>>,
    callback: Option<EventCallback>,
    selection: SharedSelection,
    pointer_requests: crate::events::state::PointerRequests,
}

/// Opens the window of one renderer on the App, with the root view that draws its tree.
#[cfg(target_os = "macos")]
pub(crate) fn open_gpuix_window(
    cx: &mut gpui::App,
    request: &WindowRequest,
) -> std::result::Result<gpui::WindowHandle<GpuixView>, String> {
    let bounds = gpui::Bounds::centered(
        None,
        gpui::size(gpui::px(request.width as f32), gpui::px(request.height as f32)),
        cx,
    );
    cx.open_window(
        to_gpui_window_options(&request.window_options, request.window_kind.clone(), bounds, &request.displays),
        |window, cx| {
            cx.new(|cx| {
                let mut view = GpuixView::new(
                    request.tree.clone(),
                    request.callback.clone(),
                    request.title.clone(),
                    request.selection.clone(),
                    request.pointer_requests.clone(),
                );
                view.observe_appearance(window, cx);
                // Emulation first: turning it on notifies activation observers at once, and ours
                // would update the view that is still being built here. Registered after, it only
                // sees later activation changes.
                crate::focus_emulation::apply(window, cx);
                view.observe_window_activity(window, cx);
                view.observe_viewport(window, cx);
                view.observe_scroller_style(cx);
                view.observe_media_features(window, cx);
                view.set_frameless(request.window_options.frameless());
                crate::events::enable_dom_hit_testing(window);
                crate::layout::container::allow_redraw_passes(window);
                view.install_key_interception(window, cx);
                view
            })
        },
    )
    .map_err(|error| error.to_string())
}

#[cfg(target_os = "macos")]
/// Runs `update` against the app alone. From inside a sync handler the app is
/// already borrowed by the input being dispatched, so it uses that one.
fn update_app<R>(update: impl FnOnce(&mut gpui::App) -> R) -> Result<R> {
    crate::events::sync_dispatch::route(
        update,
        |update| {
            crate::events::sync_dispatch::update_active_window(|_window, cx| update(cx))
        },
        Error::from_reason,
        |update| {
            GPUI_APP.with(|app| {
                let app = app.borrow();
                let app = app
                    .as_ref()
                    .ok_or_else(|| Error::from_reason("GPUI application is not initialized"))?;
                Ok(app.update(update))
            })
        },
    )
}

/// Marks the root view dirty for a change JS made to the tree, a scroll offset or a motion
/// value, and wakes the platform. Both renderers go through it, so the test renderer draws the
/// frame the live window does.
///
/// It must not call `Window::refresh`: that sets `refreshing`, and a refreshing frame skips no
/// replay, so every element is built (5403 for one hover write over 3000 nodes, against 5).
/// Retention sees all of these: a mutation moves a `subtree_revision`, and a scroll offset and a
/// running motion are frame deltas. `refresh` is for what it cannot see, as `set_live_image` and
/// `register_font` do.
pub(crate) fn invalidate_after_commit(cx: &mut gpui::App, view: gpui::EntityId) {
    cx.notify(view);
}

/// [`invalidate_after_commit`] for the changes `RetainedTree::take_dirty` reported. A paint-only
/// batch still draws the next frame, which rebuilds the elements it changed, but a read of bounds
/// or a scroll write before it needs no layout pass: no box moved.
///
/// A batch whose restyles a patch frame can follow (`Dirty::PaintPatchable`) asks for a tick, as a
/// hover that only paints does: the roots that hold the restyled elements are built again and
/// painted over the frame shown, and a tick that cannot be patched is drawn whole in the same draw.
/// The layout stays current as it does for `notify_paint_only`, so a read before the frame lays
/// nothing out. A batch whose changes all lie in anchors (`Dirty::LayoutPatchable`) asks for a tick too,
/// but moves boxes: the tree says its layout is pending, and a read of geometry before the draw
/// answers from a patch it prepares for the anchors (`settle_pending_layout`).
///
/// A batch is joined with the layout the view is still owed from the ones before it ([`layout_owed`], by [`Dirty::merge`]): a
/// paint-only batch after a `Dirty::LayoutPatchable` one is a `Dirty::Layout`, since boxes moved that no layout invalidation was counted for.
///
/// A change made after a read prepared that patch is not in it: the patch is thrown away, and the
/// next read prepares another (or notifies the view, as before) for all the changes.
pub(crate) fn invalidate_after_mutation(window: &mut gpui::Window, cx: &mut gpui::App, view: gpui::EntityId, dirty: Dirty) {
    if dirty == Dirty::Clean {
        return;
    }
    let window_id = window.window_handle().window_id();
    discard_prepared_patch(window, cx, view, PendingLayout::Waiting);
    // The batches before this one that moved boxes are still owed their layout, and this one does not take that away.
    let dirty = dirty.merge(layout_owed(window_id));
    match dirty {
        Dirty::Clean => {}
        Dirty::PaintPatchable => window.request_tick(),
        Dirty::LayoutPatchable => {
            LAYOUT_PENDING.with(|pending| pending.borrow_mut().insert(window_id, OwedLayout { view, state: PendingLayout::Waiting }));
            window.request_tick();
        }
        Dirty::Paint => {
            note_pending(window_id, PendingLayout::Notified);
            cx.notify_paint_only(view)
        }
        Dirty::Layout => {
            note_pending(window_id, PendingLayout::Notified);
            invalidate_after_commit(cx, view)
        }
    }
}

/// What the layout the view is owed asks of the window, as the batches that owe it did: [`Dirty::LayoutPatchable`] while a read has
/// not prepared the patch for them, [`Dirty::Layout`] once the view is invalidated.
fn layout_owed(window: gpui::WindowId) -> Dirty {
    LAYOUT_PENDING.with(|pending| match pending.borrow().get(&window).map(|owed| owed.state) {
        None => Dirty::Clean,
        Some(PendingLayout::Waiting | PendingLayout::Prepared) => Dirty::LayoutPatchable,
        Some(PendingLayout::Notified) => Dirty::Layout,
    })
}

/// Throws away the patch a read prepared, because the tree or a scroller changed after it, and says what
/// the view's pending layout is now: `then` if a patch was waiting for it (`Waiting`, a patch for the
/// changes made so far is prepared by the next read; `Notified`, the view is invalidated and the next read
/// lays out).
pub(crate) fn discard_prepared_patch(window: &mut gpui::Window, cx: &mut gpui::App, view: gpui::EntityId, then: PendingLayout) {
    if window.prepared_patch_units().is_none() {
        return;
    }
    window.discard_prepared_patch(cx);
    note_pending(window.window_handle().window_id(), then);
}

/// Says what the pending layout of `window` is now, if it has one.
fn note_pending(window: gpui::WindowId, state: PendingLayout) {
    LAYOUT_PENDING.with(|pending| {
        if let Some(held) = pending.borrow_mut().get_mut(&window) {
            held.state = state;
        }
    });
}

/// What a view that has a patch of anchors to draw has done about the layout a read needs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PendingLayout {
    /// Nothing yet: the next read prepares the patch.
    Waiting,
    /// A patch is prepared, and answers reads until something changes.
    Prepared,
    /// The view is invalidated: the next read lays out from the root of the window, and the tick that was asked for is drawn whole.
    Notified,
}

/// The layout a window's root view is owed, and what a read has done about it.
#[derive(Clone, Copy)]
struct OwedLayout {
    view: gpui::EntityId,
    state: PendingLayout,
}

thread_local! {
    /// By window (a window has one root view): the windows that have a patch of anchors to draw, which moved boxes, so the layout
    /// is older than the tree. A read of one window settles its own entry and leaves the others' to the reads and frames of theirs.
    static LAYOUT_PENDING: std::cell::RefCell<rustc_hash::FxHashMap<gpui::WindowId, OwedLayout>> = Default::default();
    /// By window: the root views whose list was written to quietly (`invalidate_after_scroll`) and not drawn since: the boxes of the
    /// rows are where the write put the offset only in a layout, which a read of boxes runs.
    static LIST_WRITTEN: std::cell::RefCell<rustc_hash::FxHashMap<gpui::WindowId, gpui::EntityId>> = Default::default();
}

/// The window closed: what it was owed goes, and a window that is opened with the id later owes nothing.
pub(crate) fn forget_pending_layout(window: gpui::WindowId) {
    LAYOUT_PENDING.with(|pending| pending.borrow_mut().remove(&window));
    LIST_WRITTEN.with(|written| written.borrow_mut().remove(&window));
}

#[cfg(test)]
pub(crate) fn holds_pending_layout(window: gpui::WindowId) -> bool {
    LAYOUT_PENDING.with(|pending| pending.borrow().contains_key(&window)) || LIST_WRITTEN.with(|written| written.borrow().contains_key(&window))
}

/// What a read of geometry does before it lays out. A view with a patch of anchors waiting has its
/// patch prepared: gpui lays out and prepaints the anchors, and the read is answered by the boxes they
/// publish, with no pass from the root of the window and with no second build of the anchors in the
/// draw (patch-frames.md, "Contained-layout patches"). When the patch cannot be prepared (gpui
/// declines it, or the tree is not a patch any more) the view is invalidated, as a commit that lays
/// out invalidates it, so the read sees the tree's boxes, and the tick that was asked for is drawn whole.
///
/// Only the reading window's own layout is settled: another window's write that waits for a read of its own keeps its patch.
pub(crate) fn settle_pending_layout(window: &mut gpui::Window, cx: &mut gpui::App) {
    let window_id = window.window_handle().window_id();
    // A read of boxes after a write to a list's offset sees the rows where the write put them, as a browser's does: the view is
    // notified as a `div` scroller's write notifies it, which a patch that was prepared does not survive.
    let written = LIST_WRITTEN.with(|written| written.borrow_mut().remove(&window_id));
    if let Some(view) = written {
        discard_prepared_patch(window, cx, view, PendingLayout::Notified);
        note_pending(window_id, PendingLayout::Notified);
        cx.notify_scroll_only(view);
    }
    let Some(owed) = LAYOUT_PENDING.with(|pending| pending.borrow().get(&window_id).copied()) else {
        return;
    };
    let root = window.root::<GpuixView>().flatten().filter(|root| root.entity_id() == owed.view);
    match (owed.state, root) {
        (PendingLayout::Prepared, Some(_)) if window.prepared_patch_units().is_some() => return,
        (PendingLayout::Waiting, Some(root)) if GpuixView::prepare_for_read(&root, window, cx) => {
            note_pending(window_id, PendingLayout::Prepared);
            return;
        }
        _ => {}
    }
    invalidate_after_commit(cx, owed.view);
    note_pending(window_id, PendingLayout::Notified);
}

/// [`settle_pending_layout`] for a read that has no window to prepare in: the view is invalidated.
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
pub(crate) fn notify_pending_layout(cx: &mut gpui::App) {
    let owed: Vec<(gpui::WindowId, gpui::EntityId)> =
        LAYOUT_PENDING.with(|pending| pending.borrow().iter().map(|(window, owed)| (*window, owed.view)).collect());
    for (window, view) in owed {
        invalidate_after_commit(cx, view);
        note_pending(window, PendingLayout::Notified);
    }
}

/// Whether a commit that moved boxes in anchors waits for a read to prepare its patch: no layout
/// invalidation was counted for it, yet the scroll metrics are older than the tree.
/// A commit of another window does not count: its scroll metrics are its own.
pub(crate) fn layout_awaits_a_read(window: gpui::WindowId) -> bool {
    LAYOUT_PENDING.with(|pending| pending.borrow().get(&window).is_some_and(|owed| owed.state == PendingLayout::Waiting))
}

/// A frame is being built: the window's layout is no older than the tree.
pub(crate) fn layout_is_drawn(window: gpui::WindowId) {
    LAYOUT_PENDING.with(|pending| pending.borrow_mut().remove(&window));
    list_writes_drawn(window);
}

/// The draw that follows a quiet write to a list's offset is done.
pub(crate) fn list_writes_drawn(window: gpui::WindowId) {
    LIST_WRITTEN.with(|written| written.borrow_mut().remove(&window));
}

/// What a read of geometry does about the content of the skipped ancestors of its element.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkippedContent {
    /// Lays it out for the read, as a read of geometry does in a browser.
    Force,
    /// Leaves it unbuilt: the read is of what the frames built, which is not the content of a
    /// skipped element (see [`read_bounds`]).
    Leave,
}

/// The box `id` published: for a read that leaves skipped content unbuilt, none for an element in
/// it, since the boxes a forced read published may still be the window's.
pub(crate) fn read_bounds(
    tree: &Mutex<RetainedTree>,
    skipped: SkippedContent,
    window: gpui::WindowId,
    id: u64,
) -> Option<crate::automation::ElementBounds> {
    if skipped == SkippedContent::Leave {
        let tree = tree.lock().unwrap();
        let element = tree.elements.get(&id)?;
        if crate::layout::content_visibility::is_skipped_by_ancestor(&tree, element) {
            return None;
        }
    }
    crate::automation::get_bounds(window, id)
}

/// Lays out the window as `lay_out` does and reads what it published with `read`, laying out the
/// content of the skipped ancestors of `id` too when it has any (`skipped` is `Force`): Chrome's forced layout of a
/// locked subtree (`DisplayLockUtilities::ScopedForcedUpdate`) for a read of geometry. The
/// ancestors are forced for one layout-only pass, which builds their content and publishes its
/// boxes and paints nothing, and then skip again: the window is invalidated once more, so the
/// frame that follows is not the forced one. Nothing about their state changes (see
/// `content_visibility::Relevance::force`). An element outside any skipped subtree costs the walk
/// up its ancestors.
///
/// That one pass is also the one that lays out what changed since the last. Which ancestors skip
/// is known from the last build (`skipped_ancestors`), which is stale for an ancestor the change
/// turned `hidden` or inserted, so every ancestor is registered with the pass
/// (`Relevance::force_for_read`) and one the build finds skipping is forced as it is built. The
/// pass is repeated only if an ancestor still skips that the forced set does not hold, which the
/// registration leaves no case of.
///
/// The forced pass is shared with the reads that follow it: while the window is as it left it
/// (see `Relevance::forced_by_last_read`), a read whose skipped ancestors that pass forced
/// reads its boxes without another pass, and one that needs others forces them together with
/// those, in one pass, so the boxes read before stay what they were.
pub(crate) fn read_after_layout<R>(
    tree: &Mutex<RetainedTree>,
    id: u64,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
    skipped: SkippedContent,
    lay_out: fn(&mut gpui::Window, &mut gpui::App) -> bool,
    read: impl FnOnce(gpui::WindowId) -> R,
) -> Result<R> {
    use crate::layout::content_visibility::{ancestors_of, skipped_ancestors};
    settle_pending_layout(window, cx);
    let window_id = window.window_handle().window_id();
    if skipped == SkippedContent::Leave {
        lay_out(window, cx);
        return Ok(read(window_id));
    }
    let (relevance, known, chain) = {
        let tree = tree.lock().unwrap();
        (tree.relevance.clone(), skipped_ancestors(&tree, id), ancestors_of(&tree, id))
    };
    let mut path = chain.clone();
    path.push(id);
    // A transform written since the boxes were captured leaves the layout current, and the boxes read
    // through the old one.
    let lay_out = if relevance.transforms_stale(&path) { gpui::Window::draw_for_transforms } else { lay_out };
    let view = window.root::<GpuixView>().flatten();
    // The instant a pass laid out now would sample: the one of the last draw, which the pass of a read
    // that built something running sampled too if no frame has been built since (see `read_instant`).
    let instant = view.as_ref().and_then(|view| view.read(cx).read_instant());
    let shared = relevance.forced_by_last_read(window.layout_stamp(), window, &known, &path, instant);
    let mut forcing = shared.clone().unwrap_or_default();
    // A window nothing happened to since the forced pass has nothing to lay out but the content
    // that pass did not force.
    if shared.is_some() && known.iter().all(|ancestor| forcing.contains(ancestor)) {
        // The frames since skipped the content the pass forced and left its boxes unwritten.
        return Ok(if known.is_empty() { read(window_id) } else { crate::automation::reading_kept(|| read(window_id)) });
    }
    for ancestor in known {
        if !forcing.contains(&ancestor) {
            forcing.push(ancestor);
        }
    }
    let view = view.map(|view| view.entity_id());
    let no_view = || Error::from_reason("the window has no view to lay out");
    if !forcing.is_empty() {
        // A clean window lays nothing out, and the ancestors are not forced in a pass that is not run.
        invalidate_after_commit(cx, view.ok_or_else(no_view)?);
    }
    relevance.force_for_read(forcing, chain);
    let mut laid_out = lay_out(window, cx);
    relevance.end_read_chain();
    let mut forcing = relevance.forced();
    let fresh = skipped_ancestors(&tree.lock().unwrap(), id);
    if !fresh.iter().all(|ancestor| forcing.contains(ancestor)) {
        for ancestor in fresh {
            if !forcing.contains(&ancestor) {
                forcing.push(ancestor);
            }
        }
        relevance.force(forcing.clone());
        match view {
            Some(view) => invalidate_after_commit(cx, view),
            None => {
                relevance.unforce();
                return Err(no_view());
            }
        }
        laid_out = lay_out(window, cx);
    }
    let read = read(window_id);
    if forcing.is_empty() {
        return Ok(read);
    }
    relevance.unforce();
    invalidate_after_commit(cx, view.ok_or_else(no_view)?);
    if laid_out {
        crate::automation::keep_bounds(window_id);
        keep_scroll_state(window_id);
        let held = window.root::<GpuixView>().flatten().and_then(|view| view.read(cx).held_instant());
        relevance.remember_forced_read(forcing, window.layout_stamp(), window, held);
    }
    Ok(read)
}

/// What a write to the motion state asks of the window.
#[derive(Clone, Copy)]
pub(crate) enum Repaint {
    None,
    /// Something a frame samples changed in a way not known to leave the boxes alone.
    Layout,
    /// A write to this motion value, which leaves the boxes alone when nothing that can move
    /// one is driven by it (`MotionValueStore::writes_paint_only`).
    MotionWrite(f64),
    /// A command or a timing write of the Web Animation run `id`: a layout one, unless the run is one a script left
    /// running on an element that is not in the tree, which nothing builds and only a dormant tick brings up to date.
    WebAnimation(u64),
}

impl Repaint {
    /// Invalidates the window as the write asked, after `run` made it. A write whose
    /// classification fails is a layout one.
    pub(crate) fn invalidate(
        self,
        view: &mut GpuixView,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<GpuixView>,
        entity: gpui::EntityId,
    ) {
        match self {
            Self::None => {}
            Self::WebAnimation(id) if view.css_animations.is_orphaned_run(id) => {
                view.wake_dormant(crate::dormant_wake::Wake::NextFrame, window, cx);
            }
            Self::WebAnimation(_) => invalidate_after_commit(cx, entity),
            Self::MotionWrite(id) if matches!(view.motion_values.writes_paint_only(id), Ok(true)) => {
                if !matches!(view.motion_values.writes_no_transform(id), Ok(true)) {
                    view.tree.lock().unwrap().relevance.note_transform_write_anywhere();
                }
                if view.patches_ticks() {
                    // The write is a source for a patch, as the clock is for a tick: the elements bound to
                    // the value are built alone and painted again in the frame shown, and a tick that
                    // cannot be patched is drawn whole in the same draw. The layout stays current, so a
                    // read of bounds before the frame lays nothing out.
                    window.request_tick();
                } else {
                    // The frame that follows still draws; only a read of bounds before it learns
                    // that no layout is due.
                    cx.notify_paint_only(entity);
                }
            }
            Self::MotionWrite(_) | Self::Layout => invalidate_after_commit(cx, entity),
        }
    }
}

pub(crate) fn is_virtual_list(window: gpui::WindowId, id: u64) -> bool {
    VIRTUAL_LIST_STATES.with(|cell| cell.borrow().contains(window, id))
}

/// [`invalidate_after_commit`] for a scroll write of a `div` scroller or a virtual list, clamped
/// to its range. It moves the boxes of what the scroller holds and nothing a scroll query reads, as
/// in a browser, where a scroll offset is a paint property.
///
/// The next frame builds the rows of a list at the new offset, or moves the ones it has and builds the
/// ones that come in, as one after a wheel does (`Window::note_list_scrolled`). That write is quiet: it
/// asks for the draw and notifies nothing, so a patch a read prepared is still there for the draw to
/// finish before it moves the rows, and the frame whose translate declines is built whole by the view
/// gpui queues for it. A window that does not classify the frame is notified, as a `div` scroller is.
pub(crate) fn invalidate_after_scroll(window: &mut gpui::Window, cx: &mut gpui::App, view: gpui::EntityId, list: bool) {
    if list && crate::retain::scroll_gate::list_write_is_quiet(view) {
        window.note_list_scrolled(view);
        LIST_WRITTEN.with(|written| written.borrow_mut().insert(window.window_handle().window_id(), view));
        return;
    }
    // The view is notified, so the patch of anchors a read prepared is gone and the tick is drawn whole. A layout still owed
    // (`Waiting`) stays owed: this notifies the scroll only, and `layout_awaits_a_read` is what tells the next write that the
    // scroll metrics are older than the tree.
    discard_prepared_patch(window, cx, view, PendingLayout::Notified);
    cx.notify_scroll_only(view);
}

#[cfg(target_os = "macos")]
fn invalidate_window_in(handle: gpui::WindowHandle<GpuixView>, dirty: Dirty) -> Result<()> {
    if crate::events::sync_dispatch::in_sync_call()
        && crate::events::sync_dispatch::active_window_is(handle.window_id())
    {
        return crate::events::sync_dispatch::invalidate_root_view(dirty).map_err(Error::from_reason);
    }
    crate::window_set::update_window_in(handle, move |_view, window, cx| {
        let view = cx.entity_id();
        invalidate_after_mutation(window, cx, view, dirty);
    })
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
enum MouseInput {
    Click {
        x: f64,
        y: f64,
        button: u32,
        modifiers: gpui::Modifiers,
    },
    Down {
        x: f64,
        y: f64,
        button: u32,
        modifiers: gpui::Modifiers,
    },
    Up {
        x: f64,
        y: f64,
        button: u32,
        modifiers: gpui::Modifiers,
    },
    Move {
        x: f64,
        y: f64,
        pressed_button: Option<u32>,
        modifiers: gpui::Modifiers,
    },
    Wheel {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        modifiers: gpui::Modifiers,
        phase: gpui::TouchPhase,
    },
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
enum KeyInput {
    Keystrokes(Vec<crate::automation::KeyStep>),
    Down { keystroke: String, is_held: bool },
    Up(String),
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
enum ClockControl {
    Pause,
    Set(f64),
    FastForward(f64),
    Resume,
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
enum UiCommand {
    Invalidate,
    ActivateWindow,
    MinimizeWindow,
    ZoomWindow,
    ToggleFullscreen,
    SetWindowTitle(String),
    PromptForPaths {
        options: gpui::PathPromptOptions,
        deferred: PathPromptDeferred,
    },
    WriteClipboardText {
        text: String,
        response: SyncSender<()>,
    },
    ReadClipboardText {
        response: SyncSender<Option<String>>,
    },
    SetDebugFrameOverlay(gpui::DebugFrameOverlayMode),
    CycleDebugFrameOverlay {
        response: SyncSender<String>,
    },
    GetDebugFrameOverlay {
        response: SyncSender<String>,
    },
    GetDebugFrameOverlayStats {
        response: SyncSender<DebugFrameOverlayStats>,
    },
    ResetDebugFrameOverlayStats,
    ScrollTo {
        id: u64,
        left: Option<f64>,
        top: Option<f64>,
        behavior: crate::scroll::Behavior,
    },
    ScrollToItem {
        id: u64,
        index: usize,
        offset: f32,
    },
    ScrollIntoView {
        id: u64,
        options: crate::scroll::IntoView,
    },
    SetImagePixels {
        id: u64,
        width: u32,
        height: u32,
        bytes: Vec<u8>,
        format: crate::custom_elements::img::PixelFormat,
        response: SyncSender<std::result::Result<(), String>>,
    },
    SetImage {
        id: u64,
        bytes: Vec<u8>,
        response: SyncSender<std::result::Result<(), String>>,
    },
    SetTextSelection {
        id: u64,
        request: crate::custom_elements::text_selection::SelectionRequest,
        response: SyncSender<std::result::Result<(), String>>,
    },
    GetTextSelection {
        id: u64,
        response: SyncSender<
            std::result::Result<crate::custom_elements::text_selection::TextSelection, String>,
        >,
    },
    GetTextValue {
        id: u64,
        response: SyncSender<std::result::Result<String, String>>,
    },
    RequestSubmit {
        id: u64,
        submitter: Option<u64>,
        response: SyncSender<std::result::Result<(), String>>,
    },
    RegisterFont {
        bytes: Vec<u8>,
        response: SyncSender<std::result::Result<(), String>>,
    },
    GetScrollOffset {
        id: u64,
        response: SyncSender<Option<[f64; 2]>>,
    },
    GetScrollMetrics {
        id: u64,
        response: SyncSender<Option<[f64; 6]>>,
    },
    ScrollByKey {
        key: String,
        shift: bool,
        response: SyncSender<bool>,
    },
    GetListScrollTop {
        id: u64,
        response: SyncSender<Option<[f64; 3]>>,
    },
    GetAutomationBounds {
        response: SyncSender<HashMap<u64, crate::automation::ElementBounds>>,
    },
    GetWindowSize {
        response: SyncSender<WindowSize>,
    },
    GetElementBounds {
        id: u64,
        response: SyncSender<Option<crate::automation::ElementBounds>>,
    },
    FocusElement(u64),
    ClickElement {
        id: u64,
        response: SyncSender<std::result::Result<(), String>>,
    },
    BlurElement(u64),
    MatchesFocus {
        id: u64,
        selector: String,
        response: SyncSender<std::result::Result<bool, String>>,
    },
    FocusNext,
    FocusPrevious,
    GetFocusedElementId {
        response: SyncSender<Option<u64>>,
    },
    FocusNextWithin(u64),
    FocusPreviousWithin(u64),
    SetWindowKeyEvents {
        key_down: bool,
        key_up: bool,
        event_id: u64,
    },
    SetWindowSelectionChange {
        enabled: bool,
        event_id: u64,
    },
    SetWindowAppearanceChange {
        enabled: bool,
        event_id: u64,
    },
    SetWindowMediaChange {
        enabled: bool,
    },
    SetAppearance(Option<gpui::WindowAppearance>),
    GetAppearance {
        response: SyncSender<String>,
    },
    ControlClock {
        control: ClockControl,
        response: SyncSender<f64>,
    },
    MotionValues {
        run: Box<
            dyn FnOnce(&mut GpuixView, &mut gpui::Window, &mut gpui::Context<GpuixView>) + Send,
        >,
    },
    DispatchMouse {
        input: MouseInput,
        response: SyncSender<std::result::Result<(), String>>,
    },
    DispatchKey {
        input: KeyInput,
        response: SyncSender<std::result::Result<(), String>>,
    },
    #[cfg(all(target_os = "windows", feature = "test-support"))]
    CaptureScreenshot {
        path: String,
        response: SyncSender<std::result::Result<(), String>>,
    },
    Blur,
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
fn invalidate_ui_window(
    window: gpui::WindowHandle<GpuixView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    window.update(cx, |_view, _window, cx| {
        let view = cx.entity_id();
        invalidate_after_commit(cx, view);
    })
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
async fn run_ui_commands(
    mut commands: mpsc::UnboundedReceiver<UiCommand>,
    window: gpui::WindowHandle<GpuixView>,
    cx: &mut gpui::AsyncApp,
) {
    while let Some(command) = commands.next().await {
        let result = match command {
            UiCommand::Invalidate => invalidate_ui_window(window, cx),
            UiCommand::ActivateWindow => window.update(cx, |_view, window, cx| {
                cx.activate(true);
                window.activate_window();
            }),
            UiCommand::MinimizeWindow => {
                window.update(cx, |_view, window, _cx| window.minimize_window())
            }
            UiCommand::ZoomWindow => window.update(cx, |_view, window, _cx| window.zoom_window()),
            UiCommand::ToggleFullscreen => {
                window.update(cx, |_view, window, _cx| window.toggle_fullscreen())
            }
            UiCommand::SetWindowTitle(title) => window.update(cx, move |view, window, cx| {
                view.window_title = title;
                cx.notify();
                window.refresh();
            }),
            UiCommand::PromptForPaths { options, deferred } => {
                let background_executor = cx.background_executor().clone();
                let receiver = cx.update(|cx| cx.prompt_for_paths(options));
                settle_path_prompt(background_executor, receiver, deferred);
                Ok(())
            }
            UiCommand::WriteClipboardText { text, response } => {
                cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)));
                response.send(()).ok();
                Ok(())
            }
            UiCommand::ReadClipboardText { response } => {
                let text = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
                response.send(text).ok();
                Ok(())
            }
            UiCommand::SetDebugFrameOverlay(mode) => {
                window.update(cx, move |_view, window, _cx| {
                    window.set_debug_frame_overlay_mode(mode);
                })
            }
            UiCommand::CycleDebugFrameOverlay { response } => {
                window.update(cx, move |_view, window, _cx| {
                    window.cycle_debug_frame_overlay_mode();
                    response
                        .send(
                            debug_frame_overlay_mode_name(window.debug_frame_overlay_mode()).into(),
                        )
                        .ok();
                })
            }
            UiCommand::GetDebugFrameOverlay { response } => {
                window.update(cx, move |_view, window, _cx| {
                    response
                        .send(
                            debug_frame_overlay_mode_name(window.debug_frame_overlay_mode()).into(),
                        )
                        .ok();
                })
            }
            UiCommand::GetDebugFrameOverlayStats { response } => {
                window.update(cx, move |_view, window, _cx| {
                    response
                        .send(debug_frame_overlay_stats_js(
                            window.debug_frame_overlay_stats(),
                        ))
                        .ok();
                })
            }
            UiCommand::ResetDebugFrameOverlayStats => window.update(cx, |_view, window, _cx| {
                window.reset_debug_frame_overlay_stats();
            }),
            UiCommand::ScrollTo {
                id,
                left,
                top,
                behavior,
            } => window.update(cx, move |_view, window, cx| {
                if scroll_write_lays_out_first(window.window_handle().window_id(), crate::scroll_write::metrics_current(window), id, top, behavior) {
                    { crate::renderer::notify_pending_layout(cx); window.draw_if_scroll_metrics_dirty(cx) };
                }
                let was_current = crate::scroll_write::metrics_current(window);
                if scroll_element_to(window.window_handle().window_id(), was_current, id, left, top, behavior) {
                    let view = cx.entity_id();
                    crate::scroll_write::finish_write(window, cx, view, id);
                }
            }),
            UiCommand::ScrollToItem { id, index, offset } => {
                let window_id = window.window_id();
                if !VIRTUAL_LIST_STATES.with(|cell| {
                    if !cell.borrow().contains(window_id, id) {
                        return false;
                    }
                    queue_virtual_list_scroll(window_id, id, index, offset);
                    true
                }) {
                    SCROLL_HANDLES.with(|cell| {
                        if let Some(handle) = cell.borrow().get(window_id, id) {
                            handle.scroll_to_item(index);
                        }
                    });
                }
                invalidate_ui_window(window, cx)
            }
            UiCommand::ScrollIntoView { id, options } => {
                // Align by the tree as it is, not the last frame; see `GetElementBounds`.
                gpui::AnyWindowHandle::from(window)
                    .update(cx, |_view, window, cx| { crate::renderer::settle_pending_layout(window, cx); window.draw_if_dirty(cx) })?;
                window.update(cx, move |view, window, cx| {
                    if view.scroll_element_into_view(window, id, options) {
                        cx.notify();
                        window.refresh();
                    }
                })
            }
            UiCommand::GetScrollMetrics { id, response } => {
                gpui::AnyWindowHandle::from(window).update(cx, move |_view, window, cx| {
                    { crate::renderer::settle_pending_layout(window, cx); window.draw_if_scroll_metrics_dirty(cx) };
                    response.send(scroll_metrics(window.window_handle().window_id(), id)).ok();
                })
            }
            UiCommand::ScrollByKey { key, shift, response } => {
                window.update(cx, move |view, window, cx| {
                    let scrolled = view.scroll_by_key(&key, shift, window);
                    if scrolled {
                        cx.notify();
                        window.refresh();
                    }
                    response.send(scrolled).ok();
                })
            }
            UiCommand::SetImagePixels {
                id,
                width,
                height,
                bytes,
                format,
                response,
            } => window.update(cx, move |view, window, cx| {
                response
                    .send(view.set_image_pixels(id, width, height, bytes, format, window, cx))
                    .ok();
            }),
            UiCommand::SetImage {
                id,
                bytes,
                response,
            } => window.update(cx, move |view, window, cx| {
                response
                    .send(view.set_encoded_image(id, bytes, window, cx))
                    .ok();
            }),
            UiCommand::SetTextSelection {
                id,
                request,
                response,
            } => window.update(cx, move |view, window, cx| {
                response
                    .send(view.set_text_selection(id, request, window, cx))
                    .ok();
            }),
            UiCommand::GetTextSelection { id, response } => {
                window.update(cx, move |view, _window, cx| {
                    response.send(view.text_selection(id, cx)).ok();
                })
            }
            UiCommand::GetTextValue { id, response } => {
                window.update(cx, move |view, _window, cx| {
                    response.send(view.text_control_value(id, cx)).ok();
                })
            }
            UiCommand::RequestSubmit { id, submitter, response } => gpui::AnyWindowHandle::from(window)
                .update(cx, move |_view, window, cx| {
                    response
                        .send(crate::forms::request_submit(window, cx, id, submitter))
                        .ok();
                }),
            UiCommand::RegisterFont { bytes, response } => {
                window.update(cx, move |view, window, cx| {
                    response.send(view.register_font(bytes, window, cx)).ok();
                })
            }
            UiCommand::GetScrollOffset { id, response } => {
                response.send(scroll_element_position(window.window_id(), id)).ok();
                Ok(())
            }
            UiCommand::GetListScrollTop { id, response } => {
                let top = VIRTUAL_LIST_STATES.with(|cell| {
                    cell.borrow().get(window.window_id(), id).map(|state| {
                        let top = state.logical_scroll_top();
                        [
                            top.item_ix as f64,
                            f64::from(f32::from(top.offset_in_item)),
                            f64::from(f32::from(state.viewport_bounds().size.height)),
                        ]
                    })
                });
                response.send(top).ok();
                Ok(())
            }
            UiCommand::GetWindowSize { response } => {
                window.update(cx, move |_view, window, _cx| {
                    let size = window.viewport_size();
                    response
                        .send(WindowSize {
                            width: f32::from(size.width) as f64,
                            height: f32::from(size.height) as f64,
                        })
                        .ok();
                })
            }
            // Not `window.update`: that call leases the root view, and drawing
            // builds it.
            UiCommand::GetAutomationBounds { response } => {
                gpui::AnyWindowHandle::from(window).update(cx, move |_view, window, cx| {
                    { crate::renderer::settle_pending_layout(window, cx); window.draw_if_dirty(cx) };
                    response.send(crate::automation::all_bounds(window.window_handle().window_id())).ok();
                })
            }
            UiCommand::GetElementBounds { id, response } => {
                gpui::AnyWindowHandle::from(window).update(cx, move |_view, window, cx| {
                    { crate::renderer::settle_pending_layout(window, cx); window.draw_if_dirty(cx) };
                    response.send(crate::automation::get_bounds(window.window_handle().window_id(), id)).ok();
                })
            }
            UiCommand::FocusElement(id) => window.update(cx, move |view, window, cx| {
                view.request_focus(id, window, cx);
                window.refresh();
            }),
            // Not `window.update`: the click's handlers may update the root view.
            UiCommand::ClickElement { id, response } => {
                gpui::AnyWindowHandle::from(window).update(cx, move |_view, window, cx| {
                    response
                        .send(crate::events::activation::click_element(id, window, cx))
                        .ok();
                })
            }
            UiCommand::BlurElement(id) => window.update(cx, move |view, window, cx| {
                view.blur_element(id, window, cx);
                window.refresh();
            }),
            UiCommand::MatchesFocus {
                id,
                selector,
                response,
            } => window.update(cx, move |view, window, _cx| {
                response
                    .send(view.matches_focus(id, &selector, window))
                    .ok();
            }),
            UiCommand::FocusNext => window.update(cx, |_view, window, cx| {
                if let Err(error) = crate::focus::step_focus(window, cx, false) {
                    crate::events::sync_dispatch::report_deferred_error(error);
                }
            }),
            UiCommand::FocusPrevious => window.update(cx, |_view, window, cx| {
                if let Err(error) = crate::focus::step_focus(window, cx, true) {
                    crate::events::sync_dispatch::report_deferred_error(error);
                }
            }),
            UiCommand::GetFocusedElementId { response } => {
                window.update(cx, |view, window, _cx| {
                    response.send(view.focused_element_id(window)).ok();
                })
            }
            UiCommand::FocusNextWithin(id) => window.update(cx, |view, window, cx| {
                view.focus_next_within(id, window, cx);
                cx.notify();
                window.refresh();
            }),
            UiCommand::FocusPreviousWithin(id) => window.update(cx, |view, window, cx| {
                view.focus_previous_within(id, window, cx);
                cx.notify();
                window.refresh();
            }),
            UiCommand::SetWindowKeyEvents {
                key_down,
                key_up,
                event_id,
            } => window.update(cx, move |view, window, cx| {
                view.routing.set_window_keys(key_down, key_up, event_id);
                cx.notify();
                window.refresh();
            }),
            UiCommand::SetWindowSelectionChange { enabled, event_id } => {
                window.update(cx, move |view, window, cx| {
                    view.set_selection_change_listener(enabled, event_id);
                    cx.notify();
                    window.refresh();
                })
            }
            UiCommand::SetWindowAppearanceChange { enabled, event_id } => {
                window.update(cx, move |view, _window, _cx| {
                    view.set_appearance_change_listener(enabled, event_id);
                })
            }
            UiCommand::SetWindowMediaChange { enabled } => {
                window.update(cx, move |view, _window, _cx| {
                    view.set_media_change_listener(enabled);
                })
            }
            UiCommand::SetAppearance(appearance) => {
                cx.update(|cx| cx.set_window_appearance(appearance));
                Ok(())
            }
            UiCommand::GetAppearance { response } => {
                window.update(cx, move |_view, window, _cx| {
                    response
                        .send(appearance_name(window.appearance()).to_string())
                        .ok();
                })
            }
            UiCommand::ControlClock { control, response } => {
                window.update(cx, move |view, _window, cx| {
                    let now_ms = match control {
                        ClockControl::Pause => view.clock.pause(),
                        ClockControl::Set(now_ms) => view.clock.set_ms(now_ms),
                        ClockControl::FastForward(delta_ms) => view.clock.fast_forward_ms(delta_ms),
                        ClockControl::Resume => view.clock.resume(),
                    };
                    cx.notify();
                    response.send(now_ms).ok();
                })
            }
            UiCommand::MotionValues { run } => {
                window.update(cx, move |view, window, cx| run(view, window, cx))
            }
            UiCommand::DispatchMouse { input, response } => {
                let result =
                    gpui::AnyWindowHandle::from(window).update(cx, move |_view, window, cx| {
                        match input {
                            MouseInput::Click {
                                x,
                                y,
                                button,
                                modifiers,
                            } => {
                                crate::automation::dispatch_click(
                                    window, cx, x, y, button, modifiers,
                                );
                            }
                            MouseInput::Down {
                                x,
                                y,
                                button,
                                modifiers,
                            } => {
                                crate::automation::dispatch_mouse_down(
                                    window, cx, x, y, button, modifiers,
                                );
                            }
                            MouseInput::Up {
                                x,
                                y,
                                button,
                                modifiers,
                            } => {
                                crate::automation::dispatch_mouse_up(
                                    window, cx, x, y, button, modifiers,
                                );
                            }
                            MouseInput::Move {
                                x,
                                y,
                                pressed_button,
                                modifiers,
                            } => {
                                crate::automation::dispatch_mouse_move(
                                    window,
                                    cx,
                                    x,
                                    y,
                                    pressed_button,
                                    modifiers,
                                );
                            }
                            MouseInput::Wheel {
                                x,
                                y,
                                delta_x,
                                delta_y,
                                modifiers,
                                phase,
                            } => {
                                crate::automation::dispatch_scroll_wheel(
                                    window, cx, x, y, delta_x, delta_y, modifiers, phase,
                                );
                            }
                        }
                    });
                response
                    .send(
                        result
                            .as_ref()
                            .map(|_| ())
                            .map_err(|error| format!("{error:#}")),
                    )
                    .ok();
                result
            }
            UiCommand::DispatchKey { input, response } => {
                let handle = gpui::AnyWindowHandle::from(window);
                let result = match input {
                    // An update per step, as the platform sends the events: what a keydown defers
                    // (the editor's `input`) is delivered before the keyup, not after the sequence.
                    KeyInput::Keystrokes(steps) => {
                        let mut result = Ok(());
                        for step in steps {
                            result = handle.update(cx, move |_view, window, cx| {
                                step.dispatch(window, cx)
                            });
                            if result.is_err() {
                                break;
                            }
                        }
                        result
                    }
                    KeyInput::Down { keystroke, is_held } => handle
                        .update(cx, move |_view, window, cx| {
                            crate::automation::dispatch_key_down(window, cx, &keystroke, is_held)
                        })
                        .and_then(|result| result.map_err(anyhow::Error::msg)),
                    KeyInput::Up(keystroke) => handle
                        .update(cx, move |_view, window, cx| {
                            crate::automation::dispatch_key_up(window, cx, &keystroke)
                        })
                        .and_then(|result| result.map_err(anyhow::Error::msg)),
                };
                response
                    .send(
                        result
                            .as_ref()
                            .map(|_| ())
                            .map_err(|error| format!("{error:#}")),
                    )
                    .ok();
                result
            }
            #[cfg(all(target_os = "windows", feature = "test-support"))]
            UiCommand::CaptureScreenshot { path, response } => {
                let error_response = response.clone();
                let result = window.update(cx, move |_view, window, cx| {
                    cx.notify();
                    window.refresh();
                    window.on_next_frame(move |window, _cx| {
                        let result = window
                            .render_to_image()
                            .map_err(|error| format!("Screenshot capture failed: {error}"))
                            .and_then(|image| {
                                image
                                    .save(&path)
                                    .map_err(|error| format!("Failed to save screenshot: {error}"))
                            });
                        response.send(result).ok();
                    });
                });
                if let Err(error) = &result {
                    error_response.send(Err(format!("{error:#}"))).ok();
                }
                result
            }
            UiCommand::Blur => window.update(cx, |_view, window, _cx| window.blur()),
        };
        if let Err(error) = result {
            if cx.update(|cx| cx.windows().is_empty()) {
                break;
            }
            log::error!("Failed to handle GPUI UI command: {error:#}");
        }
    }
    cx.update(|cx| cx.quit());
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

/// `GPUIX_INPUT_FRAME_OFF`: `stepStartedLinks` does not step a display link a tick started (the
/// A-B switch for the input frame, docs/fork/testing.md). Read once, so set it before the first call.
#[cfg(target_os = "macos")]
static INPUT_FRAME_OFF: std::sync::LazyLock<std::sync::atomic::AtomicBool> =
    std::sync::LazyLock::new(|| {
        std::sync::atomic::AtomicBool::new(std::env::var_os("GPUIX_INPUT_FRAME_OFF").is_some())
    });

#[cfg(target_os = "macos")]
type FrameWakeHook = crate::shared_wake::WakeHook;

/// The run-loop wake path. The wake means the main run loop has work (input, a main-queue
/// block such as the display link's frame step, a timer). The hook and its `pending` flag are
/// shared by every renderer on the App (`crate::shared_wake`): `pending` is set by the wake that
/// queues JS work and cleared only when a `tick()` returns, so a wake that lands during a frame
/// is dropped instead of queued behind it.
#[cfg(target_os = "macos")]
pub(crate) struct FrameWake {
    owner: u64,
    /// The closure the run-loop watch calls, kept here so the test thread calls the same one.
    hook: Arc<Mutex<Option<FrameWakeHook>>>,
    #[cfg(feature = "test-support")]
    simulator: Mutex<Option<WakeSimulator>>,
    #[cfg(feature = "test-support")]
    tick_delay_ms: std::sync::atomic::AtomicU32,
}

#[cfg(target_os = "macos")]
impl Default for FrameWake {
    fn default() -> Self {
        static NEXT_OWNER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            owner: NEXT_OWNER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            hook: Arc::default(),
            #[cfg(feature = "test-support")]
            simulator: Mutex::default(),
            #[cfg(feature = "test-support")]
            tick_delay_ms: std::sync::atomic::AtomicU32::new(0),
        }
    }
}

#[cfg(target_os = "macos")]
impl FrameWake {
    /// Makes `callback` what the run-loop watch wakes for this renderer, at most once until
    /// `tick_finished`. The callbacks of other renderers stay.
    pub(crate) fn install(&self, callback: Function<(), ()>) -> Result<()> {
        let wake = callback
            .build_threadsafe_function::<()>()
            .callee_handled::<false>()
            .weak::<true>()
            .build_callback(|_| Ok(()))?;
        let hook = crate::shared_wake::register(
            self.owner,
            Arc::new(move || wake.call((), ThreadsafeFunctionCallMode::NonBlocking) == napi::Status::Ok),
        );
        *self.hook.lock().unwrap() = Some(hook);
        Ok(())
    }

    /// After the frame, on every path: a wake that landed during it was dropped, and the
    /// watch only wakes again once it is told the run loop was pumped.
    pub(crate) fn tick_finished(&self) {
        crate::shared_wake::tick_finished();
    }

    /// Takes this renderer's callback out. The watch stops when no renderer has one.
    pub(crate) fn clear(&self) {
        crate::shared_wake::unregister(self.owner);
        self.hook.lock().unwrap().take();
        #[cfg(feature = "test-support")]
        self.stop_simulator();
    }

    #[cfg(feature = "test-support")]
    fn stop_simulator(&self) {
        let simulator = self.simulator.lock().unwrap().take();
        if let Some(simulator) = simulator {
            simulator.stop();
        }
    }
}

/// Calls the wake closure from a Rust thread at a fixed interval, as the run-loop watch does.
#[cfg(all(target_os = "macos", feature = "test-support"))]
struct WakeSimulator {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

#[cfg(all(target_os = "macos", feature = "test-support"))]
impl WakeSimulator {
    fn start(interval: Duration, hook: Arc<Mutex<Option<FrameWakeHook>>>) -> Self {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            // Deadlines, not a sleep per wake, so a busy machine does not stretch the period.
            let mut next = std::time::Instant::now() + interval;
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = stopped
                .recv_timeout(next.saturating_duration_since(std::time::Instant::now()))
            {
                next += interval;
                let wake = hook.lock().unwrap().clone();
                if let Some(wake) = wake {
                    wake();
                }
            }
        });
        Self { stop, thread }
    }

    fn stop(self) {
        drop(self.stop);
        self.thread.join().expect("the wake simulator thread panicked");
    }
}

/// The main GPUI renderer exposed to Node.js.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[napi]
pub struct GpuixRenderer {
    #[cfg(target_os = "macos")]
    frame_wake: FrameWake,
    /// This renderer's window, which `init` opens on the thread's App. Every call that needs the
    /// window goes through it, so renderers on one App each act on their own.
    #[cfg(target_os = "macos")]
    window: Mutex<Option<gpui::WindowHandle<GpuixView>>>,
    event_callback: Mutex<Option<Arc<ThreadsafeFunction<EventPayload>>>>,
    sync_handler: crate::events::sync_dispatch::SyncHandlerOwner,
    tree: Arc<Mutex<RetainedTree>>,
    initialized: Arc<Mutex<bool>>,
    /// Shared with GpuixView so napi methods can read the live selection
    /// without an App context. Paint and napi calls can use different threads.
    selection: SharedSelection,
    pointer_requests: crate::events::state::PointerRequests,
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
    ui_commands: Mutex<Option<mpsc::UnboundedSender<UiCommand>>>,
    /// False after `Platform::run` returns. `tick()` reports that so JS can
    /// `process.exit`, matching macOS where `pump_events` returning false is
    /// the last-window-closed signal. The UI thread owns the Win32/Linux loop,
    /// so `tick()` cannot pump it; it only observes this flag.
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
    ui_running: Arc<AtomicBool>,
}

#[cfg(all(target_os = "macos", not(all(target_arch = "wasm32", target_os = "unknown"))))]
impl GpuixRenderer {
    fn window_handle(&self) -> Result<gpui::WindowHandle<GpuixView>> {
        (*self.window.lock().unwrap())
            .ok_or_else(|| Error::from_reason("GPUI window is not initialized"))
    }

    /// The window of this renderer, `None` before `init`.
    fn window_id(&self) -> Option<gpui::WindowId> {
        self.window.lock().unwrap().map(|window| window.window_id())
    }

    /// The handle for a call that needs the window itself (a read, a measurement): once the window
    /// is gone there is nothing to answer from, and the error says so.
    fn open_window_handle(&self) -> Result<gpui::WindowHandle<GpuixView>> {
        let handle = self.window_handle()?;
        if crate::window_set::is_open(handle.window_id()) {
            Ok(handle)
        } else {
            Err(Error::from_reason("The window is closed"))
        }
    }

    /// Runs a setter that only means something for a window that is there: once the window is gone
    /// (closed by the user, by `closeWindow`, or by the app quitting) it has nothing to set and does
    /// nothing. A window that went while `set` ran does nothing either; an error of a window that is
    /// still there (one only in the middle of its own update) is the caller's.
    fn unless_closed(&self, set: impl FnOnce() -> Result<()>) -> Result<()> {
        if self.is_window_closed() {
            return Ok(());
        }
        set().or_else(|error| if self.is_window_closed() { Ok(()) } else { Err(error) })
    }

    fn update_window<R>(
        &self,
        update: impl FnOnce(&mut GpuixView, &mut gpui::Window, &mut gpui::Context<GpuixView>) -> R,
    ) -> Result<R> {
        crate::window_set::update_window_in(self.open_window_handle()?, update)
    }

    fn update_window_or_defer(
        &self,
        update: impl FnOnce(&mut GpuixView, &mut gpui::Window, &mut gpui::Context<GpuixView>) + 'static,
    ) -> Result<()> {
        self.unless_closed(|| crate::window_set::update_window_or_defer_in(self.window_handle()?, update))
    }

    fn update_window_without_view<R>(
        &self,
        update: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> R,
    ) -> Result<R> {
        crate::window_set::update_window_without_view_in(self.open_window_handle()?, update)
    }

    fn invalidate_window(&self, dirty: Dirty) -> Result<()> {
        self.unless_closed(|| invalidate_window_in(self.window_handle()?, dirty))
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl GpuixRenderer {
    fn apply_text_selection(
        &self,
        id: u64,
        request: crate::custom_elements::text_selection::SelectionRequest,
    ) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, window, cx| {
            view.set_text_selection(id, request, window, cx)
        })?
        .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::SetTextSelection {
                id,
                request,
                response,
            })?;
            return recv_ui_response(receiver, "the text selection update")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[napi]
impl GpuixRenderer {
    fn event_callback_for_view(&self) -> Option<EventCallback> {
        self.event_callback.lock().unwrap().clone().map(|tsf| {
            Arc::new(move |payload: EventPayload| {
                tsf.call(Ok(payload), ThreadsafeFunctionCallMode::NonBlocking);
            }) as EventCallback
        })
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
    fn send_ui_command(&self, command: UiCommand) -> Result<()> {
        self.ui_commands
            .lock()
            .unwrap()
            .as_ref()
            .ok_or_else(|| Error::from_reason("GPUI application is not initialized"))?
            .unbounded_send(command)
            .map_err(|_| Error::from_reason("The GPUI UI thread is not running"))
    }

    fn begin_path_prompt(&self, options: gpui::PathPromptOptions, deferred: PathPromptDeferred) {
        #[cfg(target_os = "macos")]
        {
            let prompt = update_app(|cx| {
                (
                    cx.background_executor().clone(),
                    cx.prompt_for_paths(options),
                )
            });
            match prompt {
                Ok((background_executor, receiver)) => {
                    settle_path_prompt(background_executor, receiver, deferred)
                }
                Err(error) => deferred.reject(error),
            }
            return;
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            if !self.ui_running.load(Ordering::Acquire) {
                deferred.reject(Error::from_reason("The GPUI UI thread is not running"));
                return;
            }
            let sender = self.ui_commands.lock().unwrap().as_ref().cloned();
            let Some(sender) = sender else {
                deferred.reject(Error::from_reason("GPUI application is not initialized"));
                return;
            };
            if let Err(error) =
                sender.unbounded_send(UiCommand::PromptForPaths { options, deferred })
            {
                if let UiCommand::PromptForPaths { deferred, .. } = error.into_inner() {
                    deferred.reject(Error::from_reason("The GPUI UI thread is not running"));
                }
            }
            return;
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = options;
            deferred.reject(Error::from_reason("Unsupported operating system"));
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
    fn dispatch_mouse_input(&self, input: MouseInput) -> Result<()> {
        let (response_sender, response_receiver) = sync_channel(1);
        self.send_ui_command(UiCommand::DispatchMouse {
            input,
            response: response_sender,
        })?;
        recv_ui_response(response_receiver, "the GPUI UI command")?.map_err(Error::from_reason)
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
    fn dispatch_key_input(&self, input: KeyInput) -> Result<()> {
        let (response_sender, response_receiver) = sync_channel(1);
        self.send_ui_command(UiCommand::DispatchKey {
            input,
            response: response_sender,
        })?;
        recv_ui_response(response_receiver, "the GPUI key command")?.map_err(Error::from_reason)
    }

    /// Lay out any pending change now, so a bounds read answers for the tree as it is, like
    /// `getBoundingClientRect` forcing layout. Nothing is painted: the next display-link step
    /// draws and presents once, however many reads came before it.
    ///
    /// Without this, bounds come from the last display-link frame, which may
    /// not exist yet right after a commit. Call it before locking `tree`: the
    /// pass builds the view from it.
    ///
    /// Returns the window that was laid out, which is where its boxes are. `None` before
    /// `init`: nothing was laid out.
    #[cfg(target_os = "macos")]
    fn draw_pending_changes(&self) -> Result<Option<gpui::WindowId>> {
        self.with_initialized_window(|window, cx| { crate::renderer::settle_pending_layout(window, cx); window.draw_if_dirty(cx) })
    }

    /// Like `draw_pending_changes`, for a read of what a frame painted (the painted text), which
    /// a layout does not produce.
    #[cfg(target_os = "macos")]
    fn paint_pending_changes(&self) -> Result<Option<gpui::WindowId>> {
        self.with_initialized_window(|window, cx| window.paint_if_dirty(cx))
    }

    /// Runs a read of the painted text after the window painted what changed. `None` before `init`.
    #[cfg(target_os = "macos")]
    fn read_painted_dom<R>(&self, read: impl FnOnce(&crate::editing::Reads<'_>) -> std::result::Result<R, String>) -> Result<Option<R>> {
        let Some(window) = self.paint_pending_changes()? else { return Ok(None) };
        let tree = self.tree.lock().unwrap();
        read(&crate::editing::Reads { tree: &tree, window, now: web_time::Instant::now() }).map(Some).map_err(Error::from_reason)
    }

    #[cfg(not(target_os = "macos"))]
    fn read_painted_dom<R>(&self, _read: impl FnOnce(&crate::editing::Reads<'_>) -> std::result::Result<R, String>) -> Result<Option<R>> {
        Err(Error::from_reason("Unsupported operating system"))
    }

    #[cfg(target_os = "macos")]
    fn with_initialized_window(
        &self,
        pass: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> bool,
    ) -> Result<Option<gpui::WindowId>> {
        if !*self.initialized.lock().unwrap() {
            return Ok(None);
        }
        self.update_window_without_view(|window, cx| {
            pass(window, cx);
            window.window_handle().window_id()
        })
        .map(Some)
    }

    fn automation_bounds(&self) -> Result<HashMap<u64, crate::automation::ElementBounds>> {
        #[cfg(target_os = "macos")]
        {
            return Ok(self
                .draw_pending_changes()?
                .map(crate::automation::all_bounds)
                .unwrap_or_default());
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetAutomationBounds { response })?;
            return recv_ui_response(receiver, "the automation bounds query");
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    fn elements_at(&self, x: f64, y: f64) -> Result<Vec<u64>> {
        #[cfg(target_os = "macos")]
        {
            let window = self.draw_pending_changes()?;
            let tree = self.tree.lock().unwrap();
            return Ok(tree.elements_at(x, y, &|id| {
                window.and_then(|window| crate::automation::get_bounds(window, id))
            }));
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let bounds = self.automation_bounds()?;
            let tree = self.tree.lock().unwrap();
            return Ok(tree.elements_at(x, y, &|id| bounds.get(&id).copied()));
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (x, y);
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    fn element_bounds(&self, id: u64, skipped: SkippedContent) -> Result<Option<crate::automation::ElementBounds>> {
        #[cfg(target_os = "macos")]
        {
            if !*self.initialized.lock().unwrap() {
                return Ok(None);
            }
            return self.update_window_without_view(|window, cx| {
                read_after_layout(
                    &self.tree,
                    id,
                    window,
                    cx,
                    skipped,
                    gpui::Window::draw_if_dirty,
                    |window| read_bounds(&self.tree, skipped, window, id),
                )
            })?;
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let _ = skipped;
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetElementBounds { id, response })?;
            return recv_ui_response(receiver, "the element bounds query");
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (id, skipped);
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
    fn control_clock(&self, control: ClockControl) -> Result<f64> {
        let (response, receiver) = sync_channel(1);
        self.send_ui_command(UiCommand::ControlClock { control, response })?;
        recv_ui_response(receiver, "the automation clock command")
    }

    /// Runs `run` on the UI thread against the window's motion values at the
    /// window clock's instant. A write repaints, so the frame samples it.
    fn with_motion_values<R: Send + 'static>(
        &self,
        repaint: Repaint,
        run: impl FnOnce(&mut crate::motion::MotionValueStore, web_time::Instant) -> std::result::Result<R, String>
            + Send
            + 'static,
    ) -> Result<R> {
        self.with_motion_state(repaint, move |view, now| run(&mut view.motion_values, now))
    }

    /// Runs `run` on the UI thread against the window's view at the window
    /// clock's instant. Only the motion state of the view is for it to touch.
    fn with_motion_state<R: Send + 'static>(
        &self,
        repaint: Repaint,
        run: impl FnOnce(&mut GpuixView, web_time::Instant) -> std::result::Result<R, String>
            + Send
            + 'static,
    ) -> Result<R> {
        let apply = move |view: &mut GpuixView,
                          window: &mut gpui::Window,
                          cx: &mut gpui::Context<GpuixView>| {
            let now = view.clock.now();
            view.motion_values
                .set_appearance(color_scheme_of(window.appearance()));
            let viewport = window.viewport_size();
            view.motion_values
                .set_viewport(f64::from(f32::from(viewport.width)), f64::from(f32::from(viewport.height)));
            let result = run(view, now);
            let entity = cx.entity_id();
            repaint.invalidate(view, window, cx, entity);
            result
        };

        #[cfg(target_os = "macos")]
        return self.update_window(apply)?.map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::MotionValues {
                run: Box::new(move |view, window, cx| {
                    response.send(apply(view, window, cx)).ok();
                }),
            })?;
            return recv_ui_response(receiver, "the motion value command")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = apply;
            Err(Error::from_reason(
                "The production GPUIX renderer does not support this operating system",
            ))
        }
    }

    /// Applies the pointer lock request now where the window is on this thread,
    /// else at the next frame. `Window::request_pointer_lock` is a platform call
    /// that only macOS implements, and there GPUI runs on the JS thread.
    fn settle_pointer_lock(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.update_window_or_defer(|view, window, cx| view.apply_pointer_lock(window, cx));

        #[cfg(not(target_os = "macos"))]
        self.request_invalidate()
    }

    fn request_invalidate(&self) -> Result<()> {
        self.request_invalidate_for(Dirty::Layout)
    }

    /// Asks for a frame for what `dirty` says changed. The other renderers have one kind of frame.
    fn request_invalidate_for(&self, dirty: Dirty) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.invalidate_window(dirty);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::Invalidate);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    #[napi(constructor)]
    pub fn new(event_callback: Option<ThreadsafeFunction<EventPayload>>) -> Self {
        let _ = env_logger::try_init();
        Self {
            event_callback: Mutex::new(event_callback.map(Arc::new)),
            sync_handler: crate::events::sync_dispatch::SyncHandlerOwner::new(),
            tree: Arc::new(Mutex::new(RetainedTree::new())),
            initialized: Arc::new(Mutex::new(false)),
            selection: SharedSelection::default(),
            pointer_requests: Default::default(),
            #[cfg(target_os = "macos")]
            frame_wake: FrameWake::default(),
            #[cfg(target_os = "macos")]
            window: Mutex::new(None),
            #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
            ui_commands: Mutex::new(None),
            #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
            ui_running: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Initialize GPUI using the native event-loop architecture for this OS.
    #[napi]
    pub fn init(&self, options: Option<WindowOptions>) -> Result<()> {
        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = options;
            return Err(Error::from_reason(
                "The production GPUIX renderer does not support this operating system",
            ));
        }

        #[cfg(target_os = "macos")]
        return self.init_macos(options);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.init_threaded(options);
    }

    /// The first renderer on a thread creates the GPUI App and its window. Every renderer after
    /// it opens another window on that App (`window_set`).
    #[cfg(target_os = "macos")]
    fn init_macos(&self, options: Option<WindowOptions>) -> Result<()> {
        let options = options.unwrap_or_default();

        {
            let initialized = self.initialized.lock().unwrap();
            if *initialized {
                return Err(Error::from_reason("Renderer is already initialized"));
            }
        }
        // `MAC_PLATFORM`, not `GPUI_APP`, says whether an App exists: thread-locals are destroyed
        // in the order they were first used, and the App (in `GPUI_APP`) has to go before the
        // profiler journal's thread-local that its windows write to when they drop, so `GPUI_APP`
        // must not be touched before the first window is open.
        let has_app = MAC_PLATFORM.with(|platform| platform.borrow().is_some());
        if has_app && (crate::window_set::app_has_ended() || GPUI_APP.with(|app| app.borrow().is_none())) {
            return Err(Error::from_reason(
                "The GPUI application of this thread has ended, so it cannot open a window",
            ));
        }

        let title = options.title.clone().unwrap_or_else(|| "GPUIX".to_string());
        let app_name = options.app_name.clone().unwrap_or_else(|| title.clone());
        // `focus: false` must also skip `cx.activate`: the window flag only
        // decides key status inside the app, activation is what steals focus.
        let window_kind = crate::window_kind::window_kind(&options).map_err(Error::from_reason)?;
        let activate = crate::window_kind::activates_application(
            &window_kind,
            options.focus.unwrap_or(true),
        );
        let appearance = appearance_override(&options).map_err(Error::from_reason)?;
        let request = WindowRequest {
            width: options.width.unwrap_or(800.0),
            height: options.height.unwrap_or(600.0),
            displays: crate::screen::all_displays()?,
            window_kind,
            window_options: options,
            title,
            tree: self.tree.clone(),
            callback: self.event_callback_for_view(),
            selection: self.selection.clone(),
            pointer_requests: self.pointer_requests.clone(),
        };

        if has_app {
            let window_handle = crate::window_set::open_another(&request, appearance, activate)?;
            return self.finish_init(window_handle);
        }

        let platform = Rc::new(gpui_macos::MacPlatform::new_embedded());
        if crate::invisible_windows::enabled() {
            platform.invisible_windows();
        }
        // Key handlers run JS, and each key needs its own microtask checkpoint: see
        // docs/fork/frames-and-wakes.md.
        platform.set_yield_after_key_event(true);

        let app_name_for_app = app_name;
        let opened_window = Rc::new(RefCell::new(None));
        let startup_error = Rc::new(RefCell::new(None));
        let opened_window_for_app = opened_window.clone();
        let startup_error_for_app = startup_error.clone();
        // bun/node is not a .app. A Dock icon with no window cannot relaunch.
        // Last window close quits AppKit; tick() returns false and JS exits.
        let app = gpui::Application::with_platform(platform.clone())
            .with_quit_mode(gpui::QuitMode::LastWindowClosed);
        let app_handle = app.run_embedded(move |cx: &mut gpui::App| {
            crate::custom_elements::input::init(cx);
            crate::custom_elements::img::init(cx);
            crate::events::clipboard::init(cx);
            // After the other bindings: `set_menus` reads key equivalents out of
            // the keymap, so every binding must exist before it runs.
            crate::app_menu::init(&app_name_for_app, cx);
            crate::window_set::observe_closes(cx);
            cx.set_window_appearance(appearance);

            match open_gpuix_window(cx, &request) {
                Ok(window_handle) => {
                    *opened_window_for_app.borrow_mut() = Some(window_handle);
                    if activate {
                        cx.activate(true);
                    }
                }
                Err(error) => {
                    *startup_error_for_app.borrow_mut() = Some(error);
                }
            }
        });

        let startup_result = match startup_error.borrow_mut().take() {
            Some(error) => Err(Error::from_reason(format!(
                "Failed to open the GPUI window: {error}"
            ))),
            None => opened_window
                .borrow_mut()
                .take()
                .ok_or_else(|| Error::from_reason("GPUI did not open the application window")),
        };
        let window_handle = match startup_result {
            Ok(window_handle) => window_handle,
            Err(error) => {
                app_handle.update(|cx| cx.quit());
                if platform.pump_events() {
                    MAC_PLATFORM.with(|stored| {
                        *stored.borrow_mut() = Some(platform.clone());
                    });
                }
                return Err(error);
            }
        };

        MAC_PLATFORM.with(|stored| {
            *stored.borrow_mut() = Some(platform);
        });
        GPUI_APP.with(|a| {
            *a.borrow_mut() = Some(app_handle);
        });
        self.finish_init(window_handle)
    }

    #[cfg(target_os = "macos")]
    fn finish_init(&self, window_handle: gpui::WindowHandle<GpuixView>) -> Result<()> {
        crate::window_set::opened(window_handle.window_id());
        *self.window.lock().unwrap() = Some(window_handle);
        self.sync_handler.bind_window(window_handle.window_id());

        *self.initialized.lock().unwrap() = true;
        self.event_callback.lock().unwrap().take();
        Ok(())
    }

    // GPUI declares PerMonitorV2 only in the host exe manifest (zed#8936).
    // A napi .node is loaded by node.exe/bun.exe, so that manifest never applies.
    // Call on gpuix-ui only, before WindowsPlatform::new. Never on the Node thread:
    // the V2 fallback is SetThreadDpiAwarenessContext, which would change bun itself.
    #[cfg(target_os = "windows")]
    fn enable_per_monitor_dpi() {
        use windows::Win32::UI::HiDpi::{
            AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
            SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };

        unsafe {
            let current = GetThreadDpiAwarenessContext();
            if AreDpiAwarenessContextsEqual(current, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                .as_bool()
            {
                return;
            }
            if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() {
                return;
            }
            if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE).is_ok() {
                return;
            }
            // Process awareness is already locked (node/bun manifest). This thread has no HWND yet.
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
    fn init_threaded(&self, options: Option<WindowOptions>) -> Result<()> {
        let options = options.unwrap_or_default();
        if *self.initialized.lock().unwrap() {
            return Err(Error::from_reason("Renderer is already initialized"));
        }

        let width = options.width.unwrap_or(800.0);
        let height = options.height.unwrap_or(600.0);
        let title = options.title.clone().unwrap_or_else(|| "GPUIX".to_string());
        // `focus: false` must also skip `cx.activate`: the window flag only
        // decides key status inside the app, activation is what steals focus.
        let window_kind = crate::window_kind::window_kind(&options).map_err(Error::from_reason)?;
        let activate = crate::window_kind::activates_application(
            &window_kind,
            options.focus.unwrap_or(true),
        );
        let window_options = options.clone();
        let appearance = appearance_override(&options).map_err(Error::from_reason)?;
        let tree = self.tree.clone();
        let selection = self.selection.clone();
        let pointer_requests = self.pointer_requests.clone();
        let callback = self.event_callback_for_view();
        let (command_sender, command_receiver) = mpsc::unbounded();
        let (startup_sender, startup_receiver) = sync_channel(1);
        let exit_startup_sender = startup_sender.clone();
        let ui_running = self.ui_running.clone();
        let ui_running_for_run = ui_running.clone();

        std::thread::Builder::new()
            .name("gpuix-ui".to_string())
            .spawn(move || {
                #[cfg(target_os = "windows")]
                Self::enable_per_monitor_dpi();
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // Default is already LastWindowClosed on Windows/Linux.
                    // Set it anyway so a GPUI default change cannot leave bun
                    // running after the last window closes, as on macOS.
                    gpui_platform::application()
                        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
                        .run(move |cx| {
                            crate::custom_elements::input::init(cx);
                            crate::custom_elements::img::init(cx);
                            crate::events::clipboard::init(cx);
                            cx.set_window_appearance(appearance);
                            let size = gpui::size(gpui::px(width as f32), gpui::px(height as f32));
                            // A layer-shell surface is positioned by the compositor from its
                            // anchor, so it opens at the origin; a normal window is centered.
                            let bounds = if window_options.layer_shell.is_some() {
                                gpui::Bounds {
                                    origin: gpui::point(gpui::px(0.0), gpui::px(0.0)),
                                    size,
                                }
                            } else {
                                gpui::Bounds::centered(None, size, cx)
                            };
                            let window = match cx.open_window(
                                to_gpui_window_options(&window_options, window_kind, bounds, &[]),
                                |window, cx| {
                                    cx.new(|cx| {
                                        let mut view = GpuixView::new(
                                            tree,
                                            callback,
                                            title,
                                            selection,
                                            pointer_requests,
                                        );
                                        view.observe_appearance(window, cx);
                                        // Emulation first: turning it on notifies activation observers at once, and ours
                                        // would update the view that is still being built here. Registered after, it only
                                        // sees later activation changes.
                                        crate::focus_emulation::apply(window, cx);
                                        view.observe_window_activity(window, cx);
                                        view.observe_viewport(window, cx);
                                        view.observe_scroller_style(cx);
                                        view.observe_media_features(window, cx);
                                        view.set_frameless(window_options.frameless());
                                        crate::events::enable_dom_hit_testing(window);
                                        crate::layout::container::allow_redraw_passes(window);
                                        view.install_key_interception(window, cx);
                                        view
                                    })
                                },
                            ) {
                                Ok(window) => window,
                                Err(error) => {
                                    startup_sender
                                        .send(Err(format!(
                                            "Failed to open the GPUI window: {error}"
                                        )))
                                        .ok();
                                    cx.quit();
                                    return;
                                }
                            };

                            cx.spawn(async move |cx| {
                                run_ui_commands(command_receiver, window, cx).await;
                            })
                            .detach();
                            if activate {
                                cx.activate(true);
                            }
                            ui_running_for_run.store(true, Ordering::Release);
                            startup_sender.send(Ok(())).ok();
                        });
                }));
                ui_running.store(false, Ordering::Release);

                let error = match result {
                    Ok(()) => {
                        "The GPUI event loop exited before initialization completed".to_string()
                    }
                    Err(payload) => format!(
                        "The GPUI UI thread panicked during initialization: {}",
                        panic_message(payload)
                    ),
                };
                exit_startup_sender.try_send(Err(error)).ok();
            })
            .map_err(|error| {
                Error::from_reason(format!("Failed to spawn the GPUI UI thread: {error}"))
            })?;

        startup_receiver
            .recv()
            .map_err(|_| Error::from_reason("The GPUI UI thread stopped during initialization"))?
            .map_err(Error::from_reason)?;

        *self.ui_commands.lock().unwrap() = Some(command_sender);
        *self.initialized.lock().unwrap() = true;
        self.event_callback.lock().unwrap().take();
        Ok(())
    }

    /// Apply a batch of mutations in a single FFI call.
    ///
    /// `bytes` is the binary batch `packages/native/js/wire.ts` writes, read in
    /// place (no copy, no string): a version byte, the op count, then one op per
    /// opcode. `docs/reference.md` ("Wire format") is the spec, and
    /// `crate::batch::wire` the decoder.
    ///
    /// Returns accumulated destroyed IDs from all destroyElement ops.
    /// Acquires the tree mutex ONCE for the entire batch.
    #[napi]
    pub fn apply_batch(&self, bytes: Uint8Array) -> Result<Vec<f64>> {
        let mut tree = self.tree.lock().unwrap();
        let destroyed = apply_batch_to_tree(&mut tree, &bytes).map_err(Error::from_reason)?;
        let dirty = tree.take_dirty();
        let auto_focus = tree.take_auto_focus_request();
        let tree_id = tree.id();
        drop(tree);
        crate::custom_elements::nativeview::teardown::tell_destroyed(tree_id, &destroyed)?;
        // A closed window still takes the batch, which is what unmounting the root of a window the
        // user closed sends: the tree is the renderer's, and there is no window left to draw or focus.
        if self.is_window_closed() {
            return Ok(destroyed);
        }
        // A re-render that changed nothing sends a batch of identical resends.
        // Waking the window for it makes it rebuild and diff the whole element
        // tree to draw the frame it already has.
        if dirty != Dirty::Clean {
            self.request_invalidate_for(dirty)?;
        }
        if auto_focus {
            self.commit_auto_focus()?;
        }
        Ok(destroyed)
    }

    /// Windows and Linux render on their own thread, which cannot call JS
    /// synchronously; there the next frame focuses the element.
    fn commit_auto_focus(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(|window, cx| {
            crate::focus::change_focus(window, cx, |view, window, cx| {
                view.commit_auto_focus(window, cx)
            })
        })?
        .map_err(Error::from_reason);

        #[cfg(not(target_os = "macos"))]
        Ok(())
    }

    // ── Frame loop ───────────────────────────────────────────────────

    /// Pump the native event loop. Returns false after the last window closes.
    #[napi]
    pub fn tick(&self) -> Result<bool> {
        let initialized = *self.initialized.lock().unwrap();
        if !initialized {
            return Err(Error::from_reason(
                "Renderer not initialized. Call init() first.",
            ));
        }

        #[cfg(target_os = "macos")]
        {
            // Key input is dispatched while the platform pumps, and JS handlers
            // run synchronously from there.
            let result = crate::events::sync_dispatch::native_call(|| {
                let pumped = MAC_PLATFORM.with(|p| {
                    p.borrow()
                        .as_ref()
                        .map(|platform| platform.pump_events_reporting_step())
                });
                let running = pumped.is_some_and(|outcome| outcome.is_some());
                if !running {
                    crate::window_set::note_app_ended();
                }
                #[cfg(feature = "test-support")]
                {
                    let delay = self
                        .frame_wake
                        .tick_delay_ms
                        .load(std::sync::atomic::Ordering::Relaxed);
                    if delay > 0 {
                        std::thread::sleep(Duration::from_millis(delay.into()));
                    }
                }
                Ok(running)
            });
            self.frame_wake.tick_finished();
            return result;
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let running = self.ui_running.load(Ordering::Acquire);
            if !running {
                self.ui_commands.lock().unwrap().take();
            }
            return Ok(running);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    #[napi]
    pub fn is_initialized(&self) -> bool {
        *self.initialized.lock().unwrap()
    }

    /// Whether the window this renderer opened is gone: the user closed it, `closeWindow()` did, or
    /// the app quit. The App goes on for the windows that are left, and `tick()` keeps pumping it
    /// and answering `true` until the last one closes. False before `init`.
    #[napi]
    pub fn is_window_closed(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.window_id().is_some_and(|window| !crate::window_set::is_open(window))
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            *self.initialized.lock().unwrap() && !self.ui_running.load(Ordering::Acquire)
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            false
        }
    }

    /// Closes this renderer's window and no other. The App ends when the last window closes (the
    /// quit `tick()` reports), as when the user closes it. Closing a window that is already gone
    /// does nothing.
    #[napi]
    pub fn close_window(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            if self.window_id().is_none_or(|window| !crate::window_set::is_open(window)) {
                return Ok(());
            }
            return self.update_window_without_view(|window, _cx| window.remove_window());
        }

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("closeWindow is only implemented on macOS"))
    }

    /// Whether a display link started since it last drew still waits for its first step, so the
    /// frame loop has to call `stepStartedLinks` after the task and microtasks of the tick that
    /// started it. macOS only; everything else answers false.
    #[napi]
    pub fn started_links_pending(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            gpui_macos::started_display_links_pending()
        }

        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// Draws the input frame: the first step of the display links the last ticks started, now
    /// instead of at the link's first vsync, which comes up to a frame period later. The frame
    /// loop calls it from its own task after the tick's microtasks, so what the key's handlers
    /// queued there is in the frame, as a browser paints after an input task and its microtasks.
    /// Returns whether it stepped a window.
    ///
    /// Throws when called from a handler: a step draws, and a handler is inside the input
    /// dispatch of a tick. It discards the list with `GPUIX_INPUT_FRAME_OFF` set. macOS only;
    /// everything else answers false.
    #[napi]
    pub fn step_started_links(&self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        {
            crate::events::sync_dispatch::native_call(|| {
                if !crate::events::sync_dispatch::outermost_native_call() {
                    return Err(Error::from_reason(
                        "stepStartedLinks cannot run inside an event handler that native called synchronously: it draws a frame. The frame loop calls it from its own task.",
                    ));
                }
                if INPUT_FRAME_OFF.load(std::sync::atomic::Ordering::Relaxed) {
                    gpui_macos::discard_started_display_links();
                    return Ok(false);
                }
                if !gpui_macos::started_display_links_pending() {
                    return Ok(false);
                }
                gpui_macos::step_started_display_links();
                Ok(true)
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            Ok(false)
        }
    }

    /// Whether the last `tick()` left a key event queued or ended after sending one, so the
    /// frame loop has to tick again at once instead of waiting for a wake or its timer. Only a
    /// macOS window yields per key event; everything else answers false.
    #[napi]
    pub fn key_event_pending(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            MAC_PLATFORM.with(|platform| {
                platform
                    .borrow()
                    .as_ref()
                    .is_some_and(|platform| platform.key_event_pending())
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// Registers the function native calls synchronously for events whose
    /// default JS can cancel: `keydown`, `keyup`. It takes the `EventPayload`
    /// and returns `{ defaultPrevented, propagationStopped }`. Pass `null` to
    /// remove it.
    ///
    /// Synchronous on macOS, where GPUI runs on the JS thread inside `tick()`.
    /// Windows and Linux run GPUI on another thread and keep delivering these
    /// events through the queue, so their handlers cannot cancel anything.
    #[napi]
    pub fn set_sync_event_handler(
        &self,
        env: &Env,
        handler: Option<Function<EventPayload, crate::events::sync_dispatch::SyncDispatchResult>>,
    ) -> Result<()> {
        crate::events::sync_dispatch::register(&self.sync_handler, env, handler)
    }

    /// Wake JavaScript when the main run loop has work: input, a main-queue block (the
    /// display link's frame step among them), a timer. Returns true on macOS, false on
    /// other platforms. The callback should schedule the tick rather than run it inline,
    /// and tick() never blocks. A wake that lands while a tick is running, or after another
    /// wake that has not been ticked yet, is dropped; work that arrived meanwhile wakes
    /// again when the tick re-arms the watch. An idle app gets no wakes. Wakes do not keep
    /// the process alive.
    /// Pass null to clear the callback. Already queued callbacks may still arrive.
    #[napi]
    pub fn set_frame_wake_callback(&self, callback: Option<Function<(), ()>>) -> Result<bool> {
        #[cfg(target_os = "macos")]
        {
            let Some(callback) = callback else {
                self.frame_wake.clear();
                return Ok(true);
            };
            if !self.is_initialized() {
                return Err(Error::from_reason(
                    "Call init() before setting a frame wake callback",
                ));
            }
            self.frame_wake.install(callback)?;
            return Ok(true);
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = callback;
            Ok(false)
        }
    }

    /// Whether JavaScript must call tick() until it returns false.
    ///
    /// macOS: tick() pumps AppKit. Windows/Linux: tick() only reports whether
    /// the UI thread is still inside `Platform::run`. Both return false after
    /// the last window closes so the JS frame loop can exit the process.
    #[napi]
    pub fn requires_tick(&self) -> bool {
        cfg!(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        ))
    }

    /// The paintable size of the window in logical pixels, excluding any
    /// platform title bar. This used to answer a hardcoded 800x600, so anything
    /// that turned a mouse position into layout coordinates pointed at the
    /// wrong place on every window that was not exactly that size.
    #[napi]
    pub fn get_window_size(&self) -> Result<WindowSize> {
        #[cfg(target_os = "macos")]
        return self.update_window(|_view, window, _cx| {
            let size = window.viewport_size();
            WindowSize {
                width: f32::from(size.width) as f64,
                height: f32::from(size.height) as f64,
            }
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetWindowSize { response })?;
            return recv_ui_response(receiver, "the window size query");
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    #[napi]
    pub fn get_window_insets(&self) -> Result<WindowInsets> {
        #[cfg(target_os = "macos")]
        return self.update_window(|_view, window, _cx| WindowInsets::from_gpui(window.insets()));

        #[cfg(not(target_os = "macos"))]
        Ok(WindowInsets::default())
    }

    /// `"hidden"` | `"minimal"` | `"full"`. Paints into the scene after layout.
    #[napi]
    pub fn set_debug_frame_overlay(&self, mode: String) -> Result<String> {
        let mode = parse_debug_frame_overlay_mode(&mode)?;
        #[cfg(target_os = "macos")]
        return self.update_window(move |_view, window, _cx| {
            window.set_debug_frame_overlay_mode(mode);
            debug_frame_overlay_mode_name(window.debug_frame_overlay_mode()).to_string()
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            self.send_ui_command(UiCommand::SetDebugFrameOverlay(mode))?;
            return self.debug_frame_overlay_mode();
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Hidden → minimal → full → hidden.
    #[napi]
    pub fn cycle_debug_frame_overlay(&self) -> Result<String> {
        #[cfg(target_os = "macos")]
        return self.update_window(move |_view, window, _cx| {
            window.cycle_debug_frame_overlay_mode();
            debug_frame_overlay_mode_name(window.debug_frame_overlay_mode()).to_string()
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::CycleDebugFrameOverlay { response })?;
            return recv_ui_response(receiver, "the debug frame overlay query");
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    #[napi]
    pub fn get_debug_frame_overlay(&self) -> Result<String> {
        self.debug_frame_overlay_mode()
    }

    fn debug_frame_overlay_mode(&self) -> Result<String> {
        #[cfg(target_os = "macos")]
        return self.update_window(|_view, window, _cx| {
            debug_frame_overlay_mode_name(window.debug_frame_overlay_mode()).to_string()
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetDebugFrameOverlay { response })?;
            recv_ui_response(receiver, "the debug frame overlay query")
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Clears the last 1000 draw samples. Frame count stays.
    #[napi]
    pub fn reset_debug_frame_overlay_stats(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(|_view, window, _cx| {
                window.reset_debug_frame_overlay_stats();
            })
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::ResetDebugFrameOverlayStats);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Same numbers as the on-screen overlay: current, p90, p99, max, frames.
    #[napi]
    pub fn get_debug_frame_overlay_stats(&self) -> Result<DebugFrameOverlayStats> {
        #[cfg(target_os = "macos")]
        return self.update_window(|_view, window, _cx| {
            debug_frame_overlay_stats_js(window.debug_frame_overlay_stats())
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetDebugFrameOverlayStats { response })?;
            match receiver.recv_timeout(Duration::from_secs(2)) {
                Ok(stats) => Ok(stats),
                Err(RecvTimeoutError::Timeout) => Err(Error::from_reason(
                    "Timed out after 2 seconds waiting for debug frame overlay stats",
                )),
                Err(RecvTimeoutError::Disconnected) => Err(Error::from_reason(
                    "The GPUI UI thread stopped during the debug frame overlay stats query",
                )),
            }
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// How ticks were drawn by patching the frame before them since the window was made, with why
    /// the others were drawn whole: subtract two reads for a span of frames.
    #[napi]
    pub fn get_patch_counters(&self) -> Result<PatchCounters> {
        #[cfg(target_os = "macos")]
        return self.update_window(|view, window, _cx| patch_counters_js(view, window));

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("getPatchCounters needs macOS"))
    }

    /// How many frames the window has painted, as the test renderer's `getPaintedFrameCount`: a
    /// test of a live window compares reads to see which tick drew a frame.
    #[cfg(feature = "test-support")]
    #[napi]
    pub fn get_painted_frame_count(&self) -> Result<f64> {
        #[cfg(target_os = "macos")]
        return self.update_window(|view, _window, _cx| view.painted_frame_count() as f64);

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("getPaintedFrameCount needs macOS"))
    }

    /// Whether AppKit counts this window as visible (not occluded), which a display link needs to
    /// start: a test of the frame a window draws skips itself while this is false.
    #[cfg(feature = "test-support")]
    #[napi]
    pub fn is_window_visible(&self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(|window, _cx| crate::window_key::is_visible(window))?;

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("isWindowVisible needs macOS"))
    }

    /// Whether AppKit reports this window as the key window. A `kind: "panel"` window opened
    /// with `focus: true` is key while another app stays frontmost. Unlike `setWindowActive` and
    /// `GPUIX_BACKGROUND=1` focus emulation, which change what the page sees, this is the
    /// platform's answer.
    #[napi]
    pub fn is_window_key(&self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(|window, _cx| crate::window_key::is_key(window))?;

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("isWindowKey needs macOS"))
    }

    /// The window's device pixels per CSS px: `devicePixelRatio`. It follows the display the
    /// window is on, so read it again after a `mediaChange`.
    #[napi]
    pub fn get_scale_factor(&self) -> Result<f64> {
        self.update_window_without_view(|window, _cx| f64::from(window.scale_factor()))
    }

    /// Where the window's top-left corner is, in CSS px in the global space `getAllDisplays()`
    /// reports (`screenX` and `screenY`). macOS only.
    #[napi]
    pub fn get_window_position(&self) -> Result<WindowPosition> {
        #[cfg(target_os = "macos")]
        {
            let (local, display) = self.update_window_without_view(|window, cx| {
                let bounds = window.bounds();
                let display = window.display(cx).map(|display| u64::from(display.id()));
                (bounds.origin, display)
            })?;
            let displays = crate::screen::all_displays()?;
            // A window on no display (still opening) is placed against the primary one, whose origin is the global one.
            let origin = display
                .and_then(|id| displays.iter().find(|candidate| u64::from(candidate.id) == id))
                .map_or((0.0, 0.0), |display| (display.bounds.x, display.bounds.y));
            return Ok(WindowPosition {
                x: origin.0 + f64::from(f32::from(local.x)),
                y: origin.1 + f64::from(f32::from(local.y)),
            });
        }

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("getWindowPosition needs macOS"))
    }

    /// Sets the size of the window's content in CSS px, as the user dragging an edge would
    /// (`window.resizeTo`). The window is not clamped to the display. macOS only.
    #[napi]
    pub fn set_window_size(&self, width: f64, height: f64) -> Result<()> {
        if !(width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0) {
            return Err(Error::from_reason(format!(
                "The window size has to be positive, got {width} x {height}"
            )));
        }
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(|window, _cx| {
                window.resize(gpui::size(gpui::px(width as f32), gpui::px(height as f32)));
            })
        });

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("setWindowSize needs macOS"))
    }

    /// Bring the window forward and give it focus. This is how a window opened
    /// with `show: false` or `focus: false` is revealed later.
    #[napi]
    pub fn activate_window(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(|_view, window, cx| {
                cx.activate(true);
                window.activate_window();
            })
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::ActivateWindow);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    /// Minimize the native window.
    #[napi]
    pub fn minimize_window(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(|_view, window, _cx| window.minimize_window())
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::MinimizeWindow);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    /// Run the native zoom or maximize operation.
    #[napi]
    pub fn zoom_window(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(|_view, window, _cx| window.zoom_window())
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::ZoomWindow);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    /// Enter or exit native fullscreen.
    #[napi]
    pub fn toggle_fullscreen(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(|_view, window, _cx| window.toggle_fullscreen())
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::ToggleFullscreen);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    #[napi]
    pub fn set_window_title(&self, title: String) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(move |view, window, cx| {
                view.window_title = title;
                cx.notify();
                window.refresh();
            })
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::SetWindowTitle(title));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    /// Open the platform path picker. Returns null when the user cancels.
    #[napi(ts_return_type = "Promise<Array<string> | null>")]
    pub fn prompt_for_paths<'env>(
        &self,
        env: &'env Env,
        options: Option<PathPromptOptions>,
    ) -> Result<Object<'env>> {
        let (deferred, promise): (PathPromptDeferred, Object<'env>) = env.create_deferred()?;
        match PathPromptOptions::to_gpui(options) {
            Ok(options) => self.begin_path_prompt(options, deferred),
            Err(error) => deferred.reject(error),
        }
        Ok(promise)
    }

    /// Replace the system clipboard's contents with `items`. `text/plain`, `text/html` and
    /// `text/uri-list` take their native pasteboard types, every other type goes into the web
    /// custom data that Chrome reads (`docs/fork/events-and-input.md#clipboard`). Windows and
    /// Linux hold `text/plain` only.
    #[napi]
    pub fn write_clipboard(&self, items: Vec<crate::clipboard::ClipboardData>) -> Result<()> {
        #[cfg(target_os = "macos")]
        return crate::platform::pasteboard_macos::write(
            &crate::platform::pasteboard_macos::general(),
            &items,
        )
        .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            if let Some(other) = items
                .iter()
                .find(|item| item.mime_type != crate::clipboard::TEXT_PLAIN)
            {
                return Err(Error::from_reason(format!(
                    "The clipboard holds text/plain only on this platform, not {}",
                    other.mime_type
                )));
            }
            let text = items.into_iter().next().map(|item| item.data).unwrap_or_default();
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::WriteClipboardText { text, response })?;
            return recv_ui_response(receiver, "the clipboard write");
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Every type of the system clipboard that `writeClipboard` writes, in `DataTransfer` order:
    /// `text/plain`, `text/html`, `text/uri-list`, then each custom type.
    #[napi]
    pub fn read_clipboard(&self) -> Result<Vec<crate::clipboard::ClipboardData>> {
        #[cfg(target_os = "macos")]
        return Ok(crate::platform::pasteboard_macos::read(
            &crate::platform::pasteboard_macos::general(),
        ));

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::ReadClipboardText { response })?;
            let text = recv_ui_response(receiver, "the clipboard read")?;
            return Ok(text
                .map(|data| crate::clipboard::ClipboardData {
                    mime_type: crate::clipboard::TEXT_PLAIN.to_string(),
                    data,
                })
                .into_iter()
                .collect());
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Whether `openEyeDropper` exists on this platform. macOS only.
    #[napi]
    pub fn supports_eye_dropper(&self) -> bool {
        crate::platform::eyedropper::is_supported()
    }

    /// Run the screen colour picker. Resolves `#rrggbb`, or null when the user
    /// cancels. There is no way to dismiss it from code.
    #[napi(ts_return_type = "Promise<string | null>")]
    pub fn open_eye_dropper<'env>(&self, env: &'env Env) -> Result<Object<'env>> {
        let (deferred, promise): (crate::platform::eyedropper::EyeDropperDeferred, Object<'env>) =
            env.create_deferred()?;
        crate::platform::eyedropper::open(deferred);
        Ok(promise)
    }

    /// `loadURL(url)` (with the URL as `argument`), `reload()`, `stop()`, `goBack()` and
    /// `goForward()` of a `<webview>`.
    #[napi]
    pub fn webview_command(&self, element_id: f64, command: String, argument: Option<String>) -> Result<()> {
        let id = to_element_id(element_id)?;
        let action = crate::custom_elements::webview::WebviewAction::parse(&command, argument)
            .map_err(Error::from_reason)?;
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, _cx| view.webview_do(id, action))?
            .map_err(Error::from_reason);

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (id, action);
            Err(Error::from_reason(crate::custom_elements::webview::js_api::UNSUPPORTED))
        }
    }

    /// The URL, the title and the history of a `<webview>`.
    #[napi]
    pub fn webview_state(
        &self,
        element_id: f64,
    ) -> Result<crate::custom_elements::webview::js_api::WebviewStateReading> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, _cx| view.webview_state(id))?
            .map(Into::into)
            .map_err(Error::from_reason);

        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            Err(Error::from_reason(crate::custom_elements::webview::js_api::UNSUPPORTED))
        }
    }

    /// Runs `code` in the page of a `<webview>`. Resolves with the JSON of the result of its last
    /// expression, or null when that is `undefined`; rejects with the script's error.
    #[napi(ts_return_type = "Promise<string | null>")]
    pub fn webview_execute_javascript<'env>(
        &self,
        env: &'env Env,
        element_id: f64,
        code: String,
    ) -> Result<Object<'env>> {
        let id = to_element_id(element_id)?;
        let (settle, promise) = crate::custom_elements::webview::js_api::ScriptPromise::new(env)?;
        #[cfg(target_os = "macos")]
        {
            let done = settle.completion();
            if let Err(error) = self.update_window(move |view, _window, _cx| view.webview_execute_javascript(id, &code, done)) {
                settle.reject(error.reason.clone());
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (id, code);
            settle.reject(crate::custom_elements::webview::js_api::UNSUPPORTED.to_string());
        }
        Ok(promise)
    }

    /// `element.focus()`: asks for focus on `element_id` and says whether it was asked for. False when
    /// script may not focus it (`focus::script_may_focus`: not rendered, `visibility` hidden or
    /// collapsed, inert, not focusable), in which case nothing happens and no event fires.
    #[napi]
    pub fn focus_element(&self, element_id: f64) -> Result<bool> {
        let id = to_element_id(element_id)?;
        if !crate::focus::script_may_focus(&self.tree.lock().unwrap(), id) {
            return Ok(false);
        }
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::focus::change_focus(window, cx, move |view, window, cx| {
                view.request_focus(id, window, cx)
            })
        })?
        .map(|()| true)
        .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::FocusElement(id)).map(|()| true);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// `element.blur()`: clear focus when `element_id` is the focused element.
    #[napi]
    pub fn blur_element(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(move |window, cx| {
                crate::focus::change_focus(window, cx, move |view, window, cx| {
                    view.blur_element(id, window, cx)
                })
            })?
            .map_err(Error::from_reason)
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::BlurElement(id));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// `element.matches(selector)` for `:focus`, `:focus-visible`,
    /// `:focus-within`, `:hover` and `:active`. Any other selector is an error.
    #[napi]
    pub fn matches_focus(&self, element_id: f64, selector: String) -> Result<bool> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        {
            let matches = self.update_window(move |view, window, _cx| {
                view.matches_focus(id, &selector, window)
            })?
            .map_err(Error::from_reason)?;
            self.update_window_without_view(crate::focus::settle_focus)?.map_err(Error::from_reason)?;
            return Ok(matches);
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::MatchesFocus {
                id,
                selector,
                response,
            })?;
            return recv_ui_response(receiver, "the focus selector query")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Move focus to the next GPUI tab stop.
    #[napi]
    pub fn focus_next(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(|window, cx| crate::focus::step_focus(window, cx, false))?
            .map_err(Error::from_reason)
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::FocusNext);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Move focus to the previous GPUI tab stop.
    #[napi]
    pub fn focus_previous(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(|window, cx| crate::focus::step_focus(window, cx, true))?
            .map_err(Error::from_reason)
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::FocusPrevious);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Host id of the focused element, or null when nothing is focused.
    #[napi]
    pub fn get_focused_element_id(&self) -> Result<Option<f64>> {
        #[cfg(target_os = "macos")]
        return self.update_window(|view, window, _cx| {
            view.focused_element_id(window).map(|id| id as f64)
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetFocusedElementId { response })?;
            return recv_ui_response(receiver, "the focused element id query")
                .map(|id| id.map(|id| id as f64));
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Move focus to the next tab stop inside `element_id`, wrapping in that subtree.
    #[napi]
    pub fn focus_next_within(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(move |window, cx| {
                crate::focus::change_focus(window, cx, move |view, window, cx| {
                    view.focus_next_within(id, window, cx);
                    cx.notify();
                })
            })?
            .map_err(Error::from_reason)
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::FocusNextWithin(id));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Move focus to the previous tab stop inside `element_id`, wrapping in that subtree.
    #[napi]
    pub fn focus_previous_within(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(move |window, cx| {
                crate::focus::change_focus(window, cx, move |view, window, cx| {
                    view.focus_previous_within(id, window, cx);
                    cx.notify();
                })
            })?
            .map_err(Error::from_reason)
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::FocusPreviousWithin(id));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Enable the window key events requested by the React renderer.
    #[napi]
    pub fn set_window_key_events(&self, key_down: bool, key_up: bool, event_id: f64) -> Result<()> {
        let event_id = to_element_id(event_id)?;
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(move |view, window, cx| {
                view.routing.set_window_keys(key_down, key_up, event_id);
                cx.notify();
                window.refresh();
            })
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::SetWindowKeyEvents {
            key_down,
            key_up,
            event_id,
        });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    #[napi]
    pub fn blur(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(move |window, _cx| window.blur())
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::Blur);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Enable the window selectionChange event requested by the React renderer.
    #[napi]
    pub fn set_window_selection_change(&self, enabled: bool, event_id: f64) -> Result<()> {
        let event_id = to_element_id(event_id)?;
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(move |view, window, cx| {
                view.set_selection_change_listener(enabled, event_id);
                cx.notify();
                window.refresh();
            })
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::SetWindowSelectionChange { enabled, event_id });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Enable the window appearanceChange event requested by the React renderer.
    #[napi]
    pub fn set_window_appearance_change(&self, enabled: bool, event_id: f64) -> Result<()> {
        let event_id = to_element_id(event_id)?;
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(move |view, _window, _cx| {
                view.set_appearance_change_listener(enabled, event_id);
            })
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::SetWindowAppearanceChange { enabled, event_id });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    /// Enable the `mediaChange` event behind `matchMedia`. It fires when the OS
    /// accessibility preferences or the window appearance change.
    #[napi]
    pub fn set_window_media_change(&self, enabled: bool) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window(move |view, _window, _cx| {
                view.set_media_change_listener(enabled);
            })
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::SetWindowMediaChange { enabled });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    /// The OS accessibility preferences that media queries expose. All false
    /// where the OS has no read (everything but macOS).
    #[napi]
    pub fn get_media_features(&self) -> crate::media::MediaFeatures {
        crate::media::read_system_features()
    }

    /// `"system"` follows the OS light/dark setting, `"light"` and `"dark"`
    /// force it for the whole app. Only macOS applies it; elsewhere GPUI has no
    /// override and the call is accepted and ignored.
    #[napi]
    pub fn set_appearance(&self, appearance: String) -> Result<()> {
        let appearance = parse_window_appearance(&appearance).map_err(Error::from_reason)?;
        #[cfg(target_os = "macos")]
        return self.unless_closed(|| {
            self.update_window_without_view(move |_window, cx| cx.set_window_appearance(appearance))
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::SetAppearance(appearance));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    /// The effective appearance of the window, `"light"` or `"dark"`.
    #[napi]
    pub fn get_appearance(&self) -> Result<String> {
        #[cfg(target_os = "macos")]
        return self.update_window(|_view, window, _cx| {
            appearance_name(window.appearance()).to_string()
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetAppearance { response })?;
            return recv_ui_response(receiver, "the appearance query");
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason(
            "The production GPUIX renderer does not support this operating system",
        ))
    }

    // ── Motion values ────────────────────────────────────────────────
    //
    // JS chooses the ids (one counter per process), so a value can exist there
    // before it is bound to a renderer. Values and transitions travel as JSON:
    // a number, a colour or percentage string, a list of numbers, or a
    // `boxShadow` layer or list. Reads sample at the window clock, so they
    // follow `clockSet` and `clockFastForward`. A value that something binds
    // through the `motionValues` prop, or that has a listener, is sampled on
    // every frame; `motionValueChange`, `motionValueAnimationStart` and
    // `motionValueAnimationComplete` events carry the value id as `elementId`.

    /// A value that is written with `set` and `jump` or animated.
    #[napi]
    pub fn create_motion_value(&self, id: f64, initial: serde_json::Value) -> Result<()> {
        self.with_motion_values(Repaint::None, move |values, _now| values.create_source(id, &initial))
    }

    /// A value mapped from the number value `input` through `inputRange` and
    /// `outputRange`. `options` is `{ clamp?: boolean, ease?: ease | ease[] }`.
    #[napi]
    pub fn create_motion_transform(
        &self,
        id: f64,
        input: f64,
        input_range: Vec<f64>,
        output_range: serde_json::Value,
        options: Option<serde_json::Value>,
    ) -> Result<()> {
        self.with_motion_values(Repaint::None, move |values, _now| {
            values.create_transform(id, input, input_range, &output_range, options.as_ref())
        })
    }

    /// A spring that chases another value. `config` is a spring transition
    /// without the `type`.
    #[napi]
    pub fn create_motion_follower(
        &self,
        id: f64,
        source: f64,
        config: serde_json::Value,
    ) -> Result<()> {
        self.with_motion_values(Repaint::None, move |values, now| {
            values.create_follower(id, source, &config, now)
        })
    }

    /// A spring with a target of its own, which `setMotionValue` moves.
    #[napi]
    pub fn create_motion_spring(
        &self,
        id: f64,
        initial: serde_json::Value,
        config: serde_json::Value,
    ) -> Result<()> {
        self.with_motion_values(Repaint::None, move |values, now| {
            values.create_spring(id, &initial, &config, now)
        })
    }

    /// Whether the value existed. Values that read it fail from then on.
    #[napi]
    pub fn dispose_motion_value(&self, id: f64) -> Result<bool> {
        self.with_motion_values(Repaint::None, move |values, _now| values.dispose(id))
    }

    #[napi]
    pub fn get_motion_value(&self, id: f64) -> Result<serde_json::Value> {
        self.with_motion_values(Repaint::None, move |values, now| values.get(id, now))
    }

    /// Units per second. Errors for a value that is not a number.
    #[napi]
    pub fn get_motion_value_velocity(&self, id: f64) -> Result<f64> {
        self.with_motion_values(Repaint::None, move |values, now| values.velocity(id, now))
    }

    #[napi]
    pub fn is_motion_value_animating(&self, id: f64) -> Result<bool> {
        self.with_motion_values(Repaint::None, move |values, now| values.is_animating(id, now))
    }

    /// Writes the value. Over a running animation this does not stop it:
    /// call `stopMotionValue` first to take the value from the animation.
    #[napi]
    pub fn set_motion_value(&self, id: f64, value: serde_json::Value) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| values.set(id, &value, now))
    }

    /// Writes the value, ending any animation and dropping its velocity.
    #[napi]
    pub fn jump_motion_value(&self, id: f64, value: serde_json::Value) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| values.jump(id, &value, now))
    }

    /// Animates a value from where it is, with the speed it has. `transition`
    /// is the same description `motion` takes, tween by default.
    #[napi]
    pub fn animate_motion_value(
        &self,
        id: f64,
        target: serde_json::Value,
        transition: Option<serde_json::Value>,
    ) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| {
            values.animate(id, &target, transition.as_ref(), now)
        })
    }

    /// Ends an animation where it is, keeping the speed for the next one.
    #[napi]
    pub fn stop_motion_value(&self, id: f64) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| values.stop(id, now))
    }

    /// Holds the value's animation where it is. The value stays, its velocity
    /// reads 0 and no frame is asked for; `isMotionValueAnimating` stays true.
    #[napi]
    pub fn pause_motion_value(&self, id: f64) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| values.pause(id, now))
    }

    /// Continues a held animation from the time it holds. A finished one plays
    /// again from its start, or from its end when its speed is negative.
    #[napi]
    pub fn play_motion_value(&self, id: f64) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| values.play(id, now))
    }

    /// Sets the time of the value's animation, Motion's `time`: it counts the
    /// delay, so a time inside the delay shows the first keyframe. A finished
    /// animation is held there; one seeked past its end finishes, and its time
    /// reads back as set.
    #[napi]
    pub fn seek_motion_value(&self, id: f64, seconds: f64) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| {
            values.seek(id, seconds, now)
        })
    }

    /// Sets the pace of the value's animation: 2 is twice as fast, a negative
    /// speed runs it backwards to its first keyframe, 0 holds it while it stays
    /// in effect. As in Motion, a hold lasts until `play`, whatever the speed
    /// is set to after.
    #[napi]
    pub fn set_motion_value_speed(&self, id: f64, speed: f64) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| {
            values.set_speed(id, speed, now)
        })
    }

    /// Jumps the value's animation to its last keyframe (the first when it runs
    /// backwards) and finishes it.
    #[napi]
    pub fn complete_motion_value(&self, id: f64) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| values.complete(id, now))
    }

    /// What the controls of the value's animation read, or null if it has none:
    /// it was never animated, or was stopped or jumped.
    #[napi]
    pub fn get_motion_value_playback(&self, id: f64) -> Result<Option<MotionValuePlayback>> {
        self.with_motion_state(Repaint::None, move |view, now| {
            let now_ms = view.clock.now_ms();
            view.motion_values
                .playback(id, now)
                .map(|info| info.map(|info| MotionValuePlayback::at(info, now_ms)))
        })
    }

    /// Takes the frames away from the clock of the value's animation, as Motion's
    /// `attachTimeline` does: it holds the time it has until something sets another.
    #[napi]
    pub fn detach_motion_value_clock(&self, id: f64) -> Result<()> {
        self.with_motion_values(Repaint::MotionWrite(id), move |values, now| values.detach(id, now))
    }

    /// Chooses which events the value delivers. Neither removes the listener.
    #[napi]
    pub fn set_motion_value_listener(&self, id: f64, change: bool, animation: bool) -> Result<()> {
        self.with_motion_values(Repaint::None, move |values, now| {
            values.listen(id, change, animation, now)
        })
    }

    /// Defines the keyframes `animation-name: name` plays, as the `@keyframes`
    /// rule does. `framesJson` is a JSON object of `from`, `to`, `N%` or comma
    /// list keys to the animatable style properties plus `animationTimingFunction`.
    /// Redefining a name replaces it for running animations too. A bad
    /// definition throws and leaves the earlier one. Use `defineKeyframes` from
    /// `@ghia/native/host`, which defines it on every renderer.
    #[napi]
    pub fn define_keyframes(&self, name: String, frames_json: String) -> Result<()> {
        self.with_motion_state(Repaint::Layout, move |view, _now| {
            view.keyframes.define(&name, &frames_json)
        })
    }

    /// The CSS transitions, then the CSS animations, of an element that are
    /// running, paused or in effect through a fill, in the order of the DOM's
    /// `getAnimations()`, then the animations of a `motion` element that Motion hands to the browser.
    ///
    /// An element inside skipped content is styled first, as a read of its geometry would: Chrome
    /// makes the CSS animations of content it never rendered when one of its elements is read.
    #[napi]
    pub fn get_animations(&self, element_id: f64) -> Result<Vec<WebAnimationInfo>> {
        let id = to_element_id(element_id)?;
        if !crate::layout::content_visibility::skipped_ancestors(&self.tree.lock().unwrap(), id).is_empty() {
            self.element_bounds(id, SkippedContent::Force)?;
        }
        self.with_motion_state(Repaint::None, move |view, now| Ok(view.web_animations(id, now)))
    }

    /// `element.animate(keyframes, options)`: starts an animation of the element that no style
    /// owns and returns it as `getAnimations()` lists it. `keyframesJson` is a JSON array of
    /// `{ offset, easing?, <property>: value }` with every offset set, JS having normalised both
    /// forms of the DOM's keyframes; `timing` is what `options` set, a member left out at its
    /// default. Throws `TypeError: ...` for an offset or an easing that is wrong, and for an
    /// element that is not in the tree.
    #[napi]
    pub fn animate_element(
        &self,
        element_id: f64,
        keyframes_json: String,
        timing: WebAnimationTimingUpdate,
    ) -> Result<WebAnimationInfo> {
        let id = to_element_id(element_id)?;
        self.with_motion_state(Repaint::Layout, move |view, now| {
            view.animate_element(id, &keyframes_json, timing, now)
        })
    }

    /// `getAnimations({ subtree: true })` of an element: the CSS transitions, then the CSS
    /// animations, of the element and the elements below it, each in document order of the
    /// elements, with the element each is of. Throws for an element id that is not valid; an
    /// element that is not in the tree has none.
    #[napi]
    pub fn get_subtree_animations(&self, element_id: f64) -> Result<Vec<ElementWebAnimationInfo>> {
        let id = to_element_id(element_id)?;
        self.with_motion_state(Repaint::None, move |view, now| Ok(view.web_animations_below(Some(id), now)))
    }

    /// `document.getAnimations()` of this renderer's window: as `getSubtreeAnimations` for the
    /// root of the tree.
    #[napi]
    pub fn get_document_animations(&self) -> Result<Vec<ElementWebAnimationInfo>> {
        self.with_motion_state(Repaint::None, move |view, now| Ok(view.web_animations_below(None, now)))
    }

    /// One CSS animation or transition by the id `getAnimations` gave. A run
    /// that finished or was cancelled answers as it ended until
    /// `releaseAnimation` says JS consumed its `webanimationfinish` or
    /// `webanimationcancel` event; after that, and for a transition whose style
    /// moved off its end value, it throws.
    #[napi]
    pub fn get_animation(&self, animation_id: f64) -> Result<WebAnimationInfo> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::None, move |view, now| view.web_animation(id, now))
    }

    /// What `effect.getTiming()` and `effect.getComputedTiming()` read of the run `animationId`,
    /// as of the last frame. Throws for a run native no longer has.
    #[napi]
    pub fn get_animation_effect(&self, animation_id: f64) -> Result<WebAnimationEffectInfo> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::None, move |view, now| view.web_animation_effect(id, now))
    }

    /// `effect.getKeyframes()` of the run `animationId`. Throws for a run native no longer has.
    #[napi]
    pub fn get_animation_keyframes(&self, animation_id: f64) -> Result<Vec<WebAnimationKeyframeInfo>> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::None, move |view, _now| view.web_animation_keyframes(id))
    }

    /// `effect.updateTiming(timing)` of the run `animationId`: what it sets stays set against a
    /// later style. Throws `TypeError: ...` for an easing that does not parse.
    #[napi]
    pub fn update_animation_timing(&self, animation_id: f64, timing: WebAnimationTimingUpdate) -> Result<()> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::WebAnimation(id), move |view, now| view.update_web_animation_timing(id, timing, now))
    }

    /// JS consumed one `webanimationfinish` or `webanimationcancel` event of the
    /// run: native stops answering for what it ended as. Call it for every such
    /// event, whether or not an `Animation` object exists for the run.
    #[napi]
    pub fn release_animation(&self, animation_id: f64) -> Result<()> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::None, move |view, _now| {
            view.release_web_animation(id);
            Ok(())
        })
    }

    /// JS no longer holds an `Animation` for the run: native drops what it kept of a run that was
    /// cancelled, for a command to bring it back. A run that plays is not affected, and a call
    /// for a run native has already dropped is nothing.
    #[napi]
    pub fn forget_animation(&self, animation_id: f64) -> Result<()> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::None, move |view, _now| {
            view.forget_web_animation(id);
            Ok(())
        })
    }

    /// `animation.pause()`: holds the current time at once, and from here the
    /// style's `animation-play-state` no longer decides.
    #[napi]
    pub fn pause_animation(&self, animation_id: f64) -> Result<()> {
        self.command_animation(animation_id, crate::motion::web_animation::Command::Pause)
    }

    /// `animation.play()`: continues from the held time at the next frame, or
    /// from the start (the end when running backwards) if it has finished.
    #[napi]
    pub fn play_animation(&self, animation_id: f64) -> Result<()> {
        self.command_animation(animation_id, crate::motion::web_animation::Command::Play)
    }

    /// `animation.currentTime = milliseconds`.
    #[napi]
    pub fn set_animation_current_time(&self, animation_id: f64, milliseconds: f64) -> Result<()> {
        self.command_animation(
            animation_id,
            crate::motion::web_animation::Command::SetCurrentTime(milliseconds),
        )
    }

    /// `animation.playbackRate = rate`, keeping the current time.
    #[napi]
    pub fn set_animation_playback_rate(&self, animation_id: f64, rate: f64) -> Result<()> {
        self.command_animation(
            animation_id,
            crate::motion::web_animation::Command::SetPlaybackRate(rate),
        )
    }

    /// `animation.cancel()`: the animation is idle, with no current time and out of
    /// `getAnimations()`; `play()` brings it back from the start.
    #[napi]
    pub fn cancel_animation(&self, animation_id: f64) -> Result<()> {
        self.command_animation(animation_id, crate::motion::web_animation::Command::Cancel)
    }

    /// `animation.finish()`. Throws `InvalidStateError: ...` for a rate of 0 and for an animation
    /// that never ends.
    #[napi]
    pub fn finish_animation(&self, animation_id: f64) -> Result<()> {
        self.command_animation(animation_id, crate::motion::web_animation::Command::Finish)
    }

    /// `animation.reverse()`: the rate flips at the next frame. Throws `InvalidStateError: ...`
    /// for an animation that never ends, from its start.
    #[napi]
    pub fn reverse_animation(&self, animation_id: f64) -> Result<()> {
        self.command_animation(animation_id, crate::motion::web_animation::Command::Reverse)
    }

    /// `animation.updatePlaybackRate(rate)`: at the next frame for a running animation, at once
    /// for the others.
    #[napi]
    pub fn update_animation_playback_rate(&self, animation_id: f64, rate: f64) -> Result<()> {
        self.command_animation(
            animation_id,
            crate::motion::web_animation::Command::UpdatePlaybackRate(rate),
        )
    }

    /// `animation.startTime = startTime`, in milliseconds on the timeline of the animations
    /// (`getAnimationTimelineTime`); `null` holds the current time.
    #[napi]
    pub fn set_animation_start_time(&self, animation_id: f64, start_time: Option<f64>) -> Result<()> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::WebAnimation(id), move |view, now| {
            view.set_web_animation_start_time(id, start_time, now)
        })
    }

    /// The time of the timeline of the animations (`animation.timeline.currentTime`): the
    /// instant of the last frame, in milliseconds on the clock of the renderer. The same
    /// number `startTime` and the `timelineTime` of the events are on.
    #[napi]
    pub fn get_animation_timeline_time(&self) -> Result<f64> {
        self.with_motion_state(Repaint::None, move |view, now| Ok(view.web_animation_timeline_time(now)))
    }

    fn command_animation(
        &self,
        animation_id: f64,
        command: crate::motion::web_animation::Command,
    ) -> Result<()> {
        let id = to_element_id(animation_id)?;
        self.with_motion_state(Repaint::WebAnimation(id), move |view, now| view.command_web_animation(id, command, now))
    }

    // ── Selection API ────────────────────────────────────────────────

    /// The current text selection joined in document order, or null.
    #[napi]
    pub fn get_selected_text(&self) -> Option<String> {
        self.selection.lock().selected_text()
    }

    /// Drop the current selection and request a repaint.
    #[napi]
    pub fn clear_selection(&self) -> Result<()> {
        self.selection.lock().clear();
        self.request_invalidate()
    }

    // ── Scroll API ───────────────────────────────────────────────────
    // GpuixView syncs scroll handles and virtual list states to thread-local maps.

    /// Scroll an element to a DOM scroll position: `left` and `top` are `scrollLeft` and
    /// `scrollTop`, zero or more, so scrolling down is a larger `top`. An axis left out stays where
    /// it is.
    ///
    /// `behavior` is `"instant"`, `"smooth"` or `"auto"` (the default), which follows the
    /// element's `scrollBehavior` style. A smooth scroll animates over the next frames.
    #[napi]
    pub fn scroll_to(
        &self,
        element_id: f64,
        left: Option<f64>,
        top: Option<f64>,
        behavior: Option<String>,
    ) -> Result<()> {
        let id = to_element_id(element_id)?;
        let behavior =
            crate::scroll::Behavior::parse(behavior.as_deref()).map_err(Error::from_reason)?;
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            // Nothing is laid out for most writes (see `scroll_write`): a write the layout is behind
            // is clamped by the layout that comes next, and a read after it lays out first.
            if scroll_write_lays_out_first(window.window_handle().window_id(), crate::scroll_write::metrics_current(window), id, top, behavior) {
                { crate::renderer::settle_pending_layout(window, cx); window.draw_if_scroll_metrics_dirty(cx) };
            }
            let was_current = crate::scroll_write::metrics_current(window);
            if scroll_element_to(window.window_handle().window_id(), was_current, id, left, top, behavior) {
                let view = crate::events::sync_dispatch::root_view(window).map_err(Error::from_reason)?;
                crate::scroll_write::finish_write(window, cx, view.entity_id(), id);
            }
            Ok(())
        })?;

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::ScrollTo {
            id,
            left,
            top,
            behavior,
        });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Scroll a child into view by its index in the children list.
    ///
    /// For a `<virtual-list>` the scroll is queued and applied on the next
    /// render, after that frame's child splice, so indices computed against a
    /// just-committed child list are never shifted twice. `offsetInItem` is in
    /// pixels and may be negative, which anchors the viewport top above the
    /// item and resolves against measured heights at layout time.
    #[napi]
    pub fn scroll_to_item(
        &self,
        element_id: f64,
        index: f64,
        offset_in_item: Option<f64>,
    ) -> Result<()> {
        let id = to_element_id(element_id)?;
        let index = index as usize;
        let offset = offset_in_item.unwrap_or(0.0) as f32;
        #[cfg(target_os = "macos")]
        {
            let window = self.window_handle()?.window_id();
            if !VIRTUAL_LIST_STATES.with(|cell| {
                if !cell.borrow().contains(window, id) {
                    return false;
                }
                queue_virtual_list_scroll(window, id, index, offset);
                true
            }) {
                SCROLL_HANDLES.with(|cell| {
                    let handles = cell.borrow();
                    if let Some(handle) = handles.get(window, id) {
                        handle.scroll_to_item(index);
                    }
                });
            }
            return self.invalidate_window(Dirty::Layout);
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::ScrollToItem { id, index, offset });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = offset;
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    /// The logical scroll anchor of a `<virtual-list>`:
    /// `[itemIndex, offsetInItemPx, viewportHeightPx]`, or null for anything
    /// else. `itemIndex == item count` is gpui's at-end sentinel.
    ///
    /// Unlike `getScrollOffset` this is exact even while row heights are still
    /// estimates, because it is the anchor gpui itself scrolls by.
    #[napi]
    pub fn get_list_scroll_top(&self, element_id: f64) -> Result<Option<Vec<f64>>> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return Ok(self.window_id().and_then(|window| {
            VIRTUAL_LIST_STATES.with(|cell| {
                cell.borrow().get(window, id).map(|state| {
                    let top = state.logical_scroll_top();
                    vec![
                        top.item_ix as f64,
                        f64::from(f32::from(top.offset_in_item)),
                        f64::from(f32::from(state.viewport_bounds().size.height)),
                    ]
                })
            })
        }));

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetListScrollTop { id, response })?;
            return Ok(
                recv_ui_response(receiver, "the GPUI list scroll query")?.map(|top| top.to_vec())
            );
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The DOM scroll position of a scrollable element, `[scrollLeft, scrollTop]` (zero or
    /// more), or null if it is not a scroll container or a `<virtual-list>`.
    #[napi]
    pub fn get_scroll_offset(&self, element_id: f64) -> Result<Option<Vec<f64>>> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        {
            let Some(window) = self.window_id() else {
                return Ok(None);
            };
            if crate::scroll_write::has_pending_container(window, id) {
                self.update_window_without_view(|window, cx| {
                    { crate::renderer::settle_pending_layout(window, cx); window.draw_if_scroll_metrics_dirty(cx) };
                })?;
            }
            return Ok(scroll_element_position(window, id).map(|position| position.to_vec()));
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetScrollOffset { id, response })?;
            return Ok(
                recv_ui_response(receiver, "the GPUI scroll query")?.map(|[x, y]| vec![x, y])
            );
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The DOM's `scrollIntoView`: scrolls every scrollable ancestor so the element sits where
    /// `block` (default `"start"`) and `inline` (default `"nearest"`) ask. Each is `"start"`,
    /// `"center"`, `"end"` or `"nearest"`. `behavior` is as for `scrollTo`.
    #[napi]
    pub fn scroll_into_view(
        &self,
        element_id: f64,
        block: Option<String>,
        inline: Option<String>,
        behavior: Option<String>,
    ) -> Result<()> {
        let id = to_element_id(element_id)?;
        let options =
            crate::scroll::IntoView::parse(block.as_deref(), inline.as_deref(), behavior.as_deref())
                .map_err(Error::from_reason)?;
        #[cfg(target_os = "macos")]
        {
            // Before `update_window_or_defer`, which leases the view the draw needs.
            self.draw_pending_changes()?;
            self.update_window_or_defer(move |view, window, cx| {
                if view.scroll_element_into_view(window, id, options) {
                    cx.notify();
                    window.refresh();
                }
            })?;
            return Ok(());
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.send_ui_command(UiCommand::ScrollIntoView { id, options });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The default action of a scrolling key (`"up"`, `"down"`, `"left"`, `"right"`,
    /// `"pageup"`, `"pagedown"`, `"home"`, `"end"`, `"space"`): scrolls the innermost scrollable
    /// ancestor of the focused element, or the scroller under the pointer if nothing is focused.
    /// A focused text input or control keeps its keys.
    ///
    /// It reports nothing: called while the root view is being updated, it runs once that update
    /// has returned, and whether anything scrolled is not known yet at that point.
    #[napi]
    pub fn scroll_by_key(&self, key: String, shift: bool) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.update_window_or_defer(move |view, window, cx| {
            if view.scroll_by_key(&key, shift, window) {
                cx.notify();
                window.refresh();
            }
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::ScrollByKey { key, shift, response })?;
            recv_ui_response(receiver, "the scroll key command")?;
            return Ok(());
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The DOM scroll geometry of an element:
    /// `[scrollLeft, scrollTop, scrollWidth, scrollHeight, clientWidth, clientHeight]`, or null
    /// if it has not been painted.
    #[napi]
    pub fn get_scroll_metrics(&self, element_id: f64) -> Result<Option<Vec<f64>>> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        {
            if !*self.initialized.lock().unwrap() {
                return Ok(None);
            }
            return self.update_window_without_view(|window, cx| {
                read_after_layout(
                    &self.tree,
                    id,
                    window,
                    cx,
                    SkippedContent::Force,
                    gpui::Window::draw_if_scroll_metrics_dirty,
                    |window| scroll_metrics(window, id).map(|metrics| metrics.to_vec()),
                )
            })?;
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetScrollMetrics { id, response })?;
            return Ok(recv_ui_response(receiver, "the GPUI scroll query")?.map(|m| m.to_vec()));
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The values `getComputedStyle` reads of an element, as `[name, value, name, value, ...]`, or
    /// null while the element is not in the document. `pseudo_element` (`"before"` or `"after"`)
    /// asks for that box of the element. Laid out as `getBoundingClientRect` is, never stale.
    #[napi]
    pub fn get_computed_style(&self, element_id: f64, pseudo_element: Option<String>) -> Result<Option<Vec<String>>> {
        let id = to_element_id(element_id)?;
        let pseudo_element = crate::css::computed_style::pseudo_of(pseudo_element)?;
        #[cfg(target_os = "macos")]
        {
            if !*self.initialized.lock().unwrap() {
                return Ok(None);
            }
            return self.update_window_without_view(|window, cx| {
                crate::css::computed_style::read_in_window(&self.tree, id, pseudo_element, window, cx)
            })?;
        }

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The event types `window` or `document` listens for. Replaces the set.
    #[napi]
    pub fn set_window_event_listeners(&self, types: Vec<String>) {
        self.pointer_requests.set_window_events(types);
    }

    /// `requestAnimationFrame`: asks the window for its next frame's steps, which send JS the
    /// `animationframe` event that runs the callbacks (see `frame_steps`). True when the window
    /// took the request; false while it is not open, in which case JS asks again once it is.
    #[napi]
    pub fn request_animation_frame(&self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        {
            if !*self.initialized.lock().unwrap() {
                return Ok(false);
            }
            self.update_window_or_defer(|view, window, _cx| view.request_animation_frame(window))?;
            return Ok(true);
        }

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("requestAnimationFrame needs macOS"))
    }

    /// Capture the mouse for `element_id`. The request is recorded before this
    /// returns, so `hasPointerCapture` answers true and the next pointer input
    /// is already aimed at the element; that input fires `gotpointercapture`
    /// before its own events, as the DOM does. Ignored while no button is down.
    #[napi]
    pub fn set_pointer_capture(&self, element_id: f64, pointer_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        let tree = self.tree.lock().unwrap();
        self.pointer_requests
            .set(&tree, id, pointer_id)
            .map_err(Error::from_reason)
    }

    /// End `element_id`'s capture, if it holds one: recorded now, and the next
    /// pointer input fires `lostpointercapture`.
    #[napi]
    pub fn release_pointer_capture(&self, element_id: f64, pointer_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        self.pointer_requests
            .release(id, pointer_id)
            .map_err(Error::from_reason)
    }

    /// Whether `element_id` holds, or has been asked to hold, the mouse capture.
    #[napi]
    pub fn has_pointer_capture(&self, element_id: f64, pointer_id: f64) -> Result<bool> {
        let id = to_element_id(element_id)?;
        let tree = self.tree.lock().unwrap();
        self.pointer_requests
            .has(&tree, id, pointer_id)
            .map_err(Error::from_reason)
    }

    /// End the element drag in progress, without a `dragend`: JS calls it when
    /// `dragstart` was cancelled. Recorded now and read first by the next
    /// pointer input, before it builds an event; the moves delivered since
    /// `dragstart` were already queued, and JS drops them.
    #[napi]
    pub fn cancel_drag(&self) {
        self.pointer_requests.cancel_drag();
    }

    /// Lock the pointer to `element_id`: the cursor hides and stops, and
    /// movement is reported as `movementX`/`movementY`. On macOS the lock is
    /// taken before this returns, from a handler too, and it fires
    /// `pointerlockchange` or, when the element is not connected or the platform
    /// refuses, `pointerlockerror`. Elsewhere the next frame applies it.
    #[napi]
    pub fn request_pointer_lock(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        self.pointer_requests.request_lock(id);
        self.settle_pointer_lock()
    }

    /// Release the pointer lock, if held. Applied like `requestPointerLock`.
    #[napi]
    pub fn exit_pointer_lock(&self) -> Result<()> {
        self.pointer_requests.exit_lock();
        self.settle_pointer_lock()
    }

    /// The element that holds the pointer lock, or null. On macOS it is the
    /// element right after `requestPointerLock`.
    #[napi]
    pub fn pointer_lock_element(&self) -> Option<f64> {
        self.pointer_requests.locked_element().map(|id| id as f64)
    }

    /// Deliver the click an activation that is not a pointer press makes on
    /// `element_id`, such as Enter on a button: a `click` with `detail` 0 that
    /// bubbles along the element's path, followed by the activation behaviour
    /// a label has. A disabled form control gets none, like
    /// `HTMLElement.click()`.
    #[napi]
    pub fn click_element(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::events::activation::click_element(id, window, cx)
        })?
        .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::ClickElement { id, response })?;
            return recv_ui_response(receiver, "the click")?.map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Run the activation behaviour of the element `element_id` (a label focuses its control, a
    /// submit button submits its form) for a `click` an app dispatched at it with `dispatchEvent`,
    /// which JS has delivered already and no listener cancelled. Delivers no click of its own.
    /// A disabled form control has none.
    #[napi]
    pub fn activate_element(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::events::activation::activate_element(id, window, cx)
        })?
        .map_err(Error::from_reason);

        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            Err(Error::from_reason("activateElement is only implemented on macOS"))
        }
    }

    /// Paint packed pixels onto an `<img>` host node. `format` is `"rgba"`
    /// (default) or `"bgra"`; BGRA skips the per-pixel swizzle.
    #[napi]
    pub fn set_image_pixels(
        &self,
        element_id: f64,
        width: f64,
        height: f64,
        pixels: Buffer,
        format: Option<String>,
    ) -> Result<()> {
        let id = to_element_id(element_id)?;
        let width = dimension_u32(width, "width")?;
        let height = dimension_u32(height, "height")?;
        let format = crate::custom_elements::img::PixelFormat::parse(format.as_deref())
            .map_err(Error::from_reason)?;
        let bytes = pixels.to_vec();
        #[cfg(target_os = "macos")]
        {
            return self.update_window(move |view, window, cx| {
                view.set_image_pixels(id, width, height, bytes, format, window, cx)
            })?
            .map_err(Error::from_reason);
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::SetImagePixels {
                id,
                width,
                height,
                bytes,
                format,
                response,
            })?;
            return recv_ui_response(receiver, "the image pixel upload")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Decode PNG, JPEG, WebP, GIF, SVG, BMP, TIFF, ICO, or Netpbm bytes onto
    /// an `<img>` host node. Prefer `setImagePixels` for live waveforms.
    #[napi]
    pub fn set_image(&self, element_id: f64, bytes: Buffer) -> Result<()> {
        let id = to_element_id(element_id)?;
        let bytes = bytes.to_vec();
        #[cfg(target_os = "macos")]
        {
            return self.update_window(move |view, window, cx| {
                view.set_encoded_image(id, bytes, window, cx)
            })?
            .map_err(Error::from_reason);
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::SetImage {
                id,
                bytes,
                response,
            })?;
            return recv_ui_response(receiver, "the encoded image upload")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Encoded bytes for the `blob:` URL a `url()` background image names. The
    /// JS layer fetches the blob, because a blob URL only exists in its process.
    #[napi]
    pub fn set_style_image(&self, url: String, bytes: Buffer) -> Result<()> {
        let bytes = bytes.to_vec();
        #[cfg(target_os = "macos")]
        {
            return self.update_window(move |_, window, cx| {
                crate::background_images::deliver_to_view(&url, bytes, window, cx)
            })?
            .map_err(Error::from_reason);
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (url, bytes);
            Err(Error::from_reason("setStyleImage is only implemented on macOS"))
        }
    }

    /// The JS layer could not read the `blob:` URL a `url()` background names.
    #[napi]
    pub fn fail_style_image(&self, url: String, message: String) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            return self.update_window(move |_, window, cx| {
                crate::background_images::fail_in_view(&url, message, window, cx)
            })?
            .map_err(Error::from_reason);
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (url, message);
            Err(Error::from_reason("failStyleImage is only implemented on macOS"))
        }
    }

    /// `select()` on an `<input>` or `<textarea>`: select all of its text.
    #[napi]
    pub fn select_text(&self, element_id: f64) -> Result<()> {
        self.apply_text_selection(
            to_element_id(element_id)?,
            crate::custom_elements::text_selection::SelectionRequest::select_all(),
        )
    }

    /// `setSelectionRange(start, end, direction)` on an `<input>` or
    /// `<textarea>`. Offsets are UTF-16 code units; `direction` is
    /// `"forward"`, `"backward"` or `"none"`.
    #[napi]
    pub fn set_selection_range(
        &self,
        element_id: f64,
        start: f64,
        end: f64,
        direction: Option<String>,
    ) -> Result<()> {
        self.apply_text_selection(
            to_element_id(element_id)?,
            crate::custom_elements::text_selection::SelectionRequest::from_dom(
                start,
                end,
                direction.as_deref(),
            ),
        )
    }

    /// `selectionStart`, `selectionEnd` and `selectionDirection` of an
    /// `<input>` or `<textarea>`.
    #[napi]
    pub fn get_text_selection(
        &self,
        element_id: f64,
    ) -> Result<crate::custom_elements::text_selection::TextSelection> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, cx| view.text_selection(id, cx))?
            .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetTextSelection { id, response })?;
            return recv_ui_response(receiver, "the text selection query")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The text of an `<input>` or `<textarea>`, which is its `value`. A separate read from
    /// `getTextSelection` so that reading a selection does not copy the text.
    #[napi]
    pub fn get_text_value(&self, element_id: f64) -> Result<String> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, cx| view.text_control_value(id, cx))?
            .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::GetTextValue { id, response })?;
            return recv_ui_response(receiver, "the text value query")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// `checked`, `defaultChecked`, `indeterminate` and `value` of an `<input>`: its state in the
    /// tree, which a click or a prop write changes (`custom_elements::input_choice`).
    #[napi]
    pub fn get_input_choice(&self, element_id: f64) -> Result<crate::custom_elements::input_choice::InputChoiceState> {
        let id = to_element_id(element_id)?;
        crate::custom_elements::input_choice::read(&self.tree.lock().unwrap(), id).map_err(Error::from_reason)
    }

    /// The toggle of the checkbox or radio that a click an app dispatches at `element_id` is about
    /// to activate, which has to be made before the click's listeners run so that they see the new
    /// state. JS calls it before delivering the click; `cancelActivation` or `activateElement`
    /// follows. Does nothing for another element, a disabled control or one that is inert.
    #[napi]
    pub fn pre_activate_element(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::events::activation::pre_activate_element(id, window, cx)
        })?
        .map_err(Error::from_reason);

        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            Err(Error::from_reason("preActivateElement is only implemented on macOS"))
        }
    }

    /// A click an app dispatched at `element_id` was canceled: the checkbox or radio that
    /// `preActivateElement` toggled is put back.
    #[napi]
    pub fn cancel_activation(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::events::activation::cancel_element(id, window, cx)
        })?
        .map_err(Error::from_reason);

        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            Err(Error::from_reason("cancelActivation is only implemented on macOS"))
        }
    }

    /// `input.checked = flag`, and `defaultChecked` and `indeterminate`, the writes of code: the
    /// state of the `<input>` changes and no prop does, so the framework's committed props stay what
    /// `restoreControlledState` goes back to. `name` is one of those three.
    #[napi]
    pub fn write_input_flag(&self, element_id: f64, name: String, value: bool) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        {
            let tree = self.tree.clone();
            return self.update_window_without_view(move |window, cx| {
                crate::events::input_state::write_flag(&tree, id, &name, value, window, cx)
            })?
            .map_err(Error::from_reason);
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (id, name, value);
            Err(Error::from_reason("writeInputFlag is only implemented on macOS"))
        }
    }

    /// `input.value = text` on a range (and so `valueAsNumber`, `stepUp` and `stepDown`): native
    /// sanitizes the value, and no prop changes.
    #[napi]
    pub fn write_range_value(&self, element_id: f64, value: String) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        {
            let tree = self.tree.clone();
            return self.update_window_without_view(move |window, cx| {
                crate::events::input_state::write_range_value(&tree, id, &value, window, cx)
            })?
            .map_err(Error::from_reason);
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (id, value);
            Err(Error::from_reason("writeRangeValue is only implemented on macOS"))
        }
    }

    /// React DOM's `restoreControlledState` for `element_id`: a checkbox or radio (and the radios of
    /// its group) with a `checked` prop and a range with a `value` prop show the prop. Native never
    /// does this on its own: the React adapter calls it after an event's handlers ran.
    #[napi]
    pub fn restore_controlled_state(&self, element_id: f64) -> Result<()> {
        let id = to_element_id(element_id)?;
        #[cfg(target_os = "macos")]
        {
            let tree = self.tree.clone();
            return self.update_window_without_view(move |window, cx| {
                crate::events::input_state::restore_controlled(&tree, id, window, cx)
            })?
            .map_err(Error::from_reason);
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            Err(Error::from_reason("restoreControlledState is only implemented on macOS"))
        }
    }

    /// `form.requestSubmit(submitter)`: validate the form's controls, then emit `submit`.
    /// The events are delivered before this returns. A `submitter` that is not a submit button
    /// refuses with `TypeError: ...`, and one of another form with `NotFoundError: ...`.
    #[napi]
    pub fn request_submit(&self, element_id: f64, submitter_id: Option<f64>) -> Result<()> {
        let id = to_element_id(element_id)?;
        let submitter = submitter_id.map(to_element_id).transpose()?;
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::forms::request_submit(window, cx, id, submitter)
        })?
        .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::RequestSubmit { id, submitter, response })?;
            return recv_ui_response(receiver, "the form submission")?.map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Opens an `http:`, `https:`, `mailto:` or `tel:` URL with the system's default handler. Any other
    /// scheme is an error.
    #[napi]
    pub fn open_url(&self, url: String) -> Result<()> {
        #[cfg(target_os = "macos")]
        // Only the App is needed, so it does not lease the root view: a link handler can run inside a sync input handler.
        return self.update_window_without_view(move |_window, cx| crate::open_url::open(cx, &url))?
            .map_err(Error::from_reason);

        #[cfg(not(target_os = "macos"))]
        {
            let _ = url;
            Err(Error::from_reason("Opening a link in the system's handler is only implemented on macOS"))
        }
    }

    /// Make the fonts in a TrueType or OpenType file (or a collection) usable by
    /// `fontFamily`, under the family names the file declares. Call it before
    /// the text that names the family is first laid out: a family that did not
    /// exist then has already fallen back to another font.
    #[napi]
    pub fn register_font(&self, data: Buffer) -> Result<()> {
        let bytes = data.to_vec();
        #[cfg(target_os = "macos")]
        {
            return self.update_window(move |view, window, cx| view.register_font(bytes, window, cx))?
                .map_err(Error::from_reason);
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::RegisterFont { bytes, response })?;
            return recv_ui_response(receiver, "the font registration")?
                .map_err(Error::from_reason);
        }

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    #[napi]
    pub fn get_automation_tree(&self) -> Result<String> {
        self.request_invalidate()?;
        let bounds = self.automation_bounds()?;
        let tree = self.tree.lock().unwrap();
        let json = tree.to_automation_json(&bounds);
        serde_json::to_string(&json)
            .map_err(|e| Error::from_reason(format!("JSON serialization failed: {}", e)))
    }

    #[napi]
    pub fn get_element_bounds(&self, id: f64) -> Result<Option<ElementBounds>> {
        let id = to_element_id(id)?;
        Ok(self.element_bounds(id, SkippedContent::Force)?.map(ElementBounds::from_painted))
    }

    /// The box of an element for the first report of an observer: laid out as `getElementBounds`
    /// does, but the content of a skipped ancestor is not, and an element inside it has no box
    /// (null), as Chrome's observers see it.
    #[napi]
    pub fn probe_element_bounds(&self, id: f64) -> Result<Option<ElementBounds>> {
        let id = to_element_id(id)?;
        Ok(self.element_bounds(id, SkippedContent::Leave)?.map(ElementBounds::from_painted))
    }

    /// The elements whose last painted box holds the window point `(x, y)`,
    /// topmost first, like the DOM's `elementsFromPoint`. An element that did
    /// not paint is never listed, `overflow: hidden | scroll` clips what lies
    /// outside it, and `pointer-events: none` is skipped.
    #[napi]
    pub fn get_elements_at(&self, x: f64, y: f64) -> Result<Vec<f64>> {
        Ok(self
            .elements_at(x, y)?
            .into_iter()
            .map(|id| id as f64)
            .collect())
    }

    #[napi]
    pub fn get_all_text(&self) -> Vec<String> {
        let tree = self.tree.lock().unwrap();
        let mut texts = Vec::new();
        if let Some(root_id) = tree.root_id {
            collect_text(root_id, &tree, &mut texts);
        }
        texts
    }

    #[napi]
    pub fn get_painted_text(&self) -> Result<Vec<String>> {
        #[cfg(target_os = "macos")]
        {
            return Ok(self
                .paint_pending_changes()?
                .map(crate::text::painted_text)
                .unwrap_or_default());
        }

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// Every highlight wash painted in the last frame, in paint order.
    ///
    /// A quad is invisible to `getPaintedText()`, so this is the only way to
    /// assert on `highlight` without a screenshot.
    #[napi]
    pub fn get_painted_highlights(&self) -> Result<Vec<crate::element_tree::HighlightMatch>> {
        #[cfg(target_os = "macos")]
        {
            return Ok(self
                .paint_pending_changes()?
                .map(crate::text::painted_highlights)
                .unwrap_or_default()
                .into_iter()
                .map(Into::into)
                .collect());
        }

        #[cfg(not(target_os = "macos"))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    /// The rects of the text between two DOM positions: the content area of the font for each line
    /// the range covers, in window coordinates, or none when the text did not paint. Both ends are
    /// `#text` nodes of one paragraph.
    #[napi]
    pub fn get_text_range_rects(
        &self,
        start_node_id: f64,
        start_offset: f64,
        end_node_id: f64,
        end_offset: f64,
    ) -> Result<Vec<crate::editing::geometry::TextRect>> {
        self.read_painted_dom(|reads| reads.text_range_rects(start_node_id, start_offset, end_node_id, end_offset))
            .map(Option::unwrap_or_default)
    }

    /// The DOM position at a window point, in the text under it or nearest to it, or null.
    #[napi]
    pub fn caret_position_from_point(&self, x: f64, y: f64) -> Result<Option<crate::editing::geometry::CaretPoint>> {
        self.read_painted_dom(|reads| reads.caret_position_from_point(x, y)).map(Option::flatten)
    }

    /// A DOM position moved along the lines of the painted text (`lineUp`, `lineDown`, `lineStart`,
    /// `lineEnd`), keeping `goalX` for a move up or down; null where there is no line to go to.
    #[napi]
    pub fn move_caret_visually(
        &self,
        node_id: f64,
        offset: f64,
        op: String,
        goal_x: Option<f64>,
    ) -> Result<Option<crate::editing::geometry::CaretPoint>> {
        self.read_painted_dom(|reads| reads.move_caret_visually(node_id, offset, &op, goal_x)).map(Option::flatten)
    }

    /// Press space-separated keys in Playwright's `keyboard.press` grammar
    /// (`"Enter"`, `"Shift+Tab"`, `"Meta+a"`, `"a"`, `"Space"`) through the
    /// focused element's input pipeline, each as a keydown then a keyup.
    #[napi]
    pub fn simulate_keystrokes(&self, keystrokes: String) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            // An update per event, as AppKit sends them: what a keydown defers (the editor's `input`)
            // is delivered before the keyup, not after the whole sequence.
            for step in crate::automation::keystroke_steps(&keystrokes).map_err(Error::from_reason)? {
                self.update_window_without_view(move |window, cx| step.dispatch(window, cx))?;
            }
            return Ok(());
        }

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_key_input(KeyInput::Keystrokes(
            crate::automation::keystroke_steps(&keystrokes).map_err(Error::from_reason)?,
        ));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = keystrokes;
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    /// One keydown (one press in the `simulate_keystrokes` grammar), no keyup.
    #[napi]
    pub fn simulate_key_down(&self, keystroke: String, is_held: Option<bool>) -> Result<()> {
        let is_held = is_held.unwrap_or(false);

        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::automation::dispatch_key_down(window, cx, &keystroke, is_held)
        })?
        .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_key_input(KeyInput::Down { keystroke, is_held });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (keystroke, is_held);
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    /// One keyup (one press in the `simulate_keystrokes` grammar).
    #[napi]
    pub fn simulate_key_up(&self, keystroke: String) -> Result<()> {
        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::automation::dispatch_key_up(window, cx, &keystroke)
        })?
        .map_err(Error::from_reason);

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_key_input(KeyInput::Up(keystroke));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = keystroke;
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    /// `modifiers` is hyphenated: "cmd", "cmd-shift", "alt".
    #[napi]
    pub fn simulate_click(
        &self,
        x: f64,
        y: f64,
        button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<()> {
        let button = button.unwrap_or(0);
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());

        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::automation::dispatch_click(window, cx, x, y, button, modifiers);
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_mouse_input(MouseInput::Click {
            x,
            y,
            button,
            modifiers,
        });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (x, y, button);
            Err(Error::from_reason(
                "The production GPUIX renderer does not support this operating system",
            ))
        }
    }

    #[napi]
    pub fn simulate_mouse_down(
        &self,
        x: f64,
        y: f64,
        button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<()> {
        let button = button.unwrap_or(0);
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());

        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::automation::dispatch_mouse_down(window, cx, x, y, button, modifiers);
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_mouse_input(MouseInput::Down {
            x,
            y,
            button,
            modifiers,
        });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (x, y, button);
            Err(Error::from_reason(
                "The production GPUIX renderer does not support this operating system",
            ))
        }
    }

    #[napi]
    pub fn simulate_mouse_up(
        &self,
        x: f64,
        y: f64,
        button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<()> {
        let button = button.unwrap_or(0);
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());

        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::automation::dispatch_mouse_up(window, cx, x, y, button, modifiers);
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_mouse_input(MouseInput::Up {
            x,
            y,
            button,
            modifiers,
        });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (x, y, button);
            Err(Error::from_reason(
                "The production GPUIX renderer does not support this operating system",
            ))
        }
    }

    #[napi]
    pub fn simulate_mouse_move(
        &self,
        x: f64,
        y: f64,
        pressed_button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<()> {
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());

        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::automation::dispatch_mouse_move(window, cx, x, y, pressed_button, modifiers);
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_mouse_input(MouseInput::Move {
            x,
            y,
            pressed_button,
            modifiers,
        });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (x, y, pressed_button);
            Err(Error::from_reason(
                "The production GPUIX renderer does not support this operating system",
            ))
        }
    }

    /// Dispatch a wheel event through the same GPUI hit test the trackpad uses.
    /// Deltas are pixels with the DOM's sign, like `WheelEvent.deltaY`: positive
    /// `delta_y` scrolls down, positive `delta_x` scrolls right, matching
    /// `TestGpuixRenderer::simulate_scroll_wheel`.
    ///
    /// `phase` is `"started"` (the default, a gesture of its own), `"moved"`,
    /// `"ended"` or `"cancelled"`. The scroller that took a gesture's first delta
    /// keeps the rest of it, so continue one with `"moved"`.
    #[napi]
    pub fn simulate_scroll_wheel(
        &self,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        modifiers: Option<String>,
        phase: Option<String>,
    ) -> Result<()> {
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());
        let phase = crate::scroll::parse_touch_phase(phase.as_deref()).map_err(Error::from_reason)?;

        #[cfg(target_os = "macos")]
        return self.update_window_without_view(move |window, cx| {
            crate::automation::dispatch_scroll_wheel(
                window, cx, x, y, delta_x, delta_y, modifiers, phase,
            );
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.dispatch_mouse_input(MouseInput::Wheel {
            x,
            y,
            delta_x,
            delta_y,
            modifiers,
            phase,
        });

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = (x, y, delta_x, delta_y, modifiers, phase);
            Err(Error::from_reason(
                "The production GPUIX renderer does not support this operating system",
            ))
        }
    }

    #[napi]
    pub fn clock_pause(&self) -> Result<f64> {
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, cx| {
            let now_ms = view.clock.pause();
            cx.notify();
            now_ms
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.control_clock(ClockControl::Pause);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    #[napi]
    pub fn clock_set(&self, now_ms: f64) -> Result<f64> {
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, cx| {
            let now_ms = view.clock.set_ms(now_ms);
            cx.notify();
            now_ms
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.control_clock(ClockControl::Set(now_ms));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = now_ms;
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    #[napi]
    pub fn clock_fast_forward(&self, delta_ms: f64) -> Result<f64> {
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, cx| {
            let now_ms = view.clock.fast_forward_ms(delta_ms);
            cx.notify();
            now_ms
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.control_clock(ClockControl::FastForward(delta_ms));

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            let _ = delta_ms;
            Err(Error::from_reason("Unsupported operating system"))
        }
    }

    #[napi]
    pub fn clock_resume(&self) -> Result<f64> {
        #[cfg(target_os = "macos")]
        return self.update_window(move |view, _window, cx| {
            let now_ms = view.clock.resume();
            cx.notify();
            now_ms
        });

        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        return self.control_clock(ClockControl::Resume);

        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        Err(Error::from_reason("Unsupported operating system"))
    }

    #[napi]
    pub fn capture_screenshot(&self, path: String) -> Result<()> {
        #[cfg(all(target_os = "macos", feature = "test-support"))]
        {
            let image = self.update_window(move |_view, window, cx| {
                cx.notify();
                window.refresh();
                window.render_to_image()
            })?
            .map_err(|e| Error::from_reason(format!("Screenshot capture failed: {}", e)))?;
            image
                .save(&path)
                .map_err(|e| Error::from_reason(format!("Failed to save screenshot: {}", e)))?;
            Ok(())
        }

        #[cfg(all(target_os = "windows", feature = "test-support"))]
        {
            let (response, receiver) = sync_channel(1);
            self.send_ui_command(UiCommand::CaptureScreenshot { path, response })?;
            return recv_ui_response(receiver, "screenshot capture")?.map_err(Error::from_reason);
        }

        #[cfg(not(all(
            feature = "test-support",
            any(target_os = "macos", target_os = "windows")
        )))]
        {
            let _ = path;
            Err(Error::from_reason(
                "captureScreenshot needs a test-support build on macOS or Windows",
            ))
        }
    }
}

#[cfg(all(feature = "test-support", not(all(target_arch = "wasm32", target_os = "unknown"))))]
#[napi]
impl GpuixRenderer {
    /// Calls the registered frame wake closure from a Rust thread every `intervalMs`, the
    /// function the display link calls, so a hidden window gets deterministic wakes.
    /// `null` stops it; clearing the wake callback stops it too.
    #[napi]
    pub fn simulate_frame_wakes(&self, interval_ms: Option<f64>) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            self.frame_wake.stop_simulator();
            let Some(interval_ms) = interval_ms else {
                return Ok(());
            };
            if !(interval_ms > 0.0) {
                return Err(Error::from_reason("intervalMs must be greater than 0"));
            }
            let simulator = WakeSimulator::start(
                Duration::from_secs_f64(interval_ms / 1000.0),
                self.frame_wake.hook.clone(),
            );
            *self.frame_wake.simulator.lock().unwrap() = Some(simulator);
            Ok(())
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = interval_ms;
            Err(Error::from_reason("simulateFrameWakes needs macOS"))
        }
    }

    /// Posts a real NSEvent for this window from `com.apple.NSEventThread`, the thread AppKit
    /// receives WindowServer input on, so an idle app's wake path is exercised the way input
    /// reaches it. `kind` is `"keyDown"` (the key `a`), `"mouseMove"`, `"click"` (a left mouse
    /// down, then up) or `"scroll"` (3 lines down); the last three need `x` and `y`, in logical
    /// pixels from the window's top left. The events go to `NSApplication`'s own queue: nothing
    /// is posted to the OS, and the window is not made key.
    #[napi]
    pub fn post_native_event(&self, kind: String, x: Option<f64>, y: Option<f64>) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};

            let kind = crate::native_event::Kind::parse(&kind, x, y)?;
            let ns_view = self.update_window_without_view(|window, _cx| {
                let handle = HasWindowHandle::window_handle(window)
                    .map_err(|error| Error::from_reason(error.to_string()))?;
                match handle.as_raw() {
                    RawWindowHandle::AppKit(appkit) => Ok(appkit.ns_view.as_ptr() as usize),
                    other => Err(Error::from_reason(format!(
                        "The window is not an AppKit window: {other:?}"
                    ))),
                }
            })??;
            // SAFETY: the view is the live content view of this renderer's window, and napi
            // calls run on the main thread.
            unsafe { crate::native_event::post(ns_view as *mut objc::runtime::Object, kind) };
            Ok(())
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (kind, x, y);
            Err(Error::from_reason("postNativeEvent needs macOS"))
        }
    }

    /// Makes every `tick()` sleep `ms` inside its native call, a forced-slow frame. 0 turns it off.
    #[napi]
    pub fn set_tick_delay(&self, ms: u32) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            self.frame_wake
                .tick_delay_ms
                .store(ms, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = ms;
            Err(Error::from_reason("setTickDelay needs macOS"))
        }
    }
}

fn collect_text(id: u64, tree: &RetainedTree, texts: &mut Vec<String>) {
    if let Some(element) = tree.elements.get(&id) {
        if let Some(ref content) = element.content {
            texts.push(content.clone());
        }
        for &child_id in &element.children {
            collect_text(child_id, tree, texts);
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn start_web_app(
    tree: Arc<Mutex<RetainedTree>>,
    selection: SharedSelection,
    pointer_requests: crate::events::state::PointerRequests,
    event_callback: EventCallback,
) -> Result<(), wasm_bindgen::JsValue> {
    if WEB_APP.with(|stored| stored.borrow().is_some()) {
        return Err(wasm_bindgen::JsValue::from_str(
            "GPUIX web is already running",
        ));
    }
    gpui_platform::web_init();
    let app = gpui_platform::single_threaded_web().run_embedded(move |cx| {
        crate::custom_elements::input::init(cx);
        let window = cx.open_window(Default::default(), |window, cx| {
            if let Some(mode) = PENDING_DEBUG_OVERLAY.with(|pending| pending.borrow_mut().take()) {
                window.set_debug_frame_overlay_mode(mode);
            }
            cx.new(|cx| {
                let mut view = GpuixView::new(
                    tree,
                    Some(event_callback),
                    "GPUIX Web".to_string(),
                    selection,
                    pointer_requests,
                );
                view.observe_appearance(window, cx);
                crate::events::enable_dom_hit_testing(window);
                crate::layout::container::allow_redraw_passes(window);
                view.install_key_interception(window, cx);
                if let Some((key_down, key_up, event_id)) =
                    PENDING_WINDOW_KEY_EVENTS.with(|pending| pending.borrow_mut().take())
                {
                    view.routing.set_window_keys(key_down, key_up, event_id);
                }
                if let Some((enabled, event_id)) =
                    PENDING_WINDOW_SELECTION_CHANGE.with(|pending| pending.borrow_mut().take())
                {
                    view.set_selection_change_listener(enabled, event_id);
                }
                if let Some((enabled, event_id)) =
                    PENDING_WINDOW_APPEARANCE_CHANGE.with(|pending| pending.borrow_mut().take())
                {
                    view.set_appearance_change_listener(enabled, event_id);
                }
                view
            })
        });
        match window {
            Ok(window) => WEB_WINDOW.with(|stored| *stored.borrow_mut() = Some(window)),
            Err(error) => log::error!("Failed to open the GPUIX web window: {error:#}"),
        }
        cx.activate(true);
    });
    WEB_APP.with(|stored| *stored.borrow_mut() = Some(app));
    Ok(())
}

/// The web window, where its painted boxes are. `None` before it exists: nothing was painted.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn web_window_id() -> Option<gpui::WindowId> {
    WEB_WINDOW.with(|window| window.borrow().as_ref().map(|window| window.window_id()))
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn web_element_id(id: f64) -> Result<u64, wasm_bindgen::JsValue> {
    raw_element_id(id).map_err(|error| wasm_bindgen::JsValue::from_str(&error))
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn web_number_array(values: impl IntoIterator<Item = f64>) -> wasm_bindgen::JsValue {
    let result = js_sys::Array::new();
    for value in values {
        result.push(&value.into());
    }
    result.into()
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn web_string_array(values: impl IntoIterator<Item = String>) -> wasm_bindgen::JsValue {
    let result = js_sys::Array::new();
    for value in values {
        result.push(&value.into());
    }
    result.into()
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn update_web_window<R>(
    update: impl FnOnce(&mut GpuixView, &mut gpui::Window, &mut gpui::Context<GpuixView>) -> R,
) -> Result<R, wasm_bindgen::JsValue> {
    crate::events::sync_dispatch::route(
        update,
        crate::events::sync_dispatch::update_root_view,
        |error| wasm_bindgen::JsValue::from_str(&error),
        |update| {
            WEB_APP.with(|app| {
                let app = app.borrow();
                let app = app.as_ref().ok_or_else(|| {
                    wasm_bindgen::JsValue::from_str("GPUIX web is not initialized")
                })?;
                app.update(|cx| {
                    WEB_WINDOW.with(|window| {
                        let window = (*window.borrow()).ok_or_else(|| {
                            wasm_bindgen::JsValue::from_str("GPUIX web window is not ready")
                        })?;
                        window
                            .update(cx, update)
                            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
                    })
                })
            })
        },
    )
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn update_web_window_without_view<R>(
    update: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> R,
) -> Result<R, wasm_bindgen::JsValue> {
    crate::events::sync_dispatch::route(
        update,
        crate::events::sync_dispatch::update_active_window,
        |error| wasm_bindgen::JsValue::from_str(&error),
        |update| {
            WEB_APP.with(|app| {
                let app = app.borrow();
                let app = app.as_ref().ok_or_else(|| {
                    wasm_bindgen::JsValue::from_str("GPUIX web is not initialized")
                })?;
                app.update(|cx| {
                    WEB_WINDOW.with(|window| {
                        let window = (*window.borrow()).ok_or_else(|| {
                            wasm_bindgen::JsValue::from_str("GPUIX web window is not ready")
                        })?;
                        gpui::AnyWindowHandle::from(window)
                            .update(cx, move |_view, window, cx| update(window, cx))
                            .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
                    })
                })
            })
        },
    )
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn apply_web_text_selection(
    element_id: f64,
    request: crate::custom_elements::text_selection::SelectionRequest,
) -> Result<(), wasm_bindgen::JsValue> {
    let id = web_element_id(element_id)?;
    update_web_window(move |view, window, cx| view.set_text_selection(id, request, window, cx))?
        .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn notify_web() {
    if let Err(error) = update_web_window(|_view, _window, cx| cx.notify()) {
        if WEB_WINDOW.with(|window| window.borrow().is_some()) {
            log::error!("Failed to invalidate the GPUIX web window: {error:?}");
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn web_event_callback(callback: js_sys::Function) -> EventCallback {
    Rc::new(move |payload| {
        let Ok(json) = serde_json::to_string(&payload) else {
            log::error!("Failed to serialize GPUIX browser event");
            return;
        };
        let Ok(payload) = js_sys::JSON::parse(&json) else {
            log::error!("Failed to create GPUIX browser event object");
            return;
        };
        let callback = callback.clone();
        let task = wasm_bindgen::closure::Closure::once_into_js(move || {
            if let Err(error) = callback.call2(
                &wasm_bindgen::JsValue::UNDEFINED,
                &wasm_bindgen::JsValue::NULL,
                &payload,
            ) {
                log::error!("GPUIX browser event callback failed: {error:?}");
            }
        });
        let task: js_sys::Function = task.unchecked_into();
        if let Some(window) = web_sys::window() {
            window.queue_microtask(&task);
        }
    })
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = GpuixRenderer)]
pub struct WebGpuixRenderer {
    tree: Arc<Mutex<RetainedTree>>,
    selection: SharedSelection,
    pointer_requests: crate::events::state::PointerRequests,
    event_callback: EventCallback,
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
#[wasm_bindgen::prelude::wasm_bindgen(js_class = GpuixRenderer)]
impl WebGpuixRenderer {
    #[wasm_bindgen::prelude::wasm_bindgen(constructor)]
    pub fn new(event_callback: js_sys::Function) -> Self {
        Self {
            tree: Arc::new(Mutex::new(RetainedTree::new())),
            selection: SharedSelection::default(),
            pointer_requests: Default::default(),
            event_callback: web_event_callback(event_callback),
        }
    }

    pub fn init(&self, _options: wasm_bindgen::JsValue) -> Result<(), wasm_bindgen::JsValue> {
        start_web_app(
            self.tree.clone(),
            self.selection.clone(),
            self.pointer_requests.clone(),
            self.event_callback.clone(),
        )
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = applyBatch)]
    pub fn apply_batch(
        &self,
        bytes: &[u8],
    ) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let mut tree = self.tree.lock().unwrap();
        let destroyed = apply_batch_to_tree(&mut tree, bytes)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        let dirty = tree.take_dirty();
        drop(tree);
        if dirty != Dirty::Clean {
            notify_web();
        }
        Ok(web_number_array(destroyed))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = isInitialized)]
    pub fn is_initialized(&self) -> bool {
        WEB_APP.with(|app| app.borrow().is_some())
    }

    /// See `GpuixRenderer::setSyncEventHandler`. Always synchronous here.
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setSyncEventHandler)]
    pub fn set_sync_event_handler(&self, handler: Option<js_sys::Function>) {
        crate::events::sync_dispatch::register(handler);
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = requiresTick)]
    pub fn requires_tick(&self) -> bool {
        false
    }

    pub fn tick(&self) {}

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getWindowSize)]
    pub fn get_window_size(&self) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let window = web_sys::window()
            .ok_or_else(|| wasm_bindgen::JsValue::from_str("Browser window is unavailable"))?;
        let size = js_sys::Object::new();
        js_sys::Reflect::set(&size, &"width".into(), &window.inner_width()?)?;
        js_sys::Reflect::set(&size, &"height".into(), &window.inner_height()?)?;
        Ok(size.into())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getWindowInsets)]
    pub fn get_window_insets(&self) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let insets = update_web_window(|_view, window, _cx| window.insets())?;
        window_insets_js(insets)
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setWindowTitle)]
    pub fn set_window_title(&self, title: String) -> Result<(), wasm_bindgen::JsValue> {
        update_web_window(move |view, _window, cx| {
            view.window_title = title;
            cx.notify();
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = promptForPaths)]
    pub fn prompt_for_paths(&self, _options: wasm_bindgen::JsValue) -> js_sys::Promise {
        js_sys::Promise::reject(
            &js_sys::Error::new("promptForPaths is not supported on the web").into(),
        )
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = focusElement)]
    pub fn focus_element(&self, element_id: f64) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        PENDING_FOCUS_ELEMENT.with(|pending| *pending.borrow_mut() = Some(id));
        notify_web();
        Ok(())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = blurElement)]
    pub fn blur_element(&self, element_id: f64) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        update_web_window(move |view, window, cx| view.blur_element(id, window, cx))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = matchesFocus)]
    pub fn matches_focus(
        &self,
        element_id: f64,
        selector: String,
    ) -> Result<bool, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        update_web_window(move |view, window, _cx| view.matches_focus(id, &selector, window))?
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = focusNext)]
    pub fn focus_next(&self) -> Result<(), wasm_bindgen::JsValue> {
        update_web_window(|view, window, cx| {
            window.focus_next(cx);
            view.scroll_focus_into_view(window, cx);
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = focusPrevious)]
    pub fn focus_previous(&self) -> Result<(), wasm_bindgen::JsValue> {
        update_web_window(|view, window, cx| {
            window.focus_prev(cx);
            view.scroll_focus_into_view(window, cx);
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getFocusedElementId)]
    pub fn get_focused_element_id(&self) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let id = update_web_window(|view, window, _cx| view.focused_element_id(window))?;
        Ok(match id {
            Some(id) => wasm_bindgen::JsValue::from_f64(id as f64),
            None => wasm_bindgen::JsValue::NULL,
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = focusNextWithin)]
    pub fn focus_next_within(&self, element_id: f64) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        update_web_window(move |view, window, cx| {
            view.focus_next_within(id, window, cx);
            cx.notify();
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = focusPreviousWithin)]
    pub fn focus_previous_within(&self, element_id: f64) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        update_web_window(move |view, window, cx| {
            view.focus_previous_within(id, window, cx);
            cx.notify();
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setWindowKeyEvents)]
    pub fn set_window_key_events(
        &self,
        key_down: bool,
        key_up: bool,
        event_id: f64,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let event_id = web_element_id(event_id)?;
        // Graphics init is async. createRoot() sets this before WEB_WINDOW exists.
        if WEB_WINDOW.with(|window| window.borrow().is_none()) {
            PENDING_WINDOW_KEY_EVENTS.with(|pending| {
                *pending.borrow_mut() = Some((key_down, key_up, event_id));
            });
            return Ok(());
        }
        update_web_window(move |view, _window, cx| {
            view.routing.set_window_keys(key_down, key_up, event_id);
            cx.notify();
        })
    }

    pub fn blur(&self) -> Result<(), wasm_bindgen::JsValue> {
        update_web_window(|_view, window, _cx| window.blur())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setWindowSelectionChange)]
    pub fn set_window_selection_change(
        &self,
        enabled: bool,
        event_id: f64,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let event_id = web_element_id(event_id)?;
        if WEB_WINDOW.with(|window| window.borrow().is_none()) {
            PENDING_WINDOW_SELECTION_CHANGE.with(|pending| {
                *pending.borrow_mut() = Some((enabled, event_id));
            });
            return Ok(());
        }
        update_web_window(move |view, _window, cx| {
            view.set_selection_change_listener(enabled, event_id);
            cx.notify();
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setWindowAppearanceChange)]
    pub fn set_window_appearance_change(
        &self,
        enabled: bool,
        event_id: f64,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let event_id = web_element_id(event_id)?;
        if WEB_WINDOW.with(|window| window.borrow().is_none()) {
            PENDING_WINDOW_APPEARANCE_CHANGE.with(|pending| {
                *pending.borrow_mut() = Some((enabled, event_id));
            });
            return Ok(());
        }
        update_web_window(move |view, _window, _cx| {
            view.set_appearance_change_listener(enabled, event_id);
        })
    }

    /// The browser owns light/dark, so this validates and does nothing.
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setAppearance)]
    pub fn set_appearance(&self, appearance: String) -> Result<(), wasm_bindgen::JsValue> {
        parse_window_appearance(&appearance)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        Ok(())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getAppearance)]
    pub fn get_appearance(&self) -> Result<String, wasm_bindgen::JsValue> {
        update_web_window(|_view, window, _cx| appearance_name(window.appearance()).to_string())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getSelectedText)]
    pub fn get_selected_text(&self) -> wasm_bindgen::JsValue {
        self.selection
            .lock()
            .selected_text()
            .map_or(wasm_bindgen::JsValue::NULL, |value| {
                wasm_bindgen::JsValue::from_str(&value)
            })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = clearSelection)]
    pub fn clear_selection(&self) {
        self.selection.lock().clear();
        notify_web();
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = scrollTo)]
    pub fn scroll_to(
        &self,
        element_id: f64,
        x: Option<f64>,
        y: Option<f64>,
        behavior: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let behavior = crate::scroll::Behavior::parse(behavior.as_deref())
            .map_err(|message| wasm_bindgen::JsValue::from_str(&message))?;
        let window = web_window_id().ok_or_else(|| wasm_bindgen::JsValue::from_str("GPUI window is not initialized"))?;
        if scroll_element_to(window, false, id, x, y, behavior) {
            notify_web();
        }
        Ok(())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = scrollToItem)]
    pub fn scroll_to_item(
        &self,
        element_id: f64,
        index: f64,
        offset_in_item: Option<f64>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let index = index as usize;
        let offset = offset_in_item.unwrap_or(0.0) as f32;
        let window = web_window_id().ok_or_else(|| wasm_bindgen::JsValue::from_str("GPUI window is not initialized"))?;
        if !VIRTUAL_LIST_STATES.with(|states| {
            if !states.borrow().contains(window, id) {
                return false;
            }
            queue_virtual_list_scroll(window, id, index, offset);
            true
        }) {
            SCROLL_HANDLES.with(|handles| {
                if let Some(handle) = handles.borrow().get(window, id) {
                    handle.scroll_to_item(index);
                }
            });
        }
        notify_web();
        Ok(())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = scrollIntoView)]
    pub fn scroll_into_view(
        &self,
        element_id: f64,
        block: Option<String>,
        inline: Option<String>,
        behavior: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let options = crate::scroll::IntoView::parse(
            block.as_deref(),
            inline.as_deref(),
            behavior.as_deref(),
        )
        .map_err(|message| wasm_bindgen::JsValue::from_str(&message))?;
        update_web_window(move |view, window, cx| {
            if view.scroll_element_into_view(window, id, options) {
                cx.notify();
                window.refresh();
            }
        })
    }


    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setWindowEventListeners)]
    pub fn set_window_event_listeners(&self, types: Vec<String>) {
        self.pointer_requests.set_window_events(types);
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setPointerCapture)]
    pub fn set_pointer_capture(
        &self,
        element_id: f64,
        pointer_id: f64,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let tree = self.tree.lock().unwrap();
        self.pointer_requests
            .set(&tree, id, pointer_id)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = releasePointerCapture)]
    pub fn release_pointer_capture(
        &self,
        element_id: f64,
        pointer_id: f64,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        self.pointer_requests
            .release(id, pointer_id)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = hasPointerCapture)]
    pub fn has_pointer_capture(
        &self,
        element_id: f64,
        pointer_id: f64,
    ) -> Result<bool, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let tree = self.tree.lock().unwrap();
        self.pointer_requests
            .has(&tree, id, pointer_id)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = cancelDrag)]
    pub fn cancel_drag(&self) {
        self.pointer_requests.cancel_drag();
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = requestPointerLock)]
    pub fn request_pointer_lock(&self, element_id: f64) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        self.pointer_requests.request_lock(id);
        update_web_window_without_view(|window, _cx| window.refresh())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = exitPointerLock)]
    pub fn exit_pointer_lock(&self) -> Result<(), wasm_bindgen::JsValue> {
        self.pointer_requests.exit_lock();
        update_web_window_without_view(|window, _cx| window.refresh())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = pointerLockElement)]
    pub fn pointer_lock_element(&self) -> Option<f64> {
        self.pointer_requests.locked_element().map(|id| id as f64)
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = clickElement)]
    pub fn click_element(&self, element_id: f64) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        update_web_window_without_view(move |window, cx| {
            crate::events::activation::click_element(id, window, cx)
        })?
        .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setImagePixels)]
    pub fn set_image_pixels(
        &self,
        element_id: f64,
        width: f64,
        height: f64,
        pixels: js_sys::Uint8Array,
        format: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let width = raw_dimension_u32(width, "width")
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        let height = raw_dimension_u32(height, "height")
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        let format = crate::custom_elements::img::PixelFormat::parse(format.as_deref())
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        let bytes = pixels.to_vec();
        update_web_window(move |view, window, cx| {
            view.set_image_pixels(id, width, height, bytes, format, window, cx)
                .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
        })?
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setImage)]
    pub fn set_image(
        &self,
        element_id: f64,
        bytes: js_sys::Uint8Array,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let bytes = bytes.to_vec();
        update_web_window(move |view, window, cx| {
            view.set_encoded_image(id, bytes, window, cx)
                .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
        })?
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = selectText)]
    pub fn select_text(&self, element_id: f64) -> Result<(), wasm_bindgen::JsValue> {
        apply_web_text_selection(
            element_id,
            crate::custom_elements::text_selection::SelectionRequest::select_all(),
        )
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setSelectionRange)]
    pub fn set_selection_range(
        &self,
        element_id: f64,
        start: f64,
        end: f64,
        direction: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        apply_web_text_selection(
            element_id,
            crate::custom_elements::text_selection::SelectionRequest::from_dom(
                start,
                end,
                direction.as_deref(),
            ),
        )
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getTextSelection)]
    pub fn get_text_selection(
        &self,
        element_id: f64,
    ) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let selection = update_web_window(move |view, _window, cx| view.text_selection(id, cx))?
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        let object = js_sys::Object::new();
        for (key, value) in [
            ("start", wasm_bindgen::JsValue::from_f64(f64::from(selection.start))),
            ("end", wasm_bindgen::JsValue::from_f64(f64::from(selection.end))),
            ("direction", wasm_bindgen::JsValue::from_str(&selection.direction)),
        ] {
            js_sys::Reflect::set(&object, &wasm_bindgen::JsValue::from_str(key), &value)?;
        }
        Ok(object.into())
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getTextValue)]
    pub fn get_text_value(&self, element_id: f64) -> Result<String, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        update_web_window(move |view, _window, cx| view.text_control_value(id, cx))?
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = requestSubmit)]
    pub fn request_submit(&self, element_id: f64, submitter_id: Option<f64>) -> Result<(), wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let submitter = submitter_id.map(web_element_id).transpose()?;
        update_web_window_without_view(move |window, cx| {
            crate::forms::request_submit(window, cx, id, submitter)
        })?
        .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getListScrollTop)]
    pub fn get_list_scroll_top(
        &self,
        element_id: f64,
    ) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let window = web_window_id().ok_or_else(|| wasm_bindgen::JsValue::from_str("GPUI window is not initialized"))?;
        let top = VIRTUAL_LIST_STATES.with(|states| {
            states.borrow().get(window, id).map(|state| {
                let top = state.logical_scroll_top();
                [
                    top.item_ix as f64,
                    f64::from(f32::from(top.offset_in_item)),
                    f64::from(f32::from(state.viewport_bounds().size.height)),
                ]
            })
        });
        let Some(top) = top else {
            return Ok(wasm_bindgen::JsValue::NULL);
        };
        Ok(web_number_array(top))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getScrollOffset)]
    pub fn get_scroll_offset(
        &self,
        element_id: f64,
    ) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let window = web_window_id().ok_or_else(|| wasm_bindgen::JsValue::from_str("GPUI window is not initialized"))?;
        let offset = scroll_element_position(window, id);
        let Some([x, y]) = offset else {
            return Ok(wasm_bindgen::JsValue::NULL);
        };
        Ok(web_number_array([x, y]))
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getAutomationTree)]
    pub fn get_automation_tree(&self) -> Result<String, wasm_bindgen::JsValue> {
        notify_web();
        let bounds = web_window_id()
            .map(crate::automation::all_bounds)
            .unwrap_or_default();
        let tree = self.tree.lock().unwrap();
        serde_json::to_string(&tree.to_automation_json(&bounds)).map_err(|error| {
            wasm_bindgen::JsValue::from_str(&format!("JSON serialization failed: {error}"))
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getElementBounds)]
    pub fn get_element_bounds(
        &self,
        element_id: f64,
    ) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let Some(bounds) = web_window_id().and_then(|window| crate::automation::get_bounds(window, id))
        else {
            return Ok(wasm_bindgen::JsValue::NULL);
        };
        element_bounds_js(bounds)
    }

    /// [`Self::get_element_bounds`] for the first report of an observer: null for an element inside
    /// skipped content.
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = probeElementBounds)]
    pub fn probe_element_bounds(
        &self,
        element_id: f64,
    ) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let id = web_element_id(element_id)?;
        let Some(bounds) = web_window_id().and_then(|window| read_bounds(&self.tree, SkippedContent::Leave, window, id))
        else {
            return Ok(wasm_bindgen::JsValue::NULL);
        };
        element_bounds_js(bounds)
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getAllText)]
    pub fn get_all_text(&self) -> wasm_bindgen::JsValue {
        let tree = self.tree.lock().unwrap();
        let mut texts = Vec::new();
        if let Some(root_id) = tree.root_id {
            collect_text(root_id, &tree, &mut texts);
        }
        web_string_array(texts)
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getPaintedText)]
    pub fn get_painted_text(&self) -> wasm_bindgen::JsValue {
        web_string_array(web_window_id().map(crate::text::painted_text).unwrap_or_default())
    }

    /// The same array of objects the napi build returns.
    ///
    /// Through `serde_json` and `JSON.parse`, not `serde-wasm-bindgen`: this is
    /// a test-only API, and both crates here are already dependencies. Building
    /// the nested value by hand with `js_sys` is 20 lines of noise.
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getPaintedHighlights)]
    pub fn get_painted_highlights(&self) -> wasm_bindgen::JsValue {
        let matches: Vec<crate::element_tree::HighlightMatch> = web_window_id()
            .map(crate::text::painted_highlights)
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect();
        serde_json::to_string(&matches)
            .ok()
            .and_then(|json| js_sys::JSON::parse(&json).ok())
            .unwrap_or(wasm_bindgen::JsValue::NULL)
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = simulateClick)]
    pub fn simulate_click(
        &self,
        x: f64,
        y: f64,
        button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());
        update_web_window_without_view(move |window, cx| {
            crate::automation::dispatch_click(window, cx, x, y, button.unwrap_or(0), modifiers);
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = simulateMouseDown)]
    pub fn simulate_mouse_down(
        &self,
        x: f64,
        y: f64,
        button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());
        update_web_window_without_view(move |window, cx| {
            crate::automation::dispatch_mouse_down(
                window,
                cx,
                x,
                y,
                button.unwrap_or(0),
                modifiers,
            );
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = simulateMouseUp)]
    pub fn simulate_mouse_up(
        &self,
        x: f64,
        y: f64,
        button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());
        update_web_window_without_view(move |window, cx| {
            crate::automation::dispatch_mouse_up(window, cx, x, y, button.unwrap_or(0), modifiers);
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = simulateMouseMove)]
    pub fn simulate_mouse_move(
        &self,
        x: f64,
        y: f64,
        pressed_button: Option<u32>,
        modifiers: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());
        update_web_window_without_view(move |window, cx| {
            crate::automation::dispatch_mouse_move(window, cx, x, y, pressed_button, modifiers);
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = simulateScrollWheel)]
    pub fn simulate_scroll_wheel(
        &self,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        modifiers: Option<String>,
        phase: Option<String>,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let modifiers = crate::automation::parse_modifiers(modifiers.as_deref());
        let phase = crate::scroll::parse_touch_phase(phase.as_deref())
            .map_err(|message| wasm_bindgen::JsValue::from_str(&message))?;
        update_web_window_without_view(move |window, cx| {
            crate::automation::dispatch_scroll_wheel(
                window, cx, x, y, delta_x, delta_y, modifiers, phase,
            );
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = clockPause)]
    pub fn clock_pause(&self) -> Result<f64, wasm_bindgen::JsValue> {
        update_web_window(|view, _window, cx| {
            let now_ms = view.clock.pause();
            cx.notify();
            now_ms
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = clockSet)]
    pub fn clock_set(&self, now_ms: f64) -> Result<f64, wasm_bindgen::JsValue> {
        update_web_window(move |view, _window, cx| {
            let now_ms = view.clock.set_ms(now_ms);
            cx.notify();
            now_ms
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = clockFastForward)]
    pub fn clock_fast_forward(&self, delta_ms: f64) -> Result<f64, wasm_bindgen::JsValue> {
        update_web_window(move |view, _window, cx| {
            let now_ms = view.clock.fast_forward_ms(delta_ms);
            cx.notify();
            now_ms
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = clockResume)]
    pub fn clock_resume(&self) -> Result<f64, wasm_bindgen::JsValue> {
        update_web_window(|view, _window, cx| {
            let now_ms = view.clock.resume();
            cx.notify();
            now_ms
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = setDebugFrameOverlay)]
    pub fn set_debug_frame_overlay(&self, mode: String) -> Result<String, wasm_bindgen::JsValue> {
        let mode = parse_debug_frame_overlay_mode_str(&mode)
            .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
        // Graphics init is async. render() sets the overlay before WEB_WINDOW exists.
        if WEB_WINDOW.with(|window| window.borrow().is_none()) {
            PENDING_DEBUG_OVERLAY.with(|pending| *pending.borrow_mut() = Some(mode));
            return Ok(debug_frame_overlay_mode_name(mode).to_string());
        }
        update_web_window(move |_view, window, cx| {
            window.set_debug_frame_overlay_mode(mode);
            cx.notify();
            debug_frame_overlay_mode_name(window.debug_frame_overlay_mode()).to_string()
        })
    }

    #[wasm_bindgen::prelude::wasm_bindgen(js_name = getDebugFrameOverlay)]
    pub fn get_debug_frame_overlay(&self) -> Result<String, wasm_bindgen::JsValue> {
        if WEB_WINDOW.with(|window| window.borrow().is_none()) {
            let pending = PENDING_DEBUG_OVERLAY.with(|pending| *pending.borrow());
            return Ok(debug_frame_overlay_mode_name(
                pending.unwrap_or(gpui::DebugFrameOverlayMode::Hidden),
            )
            .to_string());
        }
        update_web_window(|_view, window, _cx| {
            debug_frame_overlay_mode_name(window.debug_frame_overlay_mode()).to_string()
        })
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl Drop for GpuixRenderer {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            // Takes only this renderer's entry: another renderer on the App may still want wakes.
            self.frame_wake.clear();
        }
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        self.ui_commands.lock().unwrap().take();
    }
}

// ── GPUI View ────────────────────────────────────────────────────────

pub(crate) struct GpuixView {
    pub(crate) tree: Arc<Mutex<RetainedTree>>,
    /// `RetainedTree::id` of `tree`, for what is kept by it after the window is gone (`Drop`).
    tree_id: u64,
    pub(crate) event_callback: Option<EventCallback>,
    pub(crate) window_title: String,
    /// The title this view last gave its platform window. `render` sets the window's title only when
    /// `window_title` differs from it: the platform call is an AppKit `setTitle` and an a11y update.
    applied_window_title: crate::window_title::AppliedWindowTitle,
    /// What the key and mouse listeners read about this view. See `InputRouting`.
    pub(crate) routing: crate::events::keyboard::InputRouting,
    key_down_interception: Option<gpui::Subscription>,
    pub(crate) window_selection_change: bool,
    pub(crate) window_selection_event_id: u64,
    window_appearance_change: bool,
    window_appearance_event_id: u64,
    appearance_subscription: Option<gpui::Subscription>,
    /// Tells JS when the window becomes or stops being the active one: see `window_activity`.
    pub(crate) activity_subscription: Option<gpui::Subscription>,
    bounds_subscription: Option<gpui::Subscription>,
    media_viewport: gpui::Size<gpui::Pixels>,
    /// The OS preferences the stylesheets' media queries read. The test renderer sets its own.
    pub(crate) media_features: crate::media::MediaFeatures,
    /// Keeps `media_features` current, whether or not JS listens for `mediaChange`.
    #[cfg(target_os = "macos")]
    pub(crate) sheet_media_observer: Option<crate::media::MediaChangeObserver>,
    /// Stands in for the platform's pointer lock in the test renderer, whose
    /// offscreen window is never key and so can never take a real one.
    simulated_platform: Option<crate::events::pointer_lock::SimulatedPlatform>,
    /// Stands in for the window when a press in a drag region asks it to move or zoom: the
    /// test renderer's offscreen window has no current mouse event to start a drag from.
    simulated_window_actions: Option<crate::events::app_region::SimulatedWindowActions>,
    resync_by_frame: bool,
    /// The window draws its own titlebar (`titlebarTransparent`), so `appRegion` applies.
    frameless: bool,
    window_media_change: bool,
    #[cfg(target_os = "macos")]
    media_observer: Option<crate::media::MediaChangeObserver>,
    /// Rebuilds the window when the "Show scroll bars" setting changes.
    #[cfg(target_os = "macos")]
    scroller_style_observer: Option<crate::scrollbar::ScrollerStyleObserver>,
    /// The scrollbar style to use instead of the OS setting, which the test renderer sets so a
    /// test does not depend on the machine's.
    scroller_style: Option<crate::scrollbar::ScrollerStyle>,
    /// Last identity delivered through `selectionChange`. Only written once an
    /// event is really queued, so adding the listener later still reports.
    reported_selection: Option<u64>,
    /// Persistent FocusHandles keyed by element ID.
    /// Created for every DOM-focusable element (`RetainedElement::needs_focus`).
    /// Handles persist across renders so GPUI maintains focus state.
    pub(crate) focus_handles: HashMap<u64, gpui::FocusHandle>,
    pending_focus_element: Option<PendingFocus>,
    pub(crate) focus: crate::focus::FocusState,
    /// Registry for custom element types (input, editor, diff, etc.).
    /// Stores factories (one per type) and live instances (one per element ID).
    pub(crate) custom_registry: CustomElementRegistry,
    /// Persistent ScrollHandles keyed by element ID.
    /// Created lazily for elements with overflow: "scroll" (or per-axis scroll).
    /// Handles persist across renders so GPUI maintains scroll offset state.
    pub(crate) scroll_handles: HashMap<u64, gpui::ScrollHandle>,
    /// Native animation clocks keyed by retained element ID.
    pub(crate) motion_states: HashMap<u64, crate::motion::MotionState>,
    /// What the last sync of `motion_states` read, and which of them were moving, see `sync_motions`.
    motion_synced: Option<MotionSynced>,
    /// The bindings of the tree as the last frame that sampled the motion values found them, and
    /// the key of what they were parsed under, see `motion_value_key`.
    motion_value_index: Option<(u64, std::rc::Rc<crate::motion::BindingIndex>)>,
    /// The motion value graph JS creates through `createMotionValue` and friends.
    pub(crate) motion_values: crate::motion::MotionValueStore,
    /// The `@keyframes` analogue: the sets `animation-name` refers to, pushed
    /// here by JS through `defineKeyframes`.
    pub(crate) keyframes: crate::motion::KeyframesRegistry,
    /// CSS transition state of the elements that declare `transition*`.
    pub(crate) css_transitions: crate::motion::CssTransitions,
    /// CSS animation state of the elements that declare `animation*`.
    pub(crate) css_animations: crate::motion::CssAnimations,
    /// Runs that finished or were cancelled, until JS has consumed the event.
    pub(crate) retired_animations: crate::motion::web_animation::Retired,
    /// What the animations Motion would hand to the browser told since the events were last emitted.
    script_events: Vec<crate::motion::web_animation::ApiEvent>,
    /// The motion elements a command reached since a frame built them, which that frame has to build again.
    script_commanded: Vec<u64>,
    /// The pass being built is a frame that is drawn and not a layout a read forced (`note_pass`).
    drawing: bool,
    /// What the `display: contents` elements handed down in the frame being built, see `splice_overlay`.
    contents_styles: HashMap<u64, Arc<ContentsFrame>>,
    /// What the last paint measured for the elements that animate.
    pub(crate) measurements: crate::motion::measure::Measurements,
    /// Hover and press state for those elements, until the event model owns it.
    /// The glide of the elements that declare `layout`.
    pub(crate) layout_flips: crate::motion::LayoutFlips,
    /// Shared with the closures the window keeps that read it (the pointer frame, the scroll gate), which cannot
    /// reach this view while it is leased.
    pub(crate) hover_after_scroll: Rc<crate::events::hover_after_scroll::HoverAfterScroll>,
    /// Serialised markup of the `<svg>` elements that have shape children.
    pub(crate) svg_trees: crate::custom_elements::svg_tree::SvgTrees,
    /// Live text selection, shared with the paint closures and the napi methods.
    pub(crate) selection: SharedSelection,
    /// Persistent measurement and scroll state for React-backed virtual lists.
    virtual_lists: HashMap<u64, VirtualListEntry>,
    /// Latest pointer sample and list during selection edge scrolling.
    selection_drag_position: Option<(gpui::WindowId, gpui::Point<gpui::Pixels>)>,
    selection_scroll_list: Option<u64>,
    selection_scroll_task: Option<gpui::Task<()>>,
    /// Motion / review clock. Live wall time unless automation freezes it.
    pub(crate) clock: crate::automation::AutomationClock,
    /// The instant the last draw was built at, which every pass that only lays out reads again
    /// instead of the clock: a forced layout is not a frame, and a browser's animation clock does
    /// not move between frames either. A dormant tick and a patched frame move it too, they are
    /// frames. Stamped by the first pass if no draw came yet. A verifier's reference pass does not
    /// write it.
    pub(crate) frame_instant: Option<web_time::Instant>,
    /// What the dormant animations are waiting for to be carried on, see `wake_dormant`.
    pub(crate) dormant_wake: crate::dormant_wake::DormantWake,
    paint_statics: PaintStatics,
    /// `RetainedTree::removals` when the per-element maps last dropped the destroyed elements.
    swept_at: u64,
    /// Whether a tick of paint-only animations is drawn by patching the frame before it.
    pub(crate) patch: crate::retain::Patching,
    /// Resolved `highlight` state, keyed by the element that declared it.
    /// Empty in every app that does not use search.
    highlights: HashMap<u64, HighlightCacheEntry>,
    /// What `onLayout` and `onScroll` last reported, for the elements that
    /// have the listener. Shared with the paint closures that compare against it.
    pub(crate) paint_reports: SharedPaintReports,
    /// The content box layout last produced for each query container, which the next build
    /// reads: see `layout::container`.
    containers: crate::layout::container::ContainerStore,
    /// What the last build recorded of each element, for deciding what a replay could reuse.
    pub(crate) retain: crate::retain::Retain,
    /// What the retained roots wrote into the registries the last time they were built.
    pub(crate) tapes: crate::tape::Tapes,
    /// The caret of the editing host the node selection is in, see `editing::caret`.
    pub(crate) editing_caret: Rc<crate::editing::caret::EditingCaret>,
    /// Whether the window has asked the page to blink a caret it blinked before, see `caret::hand_over`.
    caret_handover: crate::caret::Handover,
    /// The press in an editing host that is down, see `editing::pointer`.
    pub(crate) editing_pointer: Rc<crate::editing::pointer::EditingPointerState>,
    /// Where the pointer is and what it is pressing.
    /// Shared with the window's mouse-down listener, which dispatches a press
    /// without reaching the view.
    pub(crate) pointer: Rc<RefCell<crate::events::state::PointerState>>,
}

/// What `GpuixView::sync_motions` read, and the motions that were moving when it did.
struct MotionSynced {
    inputs: MotionInputs,
    moving: Vec<u64>,
    /// How `moving` divides, once a step has asked: a frame decides what is dormant after it syncs.
    split: Option<MotionSplit>,
}

/// Everything a sync of the motions reads but the clock, see `GpuixView::motion_inputs`.
#[derive(Clone, PartialEq)]
struct MotionInputs {
    /// What the motions are made of: the tree, the window and the measurements.
    structure: u64,
    /// What the gestures of the motions are made of: the elements the pointer is over or presses, and the
    /// one that matches `:focus-visible`.
    hovered: Vec<u64>,
    active: Vec<u64>,
    focus_visible: Option<u64>,
}

impl MotionInputs {
    /// The elements whose hover, press or `:focus-visible` state is not the same in `other`.
    fn gestures_flipped(&self, other: &Self) -> Vec<u64> {
        let mut flipped = Vec::new();
        for (ours, theirs) in [(&self.hovered, &other.hovered), (&self.active, &other.active)] {
            flipped.extend(ours.iter().filter(|id| !theirs.contains(id)));
            flipped.extend(theirs.iter().filter(|id| !ours.contains(id)));
        }
        if self.focus_visible != other.focus_visible {
            flipped.extend(self.focus_visible.into_iter().chain(other.focus_visible));
        }
        flipped
    }
}

/// The motions that move, divided by whether anything of them is drawn (`GpuixView::motion_sleeps`).
pub(crate) struct MotionSplit {
    awake: Vec<u64>,
    asleep: Vec<u64>,
    /// When the ones that sleep next need a sample, see `MotionState::wake`.
    wake: crate::dormant_wake::Wake,
}

/// What a step of the motions found.
pub(crate) struct MotionStep {
    /// The motions that move and are drawn.
    pub(crate) awake: Vec<u64>,
    /// When the ones that move and are not drawn need a sample.
    pub(crate) asleep: crate::dormant_wake::Wake,
    pub(crate) settled: Vec<(u64, u64)>,
}

#[derive(Default)]
pub(crate) struct PaintReports {
    /// The scrollers with an `onScroll` listener and what each last reported: the frame steps
    /// (`frame_steps`) emit the events.
    pub(crate) scrolls: crate::frame_steps::ScrollReports,
    /// Whether `requestAnimationFrame` callbacks wait for the next frame's steps.
    pub(crate) animation_frame: crate::frame_steps::AnimationFrame,
    /// What `onLayout`, `ResizeObserver` and `IntersectionObserver` last saw.
    pub(crate) observers: crate::observers::ObserverReports,
}

pub(crate) type SharedPaintReports = Rc<RefCell<PaintReports>>;

/// Two-level cache for one element's `highlight`.
///
/// The group list is keyed by `search_revision`, which a query change does NOT
/// move, so typing in a find bar never re-walks or re-folds text. The matches
/// are additionally keyed by the matcher hash, which excludes `activeIndex` and
/// the colours, so moving the find cursor only re-colours what it already found.
///
/// Do not key the group list on `subtree_revision`: `highlight` is a custom
/// prop, so every keystroke moves that revision and the cache would do nothing.
/// `highlight_cache_tests` at the bottom of this file compares `Arc` identity
/// and fails if either level regresses. A timing budget does not catch it: on
/// the 1000-turn chat the broken version is 2.7ms against 1.9ms.
struct HighlightCacheEntry {
    revision: u64,
    groups: Arc<crate::text::GroupList>,
    matcher_hash: u64,
    /// The spec plus the located matches. Ordinals and colours are decided at
    /// paint, so a colour or `activeIndex` change reuses this whole value.
    context: Arc<crate::text::HighlightContext>,
    /// Last identity delivered through `onHighlight`. Only written once an
    /// event is really queued, so adding the listener later still reports.
    reported: Option<u64>,
}

pub(crate) fn emit_motion_settled(
    callback: &Option<EventCallback>,
    tree: &crate::retained_tree::RetainedTree,
    completions: &[(u64, u64)],
) {
    for &(id, generation) in completions {
        let Some(element) = tree.elements.get(&id) else {
            continue;
        };
        if !element.events().contains("motionComplete") {
            continue;
        }
        emit_event_full(callback, id, "motionComplete", |payload| {
            payload.motion_generation = Some(generation as f64);
        });
    }
}

/// Samples the motion values the tree binds and the ones JS listens to. A
/// virtual row rebuilt between two root frames reads what this sampled.
pub(crate) fn sync_motion_values(
    tree: &crate::retained_tree::RetainedTree,
    store: &mut crate::motion::MotionValueStore,
    now: web_time::Instant,
) -> crate::motion::MotionValueFrame {
    let elements = || {
        tree.motion_value_ids
            .iter()
            .filter_map(|id| tree.elements.get(id))
    };
    store.frame(
        elements().filter_map(|element| element.custom_props().get("motionValues")),
        &elements()
            .filter_map(|element| element.custom_props().get("layout"))
            .flat_map(crate::motion::drag_value_ids)
            .collect::<Vec<_>>(),
        now,
    )
}

/// Whether nothing is drawn of the element `id` that a motion value is bound to: it is dormant, or has no
/// box (`display: none`, or the content of a `content-visibility` ancestor that skips).
fn value_sleeps(tree: &crate::retained_tree::RetainedTree, retain: &crate::retain::Retain, id: u64) -> bool {
    retain.is_dormant(id)
        || tree.elements.get(&id).is_some_and(|element| crate::layout::box_generation::is_hidden(tree, element))
}

/// What the motion values that move ask of the frames to come, given which elements are asleep.
pub(crate) fn motion_value_demand(
    tree: &crate::retained_tree::RetainedTree,
    store: &crate::motion::MotionValueStore,
    retain: &crate::retain::Retain,
) -> crate::motion::Demand {
    store.demand(tree.motion_value_ids.iter().filter_map(|id| {
        let element = tree.elements.get(id)?;
        Some((value_sleeps(tree, retain, *id), element.custom_props().get("motionValues")?))
    }))
}

/// Samples the values the subtree of a virtual row binds that the root's
/// sample did not reach: a row mounted after it has none sampled, and would
/// render unbound for a frame. Says whether one of them is still moving.
fn sync_row_motion_values(
    tree: &crate::retained_tree::RetainedTree,
    store: &mut crate::motion::MotionValueStore,
    row_id: u64,
    now: web_time::Instant,
) -> bool {
    if tree.motion_value_ids.is_empty() {
        return false;
    }
    let mut bindings = Vec::new();
    let mut read = Vec::new();
    let mut pending = vec![row_id];
    while let Some(id) = pending.pop() {
        let Some(element) = tree.elements.get(&id) else {
            continue;
        };
        if let Some(binding) = element.custom_props().get("motionValues") {
            bindings.push(binding);
        }
        if let Some(source) = element.custom_props().get("layout") {
            read.extend(crate::motion::drag_value_ids(source));
        }
        pending.extend(element.children.iter().copied());
    }
    store.sample_unsampled(bindings, &read, now)
}

/// The element id of these events is the motion value's, so the JS side tells
/// them apart by event type.
pub(crate) fn emit_motion_value_events(
    callback: &Option<EventCallback>,
    events: &[crate::motion::MotionValueEvent],
) {
    for event in events {
        emit_event_full(callback, u64::from(event.id), event.kind.event_type(), |payload| {
            payload.value = event.value.clone();
        });
    }
}

/// What `id`'s parent hands it, from the styles the tree declares: the colour
/// context and the font. Motion resolves its values before the build, which is
/// where these are otherwise made, so a state style (`hover`) that sets an
/// ancestor's `color` or `fontSize` is not in them. `known` holds what was already
/// made this frame, for the element each entry belongs to.
fn parent_inherited(
    tree: &crate::retained_tree::RetainedTree,
    id: u64,
    root: &(crate::color::ColorContext, crate::motion::ParentValues),
    known: &mut HashMap<u64, (crate::color::ColorContext, crate::motion::ParentValues)>,
) -> (crate::color::ColorContext, crate::motion::ParentValues) {
    let Some(parent) = tree.elements.get(&id).and_then(|element| element.parent) else {
        return root.clone();
    };
    if let Some(inherited) = known.get(&parent) {
        return inherited.clone();
    }
    let above = parent_inherited(tree, parent, root, known);
    let style = tree.elements.get(&parent).and_then(|element| element.style.as_deref());
    let inherited = match style {
        Some(style) => (above.0.descend(style), above.1.descend(Some(style))),
        None => (above.0, above.1.descend(None)),
    };
    known.insert(parent, inherited.clone());
    inherited
}

/// Which gestures are on an element: the states its `hover`, `active` and `focusVisible` styles
/// answer to, whether or not it declares them, in a subtree that takes input. Targets that name
/// a variant of a controlling ancestor answer to that ancestor's gestures.
pub(crate) fn gestures_of(
    tree: &crate::retained_tree::RetainedTree,
    pointer: &crate::events::state::PointerState,
    focus: &crate::focus::FocusStyles,
    id: u64,
) -> crate::motion::GestureStates {
    let states = |id: u64| {
        let live = !tree.elements.get(&id).is_some_and(crate::retained_tree::RetainedElement::has_inert_prop);
        crate::motion::Gestures {
            hover: live && pointer.is_hovered(id),
            tap: live && pointer.is_active(id),
            focus: focus.is_focus_visible(id),
            ..Default::default()
        }
    };
    crate::motion::GestureStates {
        own: states(id),
        controller: crate::motion::gesture_controller(tree, id).map(states).unwrap_or_default(),
    }
}

/// Where the animations Motion would hand to the browser tell what happened to them, and whether the pass
/// being built is a frame that is drawn, which is what starts them.
pub(crate) struct ScriptFrame<'a> {
    pub(crate) drawing: bool,
    /// The instant a track that starts in this pass starts at. A layout pass a read forced samples
    /// the instant of the last draw, which is long past after an idle window: an animation that
    /// started from it would have run its course by the frame that shows it. Chrome starts an
    /// animation at the frame after its creation, not at the last one.
    pub(crate) started: web_time::Instant,
    pub(crate) events: &'a mut Vec<crate::motion::web_animation::ApiEvent>,
}

/// [`ScriptFrame::started`] of a pass that samples at `now`.
fn motion_start(drawing: bool, now: web_time::Instant, clock: &crate::automation::AutomationClock) -> web_time::Instant {
    if drawing { now } else { now.max(clock.now()) }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_motion_states(
    tree: &crate::retained_tree::RetainedTree,
    states: &mut HashMap<u64, crate::motion::MotionState>,
    measurements: &crate::motion::measure::Measurements,
    appearance: gpui::WindowAppearance,
    viewport: gpui::Size<gpui::Pixels>,
    gestures: &dyn Fn(u64) -> crate::motion::GestureStates,
    now: web_time::Instant,
    scripts: ScriptFrame,
) -> (Vec<u64>, Vec<(u64, u64)>) {
    let gone: Vec<u64> = states.keys().filter(|id| !tree.motion_ids.contains(id)).copied().collect();
    for id in gone {
        if let Some(mut state) = states.remove(&id) {
            state.cancel_scripts(id, now, scripts.events);
        }
    }
    sync_motions(tree, states, tree.motion_ids.iter().copied(), measurements, appearance, viewport, gestures, now, scripts)
}

/// [`sync_motion_states`] for the motions in `ids` only: the ones that were moving when the tree,
/// the pointer and the rest of what a sync reads last were as they are. A sync of the others is
/// nothing but the clock, which only a motion that moves has to be told of.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_motion_states(
    tree: &crate::retained_tree::RetainedTree,
    states: &mut HashMap<u64, crate::motion::MotionState>,
    ids: &[u64],
    measurements: &crate::motion::measure::Measurements,
    appearance: gpui::WindowAppearance,
    viewport: gpui::Size<gpui::Pixels>,
    gestures: &dyn Fn(u64) -> crate::motion::GestureStates,
    now: web_time::Instant,
    scripts: ScriptFrame,
) -> (Vec<u64>, Vec<(u64, u64)>) {
    sync_motions(tree, states, ids.iter().copied(), measurements, appearance, viewport, gestures, now, scripts)
}

#[allow(clippy::too_many_arguments)]
fn sync_motions(
    tree: &crate::retained_tree::RetainedTree,
    states: &mut HashMap<u64, crate::motion::MotionState>,
    ids: impl Iterator<Item = u64>,
    measurements: &crate::motion::measure::Measurements,
    appearance: gpui::WindowAppearance,
    viewport: gpui::Size<gpui::Pixels>,
    gestures: &dyn Fn(u64) -> crate::motion::GestureStates,
    now: web_time::Instant,
    scripts: ScriptFrame,
) -> (Vec<u64>, Vec<(u64, u64)>) {
    let painted = measurements.painted_frames();
    let mut root_font = crate::motion::ParentValues::initial();
    root_font.custom = crate::css::custom_properties::CustomProperties::with_registered(tree.sheets.registered.clone());
    root_font.lengths = LengthContext::initial(
        f64::from(f32::from(viewport.width)),
        f64::from(f32::from(viewport.height)),
    );
    let root = (crate::color::ColorContext::root(color_scheme_of(appearance)), root_font);
    let mut known_colors = HashMap::new();
    let mut animating = Vec::new();
    let mut settled = Vec::new();

    for id in ids {
        let Some(element) = tree.elements.get(&id) else {
            continue;
        };
        let Some(source) = element.custom_props().get("motion") else {
            continue;
        };
        crate::perf_counters::motion_synced();
        let base = element.style.as_deref();
        let (parent_colors, parent_font) = parent_inherited(tree, id, &root, &mut known_colors);
        let colors = crate::motion::Colors::inheriting(&parent_colors, &parent_font, base);
        let measurement = measurements.get(id);
        // An SVG shape animates its attributes, not a style.
        let svg_attributes = crate::custom_elements::svg_tree::is_svg_element(tree, element)
            .then(|| element.custom_props());
        let inline = crate::text::inline::is_inline_wrapper(element);
        let state = match states.entry(id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let created = match svg_attributes {
                    Some(attributes) => {
                        crate::motion::MotionState::new_svg(source, attributes, colors.clone(), scripts.started)
                    }
                    None if inline => crate::motion::MotionState::new_inline(source, base, colors.clone(), scripts.started),
                    None => crate::motion::MotionState::new(
                        source,
                        base,
                        colors.clone(),
                        measurement.as_ref(),
                        painted,
                        scripts.started,
                    ),
                };
                match created {
                    Ok(state) => entry.insert(state),
                    Err(error) => {
                        log::warn!("Invalid motion description for element {id}: {error}");
                        entry.insert(crate::motion::MotionState::invalid(source, colors.clone(), scripts.started))
                    }
                }
            }
        };
        let synced = match svg_attributes {
            Some(attributes) => state.sync_svg(source, attributes, colors.clone(), scripts.started),
            None if inline => state.sync_inline(source, base, colors.clone(), scripts.started),
            None => state.sync(source, base, colors, measurement.as_ref(), painted, scripts.started),
        };
        if let Err(error) = synced {
            log::warn!("Invalid motion update for element {id}: {error}");
        }
        let gesture_base = match svg_attributes {
            Some(attributes) => crate::motion::GestureBase::Svg(attributes),
            None => crate::motion::GestureBase::Style(base),
        };
        let gesturing = state.set_gestures(gestures(id), gesture_base, measurement.as_ref(), painted, scripts.started);
        if let Err(error) = gesturing {
            log::warn!("Invalid motion gesture for element {id}: {error}");
        }
        // What a frame does for the animations goes first: what they leave on the tracks is what it samples.
        state.advance_scripts(id, now, scripts.drawing, scripts.events);
        let frame = state.frame(now);
        if frame.active {
            animating.push(id);
        }
        if frame.just_settled {
            settled.push((id, frame.generation));
        }
    }

    (animating, settled)
}

/// Whether the element `id` is `ancestor` or below it.
fn is_within(tree: &crate::retained_tree::RetainedTree, id: u64, ancestor: u64) -> bool {
    let mut current = Some(id);
    while let Some(id) = current {
        if id == ancestor {
            return true;
        }
        current = tree.elements.get(&id).and_then(|element| element.parent);
    }
    false
}

/// The payload of a DOM event that bubbles and cannot be cancelled, aimed at `id`, or `None` when
/// neither the element nor an ancestor listens for it.
pub(crate) fn bubbling_event_payload(
    tree: &crate::retained_tree::RetainedTree,
    id: u64,
    event_type: &str,
    build: impl FnOnce(&mut EventPayload),
) -> Option<EventPayload> {
    if !crate::events::path::path_listens(tree, id, event_type) {
        return None;
    }
    let mut payload = EventPayload {
        element_id: id as f64,
        event_type: event_type.to_string(),
        target: Some(id as f64),
        path: Some(
            crate::events::path::event_path(tree, id)
                .into_iter()
                .map(|id| id as f64)
                .collect(),
        ),
        ..Default::default()
    };
    build(&mut payload);
    Some(payload)
}

/// Emits a DOM event that bubbles and cannot be cancelled, aimed at `id`, when
/// the element or an ancestor listens for it.
pub(crate) fn emit_bubbling_event(
    callback: &Option<EventCallback>,
    tree: &crate::retained_tree::RetainedTree,
    id: u64,
    event_type: &str,
    build: impl FnOnce(&mut EventPayload),
) {
    let (Some(callback), Some(payload)) =
        (callback, bubbling_event_payload(tree, id, event_type, build))
    else {
        return;
    };
    callback(payload);
}

pub(crate) fn emit_transition_events(
    callback: &Option<EventCallback>,
    tree: &crate::retained_tree::RetainedTree,
    events: Vec<crate::motion::TransitionEvent>,
) {
    for event in events {
        emit_bubbling_event(callback, tree, event.id, event.kind.event_type(), |payload| {
            payload.property_name = Some(event.property_name());
            payload.elapsed_time = Some(event.elapsed);
            payload.pseudo_element = Some(String::new());
        });
    }
}

pub(crate) fn emit_layout_events(
    callback: &Option<EventCallback>,
    tree: &crate::retained_tree::RetainedTree,
    events: Vec<crate::motion::LayoutEvent>,
) {
    for event in events {
        let event_type = event.kind.event_type();
        let listens = tree
            .elements
            .get(&event.id)
            .is_some_and(|element| element.events().contains(event_type));
        if listens {
            emit_event_full(callback, event.id, event_type, |_| {});
        }
    }
}

pub(crate) fn emit_animation_events(
    callback: &Option<EventCallback>,
    tree: &crate::retained_tree::RetainedTree,
    events: Vec<crate::motion::AnimationEvent>,
) {
    for event in events {
        emit_bubbling_event(callback, tree, event.id, event.kind.event_type(), |payload| {
            payload.animation_name = Some(event.name);
            payload.elapsed_time = Some(event.elapsed);
            payload.pseudo_element = Some(String::new());
        });
    }
}

/// Tells JS a CSS animation or transition finished, was cancelled or became ready. The
/// payload has no path, so it reaches the element's own handlers only and no
/// ancestor, and it is not subject to a listener check: the `Animation` object
/// of `getAnimations()` listens by existing.
///
/// A finished or cancelled run is retired as it showed then, so JS can still read it until it
/// has consumed the event (`releaseAnimation`). `clock` turns the instants of the events into
/// the timeline time they carry.
fn emit_web_animation_event(
    callback: &Option<EventCallback>,
    retired: &mut crate::motion::web_animation::Retired,
    clock: &crate::automation::AutomationClock,
    event: crate::motion::web_animation::ApiEvent,
) {
    use crate::motion::web_animation::ApiEventKind;
    if callback.is_none() {
        return;
    }
    let timeline_time = clock.ms_of(event.info.at);
    let current_time = (event.kind == ApiEventKind::Finish).then_some(event.info.current_time);
    if event.kind != ApiEventKind::Ready {
        retired.retire(event.info);
    }
    emit_event_full(callback, event.element, event.kind.event_type(), |payload| {
        payload.animation_id = Some(event.run as f64);
        payload.current_time = current_time;
        payload.timeline_time = Some(timeline_time);
    });
}

/// What the CSS animations and transitions queued, in the order it happened: the DOM's events
/// of the two, each in its own order, with the events of the Web Animations objects between them
/// where they were made. Chrome tells a `finish` before the `animationend` it comes with, and a
/// pause that ran after the events of the frame.
pub(crate) fn emit_css_events(
    callback: &Option<EventCallback>,
    tree: &crate::retained_tree::RetainedTree,
    retired: &mut crate::motion::web_animation::Retired,
    clock: &crate::automation::AutomationClock,
    transitions: Vec<crate::motion::TransitionEvent>,
    animations: Vec<crate::motion::AnimationEvent>,
    mut web: Vec<crate::motion::web_animation::ApiEvent>,
) {
    enum Dom {
        Transition(crate::motion::TransitionEvent),
        Animation(crate::motion::AnimationEvent),
    }
    web.sort_by_key(|event| event.seq);
    let mut web = web.into_iter().peekable();
    let (late, dom): (Vec<_>, Vec<_>) = transitions
        .into_iter()
        .map(|event| (event.seq, event.late, Dom::Transition(event)))
        .chain(animations.into_iter().map(|event| (event.seq, event.late, Dom::Animation(event))))
        .partition(|(_, late, _)| *late);
    let tell = |event: Dom| match event {
        Dom::Transition(event) => emit_transition_events(callback, tree, vec![event]),
        Dom::Animation(event) => emit_animation_events(callback, tree, vec![event]),
    };
    for (seq, _, event) in dom {
        while let Some(earlier) = web.next_if(|event| event.seq < seq) {
            emit_web_animation_event(callback, retired, clock, earlier);
        }
        tell(event);
    }
    for event in web {
        emit_web_animation_event(callback, retired, clock, event);
    }
    for (_, _, event) in late {
        tell(event);
    }
}

pub(crate) fn emit_highlight_events(callback: &Option<EventCallback>, events: &[(u64, usize)]) {
    for &(id, total) in events {
        emit_event_full(callback, id, "highlight", |payload| {
            payload.match_count = Some(total as f64);
        });
    }
}

/// Resolve one element's `highlight` prop, reusing both cache levels.
///
/// Returns the context, plus the match count when `has_listener` and the result
/// differs from the last one this element reported. Identity, not count:
/// swapping a query for a different one with the same number of hits is still a
/// new result.
fn resolve_highlight(
    cache: &mut HashMap<u64, HighlightCacheEntry>,
    tree: &RetainedTree,
    id: u64,
    value: &serde_json::Value,
    theme: &Theme,
    has_listener: bool,
) -> Option<(Arc<crate::text::HighlightContext>, Option<usize>)> {
    let set = crate::text::HighlightSet::parse(value, theme)?;
    // `search_revision`, NOT `subtree_revision`: `highlight` is a custom prop,
    // so the general revision moves on every keystroke and this cache would
    // never hit for the one case it exists for.
    let revision = tree.elements.get(&id)?.search_revision;
    let matcher_hash = set.matcher_hash();

    let cached = cache
        .get(&id)
        .filter(|entry| entry.revision == revision && entry.matcher_hash == matcher_hash);
    let context = match cached {
        // Nothing moved at all. Returning the same `Arc` keeps the whole
        // subtree's inherited value identical, which the cache tests assert.
        Some(entry) if entry.context.set == set => entry.context.clone(),
        // Same matches, different colours or find cursor: reuse the located
        // matches and swap only the spec. No text is scanned.
        Some(entry) => {
            let context = Arc::new(crate::text::HighlightContext {
                declaration: id,
                set,
                matches: entry.context.matches.clone(),
            });
            cache.get_mut(&id)?.context = context.clone();
            context
        }
        None => {
            let groups = match cache.get(&id) {
                Some(entry) if entry.revision == revision => entry.groups.clone(),
                _ => Arc::new(crate::text::GroupList::collect(tree, id)),
            };
            let context = Arc::new(crate::text::HighlightContext {
                declaration: id,
                matches: Arc::new(crate::text::search::resolve(&groups, &set)),
                set,
            });
            let reported = cache.get(&id).and_then(|entry| entry.reported);
            cache.insert(
                id,
                HighlightCacheEntry {
                    revision,
                    groups,
                    matcher_hash,
                    context: context.clone(),
                    reported,
                },
            );
            context
        }
    };

    if !has_listener {
        return Some((context, None));
    }
    let identity = context.matches.identity();
    let entry = cache.get_mut(&id)?;
    if entry.reported == Some(identity) {
        return Some((context, None));
    }
    entry.reported = Some(identity);
    let total = context.matches.total;
    Some((context, Some(total)))
}

impl Drop for GpuixView {
    fn drop(&mut self) {
        crate::accessibility::links::forget_tree(self.tree_id);
    }
}

impl GpuixView {
    /// The instant the animations of `element` are read and commanded at: the time of the last
    /// frame, the timeline's, or the clock's `now` for an element that is dormant, since no frame
    /// is built for it and the last one may be any time ago.
    fn api_instant(&self, element: Option<u64>, now: web_time::Instant) -> Option<web_time::Instant> {
        match element {
            Some(element)
                if self.css_animations.is_dormant(element)
                    || self.css_transitions.is_dormant(element)
                    || (self.retain.is_dormant(element)
                        && self.motion_states.get(&element).is_some_and(crate::motion::MotionState::has_scripts)) =>
            {
                Some(now)
            }
            _ => self.frame_instant,
        }
    }

    /// The motion element an animation Motion would hand to the browser runs on.
    fn script_state(&self, id: u64) -> Option<(u64, &crate::motion::MotionState)> {
        self.motion_states.iter().find(|(_, state)| state.has_script(id)).map(|(element, state)| (*element, state))
    }

    /// The element a CSS animation or transition, or a script animation of the motion engine, runs on.
    fn element_of_web_animation(&self, id: u64) -> Option<u64> {
        self.css_transitions
            .element_of(id)
            .or_else(|| self.css_animations.element_of(id))
            .or_else(|| self.script_state(id).map(|(element, _)| element))
    }

    /// The Web Animations of `element`: its CSS transitions, then its CSS animations, each in composite order, then the
    /// animations of the motion engine in the order they were made, as of the last frame.
    pub(crate) fn web_animations(&self, element: u64, now: web_time::Instant) -> Vec<WebAnimationInfo> {
        // An element that is not in the tree has none, as Chrome's `getAnimations()` of a disconnected element is empty:
        // the animations a script left running on it (`CssAnimations::retain`) go on without being listed, and what
        // a state still holds until the next frame is not its either.
        if !self.tree.lock().unwrap().elements.contains_key(&element) {
            return Vec::new();
        }
        let Some(now) = self.api_instant(Some(element), now) else {
            return Vec::new();
        };
        let transitions = self.css_transitions.list(element, now);
        let animations = self.css_animations.list(element, now);
        let scripts = self.motion_states.get(&element).map(|state| state.script_list(now)).unwrap_or_default();
        // What the style let go of has no owner any more, which puts it among the animations of a script.
        let mut others: Vec<_> = self
            .css_transitions
            .list_disowned(element, now)
            .into_iter()
            .chain(self.css_animations.list_disowned(element, now))
            .chain(scripts)
            .collect();
        others.sort_by_key(|info| info.id);
        transitions
            .into_iter()
            .chain(animations)
            .chain(others)
            .map(|info| WebAnimationInfo::at(info, &self.clock))
            .collect()
    }

    /// The Web Animations of `root` and the elements below it, as `Element.getAnimations({ subtree: true })`
    /// lists them: every transition, then every animation, each kind in document order of the
    /// elements and in composite order within one. `None` for the root of the renderer lists the
    /// whole document. The elements are walked by `children`, the order of the DOM, not by `order`.
    pub(crate) fn web_animations_below(&self, root: Option<u64>, now: web_time::Instant) -> Vec<ElementWebAnimationInfo> {
        let order = self.tree.lock().unwrap().document_order(root);
        let mut listed = Vec::new();
        for element in &order {
            let Some(at) = self.api_instant(Some(*element), now) else { continue };
            listed.extend(self.css_transitions.list(*element, at).into_iter().map(|info| (*element, info)));
        }
        for element in &order {
            let Some(at) = self.api_instant(Some(*element), now) else { continue };
            listed.extend(self.css_animations.list(*element, at).into_iter().map(|info| (*element, info)));
        }
        // Script animations, and what the style let go of, come after both, in the order they were made
        // wherever they run.
        let mut scripts = Vec::new();
        for element in &order {
            let Some(at) = self.api_instant(Some(*element), now) else { continue };
            scripts.extend(self.css_transitions.list_disowned(*element, at).into_iter().map(|info| (*element, info)));
            scripts.extend(self.css_animations.list_disowned(*element, at).into_iter().map(|info| (*element, info)));
        }
        for element in &order {
            let (Some(state), Some(at)) = (self.motion_states.get(element), self.api_instant(Some(*element), now)) else {
                continue;
            };
            scripts.extend(state.script_list(at).into_iter().map(|info| (*element, info)));
        }
        scripts.sort_by_key(|(_, info)| info.id);
        listed.extend(scripts);
        listed
            .into_iter()
            .map(|(element, info)| ElementWebAnimationInfo {
                element_id: element as f64,
                info: WebAnimationInfo::at(info, &self.clock),
            })
            .collect()
    }

    /// `Element.animate()`: see `animateElement`. The caller requests the frame that paints it.
    pub(crate) fn animate_element(
        &mut self,
        element: u64,
        keyframes_json: &str,
        timing: WebAnimationTimingUpdate,
        now: web_time::Instant,
    ) -> std::result::Result<WebAnimationInfo, String> {
        if !self.tree.lock().unwrap().elements.contains_key(&element) {
            return Err(format!("Element {element} is not in the tree"));
        }
        let update = timing.into_update()?;
        let at = self.api_instant(Some(element), now).unwrap_or(now);
        let info = self.css_animations.animate(element, keyframes_json, update, at)?;
        Ok(WebAnimationInfo::at(info, &self.clock))
    }

    /// The run `id` as it is now, or as it showed when its finish or cancel
    /// was reported while JS has not consumed that event.
    pub(crate) fn web_animation(&self, id: u64, now: web_time::Instant) -> std::result::Result<WebAnimationInfo, String> {
        self.api_instant(self.element_of_web_animation(id), now)
            .and_then(|now| {
                self.css_transitions
                    .info(id, now)
                    .or_else(|| self.css_animations.info(id, now))
                    .or_else(|| self.script_state(id).and_then(|(_, state)| state.script_info(id, now)))
            })
            .or_else(|| self.retired_animations.get(id).cloned())
            .map(|info| WebAnimationInfo { orphaned: self.web_animation_orphaned(id), ..WebAnimationInfo::at(info, &self.clock) })
            .ok_or_else(|| unknown_web_animation(id))
    }

    /// Whether the element of the run `id` has left the tree, which is true from the batch that destroyed it and until
    /// the batch that makes it again, unlike `is_orphaned_run`, which the frame that sweeps and the one that builds move.
    fn web_animation_orphaned(&self, id: u64) -> bool {
        self.css_animations
            .element_of(id)
            .is_some_and(|element| !self.tree.lock().unwrap().elements.contains_key(&element))
    }

    /// The timing and computed timing of the run `id`, as of the last frame.
    pub(crate) fn web_animation_effect(&self, id: u64, now: web_time::Instant) -> std::result::Result<WebAnimationEffectInfo, String> {
        self.api_instant(self.element_of_web_animation(id), now)
            .and_then(|now| {
                self.css_transitions
                    .effect(id, now)
                    .or_else(|| self.css_animations.effect(id, now))
                    .or_else(|| self.script_state(id).and_then(|(_, state)| state.script_effect(id, now)))
            })
            .ok_or_else(|| unknown_web_animation(id))?
            .map(WebAnimationEffectInfo::from)
    }

    /// The keyframes of the run `id`.
    pub(crate) fn web_animation_keyframes(&self, id: u64) -> std::result::Result<Vec<WebAnimationKeyframeInfo>, String> {
        self.css_transitions
            .keyframes(id)
            .or_else(|| self.css_animations.keyframes(id))
            .or_else(|| self.script_state(id).and_then(|(_, state)| state.script_keyframes(id)))
            .ok_or_else(|| unknown_web_animation(id))?
            .map(|frames| frames.into_iter().map(WebAnimationKeyframeInfo::from).collect())
    }

    /// `effect.updateTiming(update)`. The caller requests the frame that paints it.
    pub(crate) fn update_web_animation_timing(
        &mut self,
        id: u64,
        update: WebAnimationTimingUpdate,
        now: web_time::Instant,
    ) -> std::result::Result<(), String> {
        let update = update.into_update()?;
        let at = self.api_instant(self.element_of_web_animation(id), now).ok_or_else(|| unknown_web_animation(id))?;
        if let Some((element, _)) = self.script_state(id) {
            let state = self.motion_states.get_mut(&element).expect("the state of an animation that was just found");
            state.script_update_timing(element, id, &update, at, &mut self.script_events);
            self.script_commanded.push(element);
            self.motion_synced = None;
            return Ok(());
        }
        self.css_transitions
            .update_timing(id, &update, at)
            .or_else(|| self.css_animations.update_timing(id, &update, at))
            .ok_or_else(|| unknown_web_animation(id))
    }

    /// The time of the timeline of the animations, in milliseconds on the clock of the renderer:
    /// the instant of the last frame, which is what everything the API reads is as of.
    pub(crate) fn web_animation_timeline_time(&self, now: web_time::Instant) -> f64 {
        self.clock.ms_of(self.frame_instant.unwrap_or(now))
    }

    /// JS consumed an event of the run `id`.
    pub(crate) fn release_web_animation(&mut self, id: u64) {
        self.retired_animations.release(id);
    }

    /// JS holds no `Animation` for the run `id` any more: what was kept of it for a command to
    /// bring back goes.
    pub(crate) fn forget_web_animation(&mut self, id: u64) {
        self.css_animations.forget(id);
        self.css_transitions.forget(id);
        if let Some((element, _)) = self.script_state(id) {
            self.motion_states.get_mut(&element).expect("the state of an animation that was just found").forget_script(id);
        }
    }

    /// Applies `command` at the time the animation reads as. The caller requests the frame that
    /// paints it.
    pub(crate) fn command_web_animation(
        &mut self,
        id: u64,
        command: crate::motion::web_animation::Command,
        now: web_time::Instant,
    ) -> std::result::Result<(), String> {
        if let Some((element, _)) = self.script_state(id) {
            let at = self.api_instant(Some(element), now).ok_or_else(|| unknown_web_animation(id))?;
            let state = self.motion_states.get_mut(&element).expect("the state of an animation that was just found");
            let outcome = state
                .script_command(element, id, command, at, &mut self.script_events)
                .unwrap_or_else(|| Err(unknown_web_animation(id)));
            self.script_commanded.push(element);
            // A held animation is not stepped by the frames, and a command can set it going.
            self.motion_synced = None;
            return outcome;
        }
        let outcome = self.api_instant(self.element_of_web_animation(id), now).and_then(|now| {
            self.css_transitions
                .command(id, command, now)
                .or_else(|| self.css_animations.command(id, command, now))
        });
        outcome.unwrap_or_else(|| Err(unknown_web_animation(id)))
    }

    /// `animation.startTime = start_time`, a time on the clock of the renderer.
    pub(crate) fn set_web_animation_start_time(
        &mut self,
        id: u64,
        start_time: Option<f64>,
        now: web_time::Instant,
    ) -> std::result::Result<(), String> {
        let at = self.api_instant(self.element_of_web_animation(id), now).ok_or_else(|| unknown_web_animation(id))?;
        let offset = start_time.map(|start| start - self.clock.ms_of(at));
        self.command_web_animation(id, crate::motion::web_animation::Command::SetStartTime(offset), now)
    }

    /// Tells what the CSS animations and transitions queued: see `emit_css_events`.
    pub(crate) fn emit_css_events(&mut self, callback: &Option<EventCallback>, tree: &crate::retained_tree::RetainedTree) {
        let mut web = self.css_animations.take_api_events();
        web.extend(self.css_transitions.take_api_events());
        web.append(&mut self.script_events);
        emit_css_events(
            callback,
            tree,
            &mut self.retired_animations,
            &self.clock,
            self.css_transitions.take_events(),
            self.css_animations.take_events(),
            web,
        );
    }

    /// Whether the pass about to be built is a layout pass a read forced rather than a frame
    /// that is drawn, which decides when the animations and transitions start and tell.
    pub(crate) fn note_pass(&mut self, window: &gpui::Window) {
        let layout_only = window.is_layout_pass();
        self.drawing = !layout_only;
        self.css_animations.set_layout_only(layout_only);
        self.css_transitions.set_layout_only(layout_only);
    }

    /// The instant the pass being built samples time at: a draw reads the clock, anything else
    /// (a layout a read forced, the reference of a verified frame) the instant of the draw
    /// before it. See `frame_instant`.
    pub(crate) fn pass_instant(&mut self, window: &gpui::Window) -> web_time::Instant {
        if window.is_retention_reference() {
            return self
                .frame_instant
                .expect("a reference pass is built right after the pass it is compared with");
        }
        if window.is_layout_pass() {
            let instant = self.read_instant().unwrap_or_else(|| self.clock.now());
            self.frame_instant = Some(instant);
            return instant;
        }
        let now = self.clock.now();
        self.frame_instant = Some(now);
        now
    }

    /// The instant a pass that only lays out would sample: the one of the last draw, but the clock's
    /// while a read has made animations or transitions in skipped content (`CssAnimations::hold`).
    /// Chrome draws frames for those whether or not the content renders and its animation clock is
    /// that of the last of them, while here nothing draws for runs that sleep.
    pub(crate) fn read_instant(&self) -> Option<web_time::Instant> {
        self.held_instant().or(self.frame_instant)
    }

    /// The clock's instant while a read has made runs that sleep, which the pass that made them
    /// answers the reads of as well, if the clock has not moved.
    pub(crate) fn held_instant(&self) -> Option<web_time::Instant> {
        (self.css_animations.holds_any() || self.css_transitions.holds_any()).then(|| self.clock.now())
    }

    fn apply_window_title(&mut self, window: &mut gpui::Window) {
        if let Some(title) = self.applied_window_title.to_apply(&self.window_title) {
            window.set_window_title(title);
        }
    }

    pub(crate) fn new(
        tree: Arc<Mutex<RetainedTree>>,
        event_callback: Option<EventCallback>,
        window_title: String,
        selection: SharedSelection,
        pointer_requests: crate::events::state::PointerRequests,
    ) -> Self {
        let routing = crate::events::keyboard::InputRouting::default();
        let tree_id = tree.lock().unwrap().id();
        Self {
            tree,
            tree_id,
            event_callback,
            window_title,
            applied_window_title: crate::window_title::AppliedWindowTitle::default(),
            routing: routing.clone(),
            key_down_interception: None,
            window_selection_change: false,
            window_selection_event_id: 0,
            window_appearance_change: false,
            window_appearance_event_id: 0,
            appearance_subscription: None,
            activity_subscription: None,
            bounds_subscription: None,
            media_viewport: gpui::Size::default(),
            media_features: crate::media::read_system_features(),
            #[cfg(target_os = "macos")]
            sheet_media_observer: None,
            simulated_platform: None,
            simulated_window_actions: None,
            resync_by_frame: false,
            frameless: false,
            window_media_change: false,
            #[cfg(target_os = "macos")]
            media_observer: None,
            #[cfg(target_os = "macos")]
            scroller_style_observer: None,
            scroller_style: None,
            reported_selection: None,
            focus_handles: HashMap::new(),
            pending_focus_element: None,
            focus: crate::focus::FocusState::with_modality(routing.modality().clone()),
            custom_registry: CustomElementRegistry::with_defaults(),
            scroll_handles: HashMap::new(),
            motion_states: HashMap::new(),
            motion_synced: None,
            motion_value_index: None,
            motion_values: Default::default(),
            keyframes: Default::default(),
            css_transitions: Default::default(),
            css_animations: Default::default(),
            retired_animations: Default::default(),
            script_events: Vec::new(),
            script_commanded: Vec::new(),
            drawing: true,
            contents_styles: Default::default(),
            measurements: Default::default(),
            layout_flips: Default::default(),
            hover_after_scroll: Default::default(),
            svg_trees: Default::default(),
            selection,
            virtual_lists: HashMap::new(),
            selection_drag_position: None,
            selection_scroll_list: None,
            selection_scroll_task: None,
            clock: crate::automation::AutomationClock::new(),
            frame_instant: None,
            dormant_wake: Default::default(),
            swept_at: 0,
            paint_statics: PaintStatics::default(),
            patch: crate::retain::Patching::new(),
            highlights: HashMap::new(),
            paint_reports: SharedPaintReports::default(),
            containers: Default::default(),
            retain: {
                let mut retain = crate::retain::Retain::new();
                retain.set_patch_roots(std::env::var_os("GPUIX_PATCH_OFF").is_none());
                retain
            },
            tapes: Default::default(),
            editing_caret: crate::editing::caret::EditingCaret::new(Theme::dark().caret),
            caret_handover: Default::default(),
            editing_pointer: Default::default(),
            pointer: Rc::new(RefCell::new(crate::events::state::PointerState::with_requests(
                pointer_requests,
            ))),
        }
    }

    /// Hands one pointer input to the dispatcher and delivers the events it
    /// produces. Runs deferred, after GPUI is done with the event. A button
    /// press does not come through here: its listener dispatches it at once.
    /// Says whether the input only changed how elements paint, for the caller to ask
    /// the window for a tick (`Output::paint`), and what the sheets restyled for it
    /// (`Output::live`), for the caller to invalidate the window with.
    pub(crate) fn handle_pointer(
        &mut self,
        mut sample: crate::events::dispatcher::PointerSample,
        cx: &mut gpui::Context<Self>,
    ) -> (bool, Dirty) {
        if let (Some(platform), crate::events::dispatcher::PointerAction::Move { .. }) =
            (&self.simulated_platform, &sample.action)
        {
            sample.movement = platform.movement();
        }
        let output = crate::events::listeners::dispatch_sample(&self.pointer, &self.tree, &sample);
        if output.restyle {
            cx.notify();
        }
        let repaint = !output.paint.is_empty();
        let live = output.live;
        if let Some(callback) = &self.event_callback {
            for payload in output.into_payloads() {
                callback(payload);
            }
        }
        (repaint, live)
    }

    pub(crate) fn set_live_image(
        &mut self,
        id: u64,
        image: std::sync::Arc<gpui::RenderImage>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> std::result::Result<(), String> {
        {
            let tree = self.tree.lock().unwrap();
            let element = tree
                .elements
                .get(&id)
                .ok_or_else(|| format!("Unknown element id {id}"))?;
            if element.element_type != "img" {
                return Err(format!(
                    "setImage is only valid on <img>, got <{}>",
                    element.element_type
                ));
            }
        }
        let previous = self.custom_registry.set_live_image(id, image)?;
        if let Some(previous) = previous {
            window.drop_image(previous).ok();
        }
        cx.notify();
        window.refresh();
        Ok(())
    }

    pub(crate) fn set_image_pixels(
        &mut self,
        id: u64,
        width: u32,
        height: u32,
        bytes: Vec<u8>,
        format: crate::custom_elements::img::PixelFormat,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> std::result::Result<(), String> {
        let image =
            crate::custom_elements::img::render_image_from_pixels(width, height, bytes, format)?;
        self.set_live_image(id, image, window, cx)
    }

    pub(crate) fn set_encoded_image(
        &mut self,
        id: u64,
        bytes: Vec<u8>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> std::result::Result<(), String> {
        let image = crate::custom_elements::img::render_image_from_encoded(
            bytes,
            cx.svg_renderer(),
        )?;
        self.set_live_image(id, image, window, cx)
    }

    /// Adds the fonts in `bytes` to the text system and repaints, so text that
    /// names one of them picks it up.
    pub(crate) fn register_font(
        &mut self,
        bytes: Vec<u8>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> std::result::Result<(), String> {
        crate::text::font_family::Fonts::of(cx).register(bytes)?;
        cx.notify();
        window.refresh();
        Ok(())
    }

    /// Scrolls for a key nothing consumed. See `GpuixRenderer::scroll_by_key`.
    pub(crate) fn scroll_by_key(&self, key: &str, shift: bool, window: &gpui::Window) -> bool {
        let key_name = key;
        let Some(key) = crate::scroll::KeyScroll::parse(key, shift) else {
            return false;
        };
        let tree = self.tree.lock().unwrap();
        let mut scrollers: Vec<(u64, &gpui::ScrollHandle)> = Vec::new();
        if let Some(focused) = self.focused_element_id(window) {
            let Some(element) = tree.elements.get(&focused) else {
                return false;
            };
            if crate::custom_elements::input_choice::is_text_editor(element)
                || (crate::html::editing::is_editable(&tree, focused)
                    && !crate::scroll::KeyScroll::scrolls_under_editable(key_name, shift))
                || crate::custom_elements::input_range::takes_key(element, key_name)
            {
                return false;
            }
            if key.activates_controls
                && (element.events().contains("click") || crate::html::activation_keys(element).is_some_and(|keys| keys.space))
            {
                return false;
            }
            let reaching = crate::layout::containing_block::reaching_ancestors(&tree, focused);
            for id in std::iter::once(focused).chain(reaching) {
                if let Some(handle) = self.scroll_handles.get(&id) {
                    scrollers.push((id, handle));
                }
            }
        } else {
            let pointer = window.mouse_position();
            let window_id = window.window_handle().window_id();
            let mut under_pointer: Vec<(f32, u64, &gpui::ScrollHandle)> = self
                .scroll_handles
                .iter()
                .filter_map(|(id, handle)| {
                    let port = handle.padding_box();
                    // The port is in the space the scroller lays out in, which a transform maps to the window.
                    let local = crate::automation::get_bounds(window_id, *id)?.to_local_point(pointer)?;
                    port.contains(&local).then(|| {
                        (f32::from(port.size.width) * f32::from(port.size.height), *id, handle)
                    })
                })
                .collect();
            under_pointer.sort_by(|a, b| a.0.total_cmp(&b.0));
            scrollers.extend(under_pointer.into_iter().map(|(_, id, handle)| (id, handle)));
        }
        crate::scroll::scroll_by_key(window.window_handle().window_id(), scrollers, key)
    }

    /// The DOM's `scrollIntoView`. Walks the scrollers around the element from the inside out
    /// and scrolls each until the element sits where `options` ask, using the element's painted
    /// box rather than its index among its siblings, so a descendant of any depth works.
    /// An element that has not been painted has no box to align, which only a virtual list's row
    /// can do without (it goes to the top). False if nothing scrolled.
    pub(crate) fn scroll_element_into_view(
        &self,
        window: &gpui::Window,
        id: u64,
        options: crate::scroll::IntoView,
    ) -> bool {
        let window_id = window.window_handle().window_id();
        let target = painted_rect(window_id, id);
        self.scroll_element_into_view_at(window, id, options, target)
    }

    /// [`Self::scroll_element_into_view`] for an element whose box the caller read, the box that
    /// holds it in the window. Each scroller takes the box that holds that one in its own space and
    /// hands the next the box that holds where its scroll left it, as Chrome does, so a turn between
    /// two scrollers makes the box a little larger each time.
    pub(crate) fn scroll_element_into_view_at(
        &self,
        window: &gpui::Window,
        id: u64,
        options: crate::scroll::IntoView,
        mut target: Option<crate::scroll::Rect>,
    ) -> bool {
        let window_id = window.window_handle().window_id();
        let tree = self.tree.lock().unwrap();
        let mut scrolled = false;
        let mut child = id;
        // Only the ancestors that move the element: an absolute one stays put under a static
        // scroller, and a fixed one under all of them.
        for ancestor_id in crate::layout::containing_block::reaching_ancestors(&tree, id) {
            if let Some(entry) = self.virtual_lists.get(&ancestor_id) {
                if let Some(index) = entry.logical_index_of(child) {
                    let viewport = entry.state.viewport_bounds();
                    // The viewport is in the space the list lays out in, and so is the row's box.
                    let row = match (
                        crate::automation::get_bounds(window_id, child),
                        crate::automation::get_bounds(window_id, ancestor_id),
                    ) {
                        (Some(row), Some(list)) => row.box_in(&list).map(Some),
                        _ => Some(None),
                    };
                    let offset = row.and_then(|row| {
                        crate::scroll::virtual_list_offset(
                            options.block,
                            row.map(|(_, y, _, height)| (y as f32, height as f32)),
                            (f32::from(viewport.origin.y), f32::from(viewport.size.height)),
                        )
                    });
                    if let Some(offset) = offset {
                        scrolled |= self.scroll_virtual_list_to_item(window_id, ancestor_id, index, offset);
                        // The row moves when the list does, and the list applies that on the
                        // next frame, so the scrollers around it have no box to align yet.
                        target = None;
                    }
                }
            } else if let (Some(handle), Some(window_box)) = (self.scroll_handles.get(&ancestor_id), target) {
                target = crate::scroll::scroll_in_its_space(window_id, ancestor_id, handle, window_box, options, &mut scrolled);
            }
            child = ancestor_id;
        }
        scrolled
    }

    pub(crate) fn set_selection_change_listener(&mut self, enabled: bool, event_id: u64) {
        self.window_selection_change = enabled;
        self.window_selection_event_id = event_id;
        self.reported_selection = None;
    }

    pub(crate) fn set_appearance_change_listener(&mut self, enabled: bool, event_id: u64) {
        self.window_appearance_change = enabled;
        self.window_appearance_event_id = event_id;
    }

    pub(crate) fn set_media_change_listener(&mut self, enabled: bool) {
        self.window_media_change = enabled;
        #[cfg(target_os = "macos")]
        {
            if !enabled {
                self.media_observer = None;
            } else if self.media_observer.is_none() {
                let callback = self.event_callback.clone();
                self.media_observer = Some(crate::media::MediaChangeObserver::new(move || {
                    crate::media::emit_media_change(&callback, "system");
                }));
            }
        }
    }

    /// The appearance half of `set_media_change_listener`: `prefers-color-scheme` changes
    /// with the window appearance. The test window has no OS notifications to observe, so it
    /// does not take the other half.
    #[cfg(feature = "test-support")]
    pub(crate) fn set_appearance_media_listener(&mut self, enabled: bool) {
        self.window_media_change = enabled;
    }

    /// How many frames have been painted, for a test that counts the draws a read caused.
    #[cfg(feature = "test-support")]
    pub(crate) fn painted_frame_count(&self) -> u64 {
        self.measurements.painted_frames()
    }

    /// Emit `appearanceChange` from GPUI's window appearance observer, not from
    /// render: the platform reports the change, so there is nothing to diff.
    pub(crate) fn observe_appearance(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.appearance_subscription =
            Some(cx.observe_window_appearance(window, |view, window, cx| {
                // `colorScheme: "light dark"` resolves against the appearance
                // while building, so a change has to rebuild even when no JS
                // listener asked for the event.
                cx.notify();
                view.sync_sheet_media(window, cx);
                if view.window_media_change {
                    crate::media::emit_media_change(&view.event_callback, "appearance");
                }
                if !view.window_appearance_change {
                    return;
                }
                let value = appearance_name(window.appearance()).to_string();
                emit_event_full(
                    &view.event_callback,
                    view.window_appearance_event_id,
                    "appearanceChange",
                    |payload| {
                        payload.value = Some(value);
                    },
                );
            }));
    }

    /// Emits `mediaChange` when the content size changes, which is what the size features of
    /// `matchMedia` read. The size is tracked whether or not anyone listens, so enabling the
    /// listener later does not report a resize that already happened.
    pub(crate) fn observe_viewport(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.media_viewport = window.viewport_size();
        // The window is being made and nothing is drawn yet, so what a flip would have to draw is.
        self.sheet_media_environment(window);
        self.bounds_subscription = Some(cx.observe_window_bounds(window, |view, window, cx| {
            view.sync_sheet_media(window, cx);
            if crate::media::viewport_resized(&mut view.media_viewport, window.viewport_size())
                && view.window_media_change
            {
                crate::media::emit_media_change(&view.event_callback, "resize");
            }
        }));
    }

    /// Rebuilds the window when the OS "Show scroll bars" setting changes, since the style
    /// decides whether bars take layout space.
    pub(crate) fn observe_scroller_style(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(target_os = "macos")]
        {
            let view = cx.weak_entity();
            let app = cx.to_async();
            self.scroller_style_observer =
                Some(crate::scrollbar::ScrollerStyleObserver::new(move || {
                    if let Err(error) = view.update(&mut app.clone(), |_, cx| cx.notify()) {
                        eprintln!("gpuix: could not rebuild after the scroll bar style changed: {error}");
                    }
                }));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
    }

    /// Uses `style` instead of the OS setting, for a renderer that must not depend on the
    /// machine it runs on.
    #[cfg(feature = "test-support")]
    pub(crate) fn force_scroller_style(&mut self, style: crate::scrollbar::ScrollerStyle) {
        self.scroller_style = Some(style);
    }

    pub(crate) fn set_frameless(&mut self, frameless: bool) {
        self.frameless = frameless;
    }

    pub(crate) fn set_resync_hover_by_frame(&mut self, by_frame: bool) {
        self.resync_by_frame = by_frame;
    }

    pub(crate) fn simulate_window_actions(
        &mut self,
        actions: crate::events::app_region::SimulatedWindowActions,
    ) {
        self.simulated_window_actions = Some(actions);
    }

    pub(crate) fn simulate_platform_pointer_lock(
        &mut self,
        platform: crate::events::pointer_lock::SimulatedPlatform,
    ) {
        self.simulated_platform = Some(platform);
    }

    /// Applies the pointer lock JS asked for and reports what came of it as
    /// `pointerlockchange` and `pointerlockerror`. Document-level events, so
    /// they name no element: JS reads the lock element from the renderer.
    pub(crate) fn apply_pointer_lock(&mut self, window: &mut gpui::Window, cx: &mut gpui::App) {
        use crate::events::pointer_lock::{apply, GpuiLock};
        let events = {
            let tree = self.tree.lock().unwrap();
            match self.simulated_platform.clone() {
                Some(mut platform) => apply(&mut self.pointer.borrow_mut(), &tree, &mut platform),
                None => apply(&mut self.pointer.borrow_mut(), &tree, &mut GpuiLock { window, cx }),
            }
        };
        for event in events {
            emit_event_full(&self.event_callback, 0, event.event_type(), |_| {});
        }
    }

    /// Send `keydown` for every keystroke, before GPUI binds it to an action.
    /// Call once, right after the view is created.
    pub(crate) fn install_key_interception(&mut self, window: &gpui::Window, cx: &mut gpui::App) {
        self.key_down_interception = Some(crate::events::keyboard::install_key_down(
            cx,
            window.window_handle().window_id(),
            self.tree.clone(),
            self.event_callback.clone(),
            self.routing.clone(),
            self.pointer.clone(),
        ));
    }

    /// Emit `selectionChange` when the selected range set changed this frame.
    ///
    /// Reads the same `SelectionState` as `getSelectedText`. Keyed on identity
    /// so an unchanged frame does not emit. Empty on mount is not a change.
    /// `reported_selection` is written only when an event is queued, so adding
    /// `onSelectionChange` later still reports a live selection.
    fn emit_selection_change(&mut self, callback: &Option<EventCallback>) {
        if !self.window_selection_change {
            return;
        }
        let selection = self.selection.lock();
        let identity = selection.identity();
        if self.reported_selection == Some(identity) {
            return;
        }
        if identity == 0 && self.reported_selection.is_none() {
            return;
        }
        let value = selection.selected_text();
        drop(selection);
        self.reported_selection = Some(identity);
        emit_event_full(
            callback,
            self.window_selection_event_id,
            "selectionChange",
            |payload| {
                payload.value = value;
            },
        );
    }

    fn build_virtual_child(
        &mut self,
        list_id: u64,
        index: usize,
        expected_child_id: u64,
        list_shape: u64,
        list_viewport: gpui::Size<gpui::Pixels>,
        list_path: Vec<u32>,
        list_hosts: Arc<[crate::text::selection::Host]>,
        inherited: Inherited,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        use gpui::prelude::*;

        let row_focus_handle = self.virtual_lists.get_mut(&list_id).and_then(|entry| {
            entry.seen_rows.insert(expected_child_id);
            (entry.child_at(index) == Some(expected_child_id))
                .then(|| {
                    index
                        .checked_sub(entry.window_start)
                        .and_then(|offset| entry.row_focus_handles.get(offset).cloned())
                })
                .flatten()
                .flatten()
        });

        let mut row_path = list_path;
        row_path.push(index as u32);
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let window_start = self
            .virtual_lists
            .get(&list_id)
            .map(|entry| entry.window_start)
            .unwrap_or(0);
        let child_matches = tree.elements.get(&list_id).and_then(|list| {
            index
                .checked_sub(window_start)
                .and_then(|offset| list.children.get(offset))
        }) == Some(&expected_child_id);
        if !child_matches {
            let height = self
                .virtual_lists
                .get(&list_id)
                .and_then(|entry| entry.config.estimated_item_height)
                .unwrap_or(1.0);
            return unmounted_virtual_row(height);
        }

        let window_id = window.window_handle().window_id();
        if self.tapes.row_built(window_id, window.retention_records(), list_id, index, expected_child_id) {
            self.retain.forget_left_rows(&[expected_child_id], &tree);
        }
        let callback = self.event_callback.clone();
        let now = self.pass_instant(window);
        let focus_styles = self.focus.styles(&tree, tree.keyboard_focus_dim());
        let pointer_state = self.pointer.clone();
        let pointer = pointer_state.borrow();
        crate::layout::box_generation::hold_display(&tree, self.css_transitions.held_displays());
        let (motion_animating, motion_settled) =
            self.sync_motions_for_build(&tree, window, now, &focus_styles, &pointer, Some(expected_child_id));
        let motion_active = !motion_animating.is_empty();
        let motion_values_active =
            sync_row_motion_values(&tree, &mut self.motion_values, expected_child_id, now);
        let mut highlight_events = Vec::new();

        // Re-resolve against the tree as it is NOW. gpui calls this during
        // layout and prepaint, after the root render returned, and on Windows
        // and Linux the Node thread can commit new text in between. Reusing the
        // captured ranges would paint a wash over the wrong glyphs, or at a byte
        // offset that is no longer a character boundary.
        let mut inherited = inherited;
        let viewport = window.viewport_size();
        inherited.lengths = inherited
            .lengths
            .with_viewport(f64::from(f32::from(viewport.width)), f64::from(f32::from(viewport.height)));
        if let Some(declaration) = inherited.highlight.as_ref().map(|ctx| ctx.declaration) {
            inherited.highlight = tree
                .elements
                .get(&declaration)
                .and_then(|element| element.custom_props().get("highlight"))
                .and_then(|value| {
                    resolve_highlight(
                        &mut self.highlights,
                        &tree,
                        declaration,
                        value,
                        &Theme::dark(),
                        false,
                    )
                })
                .map(|(context, _)| context);
        }

        crate::accessibility::links::sync(&tree);
        let activation = self.activation();
        let overdraw = self
            .virtual_lists
            .get(&list_id)
            .expect("a row is built for a list that is mounted")
            .config
            .overdraw;
        let scroller = crate::retain::Scroller::of_list(
            window.window_handle().window_id(),
            self.virtual_lists.get(&list_id).expect("a row is built for a list that is mounted").state.scroll_key(),
            list_viewport,
            gpui::px(overdraw),
            viewport,
        );
        let mut build_ctx = self.build_ctx(
            &tree,
            &callback,
            &activation,
            &pointer,
            &mut highlight_events,
            Fonts::of(cx),
            BuildStart {
                inherited,
                doc_path: row_path,
                doc_hosts: list_hosts,
                now,
                stacking_root: true,
                stacking_item: false,
                placed_by_parent: false,
                text_box_trim: Default::default(),
                focus_styles,
                control_styles: Default::default(),
                scroller: Some(scroller),
            },
        );
        build_ctx.retain.begin_row(list_shape, expected_child_id);
        let child = build_element(expected_child_id, &mut build_ctx, window, cx);
        build_ctx.retain.finish_row();
        drop(pointer);
        emit_highlight_events(&callback, &highlight_events);
        emit_motion_settled(&callback, &tree, &motion_settled);
        self.emit_css_events(&callback, &tree);
        emit_layout_events(&callback, &tree, self.layout_flips.take_events());
        let transitions_running = self.css_transitions.take_active();
        let other_running = self.css_animations.take_active() || motion_active || motion_values_active;
        // Rows built to be measured (the overdraw of a scroll, the rows a layout measures and drops) are not drawn, and their frame callbacks are dropped: what they run is asked
        // for by the frame that builds them to draw.
        if (transitions_running || other_running) && !window.is_measuring_rows() {
            self.retain.add_clock_asked(crate::retain::Asked { transitions: transitions_running, other: other_running });
            self.request_next_frame_after_draw(window, cx, crate::scroll::animating_in(window_id));
        }
        let Some(focus_handle) = row_focus_handle else {
            return child;
        };
        gpui::div()
            .id(gpui::SharedString::from(format!(
                "__gpuix_virtual_row_{}_{}",
                list_id, expected_child_id
            )))
            .w_full()
            .track_focus(&focus_handle)
            .child(child)
            .into_any_element()
    }

    /// The page's records of the rows a frame that moved the rows of a list in place took out of the frame.
    pub(crate) fn forget_left_rows(&mut self) {
        let left = self.tapes.take_left();
        let tree = self.tree.clone();
        self.retain.forget_left_rows(&left, &tree.lock().unwrap());
    }

    /// A frame moved the content of the scroller `translated` in place: the offset the next frame is compared with is the one it left.
    pub(crate) fn note_scrolls_translated(&mut self, translated: gpui::ScrollKey) {
        self.retain.note_scrolls_translated(&self.scroll_handles, translated);
    }

    pub(crate) fn scroll_virtual_list_to_item(
        &self,
        window: gpui::WindowId,
        id: u64,
        index: usize,
        offset_in_item: f32,
    ) -> bool {
        if !self.virtual_lists.contains_key(&id) {
            return false;
        }
        queue_virtual_list_scroll(window, id, index, offset_in_item);
        true
    }

    /// The list's logical scroll anchor as
    /// `[item_ix, offset_in_item_px, viewport_height_px]`.
    ///
    /// `item_ix == item count` is gpui's at-end sentinel (a bottom-aligned
    /// list resting at its very end); the viewport height is what lets a
    /// caller convert that into a position relative to the trailing rows.
    pub(crate) fn virtual_list_scroll_top(&self, id: u64) -> Option<[f64; 3]> {
        let state = &self.virtual_lists.get(&id)?.state;
        let top = state.logical_scroll_top();
        Some([
            top.item_ix as f64,
            f64::from(f32::from(top.offset_in_item)),
            f64::from(f32::from(state.viewport_bounds().size.height)),
        ])
    }

    /// The scroll handle of `id` unless the element has no box (`display: none` on it or above):
    /// there is nothing to scroll, and a script's `scrollTo` or `scrollTop` does nothing.
    pub(crate) fn scrollable_handle(&self, id: u64) -> Option<&gpui::ScrollHandle> {
        let handle = self.scroll_handles.get(&id)?;
        crate::scroll::has_scrolling_box(&self.tree.lock().unwrap(), id).then_some(handle)
    }

    /// Writes the scroll position of the list `id`: whether it moved, or `None` if `id` is not a list.
    pub(crate) fn write_virtual_list(
        &self,
        window: gpui::WindowId,
        metrics_current: bool,
        id: u64,
        top: Option<f64>,
    ) -> Option<bool> {
        let entry = self.virtual_lists.get(&id)?;
        Some(crate::scroll_write::write_list(window, metrics_current, id, &entry.state, Some(&entry.reporter), top))
    }

    pub(crate) fn virtual_list_position(&self, id: u64) -> Option<[f64; 2]> {
        Some(crate::scroll::list_position(&self.virtual_lists.get(&id)?.state))
    }

    pub(crate) fn reveal_virtual_list_ancestor(&self, window: gpui::WindowId, id: u64) -> bool {
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let mut current = id;
        let location = loop {
            let Some(parent_id) = tree
                .elements
                .get(&current)
                .and_then(|element| element.parent)
            else {
                break None;
            };
            if let Some(entry) = self.virtual_lists.get(&parent_id) {
                break entry.logical_index_of(current).map(|index| (parent_id, index));
            }
            current = parent_id;
        };
        drop(tree);

        let Some((list_id, index)) = location else {
            return false;
        };
        self.scroll_virtual_list_to_item(window, list_id, index, 0.0)
    }
}

/// Everything `build_element` threads through the tree.
///
/// Split into a struct because the recursion needs eight-plus shared references
/// and adding one more to every call site is how this file rots. `window` and
/// `cx` stay separate parameters: they are `&mut` and gpui reborrows them.
pub(crate) struct BuildCtx<'a> {
    pub tree: &'a RetainedTree,
    /// The tree as the view holds it, for what runs after the build (`scroll::translated`).
    pub tree_handle: Arc<Mutex<RetainedTree>>,
    /// The list item being built whose `inside` marker takes room at the start of its first
    /// paragraph, and the room it takes once its element is laid out.
    pub inside_marker: Option<(u64, crate::layout::list_marker_paint::Room)>,
    /// The fonts of the App the build is for, which `font-family` lists resolve against.
    pub fonts: Fonts,
    pub event_callback: &'a Option<EventCallback>,
    pub activation: &'a crate::events::activation::Activation,
    pub focus_handles: &'a HashMap<u64, gpui::FocusHandle>,
    pub scroll_handles: &'a mut HashMap<u64, gpui::ScrollHandle>,
    pub custom_registry: &'a mut CustomElementRegistry,
    virtual_lists: &'a mut HashMap<u64, VirtualListEntry>,
    pub motion_states: &'a mut HashMap<u64, crate::motion::MotionState>,
    motion_values: &'a crate::motion::MotionValueStore,
    pub(crate) css_transitions: &'a mut crate::motion::CssTransitions,
    pub(crate) css_animations: &'a mut crate::motion::CssAnimations,
    contents_styles: &'a mut HashMap<u64, Arc<ContentsFrame>>,
    keyframes: &'a crate::motion::KeyframesRegistry,
    pub measurements: &'a crate::motion::measure::Measurements,
    layout_flips: &'a crate::motion::LayoutFlips,
    svg_trees: &'a mut crate::custom_elements::svg_tree::SvgTrees,
    pub now: web_time::Instant,
    pub selection: SharedSelection,
    /// Child indices from the root to the element being built, in the retained tree: the document
    /// position selection and find order text by. A virtual-list row starts at its list's.
    pub doc_path: Vec<u32>,
    /// The paragraphs whose atomic inlines the element being built is inside, see
    /// [`crate::text::selection::DocPath`].
    pub doc_hosts: Arc<[crate::text::selection::Host]>,
    /// The line of text the inline content of the atomic inline being built continues, see
    /// [`crate::text::selection::RegisteredText::line`]. The first paragraph the box builds takes it.
    pub inline_line: Option<Arc<str>>,
    /// Inherited text state, resolved the way CSS inherits it. The renderer's
    /// own theme only seeds the root selection wash; custom elements resolve
    /// their own theme from their `theme` prop.
    pub inherited: Inherited,
    /// Persistent `highlight` caches, keyed by the declaring element.
    highlights: &'a mut HashMap<u64, HighlightCacheEntry>,
    paint_reports: &'a SharedPaintReports,
    containers: &'a crate::layout::container::ContainerStore,
    /// `onHighlight` payloads queued during the build.
    ///
    /// Never emitted inline: a handler that calls `setState` repaints, which
    /// would re-enter the build and emit again. They are flushed once the root
    /// build has returned.
    highlight_events: &'a mut Vec<(u64, usize)>,
    /// See `crate::focus::FocusState::styles`.
    pub focus_styles: crate::focus::FocusStyles,
    /// The ancestors of the form controls, for `hasDisabled` and `hasEnabled`.
    pub control_styles: crate::retained_tree::ControlStyles,
    /// Which elements are hovered or pressed, for their `hover` / `active` styles.
    pub pointer: &'a crate::events::state::PointerState,
    /// Inheritable style of the `display: contents` ancestors of the child about to be
    /// built, taken by `build_element`.
    pub contents_overlay: Option<Box<StyleDesc>>,
    /// `layout::contents::Overlay::key` of the overlay, set with it.
    pub contents_key: u64,
    /// What runs on the `display: contents` elements of the overlay (`retain::Dynamic` bits), set
    /// with it.
    pub contents_dynamic: u8,
    /// Set to an `<anchored>` element's id while building its direct children, taken by
    /// `build_element` to resolve `anchor-size()`.
    pub anchor_scope: Option<u64>,
    /// Set while building the first element of a build (the window root, a virtual-list row),
    /// which has no stacking context around it. Taken by `build_element`.
    pub stacking_root: bool,
    /// Set while building a child of a flex or grid container, which its `z-index` applies to
    /// without a `position`. Taken by `build_element`.
    pub stacking_item: bool,
    /// Set while building a block child that the box of its parent lays out and is the containing
    /// block of (`layout::containing_block::is_placed_by`). Taken by `build_element`.
    pub placed_by_parent: bool,
    /// Set while building an atomic inline, taken by `build_element`, which takes the
    /// margin and a percentage width off its style into `atomic_extracted`.
    pub atomic_root: bool,
    pub atomic_extracted: Option<crate::text::atomic::Extracted>,
    /// Whether the block container the atomic inline is in has a definite height, which a
    /// percentage `top` or `bottom` of its `position: relative` is of.
    pub atomic_height_definite: bool,
    /// The cells the atomic inlines of the paragraphs of the host being built read the
    /// content height of their containing block from, which the host writes in prepaint.
    pub containing_heights: Vec<Rc<Cell<gpui::Pixels>>>,
    /// The flex or grid container whose first item `build_content` is to watch, for the
    /// baseline of an `inline-flex` or `inline-grid` box.
    pub baseline_probe: Option<crate::text::atomic::Probe>,
    /// What the tables with collapsed borders built so far gave their parts.
    pub collapsed: crate::layout::table::Collapsed,
    /// The ends of the lines of the next element built that an ancestor's `text-box-trim`
    /// reaches through the blocks between. Taken by `build_element`.
    pub text_box_trim: gpui::TextBoxTrim,
    /// What the element being built has under it so far: how far it draws past its boxes, and
    /// whether gpui may skip it outside its clip. See `layout::cull`.
    pub subtree: crate::layout::cull::Subtree,
    /// The scroller the element being built is inside of, see `retain::Scroller`.
    pub scroller: Option<crate::retain::Scroller>,
    /// What this build is recording for the next, see `retain`.
    pub retain: &'a mut crate::retain::Retain,
    /// See `GpuixView::tapes`.
    pub tapes: &'a crate::tape::Tapes,
    /// See `GpuixView::editing_caret`.
    pub editing_caret: Rc<crate::editing::caret::EditingCaret>,
    /// The tree `tree` was read from, for the text input of an editing host, which asks it again
    /// when the platform does.
    pub shared_tree: Arc<Mutex<RetainedTree>>,
}

impl BuildCtx<'_> {
    /// Where the element being built sits in the document, which orders its text in selection and find.
    pub fn doc_path(&self) -> crate::text::selection::DocPath {
        crate::text::selection::DocPath::new(self.doc_hosts.clone(), self.doc_path.as_slice().into())
    }

    /// What element `id` computes to for its `var()`: the custom properties it computes to (the
    /// focus variants that apply to it included) and `style` with them substituted, `None` when it
    /// holds no `var()`. `self.inherited` is the element's parent's.
    pub(crate) fn substitute_vars(
        &self,
        id: u64,
        style: Option<&StyleDesc>,
    ) -> (Option<Box<StyleDesc>>, crate::css::custom_properties::CustomProperties) {
        crate::css::var_substitution::substitute_for_element(
            &self.focus_styles,
            self.focus_handles.contains_key(&id),
            id,
            style,
            &self.inherited.custom,
        )
    }

    /// The states of `id` that `style` has a refinement for. Nothing applies in
    /// an inert subtree: nothing in it can be hovered, and it also ignores a
    /// group outside it.
    pub(crate) fn pointer_states(
        &self,
        id: u64,
        style: &StyleDesc,
        inert: bool,
    ) -> crate::events::state_styles::PointerStates {
        pointer_states_of(
            &self.inherited,
            self.pointer,
            &self.focus_styles,
            ControlSource { tree: self.tree, styles: &self.control_styles },
            id,
            style,
            inert,
        )
    }

    /// The states of an inline box, for the style it shows.
    fn inline_states(&self) -> impl Fn(u64, &StyleDesc) -> crate::events::state_styles::PointerStates + '_ {
        move |id: u64, style: &StyleDesc| {
            let id = crate::layout::generated::state_owner(id);
            let inert = self
                .tree
                .elements
                .get(&id)
                .is_some_and(crate::retained_tree::RetainedElement::has_inert_prop);
            self.focus_styles
                .states_of(id, style, self.pointer_states(id, style, inert))
        }
    }

    /// The transitions and animations of the colours of the inline boxes of
    /// `paragraph`, stepped to this frame.
    fn inline_styles(&mut self, paragraph: &crate::text::inline::Paragraph) -> crate::motion::InlineStyles {
        // Field by field: the closure reads what the timeline does not borrow.
        let tree = self.tree;
        let inherited = &self.inherited;
        let pointer = self.pointer;
        let focus_styles = &self.focus_styles;
        let controls = &self.control_styles;
        let states = |id: u64, style: &StyleDesc| {
            let id = crate::layout::generated::state_owner(id);
            let inert = tree
                .elements
                .get(&id)
                .is_some_and(crate::retained_tree::RetainedElement::has_inert_prop);
            focus_styles.states_of(
                id,
                style,
                pointer_states_of(
                    inherited,
                    pointer,
                    focus_styles,
                    ControlSource { tree, styles: controls },
                    id,
                    style,
                    inert,
                ),
            )
        };
        crate::motion::InlineStyles::resolve(
            tree,
            paragraph,
            &inherited.colors,
            &inherited.parent_values(),
            &states,
            crate::motion::Timeline {
                values: &*self.motion_values,
                transitions: &mut *self.css_transitions,
                animations: &mut *self.css_animations,
                keyframes: self.keyframes,
                motion: &*self.motion_states,
                now: self.now,
            },
        )
    }
}

/// Where `:disabled` and `:enabled` are read from.
struct ControlSource<'a> {
    tree: &'a crate::retained_tree::RetainedTree,
    styles: &'a crate::retained_tree::ControlStyles,
}

impl ControlSource<'_> {
    /// `disabled`, `enabled`, `hasDisabled` and `hasEnabled` of `id`, for the ones `style` declares.
    /// Not pointer state: an `inert` subtree keeps them, as `:disabled` still matches in one.
    fn states(&self, id: u64, style: &StyleDesc) -> crate::events::state_styles::PointerStates {
        let control = (style.disabled.is_some() || style.enabled.is_some())
            .then(|| self.tree.elements.get(&id)?.control_disabled())
            .flatten();
        crate::events::state_styles::PointerStates {
            disabled: style.disabled.is_some() && control == Some(true),
            enabled: style.enabled.is_some() && control == Some(false),
            has_disabled: style.has_disabled.is_some() && self.styles.has_disabled(self.tree, id),
            has_enabled: style.has_enabled.is_some() && self.styles.has_enabled(self.tree, id),
            ..Default::default()
        }
    }
}

fn pointer_states_of(
    inherited: &Inherited,
    pointer: &crate::events::state::PointerState,
    focus: &crate::focus::FocusStyles,
    controls: ControlSource,
    id: u64,
    style: &StyleDesc,
    inert: bool,
) -> crate::events::state_styles::PointerStates {
    let controls = controls.states(id, style);
    if inert || inherited.inert {
        return controls;
    }
    let followed = |refinement: &Option<Box<StyleDesc>>| {
        refinement
            .as_deref()
            .map(|refinement| inherited.group_state(&refinement.followed_group()))
    };
    crate::events::state_styles::PointerStates {
        hovered: style.hover.is_some() && pointer.is_hovered(id),
        active: style.active.is_some() && pointer.is_active(id),
        group_hovered: followed(&style.group_hover).is_some_and(|group| group.hovered),
        group_active: followed(&style.group_active).is_some_and(|group| group.active),
        group_focused_within: followed(&style.group_focus_within)
            .is_some_and(|group| group.focused_within),
        has_hovered: style.has_hover.is_some() && pointer.has_hovered(id),
        has_active: style.has_active.is_some() && pointer.has_active(id),
        has_focused: style.has_focus.is_some() && focus.has_focus(id),
        ..controls
    }
}

/// Style properties that cascade into descendants.
///
/// Not `Copy`: `highlight` holds an `Arc`. Every call site must clone
/// explicitly, including the deferred `build_virtual_child` callback, which gpui
/// may run more than once per frame.
#[derive(Clone)]
pub(crate) struct Inherited {
    /// False once an ancestor sets `userSelect: "none"`.
    pub selectable: bool,
    /// True below an element with the `inert` prop, which wins over any
    /// `pointerEvents` or `userSelect` of its descendants.
    pub inert: bool,
    /// Selection wash colour for this subtree.
    pub selection_wash: gpui::Hsla,
    /// The nearest ancestor's `highlight`, resolved. `None` in every app that
    /// does not use search. It carries the declaring element id, which is what
    /// a virtual-list row re-resolves against: that row is built after the root
    /// render returns, and on Windows and Linux the Node thread can edit text
    /// in between, so a stale range would paint over the wrong glyphs.
    pub highlight: Option<Arc<crate::text::HighlightContext>>,
    /// True below an element with `pointerEvents: "none"` and above any
    /// descendant that sets `auto` again, as in CSS where it is inherited.
    /// Always true in an inert subtree: `auto` does not reopen it.
    pub pointer_events_none: bool,
    /// The nearest `appRegion` above, itself included. Always `None` unless the window is
    /// frameless: a window with a titlebar of its own has nothing to drag.
    pub app_region: Option<AppRegion>,
    /// Whether this window has regions at all (`titlebarTransparent`).
    pub(crate) frameless: bool,
    /// Computed `color` and `colorScheme`, which `currentColor` and
    /// `light-dark()` resolve against.
    pub colors: crate::color::ColorContext,
    /// Computed `font-size`, root font size and viewport, which `em`, `rem` and
    /// the viewport units resolve against. The viewport is read again on every
    /// build, including a virtual list's rows.
    pub lengths: LengthContext,
    /// Computed `font-weight`, which an unset one of a transition or motion starts from.
    pub font_weight: f64,
    /// Computed `text-underline-offset`, which an underline takes from the box
    /// that declares it.
    pub underline_offset: crate::css::text_underline_offset::TextUnderlineOffset,
    /// Computed `visibility` is hidden, which an unset one of a transition or motion starts from.
    pub visibility_hidden: bool,
    /// An element above, or the one built, sets `visibility` (hidden or not) in the style it is built with or in any block that
    /// can be laid over it, or can have it set by an animation (`layout::stacking::may_set_visibility`; Motion is added by the
    /// build): a hidden element is a lift barrier for everything it holds, `visible` ones too, so what is below one is not lifted
    /// into a context above it. Where this is set no element is made a context for what it lifts (`Retain::forms_pseudo_context`):
    /// paint would differ from the build before it.
    pub visibility_set: bool,
    /// The multiplier of the computed `line-height` when it is unitless, which an unset one of a
    /// transition or motion starts from.
    pub line_height: Option<f64>,
    /// The farthest an underline of an element above, or of this one, is put from its baseline
    /// and thick, in px, which a text below inks past the box of its line by (culling).
    pub underline_reach: f32,
    /// No element has been built yet: the next one is the root, whose computed
    /// font size becomes the `rem`.
    pub(crate) above_root: bool,
    /// `fontVariantNumeric` and `fontFeatureSettings` as inherited so far.
    pub font_state: crate::css::font_features::FontFeatureState,
    /// Computed `font-variation-settings`, which an unset one of a transition or motion starts from.
    pub computed_variations: gpui::FontVariations,
    /// The combined features, only on the element whose style declares one of the
    /// two: gpui inherits a text style on its own, so descendants add nothing.
    pub font_features: Option<gpui::FontFeatures>,
    /// `fontVariationSettings`, only on the element whose style declares it, as with
    /// `font_features`.
    pub font_variations: Option<gpui::FontVariations>,
    /// The nearest ancestor's `interpolateSize`.
    pub interpolate_size: crate::motion::InterpolateSize,
    /// `border-spacing`, `border-collapse`, `caption-side` and `empty-cells`, which inherit.
    pub table: crate::css::table::TableInherited,
    /// `direction` and `text-align`, which resolves against it.
    pub direction: crate::css::direction::Inherited,
    /// `list-style-type` and `list-style-position`, which a list item's marker is made from.
    pub list_style: crate::css::list_style::ListStyleInherited,
    /// The row and cell of a table the element is in, for copied text.
    pub table_row: Option<u64>,
    pub table_cell: Option<crate::text::selection::TableCell>,
    /// What the parent is as a containing block, which decides whether a
    /// percentage `height` of a child has anything to resolve against.
    pub container: crate::motion::containing::Container,
    /// The `group` declarations above this element, nearest first, with the
    /// state their `groupHover` / `groupActive` / `groupFocusWithin` followers read.
    pub groups: Option<Arc<GroupScope>>,
    /// The query containers above this element, nearest first, which its `@container`
    /// blocks are evaluated against and its container units are fractions of.
    pub containers: Option<Arc<crate::layout::container::ContainerScope>>,
    /// The container this element is, once it is built. Its children's `containers` begin
    /// with it (`enter_children`); the element's own style never sees it.
    pub(crate) self_container: Option<Arc<crate::layout::container::ContainerScope>>,
    /// The custom properties (`--name`) this element computes to, which `style()` queries read.
    pub custom: crate::css::custom_properties::CustomProperties,
    /// Counts the clones of this struct for the test renderer. Carries no data.
    clone_probe: crate::perf_counters::CloneProbe<{ crate::perf_counters::INHERITED }>,
}

/// One `group` declaration on the way down the tree.
pub(crate) struct GroupScope {
    pub(crate) name: gpui::SharedString,
    pub(crate) state: GroupState,
    pub(crate) parent: Option<Arc<GroupScope>>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct GroupState {
    pub(crate) hovered: bool,
    pub(crate) active: bool,
    /// The group element or a descendant has focus, the source `focusWithin` reads.
    pub(crate) focused_within: bool,
}

impl Inherited {
    /// The values the element being built inherits from its parent.
    fn parent_values(&self) -> crate::motion::ParentValues {
        crate::motion::ParentValues {
            lengths: self.lengths,
            above_root: self.above_root,
            weight: self.font_weight,
            variations: self.computed_variations.clone(),
            inheritable: crate::motion::Inheritable {
                underline_offset: self.underline_offset.clone(),
                table: self.table,
                pointer_events_none: self.pointer_events_none,
                visibility_hidden: self.visibility_hidden,
                line_height: self.line_height,
            },
            custom: self.custom.clone(),
        }
    }

    /// The state of the nearest ancestor `group` called `name`; all false when
    /// no ancestor declares it.
    fn group_state(&self, name: &gpui::SharedString) -> GroupState {
        let mut scope = self.groups.as_deref();
        while let Some(group) = scope {
            if group.name == *name {
                return group.state;
            }
            scope = group.parent.as_deref();
        }
        GroupState::default()
    }

    /// The tree's `@property` registrations in force at the top of it: what an element computes its
    /// custom properties to starts from their initial values.
    pub(crate) fn with_registered_properties(mut self, tree: &crate::retained_tree::RetainedTree) -> Self {
        self.custom = crate::css::custom_properties::CustomProperties::with_registered(tree.sheets.registered.clone());
        self
    }

    pub(crate) fn root(
        theme: &Theme,
        appearance: gpui::WindowAppearance,
        frameless: bool,
        viewport: gpui::Size<gpui::Pixels>,
    ) -> Self {
        let mut wash = theme.accent;
        wash.a = 0.35;
        Self {
            selectable: true,
            inert: false,
            selection_wash: wash,
            highlight: None,
            pointer_events_none: false,
            app_region: None,
            frameless,
            colors: crate::color::ColorContext::root(color_scheme_of(appearance)),
            lengths: LengthContext::initial(
                f64::from(f32::from(viewport.width)),
                f64::from(f32::from(viewport.height)),
            ),
            font_weight: crate::motion::INITIAL_FONT_WEIGHT,
            underline_offset: Default::default(),
            visibility_hidden: false,
            visibility_set: false,
            line_height: None,
            underline_reach: 0.0,
            above_root: true,
            font_state: Default::default(),
            font_features: None,
            font_variations: None,
            computed_variations: Default::default(),
            interpolate_size: Default::default(),
            table: Default::default(),
            direction: Default::default(),
            list_style: Default::default(),
            table_row: None,
            table_cell: None,
            container: crate::motion::containing::Container::WINDOW,
            groups: None,
            containers: None,
            self_container: None,
            clone_probe: Default::default(),
            custom: Default::default(),
        }
    }

    /// The containers the children of the element this is the context of are in: the element
    /// itself, if it is one, then the ones above it.
    fn container_chain(&self) -> Option<&crate::layout::container::ContainerScope> {
        self.self_container.as_deref().or(self.containers.as_deref())
    }

    /// The containers a query of the element being built is evaluated against. The element this is
    /// the context of is their parent, so `style()` with no name asks what it computes to.
    fn chain(&self) -> crate::layout::container::Chain<'_> {
        crate::layout::container::Chain {
            scopes: self.container_chain(),
            parent_custom: &self.custom,
            parent_lengths: self.lengths,
        }
    }

    /// What the children of the element this is the context of inherit as far as query
    /// containers go: the element itself, if it is one.
    fn enter_children(mut self) -> Self {
        if let Some(scope) = self.self_container.take() {
            self.lengths = scope.descendant_lengths(self.lengths);
            self.containers = Some(scope);
        }
        self
    }

    /// The custom properties an element styled by `style` computes to, below this context.
    fn custom_of(&self, style: Option<&StyleDesc>) -> crate::css::custom_properties::CustomProperties {
        match style.and_then(|style| style.custom_properties.as_ref()) {
            Some(declared) => self.custom.descend(declared),
            None => self.custom.inherit(),
        }
    }

    /// Apply the inheritable parts of `style` for the subtree below it.
    pub(crate) fn descend(self, style: Option<&StyleDesc>, inert: bool) -> Self {
        let custom = self.custom_of(style);
        self.descend_with_custom(style, inert, custom)
    }

    /// [`descend`](Self::descend) for an element whose `custom`, what `custom_of` says of its
    /// style, is known already: its `var()` was substituted from it.
    pub(crate) fn descend_with_custom(
        mut self,
        style: Option<&StyleDesc>,
        inert: bool,
        custom: crate::css::custom_properties::CustomProperties,
    ) -> Self {
        self = self.enter_children();
        self.custom = custom;
        self.lengths = self
            .lengths
            .descend_style(style, self.above_root);
        self.above_root = false;
        self.font_features = None;
        self.font_variations = None;
        self.container = self.container.within(style.unwrap_or(&EMPTY_STYLE));
        self.direction = self.direction.descend(style.unwrap_or(&EMPTY_STYLE));
        self.inert |= inert;
        if self.inert {
            self.selectable = false;
            self.pointer_events_none = true;
        }
        let Some(style) = style else { return self };
        self.underline_offset = self
            .underline_offset
            .inherit(style.text_underline_offset.as_ref(), &self.lengths);
        match style.visibility.as_deref() {
            Some("hidden") => self.visibility_hidden = true,
            Some("visible") => self.visibility_hidden = false,
            _ => {}
        }
        self.visibility_set |= crate::layout::stacking::may_set_visibility(style);
        match &style.line_height {
            Some(crate::css::line_height::LineHeight::Multiplier(multiplier)) => self.line_height = Some(*multiplier),
            Some(_) => self.line_height = None,
            None => {}
        }
        self.underline_reach = self.underline_reach.max(crate::layout::cull::line_reach(
            style,
            &self.underline_offset,
            &self.lengths,
        ));
        if let Some(weight) = &style.font_weight {
            self.font_weight = f64::from(parse_font_weight(weight).0);
        }
        (self.font_state, self.font_features) = self.font_state.descend(
            style.font_variant_numeric.as_deref(),
            style.font_feature_settings.as_deref(),
        );
        self.font_variations = style.font_variation_settings.as_ref().map(|settings| settings.variations());
        if let Some(variations) = &self.font_variations {
            self.computed_variations = variations.clone();
        }
        match style.user_select.as_deref() {
            Some("none") => self.selectable = false,
            Some("text") | Some("auto") if !self.inert => self.selectable = true,
            _ => {}
        }
        self.colors = self.colors.descend(style);
        if let Some(color) = style
            .selection_color
            .as_deref()
            .and_then(|value| self.colors.resolve(value))
        {
            self.selection_wash = color.into();
        }
        match style.pointer_events.as_deref() {
            Some("none") => self.pointer_events_none = true,
            Some("auto") => self.pointer_events_none = self.inert,
            _ => {}
        }
        if self.frameless {
            self.app_region = style
                .app_region
                .as_deref()
                .and_then(AppRegion::parse)
                .or(self.app_region);
        }
        if let Some(interpolate_size) = crate::motion::InterpolateSize::declared(style) {
            self.interpolate_size = interpolate_size;
        }
        self.table = self.table.descend(style, &self.lengths);
        self.list_style = self.list_style.descend(style);
        self
    }
}

fn json_usize(value: &serde_json::Value) -> Option<usize> {
    value
        .as_u64()
        .map(|n| n as usize)
        .or_else(|| {
            value
                .as_f64()
                .filter(|n| *n >= 0.0 && n.is_finite())
                .map(|n| n as usize)
        })
        .or_else(|| value.as_i64().filter(|n| *n >= 0).map(|n| n as usize))
}

fn window_start_from_element(element: &crate::retained_tree::RetainedElement) -> usize {
    element
        .custom_props()
        .get("windowStart")
        .and_then(json_usize)
        .unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq)]
struct VirtualListConfig {
    alignment: gpui::ListAlignment,
    follow_tail: bool,
    overdraw: f32,
    estimated_item_height: Option<f32>,
    item_count: Option<usize>,
}

impl VirtualListConfig {
    fn from_element(element: &crate::retained_tree::RetainedElement) -> Self {
        let prop = |key: &str| element.custom_props().get(key);
        let alignment = match prop("alignment").and_then(serde_json::Value::as_str) {
            Some("bottom") => gpui::ListAlignment::Bottom,
            _ => gpui::ListAlignment::Top,
        };
        let follow_tail = prop("followTail")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let overdraw = prop("overdraw")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(512.0)
            .max(0.0) as f32;
        let estimated_item_height = prop("estimatedItemHeight")
            .and_then(serde_json::Value::as_f64)
            .filter(|height| *height > 0.0)
            .map(|height| height as f32);
        let item_count = estimated_item_height.and_then(|_| prop("itemCount").and_then(json_usize));
        Self {
            alignment,
            follow_tail,
            overdraw,
            estimated_item_height,
            item_count,
        }
    }

    fn logical_count(self, child_len: usize) -> usize {
        self.item_count.unwrap_or(child_len)
    }

    /// Both are windowed lists and `other` has the same state settings but another count.
    fn differs_only_in_count(self, other: Self) -> bool {
        self.item_count.is_some()
            && other.item_count.is_some()
            && Self {
                item_count: other.item_count,
                ..self
            } == other
    }

    fn make_state(
        self,
        item_count: usize,
        focus_handles: &[Option<gpui::FocusHandle>],
    ) -> gpui::ListState {
        crate::perf_counters::list_state_created();
        let mut state = gpui::ListState::new(item_count, self.alignment, gpui::px(self.overdraw));
        // `new` already holds `item_count` rows without a handle. A windowed list has handles for
        // its window only, which `VirtualListEntry::new` splices in.
        if focus_handles.len() == item_count {
            state.splice_focusable(0..item_count, focus_handles.iter().cloned());
        }
        if let Some(height) = self.estimated_item_height {
            state = state.with_uniform_item_height(gpui::px(height));
        }
        if self.follow_tail {
            state.set_follow_mode(gpui::FollowMode::Tail);
        }
        state
    }
}

struct VirtualListEntry {
    state: gpui::ListState,
    config: VirtualListConfig,
    window_start: usize,
    child_ids: Vec<u64>,
    child_revisions: Vec<u64>,
    row_focus_handles: Vec<Option<gpui::FocusHandle>>,
    seen_rows: HashSet<u64>,
    /// Reports the list's `visibleRange` for the wheel handler and for a write that moves the list.
    reporter: Rc<crate::visible_range::RangeReporter>,
    /// What the list asks for the size of a row it has not measured, see `list_sizes`.
    sizes: Rc<crate::list_sizes::DeclaredSizes>,
    /// What each row declared at its revision and focusability, so a change of two rows reads two styles.
    declared: HashMap<u64, ((u64, bool), Option<crate::list_sizes::RowBox>)>,
}

impl VirtualListEntry {
    fn new(
        list_id: u64,
        config: VirtualListConfig,
        window_start: usize,
        child_ids: Vec<u64>,
        child_revisions: Vec<u64>,
        row_focus_handles: Vec<Option<gpui::FocusHandle>>,
    ) -> Self {
        let item_count = config.logical_count(child_ids.len());
        let state = config.make_state(item_count, &row_focus_handles);
        let sizes = Rc::new(crate::list_sizes::DeclaredSizes::default());
        sizes.install(&state);
        if row_focus_handles.len() != item_count {
            for (offset, handle) in row_focus_handles.iter().enumerate() {
                if handle.is_some() {
                    let logical = window_start + offset;
                    if logical < item_count {
                        state.splice_focusable(
                            logical..logical + 1,
                            std::iter::once(handle.clone()),
                        );
                    }
                }
            }
        }
        Self {
            state,
            config,
            window_start,
            child_ids,
            child_revisions,
            row_focus_handles,
            seen_rows: HashSet::new(),
            reporter: Rc::new(crate::visible_range::RangeReporter::new(list_id)),
            sizes,
            declared: HashMap::new(),
        }
    }

    /// Declares the rows of the window to the list again: call it when `sync` changed something,
    /// since a row's size is read from the tree at that point only.
    fn declare_sizes(&mut self, tree: &RetainedTree) {
        let mut declared = HashMap::with_capacity(self.child_ids.len());
        let rows = self
            .child_ids
            .iter()
            .zip(&self.child_revisions)
            .zip(&self.row_focus_handles)
            .map(|((id, revision), focus_handle)| {
                let key = (*revision, focus_handle.is_some());
                let row = match self.declared.get(id) {
                    Some((known, row)) if *known == key => *row,
                    _ => tree
                        .elements
                        .get(id)
                        .and_then(|element| crate::list_sizes::RowBox::of(element, key.1)),
                };
                declared.insert(*id, (key, row));
                row
            })
            .collect();
        self.declared = declared;
        self.sizes.declare(self.window_start, rows);
    }

    fn child_at(&self, logical_index: usize) -> Option<u64> {
        logical_index
            .checked_sub(self.window_start)
            .and_then(|offset| self.child_ids.get(offset).copied())
    }

    fn logical_index_of(&self, child_id: u64) -> Option<usize> {
        self.child_ids
            .iter()
            .position(|id| *id == child_id)
            .map(|offset| self.window_start + offset)
    }

    /// Whether the rows or their revisions changed, so the declared sizes are to be made again.
    fn sync(
        &mut self,
        config: VirtualListConfig,
        window_start: usize,
        child_ids: Vec<u64>,
        child_revisions: Vec<u64>,
        focusable_rows: &HashSet<u64>,
        cx: &mut gpui::Context<GpuixView>,
    ) -> bool {
        let focus_unchanged = self.child_ids == child_ids
            && self.row_focus_handles.len() == child_ids.len()
            && self
                .child_ids
                .iter()
                .zip(&self.row_focus_handles)
                .all(|(id, handle)| handle.is_some() == focusable_rows.contains(id));
        if self.config == config
            && self.window_start == window_start
            && focus_unchanged
            && self.child_revisions == child_revisions
        {
            return false;
        }

        let old_rows: HashMap<u64, (u64, Option<gpui::FocusHandle>)> = self
            .child_ids
            .iter()
            .copied()
            .zip(self.child_revisions.iter().copied())
            .zip(self.row_focus_handles.iter().cloned())
            .map(|((id, revision), focus_handle)| (id, (revision, focus_handle)))
            .collect();
        let row_focus_handles: Vec<Option<gpui::FocusHandle>> = child_ids
            .iter()
            .map(|id| {
                focusable_rows.contains(id).then(|| {
                    old_rows
                        .get(id)
                        .and_then(|(_, focus_handle)| focus_handle.clone())
                        .unwrap_or_else(|| cx.focus_handle())
                })
            })
            .collect();
        if self.config != config && self.config.differs_only_in_count(config) {
            let new_count = config.logical_count(child_ids.len());
            if let crate::list_resize::CountChange::Shrink(removed) =
                crate::list_resize::plan(self.state.item_count(), new_count)
            {
                for (offset, id) in self.child_ids.iter().enumerate() {
                    if removed.contains(&(self.window_start + offset)) {
                        self.seen_rows.remove(id);
                    }
                }
                crate::list_resize::remove_tail(&self.state, removed);
                self.config = config;
            }
        }
        if self.config != config {
            let scroll_top = self.state.logical_scroll_top();
            let should_follow =
                config.follow_tail && (!self.config.follow_tail || self.state.is_following_tail());
            let mut replacement = Self::new(
                self.reporter.list_id(),
                config,
                window_start,
                child_ids,
                child_revisions,
                row_focus_handles,
            );
            replacement.seen_rows = std::mem::take(&mut self.seen_rows);
            replacement
                .seen_rows
                .retain(|id| replacement.child_ids.contains(id));
            if !should_follow {
                replacement.state.scroll_to(scroll_top);
            }
            *self = replacement;
            return true;
        }

        // gpui anchors a list on a logical item, so splicing rows in at the
        // front keeps the rows already on screen and pushes the new ones above
        // the viewport. A browser anchors too, but suppresses it at scrollTop 0,
        // so a prepend is visible. Match the browser: remember a list pinned to
        // the top and put it back after the splice.
        //
        // While the content is shorter than the viewport gpui re-anchors to
        // item 0 every layout, so the drift only appears once the list
        // overflows. That is why `example-app` looked stuck at two rows.
        //
        // The guard is `is_following_tail()`, not `config.follow_tail`: a
        // following list that does not fill its viewport also ends layout
        // anchored at {0, 0}, and `scroll_to` would call `stop_following` on it.
        // Once the user scrolls up to the top, following is already stopped, so
        // a top-aligned `followTail` list still gets the browser behaviour.
        let top = self.state.logical_scroll_top();
        let was_pinned_to_top = matches!(config.alignment, gpui::ListAlignment::Top)
            && !self.state.is_following_tail()
            && top.item_ix == 0
            && top.offset_in_item <= gpui::px(0.0);

        // A windowed list's children are a sliding viewport. Splicing by
        // child position would treat a scroll as a rewrite of items 0..N.
        if config.item_count.is_none() && self.child_ids != child_ids {
            let prefix = self
                .child_ids
                .iter()
                .zip(&child_ids)
                .take_while(|(old, new)| old == new)
                .count();
            let suffix = self.child_ids[prefix..]
                .iter()
                .rev()
                .zip(child_ids[prefix..].iter().rev())
                .take_while(|(old, new)| old == new)
                .count();
            self.state.splice_focusable(
                prefix..self.child_ids.len().saturating_sub(suffix),
                row_focus_handles[prefix..row_focus_handles.len().saturating_sub(suffix)]
                    .iter()
                    .cloned(),
            );
            if let Some(height) = config.estimated_item_height {
                self.state = self
                    .state
                    .clone()
                    .with_uniform_item_height(gpui::px(height));
            }
        }

        for (offset, (&id, focus_handle)) in child_ids.iter().zip(&row_focus_handles).enumerate() {
            let logical = window_start + offset;
            let focusability_changed = old_rows
                .get(&id)
                .is_some_and(|(_, old_handle)| old_handle.is_some() != focus_handle.is_some());
            if focusability_changed && logical < self.state.item_count() {
                self.state
                    .splice_focusable(logical..logical + 1, std::iter::once(focus_handle.clone()));
            }
        }

        let mut changed_start = None;
        for (offset, (&id, &revision)) in child_ids.iter().zip(&child_revisions).enumerate() {
            let logical = window_start + offset;
            let changed = old_rows
                .get(&id)
                .is_some_and(|(old_revision, _)| *old_revision != revision);
            match (changed_start, changed) {
                (None, true) => changed_start = Some(logical),
                (Some(start), false) => {
                    self.remeasure(start..logical);
                    changed_start = None;
                }
                _ => {}
            }
        }
        if let Some(start) = changed_start {
            self.remeasure(start..window_start + child_ids.len());
        }
        self.remeasure_unknown_rows(window_start, &child_ids, &old_rows);
        if was_pinned_to_top {
            self.state.scroll_to(gpui::ListOffset::default());
        }

        self.window_start = window_start;
        self.child_ids = child_ids;
        self.child_revisions = child_revisions;
        self.row_focus_handles = row_focus_handles;
        true
    }

    /// A window that is still showing rows past a shrunk count has none of them in the state.
    fn remeasure(&self, rows: std::ops::Range<usize>) {
        let rows = rows.start..rows.end.min(self.state.item_count());
        if rows.start < rows.end {
            self.state.remeasure_items(rows);
        }
    }

    fn remeasure_unknown_rows(
        &mut self,
        window_start: usize,
        child_ids: &[u64],
        known: &HashMap<u64, (u64, Option<gpui::FocusHandle>)>,
    ) {
        let mut range_start = None;
        for (offset, id) in child_ids.iter().enumerate() {
            let logical = window_start + offset;
            let is_new = !known.contains_key(id);
            match (range_start, is_new) {
                (None, true) => range_start = Some(logical),
                (Some(start), false) => {
                    self.remeasure(start..logical);
                    range_start = None;
                }
                _ => {}
            }
        }
        if let Some(start) = range_start {
            self.remeasure(start..window_start + child_ids.len());
        }
    }
}

impl GpuixView {
    pub(crate) fn request_focus(&mut self, id: u64, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.reveal_virtual_list_ancestor(window.window_handle().window_id(), id);
        if let Some(handle) = self.focus_handles.get(&id) {
            self.pending_focus_element = None;
            self.focus.note_programmatic();
            handle.focus(window, cx);
            self.observe_focus(window);
        } else if self.focus_can_still_arrive(id) {
            self.pending_focus_element = Some(PendingFocus::new(id, window, cx));
        }
        cx.notify();
    }

    /// Whether `id` will get a focus handle on a coming frame: it is not in the
    /// tree yet, or it is focusable and has not been rendered. An element that
    /// exists and is not focusable ignores `focus()`, like the DOM.
    fn focus_can_still_arrive(&self, id: u64) -> bool {
        let tree = self.tree.lock().unwrap();
        !tree.elements.contains_key(&id) || tree.focusable_ids.contains(&id)
    }

    /// Scrolls the focused element to its nearest edge if it is out of view, as a browser does
    /// when focus moves to it.
    pub(crate) fn scroll_focus_into_view(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(id) = self.focused_element_id(window) else {
            return;
        };
        if self.scroll_element_into_view(window, id, crate::scroll::IntoView::NEAREST) {
            cx.notify();
            window.refresh();
        }
    }

    /// Restarts the blink clock of the editing caret when the selection moved or the caret came into view,
    /// before anything that paints it is built: by the frame built whole and by the patcher alike, or a
    /// patch of the paragraph that holds it is built against the anchor of the edit before. Returns
    /// whether the caret is shown.
    pub(crate) fn sync_editing_caret(&self, tree: &RetainedTree, window: &gpui::Window, cx: &gpui::App) -> bool {
        let shown = crate::editing::caret::is_shown(tree, &self.focus_handles, window);
        self.editing_caret.sync(window.window_handle().window_id(), tree.node_selection.generation(), shown, cx.background_executor().now());
        shown
    }

    /// Whether the caret of the node selection is painted: its editing host has focus and the window is key.
    pub(crate) fn editing_caret_shown(&self, window: &gpui::Window) -> bool {
        let tree = self.tree.lock().unwrap();
        crate::editing::caret::is_shown(&tree, &self.focus_handles, window)
    }

    pub(crate) fn focused_element_id(&self, window: &gpui::Window) -> Option<u64> {
        self.focus_handles
            .iter()
            .find_map(|(id, handle)| handle.is_focused(window).then_some(*id))
    }

    fn descendant_ids(&self, ancestor: u64) -> HashSet<u64> {
        let tree = self.tree.lock().unwrap();
        let mut ids = HashSet::new();
        fn walk(tree: &RetainedTree, id: u64, ids: &mut HashSet<u64>) {
            ids.insert(id);
            let Some(element) = tree.elements.get(&id) else {
                return;
            };
            for child in &element.children {
                walk(tree, *child, ids);
            }
        }
        walk(&tree, ancestor, &mut ids);
        ids
    }

    fn focus_among(
        &self,
        ancestor: u64,
        forward: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        let ids = self.descendant_ids(ancestor);
        let allowed: HashSet<gpui::FocusId> = self
            .focus_handles
            .iter()
            .filter_map(|(id, handle)| ids.contains(id).then_some(handle.id()))
            .collect();
        if forward {
            window.focus_next_among(|id| allowed.contains(id), cx);
        } else {
            window.focus_prev_among(|id| allowed.contains(id), cx);
        }
    }

    pub(crate) fn focus_next_within(
        &self,
        ancestor: u64,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        self.focus_among(ancestor, true, window, cx);
    }

    pub(crate) fn focus_previous_within(
        &self,
        ancestor: u64,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        self.focus_among(ancestor, false, window, cx);
    }

    fn on_selection_mouse_move(
        &mut self,
        window: gpui::WindowId,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.selection.lock().is_dragging() {
            self.stop_selection_scroll();
            return;
        }
        // The viewport is in the space the list lays out in, which a transform maps to the window.
        let list_id = self
            .selection_scroll_list
            .filter(|id| {
                self.virtual_lists.get(id).is_some_and(|entry| {
                    let bounds = entry.state.viewport_bounds();
                    list_local_pointer(window, *id, position)
                        .is_some_and(|local| local.x >= bounds.left() && local.x <= bounds.right())
                })
            })
            .or_else(|| {
                self.virtual_lists
                    .iter()
                    .find(|(id, entry)| {
                        list_local_pointer(window, **id, position)
                            .is_some_and(|local| entry.state.viewport_bounds().contains(&local))
                    })
                    .map(|(id, _)| *id)
            });
        let Some(list_id) = list_id else {
            self.stop_selection_scroll();
            return;
        };
        self.selection_drag_position = Some((window, position));
        self.selection_scroll_list = Some(list_id);
        self.schedule_selection_scroll(cx);
    }

    fn stop_selection_scroll(&mut self) {
        self.selection_drag_position = None;
        self.selection_scroll_list = None;
        self.selection_scroll_task = None;
    }

    /// How far the list under the drag scrolls now: the pointer where the list lays out against
    /// its viewport, so none where a transform flattens it.
    fn selection_scroll_step_now(&self) -> f32 {
        let (Some((window, position)), Some(list_id)) =
            (self.selection_drag_position, self.selection_scroll_list)
        else {
            return 0.0;
        };
        let Some(entry) = self.virtual_lists.get(&list_id) else {
            return 0.0;
        };
        list_local_pointer(window, list_id, position)
            .map_or(0.0, |local| selection_scroll_step(entry.state.viewport_bounds(), local))
    }

    fn schedule_selection_scroll(&mut self, cx: &mut gpui::Context<Self>) {
        if self.selection_scroll_task.is_some() || !self.selection.lock().is_dragging() {
            return;
        }
        if self.selection_scroll_step_now() == 0.0 {
            return;
        }
        self.selection_scroll_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SELECTION_SCROLL_TICK_MS))
                .await;
            if let Err(error) = view.update(cx, |view, cx| {
                view.selection_scroll_task = None;
                view.step_selection_scroll(cx);
            }) {
                log::debug!("selection scroll stopped after view teardown: {error}");
            }
        }));
    }

    fn step_selection_scroll(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.selection.lock().is_dragging() {
            self.stop_selection_scroll();
            return;
        }
        let (Some((window, position)), Some(list_id)) =
            (self.selection_drag_position, self.selection_scroll_list)
        else {
            return;
        };
        let Some(entry) = self.virtual_lists.get(&list_id) else {
            self.stop_selection_scroll();
            return;
        };
        let step = self.selection_scroll_step_now();
        if step == 0.0 {
            return;
        }

        let before = entry.state.logical_scroll_top();
        let selection_moved = crate::text::paint::update_drag_at(window, &self.selection, position);
        entry.state.scroll_by(gpui::px(step));
        let after = entry.state.logical_scroll_top();
        let list_moved =
            after.item_ix != before.item_ix || after.offset_in_item != before.offset_in_item;
        if !selection_moved && !list_moved {
            self.stop_selection_scroll();
            return;
        }
        cx.notify();
        self.schedule_selection_scroll(cx);
    }

    /// Creates the focus handle of a focusable element that has none. Focus
    /// goes to it once, here, if it asks for `autoFocus`: re-focusing every
    /// frame would steal focus back from whatever the user clicked next.
    fn create_focus_handle(
        &mut self,
        id: u64,
        element: &crate::retained_tree::RetainedElement,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (tab_index, tab_stop) = focus_handle_tab(element);
        let handle = cx.focus_handle().tab_index(tab_index).tab_stop(tab_stop);
        if element.auto_focus {
            self.focus.note_programmatic();
            handle.focus(window, cx);
        }
        self.focus_handles.insert(id, handle);
    }

    /// Focuses the elements that mounted with `autoFocus` in the batch that was
    /// just applied, as React DOM does in its commit. The next frame would find
    /// them too, but only after JS has run on with nothing focused.
    pub(crate) fn commit_auto_focus(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        for &id in &tree.focusable_ids {
            let Some(element) = tree.elements.get(&id) else {
                continue;
            };
            if element.auto_focus && !self.focus_handles.contains_key(&id) {
                self.create_focus_handle(id, element, window, cx);
            }
        }
        cx.notify();
    }

    /// Give every DOM-focusable element a gpui focus handle in tab order, report
    /// focus changes, and drop the handles of elements that are no longer
    /// focusable.
    pub(crate) fn sync_focus_handles(
        &mut self,
        tree: &RetainedTree,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Checked before this frame's autoFocus runs: an explicit request
        // outranks autoFocus, but not a Tab or click that came after it.
        if self.pending_focus_element.is_some_and(|pending| {
            window.focused(cx).map(|handle| handle.id()) != pending.focused_at_request
        }) {
            self.pending_focus_element = None;
        }
        // Only the focusable elements are visited. This runs every frame, and
        // the rest of the tree is orders of magnitude larger.
        for &id in &tree.focusable_ids {
            let Some(element) = tree.elements.get(&id) else {
                continue;
            };
            if let Some(handle) = self.focus_handles.get(&id) {
                let (tab_index, tab_stop) = focus_handle_tab(element);
                handle.clone().tab_index(tab_index).tab_stop(tab_stop);
                continue;
            }
            self.create_focus_handle(id, element, window, cx);
        }

        // Keep the request until the handle exists. A frame can render before
        // the batch that creates the element arrives (Solid flushes in a
        // microtask, Windows and Linux render on their own thread).
        if let Some(handle) = self
            .pending_focus_element
            .and_then(|pending| self.focus_handles.get(&pending.id).cloned())
        {
            self.focus.note_programmatic();
            handle.focus(window, cx);
            self.pending_focus_element = None;
        }

        // An element that stopped being focusable while focused (`disabled`, or
        // its `tabIndex` removed) must give up focus; its handle is dropped below.
        // A destroyed element is not blurred: DOM removes it without an event.
        let lost_focusability = self.focus_handles.iter().any(|(id, handle)| {
            !tree.focusable_ids.contains(id)
                && tree.elements.contains_key(id)
                && handle.is_focused(window)
        });
        if lost_focusability {
            window.blur();
        }

        self.observe_focus_in(tree, window);
        self.settle_focus_after_frame(window, cx);

        // Clean up handles for elements that no longer exist.
        self.focus_handles
            .retain(|id, _| tree.focusable_ids.contains(id));
        self.routing.set_focusables(
            self.focus_handles
                .iter()
                .map(|(id, handle)| (*id, handle.downgrade())),
        );
    }
}

/// The box that holds `id` in the window as it was last painted or laid out, for the scrolls that
/// align it.
pub(crate) fn painted_rect(window_id: gpui::WindowId, id: u64) -> Option<crate::scroll::Rect> {
    let (x, y, width, height) = crate::automation::get_bounds(window_id, id)?.window_box();
    Some(crate::scroll::Rect { x: x as f32, y: y as f32, width: width as f32, height: height as f32 })
}

/// A text control without a `tabIndex` is a tab stop at 0.
pub(crate) fn focus_handle_tab(element: &crate::retained_tree::RetainedElement) -> (isize, bool) {
    element
        .tab_index()
        .map_or((0, true), crate::focus::gpui_tab_stop)
}

/// A `focusElement` request for an element whose focus handle does not exist
/// yet. It is dropped when focus moves any other way first (Tab, a click, a
/// newer request), so a late element never steals focus from the user.
#[derive(Clone, Copy)]
struct PendingFocus {
    id: u64,
    focused_at_request: Option<gpui::FocusId>,
}

impl PendingFocus {
    fn new(id: u64, window: &gpui::Window, cx: &gpui::App) -> Self {
        Self {
            id,
            focused_at_request: window.focused(cx).map(|handle| handle.id()),
        }
    }
}

impl GpuixView {
    /// The context a build of elements starts in, with `start` handed down to the first of them.
    pub(crate) fn build_ctx<'a>(
        &'a mut self,
        tree: &'a RetainedTree,
        callback: &'a Option<EventCallback>,
        activation: &'a crate::events::activation::Activation,
        pointer: &'a crate::events::state::PointerState,
        highlight_events: &'a mut Vec<(u64, usize)>,
        fonts: Fonts,
        start: BuildStart,
    ) -> BuildCtx<'a> {
        // A build outside `render` (a read that forces layout) sees the sheets' keyframes and fonts too.
        self.keyframes.set_sheet(&tree.sheets.keyframes);
        fonts.sync_faces(&tree.sheets.font_faces);
        BuildCtx {
            tree,
            tree_handle: self.tree.clone(),
            inside_marker: None,
            fonts,
            event_callback: callback,
            activation,
            focus_handles: &self.focus_handles,
            scroll_handles: &mut self.scroll_handles,
            custom_registry: &mut self.custom_registry,
            virtual_lists: &mut self.virtual_lists,
            motion_states: &mut self.motion_states,
            motion_values: &self.motion_values,
            css_transitions: &mut self.css_transitions,
            css_animations: &mut self.css_animations,
            contents_styles: &mut self.contents_styles,
            keyframes: &self.keyframes,
            measurements: &self.measurements,
            layout_flips: &self.layout_flips,
            svg_trees: &mut self.svg_trees,
            now: start.now,
            selection: self.selection.clone(),
            doc_path: start.doc_path,
            doc_hosts: start.doc_hosts,
            inline_line: None,
            inherited: start.inherited,
            highlights: &mut self.highlights,
            paint_reports: &self.paint_reports,
            containers: &self.containers,
            highlight_events,
            focus_styles: start.focus_styles,
            control_styles: start.control_styles,
            pointer,
            contents_overlay: None,
            contents_key: 0,
            contents_dynamic: 0,
            anchor_scope: None,
            stacking_root: start.stacking_root,
            stacking_item: start.stacking_item,
            placed_by_parent: start.placed_by_parent,
            atomic_root: false,
            atomic_extracted: None,
            atomic_height_definite: false,
            containing_heights: Vec::new(),
            baseline_probe: None,
            collapsed: Default::default(),
            text_box_trim: start.text_box_trim,
            subtree: crate::layout::cull::Subtree::empty(),
            scroller: start.scroller,
            retain: &mut self.retain,
            tapes: &self.tapes,
            editing_caret: self.editing_caret.clone(),
            shared_tree: self.tree.clone(),
        }
    }

    /// The values `getComputedStyle` reads of `id` (see `css::computed_style`), at the instant a pass
    /// that only lays out would sample. `boxes` were read after the window was laid out.
    pub(crate) fn computed_style(
        &mut self,
        id: u64,
        pseudo: Option<crate::css::sheet::Pseudo>,
        boxes: &crate::css::computed_style::Boxes,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Option<Vec<String>> {
        let tree_arc = self.tree.clone();
        let mut tree = tree_arc.lock().unwrap();
        let unheld = pseudo.and_then(|pseudo| tree.unheld_pseudo_style(id, pseudo));
        let tree = tree;
        let callback = self.event_callback.clone();
        let activation = self.activation();
        let pointer_state = self.pointer.clone();
        let pointer = pointer_state.borrow();
        let mut highlight_events = Vec::new();
        let start = BuildStart {
            inherited: Inherited::root(&Theme::dark(), window.appearance(), self.frameless, window.viewport_size())
                .with_registered_properties(&tree),
            doc_path: Vec::new(),
            doc_hosts: Arc::from([]),
            now: self.read_instant().unwrap_or_else(|| self.clock.now()),
            stacking_root: true,
            stacking_item: false,
            placed_by_parent: false,
            text_box_trim: Default::default(),
            focus_styles: self.focus.styles(&tree, tree.keyboard_focus_dim()),
            control_styles: Default::default(),
            scroller: None,
        };
        let mut ctx = self.build_ctx(&tree, &callback, &activation, &pointer, &mut highlight_events, Fonts::of(cx), start);
        crate::css::computed_style::read(&mut ctx, window, id, boxes, pseudo, unheld.as_ref())
    }

    /// Builds the subtree of `id` for gpui, which asked for it while it laid out or prepainted the
    /// frame: it could not use what it recorded of the subtree, or never had. `env` is the build
    /// of the frame around the subtree as it was when the frame skipped it.
    pub(crate) fn build_subtree(
        &mut self,
        id: u64,
        env: FrameEnv,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        let env_doc = env.start.doc_path();
        let element = self.build_subtree_untaped(id, env, window, cx);
        taped(&self.tapes, id, element, window, env_doc)
    }

    /// [`Self::build_subtree`] without the tape of what the subtree writes into the registries.
    pub(crate) fn build_subtree_untaped(
        &mut self,
        id: u64,
        env: FrameEnv,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        self.note_pass(window);
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let callback = self.event_callback.clone();
        let activation = self.activation();
        let pointer_state = self.pointer.clone();
        let pointer = pointer_state.borrow();
        let mut highlight_events = Vec::new();
        self.retain.note_late_build(env.start.scroller);
        self.retain.begin_deferred(env.relocatable, env.forced);
        // The parent that spliced the element out of its wrappers is not there to say what they hand down.
        let splice = crate::layout::contents::splice_parent(&tree, id);
        let element = {
            let mut ctx = self.build_ctx(&tree, &callback, &activation, &pointer, &mut highlight_events, Fonts::of(cx), env.start);
            if let Some(parent) = splice {
                splice_overlay(&mut ctx, window, parent, id);
            }
            build_element_in(id, &mut ctx, window, cx, Some(env.enter))
        };
        self.retain.finish_deferred();
        drop(pointer);
        debug_assert!(highlight_events.is_empty(), "a highlight is never inside a retained subtree");
        self.emit_css_events(&callback, &tree);
        emit_layout_events(&callback, &tree, self.layout_flips.take_events());
        if self.css_transitions.take_active() || self.css_animations.take_active() {
            window.request_animation_frame();
        }
        // A dormant element built here is looked at in the next tick; the rest of what the frame
        // asked for is as its end left it.
        if self.dormant_clock_wake(&tree) == crate::dormant_wake::Wake::NextFrame {
            self.wake_dormant(crate::dormant_wake::Wake::NextFrame, window, cx);
        }
        element
    }

    /// Builds the unit `id` of the last frame built whole (see `Retain::begin_unit`) as it is at
    /// `now`, to be painted again in place of what that frame made of it (`Window::repaint_in_place`).
    /// It is an element to prepaint and paint onto the nodes the unit has, whose tape holds what it
    /// would write into the registries without writing it: `Tapes::same_as_recorded` says whether
    /// that is what the frame wrote. None if `id` is not a unit.
    ///
    /// Nothing of the frames is touched: not the records, the dynamic elements, the elements not yet
    /// built, the tapes, and no frame is asked for (the animations that still run are noted in
    /// `take_active`, for the caller). What the build does to the clocks of the animations and the
    /// events it emits are those of a frame, and `frame_instant` is `now`.
    pub(crate) fn build_unit(
        &mut self,
        id: u64,
        now: web_time::Instant,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<ScratchUnit> {
        use gpui::IntoElement;

        self.note_pass(window);
        let mut env = self.retain.unit(id)?.env.clone();
        env.start.now = now;
        let doc = env.start.doc_path();
        let effects = crate::tape::build_effects_len();
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let callback = self.event_callback.clone();
        let activation = self.activation();
        let pointer_state = self.pointer.clone();
        let pointer = pointer_state.borrow();
        let mut highlight_events = Vec::new();
        let recording = self.retain.suspend();
        let splice = crate::layout::contents::splice_parent(&tree, id);
        let element = {
            let mut ctx = self.build_ctx(&tree, &callback, &activation, &pointer, &mut highlight_events, Fonts::of(cx), env.start);
            if let Some(parent) = splice {
                splice_overlay(&mut ctx, window, parent, id);
            }
            build_element_in(id, &mut ctx, window, cx, None)
        };
        self.retain.resume(recording);
        let dynamic = self.retain.take_unrecorded_dynamic();
        crate::tape::truncate_build_effects(effects);
        drop(pointer);
        debug_assert!(highlight_events.is_empty(), "a highlight is never inside a unit");
        self.frame_instant = Some(now);
        self.emit_css_events(&callback, &tree);
        emit_layout_events(&callback, &tree, self.layout_flips.take_events());
        let tape = crate::tape::Tape::capturing(doc);
        Some(ScratchUnit {
            id: retained_id(id),
            element: crate::tape::Taped::new(element, tape.clone()).into_any_element(),
            tape,
            dynamic,
        })
    }

    /// The elements that an animation or a transition gives a `z-index` or a `visibility` while it runs or fills, a script's
    /// `Element.animate()` included: what no style says (`Sources::stacking_runs`).
    fn stacking_runs(&self) -> Vec<(u64, u8)> {
        let mut runs = Vec::new();
        self.css_animations.stacking_runs(&mut runs);
        self.css_transitions.stacking_runs(&mut runs);
        runs
    }

    /// Everything a sync of the motions reads but the clock: what a motion that is not moving does
    /// with a sync is the same while it is the same. None while a measurement waits for a frame to
    /// take it, which a motion reads.
    fn motion_inputs(
        &self,
        tree: &crate::retained_tree::RetainedTree,
        window: &gpui::Window,
        focus: &crate::focus::FocusStyles,
        pointer: &crate::events::state::PointerState,
    ) -> Option<MotionInputs> {
        use std::hash::{Hash, Hasher};

        if !self.measurements.peek_changed().is_empty() {
            return None;
        }
        let mut hasher = rustc_hash::FxHasher::default();
        tree.id().hash(&mut hasher);
        tree.revision().hash(&mut hasher);
        std::mem::discriminant(&window.appearance()).hash(&mut hasher);
        let viewport = window.viewport_size();
        f32::from(viewport.width).to_bits().hash(&mut hasher);
        f32::from(viewport.height).to_bits().hash(&mut hasher);
        Some(MotionInputs {
            structure: hasher.finish(),
            hovered: pointer.chains().0.to_vec(),
            active: pointer.chains().1.to_vec(),
            focus_visible: focus.visible,
        })
    }

    /// What the bindings of the motion values and what they are sampled under are, as one number:
    /// the same number is the same bindings.
    fn motion_value_key(&self, tree: &crate::retained_tree::RetainedTree, window: &gpui::Window) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = rustc_hash::FxHasher::default();
        tree.id().hash(&mut hasher);
        tree.revision().hash(&mut hasher);
        std::mem::discriminant(&window.appearance()).hash(&mut hasher);
        let viewport = window.viewport_size();
        f32::from(viewport.width).to_bits().hash(&mut hasher);
        f32::from(viewport.height).to_bits().hash(&mut hasher);
        hasher.finish()
    }

    fn bindings_of(&self, key: u64) -> Option<&crate::motion::BindingIndex> {
        self.motion_value_index.as_ref().filter(|(known, _)| *known == key).map(|(_, index)| &**index)
    }

    /// Samples every motion value the tree binds, as a frame does, and parses the bindings for the
    /// ticks that follow.
    pub(crate) fn sync_values(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        window: &gpui::Window,
        now: web_time::Instant,
    ) -> crate::motion::MotionValueFrame {
        let frame = sync_motion_values(tree, &mut self.motion_values, now);
        let key = self.motion_value_key(tree, window);
        if self.bindings_of(key).is_none() {
            let bindings = tree.motion_value_ids.iter().filter_map(|id| {
                Some((*id, tree.elements.get(id)?.custom_props().get("motionValues")?))
            });
            self.motion_value_index = Some((key, std::rc::Rc::new(crate::motion::BindingIndex::new(bindings))));
        }
        frame
    }

    /// What a tick does for the motion values: the ones that move, or that a write reached, are
    /// sampled again while the bindings are the ones the last frame sampled, and every value is
    /// when they are not. The cost of a tick does not follow the number of values bound.
    pub(crate) fn step_values(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        window: &gpui::Window,
        now: web_time::Instant,
    ) -> crate::motion::MotionValueFrame {
        let key = self.motion_value_key(tree, window);
        let index = self.motion_value_index.as_ref().filter(|(known, _)| *known == key).map(|(_, index)| index.clone());
        match index {
            Some(index) => {
                let retain = &self.retain;
                self.motion_values.step(now, &index, &|id| value_sleeps(tree, retain, id))
            }
            None => self.sync_values(tree, window, now),
        }
    }

    /// What the motion values that move ask of the frames to come, see `motion_value_demand`.
    pub(crate) fn value_demand(
        &self,
        tree: &crate::retained_tree::RetainedTree,
        window: &gpui::Window,
    ) -> crate::motion::Demand {
        match self.bindings_of(self.motion_value_key(tree, window)) {
            Some(index) => self.motion_values.demand_in(index, |id| value_sleeps(tree, &self.retain, id)),
            None => motion_value_demand(tree, &self.motion_values, &self.retain),
        }
    }

    /// Syncs every motion with the tree, as a frame does, and notes which are moving.
    pub(crate) fn sync_motions(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        window: &gpui::Window,
        now: web_time::Instant,
        focus: &crate::focus::FocusStyles,
        pointer: &crate::events::state::PointerState,
    ) -> (Vec<u64>, Vec<(u64, u64)>) {
        let inputs = self.motion_inputs(tree, window, focus, pointer);
        let synced = sync_motion_states(
            tree,
            &mut self.motion_states,
            &self.measurements,
            window.appearance(),
            window.viewport_size(),
            &|id| gestures_of(tree, pointer, focus, id),
            now,
            ScriptFrame { drawing: self.drawing, started: motion_start(self.drawing, now, &self.clock), events: &mut self.script_events },
        );
        self.motion_synced = inputs.map(|inputs| MotionSynced { inputs, moving: synced.0.clone(), split: None });
        synced
    }

    /// What a sync of the motions does for a frame that builds: while what a sync reads is what the
    /// last one found, the motions that move are stepped, but the ones whose element no box is built
    /// for in this pass (`display: none`, the content of a host that skips) only when the earliest
    /// `wake` of them is due: what such a motion shows is a function of the time, which it is asked
    /// for when it is built. `within` leaves out the motions outside the subtree of a row, which a
    /// row of a virtual list builds on its own. Of the motions that were not stepped nothing has
    /// changed since, and they stay as they were found moving.
    ///
    /// Returns the motions it stepped that still move, and the ones that settled.
    pub(crate) fn sync_motions_for_build(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        window: &gpui::Window,
        now: web_time::Instant,
        focus: &crate::focus::FocusStyles,
        pointer: &crate::events::state::PointerState,
        within: Option<u64>,
    ) -> (Vec<u64>, Vec<(u64, u64)>) {
        use crate::dormant_wake::Wake;

        let inputs = self.motion_inputs(tree, window, focus, pointer);
        let Some((mut synced, inputs)) = self
            .motion_synced
            .take()
            .zip(inputs)
            .filter(|(synced, inputs)| synced.inputs.structure == inputs.structure)
        else {
            return self.sync_motions(tree, window, now, focus, pointer);
        };
        // A motion is told of a gesture when its element, or the ancestor that controls its variants, flips
        // one. It is synced whether it moves or not, and whether it has a box or not.
        let flipped = synced.inputs.gestures_flipped(&inputs);
        // A row builds in a draw that its page rendered in, so the gestures are the page's.
        if within.is_some() && !flipped.is_empty() {
            return self.sync_motions(tree, window, now, focus, pointer);
        }
        synced.inputs = inputs;
        let touched: Vec<u64> = if flipped.is_empty() {
            Vec::new()
        } else {
            tree.motion_ids
                .iter()
                .copied()
                .filter(|id| {
                    flipped.contains(id)
                        || crate::motion::gesture_controller(tree, *id).is_some_and(|controller| flipped.contains(&controller))
                })
                .collect()
        };
        let hidden_due = synced.split.as_ref().is_none_or(|split| match split.wake {
            Wake::Never => false,
            Wake::NextFrame => true,
            Wake::At(at) => at <= now,
        });
        let (mut stepping, resting): (Vec<u64>, Vec<u64>) = synced.moving.iter().partition(|id| {
            within.is_none_or(|row| is_within(tree, **id, row)) && (hidden_due || !self.motion_is_hidden(tree, **id))
        });
        let unstepped: Vec<u64> = touched.iter().copied().filter(|id| !stepping.contains(id)).collect();
        stepping.extend(unstepped);
        let resting: Vec<u64> = resting.into_iter().filter(|id| !touched.contains(id)).collect();
        let (stepped, settled) = step_motion_states(
            tree,
            &mut self.motion_states,
            &stepping,
            &self.measurements,
            window.appearance(),
            window.viewport_size(),
            &|id| gestures_of(tree, pointer, focus, id),
            now,
            ScriptFrame { drawing: self.drawing, started: motion_start(self.drawing, now, &self.clock), events: &mut self.script_events },
        );
        synced.moving = stepped.iter().chain(&resting).copied().collect();
        self.motion_synced = Some(synced);
        (stepped, settled)
    }

    /// [`Self::motion_sleeps`] for the pass about to be built, which is not yet built: no box
    /// is, for what is certain before it.
    fn motion_is_hidden(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        let host = crate::custom_elements::svg_tree::host_of(tree, id);
        tree.elements
            .get(&host)
            .is_some_and(|element| crate::layout::box_generation::is_hidden_before_build(tree, element))
    }

    /// What a sync of the motions does for a tick: the motions that were moving are stepped, and
    /// the rest of them stay as the sync that found them still left them, unless something it
    /// reads has changed since, which is a sync of all of them. The cost of a tick does not follow
    /// the number of motions on the page, nor the number of those that move where nobody sees
    /// them: the ones that sleep are stepped when the earliest `wake` of them is due.
    pub(crate) fn step_motions(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        window: &gpui::Window,
        now: web_time::Instant,
        focus: &crate::focus::FocusStyles,
        pointer: &crate::events::state::PointerState,
    ) -> MotionStep {
        use crate::dormant_wake::Wake;

        let inputs = self.motion_inputs(tree, window, focus, pointer);
        if !self.motion_synced.as_ref().is_some_and(|synced| inputs.as_ref() == Some(&synced.inputs)) {
            let (moving, settled) = self.sync_motions(tree, window, now, focus, pointer);
            let (awake, asleep) = self.note_motion_split(tree, moving, now);
            return MotionStep { awake, asleep, settled };
        }
        let mut synced = self.motion_synced.take().expect("the sync was just found");
        // What the split was taken with is the instant the motions were last stepped at: a motion
        // that ends in this step has no wake any more.
        let split = synced.split.take();
        let asleep_due = split.as_ref().is_none_or(|split| match split.wake {
            Wake::Never => false,
            Wake::NextFrame => true,
            Wake::At(at) => at <= now,
        });
        let (stepped, settled) = step_motion_states(
            tree,
            &mut self.motion_states,
            match &split {
                Some(split) if !asleep_due => &split.awake,
                _ => &synced.moving,
            },
            &self.measurements,
            window.appearance(),
            window.viewport_size(),
            &|id| gestures_of(tree, pointer, focus, id),
            now,
            ScriptFrame { drawing: self.drawing, started: motion_start(self.drawing, now, &self.clock), events: &mut self.script_events },
        );
        let step = match split {
            Some(split) if !asleep_due => {
                synced.moving = stepped.iter().chain(&split.asleep).copied().collect();
                let step = MotionStep { awake: stepped.clone(), asleep: split.wake, settled };
                synced.split = Some(MotionSplit { awake: stepped, asleep: split.asleep, wake: split.wake });
                step
            }
            _ => {
                let split = self.split_motions(tree, stepped.clone(), now);
                synced.moving = stepped;
                let step = MotionStep { awake: split.awake.clone(), asleep: split.wake, settled };
                synced.split = Some(split);
                step
            }
        };
        self.motion_synced = Some(synced);
        step
    }

    /// Divides the motions in `moving`, which the last sync found, by whether anything of them is drawn,
    /// and keeps it for the steps after. The motions that are drawn, and when the others need a sample.
    pub(crate) fn note_motion_split(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        moving: Vec<u64>,
        now: web_time::Instant,
    ) -> (Vec<u64>, crate::dormant_wake::Wake) {
        let split = self.split_motions(tree, moving, now);
        let found = (split.awake.clone(), split.wake);
        if let Some(synced) = self.motion_synced.as_mut() {
            synced.split = Some(split);
        }
        found
    }

    /// Divides the motions in `moving` by whether anything of them is drawn.
    fn split_motions(&self, tree: &crate::retained_tree::RetainedTree, moving: Vec<u64>, now: web_time::Instant) -> MotionSplit {
        let (asleep, awake): (Vec<u64>, Vec<u64>) = moving.into_iter().partition(|id| self.motion_sleeps(tree, *id));
        let wake = crate::dormant_wake::Wake::merged(asleep.iter().map(|id| {
            self.motion_states
                .get(id)
                .expect("a motion that animates has a state")
                .wake(now)
        }));
        MotionSplit { awake, asleep, wake }
    }

    /// Whether the tick at `now` can be drawn by building the units that hold what changed, and
    /// which they are, see `Retain::preview`. Changes nothing of the animations: what the frame takes
    /// when it reads the measurements, links and commands of the animations stays for it. It does
    /// consume the hand-over of a caret from the window to the page (`caret::hand_over`) and marks
    /// the owners of the caret due, so the frame that follows builds them.
    ///
    /// The motions run as `sync_motion_states` last left them: a patcher steps them before it
    /// builds a unit, which nothing here depends on, since a motion starts or retargets only
    /// with a change of the tree or the pointer.
    pub(crate) fn preview_tick(
        &self,
        window: &gpui::Window,
        now: web_time::Instant,
    ) -> std::result::Result<Vec<u64>, crate::retain::Unpatchable> {
        self.with_sources(window, now, |sources, gliding| {
            self.retain.preview(
                sources,
                crate::scroll::animating_in(window.window_handle().window_id())
                    || crate::scrollbar::needs_frames(window.window_handle().window_id())
                    || crate::scrollbar::stale_at(window.window_handle().window_id(), now),
                gliding,
            )
        })
    }

    /// Reads everything the build takes besides the tree, as the frame at `now` would find it (changing
    /// nothing of the animations, see [`Self::preview_tick`]) and gives it to `read`, with whether a
    /// `layout` glide is in flight. The one change is the caret hand-over (`caret::hand_over`), which is
    /// consumed here and sets the due flags of the caret's owners, as the frame would.
    pub(crate) fn with_sources<R>(
        &self,
        window: &gpui::Window,
        now: web_time::Instant,
        read: impl FnOnce(&crate::retain::Sources, bool) -> R,
    ) -> R {
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let focus_styles = self.focus.styles(&tree, tree.keyboard_focus_dim());
        let pointer_state = self.pointer.clone();
        let pointer = pointer_state.borrow();
        let dormancy = Dormancy {
            tree: &tree,
            window: window.window_handle().window_id(),
            animations: &self.css_animations,
            transitions: &self.css_transitions,
            motion_states: &self.motion_states,
            keyframes: &self.keyframes,
            statics: &self.paint_statics,
            now,
        };
        let moving = self
            .motion_inputs(&tree, window, &focus_styles, &pointer)
            .and_then(|inputs| self.motion_synced.as_ref().filter(|synced| synced.inputs == inputs))
            .map(|synced| synced.moving.as_slice());
        let commanded: Vec<u64> = self
            .css_transitions
            .peek_commanded()
            .iter()
            .chain(self.css_animations.peek_commanded())
            .chain(&self.script_commanded)
            .copied()
            .collect();
        let value_bindings = self.bindings_of(self.motion_value_key(&tree, window));
        crate::caret::hand_over(&self.caret_handover, window, &self.custom_registry, &self.editing_caret);
        let caret_shown = crate::editing::caret::is_shown(&tree, &self.focus_handles, window);
        let sources = crate::retain::Sources {
            tree: &tree,
            hovered: pointer.chains().0,
            hover_paint: pointer.paint_pending(),
            active: pointer.chains().1,
            focus: &focus_styles,
            focusable: &self.focus_handles,
            scrolls: &self.scroll_handles,
            measured: self.measurements.peek_changed(),
            links: crate::accessibility::links::peek_changed(tree.id()),
            commanded,
            stacking_runs: self.stacking_runs(),
            relevance: tree.relevance.pending(),
            customs: self.custom_registry.retain_states(),
            motion: running_motion(&tree, &self.motion_states, moving, (&self.css_animations, &self.css_transitions), &self.keyframes, now),
            dormant: &|id| dormancy.holds(id),
            clock_due: &|id| {
                self.custom_registry.clock_due(id)
                    || self.editing_caret.due(id, caret_shown)
                    || match value_bindings {
                        Some(index) => self.motion_values.element_due(index, id),
                        None => motion_value_due(&self.motion_values, &tree, id),
                    }
            },
            verdicts: self.dormancy_verdicts(&tree, window),
            selection: self.selection.lock().identity(),
            pass: window.draw_pass(),
            tally: crate::retain::gate::Tally::of(&window.retained_counters()),
            relocations: window.retained_counters().relocations,
            reference: false,
            layout_only: false,
        };
        let gliding = self.layout_flips.needs_frames(&self.motion_values, |id| {
            tree.elements.get(&id).is_some_and(|element| !crate::layout::box_generation::is_hidden(&tree, element))
        });
        read(&sources, gliding)
    }

    /// Everything `Dormancy::holds` reads that a build of the element is not the only way to move,
    /// as one number that differs when any of it did: a frame asks the elements it found dormant
    /// again when it does, and never otherwise.
    fn dormancy_verdicts(&self, tree: &crate::retained_tree::RetainedTree, window: &gpui::Window) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = rustc_hash::FxHasher::default();
        self.keyframes.epoch().hash(&mut hasher);
        // The registry takes the sheets' keyframes when a frame builds; until then this says they moved.
        tree.sheets.keyframes.epoch().hash(&mut hasher);
        tree.reparents().hash(&mut hasher);
        let viewport = window.viewport_size();
        f32::from(viewport.width).to_bits().hash(&mut hasher);
        f32::from(viewport.height).to_bits().hash(&mut hasher);
        hasher.finish()
    }

    pub(crate) fn activation(&self) -> crate::events::activation::Activation {
        crate::events::activation::Activation {
            tree: self.tree.clone(),
            callback: self.event_callback.clone(),
            routing: self.routing.clone(),
            pointer: self.pointer.clone(),
        }
    }
}

/// Whether the element is bound to a value that can show otherwise than the frame that built the
/// element had it, see `MotionValueStore::binding_due`.
fn motion_value_due(store: &crate::motion::MotionValueStore, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
    tree.elements
        .get(&id)
        .and_then(|element| element.custom_props().get("motionValues"))
        .is_some_and(|binding| store.binding_due(binding))
}

/// The elements with a motion that runs at `now`, see `retain::Sources::motion`, but for the ones with
/// no box (`display: none`, or the content of a `content-visibility` host that skips): that is
/// content nobody sees, which asks for no build and no unit. The motion of a shape is its `<svg>`'s:
/// the shape is never built, and the `<svg>` is what is culled, left dormant or built again for it.
///
/// `moving` are the motions that were moving when the last sync read what it reads as it is now, if
/// they are known: a motion that moves now was one of them, since a motion starts only with a
/// change of what a sync reads, and the others need not be asked.
fn running_motion(
    tree: &crate::retained_tree::RetainedTree,
    motion_states: &HashMap<u64, crate::motion::MotionState>,
    moving: Option<&[u64]>,
    (animations, transitions): (&crate::motion::CssAnimations, &crate::motion::CssTransitions),
    keyframes: &crate::motion::KeyframesRegistry,
    now: web_time::Instant,
) -> Vec<u64> {
    let candidates: Box<dyn Iterator<Item = (&u64, &crate::motion::MotionState)>> = match moving {
        Some(ids) => Box::new(ids.iter().filter_map(|id| Some((id, motion_states.get(id)?)))),
        None => Box::new(motion_states.iter()),
    };
    candidates
        .filter(|(_, state)| state.is_animating(now))
        .map(|(id, _)| *id)
        .chain(animations.svg_shapes(keyframes))
        .chain(transitions.svg_shapes())
        .map(|id| crate::custom_elements::svg_tree::host_of(tree, id))
        // Nothing is built or drawn for an element with no box, and a tick or a frame has nothing to
        // do for what runs there: it is a change of no unit, and of no element a build reaches.
        .filter(|host| tree.elements.get(host).is_some_and(|element| !crate::layout::box_generation::is_hidden(tree, element)))
        .collect()
}

/// `id` and, for an `<svg>`, the shapes it draws: their animations are the `<svg>`'s to keep on time
/// while it is dormant.
fn with_shapes(tree: &crate::retained_tree::RetainedTree, id: u64) -> Vec<u64> {
    let shapes = tree
        .elements
        .get(&id)
        .into_iter()
        .flat_map(|element| crate::custom_elements::svg_tree::shapes(tree, element).map(|shape| shape.id));
    std::iter::once(id).chain(shapes).collect()
}

/// A unit built to be painted again, see `GpuixView::build_unit`.
pub(crate) struct ScratchUnit {
    /// The id the retained root of the unit has in the frame.
    pub id: gpui::ElementId,
    pub element: gpui::AnyElement,
    /// What the element writes into the registries when it is prepainted and painted, see
    /// `Tapes::same_as_recorded`.
    pub tape: crate::tape::SharedTape,
    /// What running was found on the elements the build made (`Retain::take_unrecorded_dynamic`), for the patch that
    /// draws it to hand to `Retain::land_patch`.
    pub dynamic: Vec<(u64, u8)>,
}

/// Whether an element can be left alone while nobody sees it, see `retain::Sources::dormant`.
struct Dormancy<'a> {
    tree: &'a crate::retained_tree::RetainedTree,
    window: gpui::WindowId,
    animations: &'a crate::motion::CssAnimations,
    transitions: &'a crate::motion::CssTransitions,
    motion_states: &'a HashMap<u64, crate::motion::MotionState>,
    keyframes: &'a crate::motion::KeyframesRegistry,
    statics: &'a PaintStatics,
    now: web_time::Instant,
}

impl Dormancy<'_> {
    fn holds(&self, id: u64) -> bool {
        crate::automation::was_culled(self.window, id)
            && self.tree.elements.get(&id).is_some_and(|element| {
                self.statics.of(self.tree, element, |statics| {
                    paints_only_running(
                        statics,
                        id,
                        self.animations,
                        self.transitions,
                        self.motion_states,
                        self.keyframes,
                        self.now,
                    )
                })
            })
    }
}

/// What decides from the tree alone whether the animations that run on an element only change
/// what it paints, kept for as long as the element and what is below it are as they were: the
/// answer is asked for every element with an animation in every frame, and nothing in it moves
/// with time.
struct Fixed {
    revision: u64,
    parent: Option<u64>,
    /// The element is never one whose frame is only paint, see [`runs_paint_only`].
    excluded: bool,
    /// The shapes an `<svg>` draws, whose animations change its picture.
    shapes: Vec<u64>,
}

impl Fixed {
    fn of(tree: &crate::retained_tree::RetainedTree, element: &crate::retained_tree::RetainedElement) -> Self {
        // An inline box is painted by its paragraph, a shape of an `<svg>` by the raster of the `<svg>`, and a
        // `layout` element glides between boxes: none is an element whose frame is only paint.
        let excluded = crate::text::inline::is_inline_wrapper(element)
            || crate::custom_elements::svg_tree::is_svg_element(tree, element)
            || element.custom_props().contains_key("layout")
            || !element
                .custom_props()
                .get("motionValues")
                .is_none_or(crate::motion::MotionValueStore::binding_paints_only);
        Self {
            revision: element.subtree_revision,
            parent: element.parent,
            excluded,
            shapes: crate::custom_elements::svg_tree::shapes(tree, element).map(|shape| shape.id).collect(),
        }
    }

    fn holds_for(&self, element: &crate::retained_tree::RetainedElement) -> bool {
        self.revision == element.subtree_revision && self.parent == element.parent
    }
}

/// [`Fixed`] of the elements asked about, which `Dormancy` asks of every dormant candidate in
/// every frame.
#[derive(Default)]
pub(crate) struct PaintStatics {
    by_element: std::cell::RefCell<rustc_hash::FxHashMap<u64, Fixed>>,
    /// The size at which the elements that left the tree are dropped.
    prune_at: std::cell::Cell<usize>,
}

impl PaintStatics {
    fn of<R>(
        &self,
        tree: &crate::retained_tree::RetainedTree,
        element: &crate::retained_tree::RetainedElement,
        read: impl FnOnce(&Fixed) -> R,
    ) -> R {
        let mut kept = self.by_element.borrow_mut();
        if kept.get(&element.id).is_none_or(|fixed| !fixed.holds_for(element)) {
            kept.insert(element.id, Fixed::of(tree, element));
        }
        read(&kept[&element.id])
    }

    /// Drops what is kept of elements that are gone, when there is twice what there was.
    fn prune(&self, exists: impl Fn(u64) -> bool) {
        let mut kept = self.by_element.borrow_mut();
        if kept.len() > self.prune_at.get() {
            kept.retain(|id, _| exists(*id));
            self.prune_at.set((kept.len() * 2).max(1024));
        }
    }
}

/// Whether everything that runs on the element only changes what it paints, so that a frame
/// that builds it again in place of the one before changes nothing it lays out.
fn runs_paint_only(
    tree: &crate::retained_tree::RetainedTree,
    element: &crate::retained_tree::RetainedElement,
    animations: &crate::motion::CssAnimations,
    transitions: &crate::motion::CssTransitions,
    motion_states: &HashMap<u64, crate::motion::MotionState>,
    keyframes: &crate::motion::KeyframesRegistry,
    now: web_time::Instant,
) -> bool {
    paints_only_running(&Fixed::of(tree, element), element.id, animations, transitions, motion_states, keyframes, now)
}

fn paints_only_running(
    fixed: &Fixed,
    id: u64,
    animations: &crate::motion::CssAnimations,
    transitions: &crate::motion::CssTransitions,
    motion_states: &HashMap<u64, crate::motion::MotionState>,
    keyframes: &crate::motion::KeyframesRegistry,
    now: web_time::Instant,
) -> bool {
    // What runs on the shapes of an `<svg>` changes its picture, never its box.
    !fixed.excluded
        && animations.paints_only(id, keyframes)
        && transitions.paints_only(id)
        && motion_states.get(&id).is_none_or(|state| state.paints_only(now))
        && fixed.shapes.iter().all(|shape| {
            animations.paints_only(*shape, keyframes)
                && motion_states.get(shape).is_none_or(|state| state.paints_only(now))
        })
}

/// What runs on the shapes of the `<svg>` `element` at `now`, as `retain::Dynamic` bits. A shape is
/// never built, so its `<svg>` is the element a running shape is a reason to build again.
fn shapes_running(
    tree: &crate::retained_tree::RetainedTree,
    element: &crate::retained_tree::RetainedElement,
    (animations, transitions): (&crate::motion::CssAnimations, &crate::motion::CssTransitions),
    motion_states: &HashMap<u64, crate::motion::MotionState>,
    keyframes: &crate::motion::KeyframesRegistry,
    now: web_time::Instant,
) -> u8 {
    use crate::retain::Dynamic;

    let mut running = 0;
    for shape in crate::custom_elements::svg_tree::shapes(tree, element) {
        if animations.shape_moves(shape.id, keyframes) {
            running |= Dynamic::Animation as u8;
        }
        if transitions.shape_moves(shape.id) {
            running |= Dynamic::Transition as u8;
        }
        if motion_states.get(&shape.id).is_some_and(|state| state.is_animating(now)) {
            running |= Dynamic::Motion as u8;
        }
    }
    running
}

impl GpuixView {
    /// Asks for what carries the dormant animations on without drawing, at `wake`: Chrome runs the
    /// animations of content it does not show without painting a frame for them, and runs none
    /// that nothing waits for. What an earlier call asked for and `wake` replaces is let go of.
    pub(crate) fn wake_dormant(
        &mut self,
        wake: crate::dormant_wake::Wake,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::dormant_wake::Request;

        match self.dormant_wake.plan(wake, self.clock.now()) {
            Request::Nothing => {}
            Request::Frame => self.post_dormant_tick(window, cx),
            Request::Timer { at, wait } => {
                let task = cx.spawn_in(window, async move |view, cx| {
                    cx.background_executor().timer(wait).await;
                    view.update_in(cx, |view, window, cx| {
                        view.dormant_wake.timer_fired();
                        if view.dormant_wake.queue_frame() == Request::Frame {
                            view.post_dormant_tick(window, cx);
                        }
                    })
                    .ok();
                });
                self.dormant_wake.hold(at, task);
            }
        }
    }

    fn post_dormant_tick(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let view = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            view.update(cx, |view, cx| view.dormant_tick(window, cx)).ok();
        });
    }

    /// The steps of "update the rendering" this window runs, see `frame_steps`.
    fn frame_steps(&self) -> crate::frame_steps::FrameSteps {
        crate::frame_steps::FrameSteps::new(
            self.paint_reports.clone(),
            self.event_callback.clone(),
            self.clock.clone(),
        )
    }

    /// `requestAnimationFrame`: the next frame's steps run the callbacks JS holds.
    pub(crate) fn request_animation_frame(&mut self, window: &mut gpui::Window) {
        self.frame_steps().request_animation_frame(window);
    }

    /// Whether nothing is drawn of the motion at `id`: its element is culled and dormant, or it
    /// has no box (`display: none`, or the content of a `content-visibility` ancestor that skips).
    pub(crate) fn motion_sleeps(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        let host = crate::custom_elements::svg_tree::host_of(tree, id);
        self.retain.is_dormant(host)
            || tree
                .elements
                .get(&host)
                .is_some_and(|element| crate::layout::box_generation::is_hidden(tree, element))
    }

    /// When the dormant CSS animations and transitions, and the motion values that are listened to,
    /// next need a tick, see `Wake`.
    pub(crate) fn dormant_clock_wake(&mut self, tree: &crate::retained_tree::RetainedTree) -> crate::dormant_wake::Wake {
        let listens = |id: u64| crate::events::path::path_listens(tree, id, "animationiteration");
        let now = self.clock.now();
        self.css_animations
            .dormant_wake(tree.revision(), &listens)
            .merge(self.css_transitions.dormant_wake(now))
            .merge(self.motion_values.dormant_wake(now))
    }

    /// A frame in which only dormant animations run: no build, no layout, no draw. What a frame
    /// would have done for them with the clock is done here: runs and transitions move to `now`,
    /// motion is stepped, `animationiteration` and its kin are emitted, and `getAnimations` reads
    /// the instant of the tick.
    fn dormant_tick(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.note_pass(window);
        self.dormant_wake.frame_ran();
        crate::perf_counters::dormant_tick();
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let callback = self.event_callback.clone();
        let now = self.clock.now();
        self.frame_instant = Some(now);
        self.css_animations.advance_dormant(now);
        self.css_transitions.advance_dormant(now);
        let step = if tree.motion_ids.is_empty() {
            MotionStep { awake: Vec::new(), asleep: crate::dormant_wake::Wake::Never, settled: Vec::new() }
        } else {
            let focus_styles = self.focus.styles(&tree, tree.keyboard_focus_dim());
            let pointer_state = self.pointer.clone();
            let pointer = pointer_state.borrow();
            self.step_motions(&tree, window, now, &focus_styles, &pointer)
        };
        emit_motion_settled(&callback, &tree, &step.settled);
        // Motion's `change` follows the animation and not the element being seen, so the events of a
        // value that only dormant elements show are sent here, in the frame they would have been in.
        self.motion_values
            .set_appearance(color_scheme_of(window.appearance()));
        let motion_values = self.motion_values.advance_dormant(now);
        emit_motion_value_events(&callback, &motion_values.events);
        self.emit_css_events(&callback, &tree);
        if !step.awake.is_empty() {
            // A motion that no frame has seen run: a frame of its own sets it going.
            cx.notify();
        } else {
            let wake = self.dormant_clock_wake(&tree).merge(step.asleep);
            self.wake_dormant(wake, window, cx);
        }
    }
}

impl gpui::Render for GpuixView {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::IntoElement;

        self.apply_window_title(window);
        settle_scroll_writes(window.window_handle().window_id());
        self.paint_reports.borrow_mut().scrolls.begin_pass();
        self.note_pass(window);
        self.apply_pointer_lock(window, cx);
        layout_is_drawn(window.window_handle().window_id());
        self.install_patcher(window, cx);
        self.sync_commit_patching();
        let verifies = self.retain.verifies_frames();
        self.tapes.verify(verifies);
        // A build is not the same twice in a frame here (anchor-size() reads the size the trigger
        // painted a pass ago), so outside the subtrees that replayed the two passes differ, and
        // every wrapper makes a dispatch node.
        window.set_retention_whole_frame(false);
        window.set_commit_survey(Some(Rc::new({
            let flips = self.layout_flips.clone();
            let tree = self.tree.clone();
            // A draw an update runs inline can start with the tree locked by that update: then
            // there is no commit to survey that the update has not just made.
            move |_: &gpui::Window| tree.try_lock().is_ok_and(|tree| flips.wants_survey(tree.revision()))
        })));
        window.set_frame_steps(Some(self.frame_steps().before_draw()));
        window.set_scroll_patch_registries(verifies.then(|| {
            let window_id = window.window_handle().window_id();
            let tapes = self.tapes.clone();
            Rc::new(move |_: &gpui::Window| {
                // The frame built whole after the translate is about to forget which rows the translate moved.
                tapes.settle_adopted(window_id);
                crate::automation::describe_registries(window_id)
            }) as Rc<dyn Fn(&gpui::Window) -> String>
        }));
        window.set_retention_verifier(verifies.then(|| {
            let tapes = self.tapes.clone();
            Rc::new(move |window: &gpui::Window| {
                // A pass that only lays out records no tape. What it publishes is the registry.
                if window.is_layout_pass() {
                    return crate::automation::describe_bounds(window.window_handle().window_id());
                }
                tapes.describe_replays(window.is_retention_reference())
            }) as Rc<dyn Fn(&gpui::Window) -> String>
        }));
        self.tapes.begin_frame();
        if !window.is_retention_reference() {
            self.tapes.forget_replays();
        }

        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        if let Some(id) = PENDING_FOCUS_ELEMENT.with(|pending| pending.borrow_mut().take()) {
            self.pending_focus_element = Some(PendingFocus::new(id, window, cx));
        }

        // Clone Arc so we don't borrow self.tree — frees self for focus_handles access.
        let tree_arc = self.tree.clone();
        {
            // Before the live states: a `focus()` requested in the commit that made the element and the
            // blur of a control that lost focusability land here, and the sheets must read the result.
            let tree = tree_arc.lock().unwrap();
            self.sync_focus_handles(&tree, window, cx);
        }
        self.sync_live_states(window);

        let tree = tree_arc.lock().unwrap();
        self.keyframes.set_sheet(&tree.sheets.keyframes);
        let callback = self.event_callback.clone();
        // What this build reports of the elements is read from the tree as it stands.
        tree.relevance.note_transforms_captured();

        // Ensure custom element instances are destroyed when their IDs disappear.
        self.custom_registry
            .prune_missing(|id| tree.elements.contains_key(&id), window);

        // Clean up scroll handles for destroyed elements (IDs removed from tree).
        // Scrollability-based cleanup (element still exists but style changed
        // from scroll to non-scroll) is handled inside build_host_container().
        self.scroll_handles
            .retain(|id, _| tree.elements.contains_key(id));
        self.virtual_lists
            .retain(|id, _| tree.elements.contains_key(id));
        self.containers.retain(|id| tree.elements.contains_key(&id));
        tree.relevance.retain(|id| tree.elements.contains_key(&id));
        // Only a destroyed element leaves these maps, and a sweep is a pass over every element in
        // them: one with a tape, one with an animation.
        let destroyed = tree.removals() != self.swept_at;
        if destroyed {
            self.tapes.retain(|id| tree.elements.contains_key(&id));
            crate::automation::retain_bounds(window.window_handle().window_id(), |id| {
                tree.elements.contains_key(&crate::layout::list_marker_paint::item_of_box(id))
            });
        }
        self.paint_statics.prune(|id| tree.elements.contains_key(&id));
        // Pruned by listener, not existence: dropping `onLayout` and adding it
        // back reports the size again, like a fresh observer.
        {
            let mut reports = self.paint_reports.borrow_mut();
            reports.scrolls.retain(|id| {
                tree.elements
                    .get(&id)
                    .is_some_and(|element| element.events().contains("scroll"))
            });
            crate::observers::prune(
                &mut reports.observers,
                |id| tree.elements.contains_key(&id),
                |id, event| {
                    tree.elements
                        .get(&id)
                        .is_some_and(|element| element.events().contains(event))
                },
            );
        }
        // Build the element tree. custom_registry, focus_handles, and scroll_handles
        // are different fields of self, so Rust allows borrowing all simultaneously.
        let theme = Theme::dark();
        // Everything time-dependent in a pass (motions, springs, transitions, animations, scroll
        // animations, scrollbar fades) reads this one instant. Only a draw takes a new one, so
        // a layout a read forces advances nothing and fires no event of progress, and a handler
        // that reads layout from a change event cannot make the next sample come early. The
        // reference pass of a verified frame takes the instant of the pass it is compared with:
        // on a clock that runs on it would be a pass ahead, and a replayed subtree placed by
        // something that animates would differ from it by the distance that moved. Those are all
        // sampled at `now` and not stepped, so building again at the same instant gives the same
        // state.
        let now = self.pass_instant(window);
        crate::scroll::begin_frame(window.window_handle().window_id(), |id| tree.elements.contains_key(&id));
        crate::layout::anchor_size::begin_frame(window.window_handle().window_id(), |id| tree.elements.contains_key(&id));
        crate::scrollbar::begin_frame(
            window.window_handle().window_id(),
            now,
            &self.clock,
            self.scroller_style
                .unwrap_or_else(|| crate::scrollbar::ScrollerStyle::of_system(cx)),
            window.draw_pass(),
        );
        // Stepped by the frame steps, before the frame that paints it.
        let scroll_animating = crate::scroll::animating_in(window.window_handle().window_id());
        // Before the motion sync reads them, so an element that stopped being
        // measured does not seed its motion from a size laid out long ago.
        self.measurements
            .prune(|id| tree.elements.contains_key(&id));
        let focus_styles = self.focus.styles(&tree, tree.keyboard_focus_dim());
        tree.relevance.set_focus_within(&focus_styles.within);
        let pointer_state = self.pointer.clone();
        let pointer = pointer_state.borrow();
        // Before the motions are synced, which ask what has a box: the builds below read the same.
        crate::layout::box_generation::hold_display(&tree, self.css_transitions.held_displays());
        // An element that went `display: none` is not built again, so this is where its subtree is told.
        for id in tree.take_pending_hides() {
            self.css_transitions.hide(&tree, id, now);
            self.css_animations.hide(&tree, id, now);
        }
        let (stepped, motion_settled) =
            self.sync_motions_for_build(&tree, window, now, &focus_styles, &pointer, None);
        let motion_animating = self.motion_synced.as_ref().map_or(stepped, |synced| synced.moving.clone());
        self.motion_values
            .set_appearance(color_scheme_of(window.appearance()));
        let motion_value_frame = self.sync_values(&tree, window, now);
        if destroyed {
            self.css_transitions
                .retain(|id| tree.elements.contains_key(&id));
            self.css_animations
                .retain(|id| tree.elements.contains_key(&id));
            self.swept_at = tree.removals();
        }
        self.contents_styles.clear();
        self.svg_trees.retain(|id| tree.elements.contains_key(&id));
        self.layout_flips.retain(tree.revision(), !window.is_layout_pass(), |id| {
            tree.elements
                .get(&id)
                .is_some_and(|element| element.custom_props().contains_key("layout"))
        });
        // Pruned by DECLARATION, not existence: an element that drops its
        // `highlight` prop keeps living, and its cached group list holds a copy
        // of every string in its subtree.
        self.highlights.retain(|id, _| {
            tree.elements
                .get(id)
                .is_some_and(|element| element.custom_props().contains_key("highlight"))
        });
        let mut highlight_events = Vec::new();
        crate::accessibility::links::sync(&tree);
        let activation = self.activation();
        let commanded: Vec<u64> = self
            .css_transitions
            .take_commanded()
            .into_iter()
            .chain(self.css_animations.take_commanded())
            .chain(std::mem::take(&mut self.script_commanded))
            .collect();
        let dormancy = Dormancy {
            tree: &tree,
            window: window.window_handle().window_id(),
            animations: &self.css_animations,
            transitions: &self.css_transitions,
            motion_states: &self.motion_states,
            keyframes: &self.keyframes,
            statics: &self.paint_statics,
            now,
        };
        let value_key = self.motion_value_key(&tree, window);
        let value_index = self.motion_value_index.as_ref().filter(|(known, _)| *known == value_key).map(|(_, index)| index.clone());
        let value_bindings = value_index.as_deref();
        self.tapes.settle_rows(window.window_handle().window_id());
        self.retain.forget_left_rows(&self.tapes.take_left(), &tree);
        if !window.is_layout_pass() {
            self.tapes.begin_rows();
        }
        crate::caret::hand_over(&self.caret_handover, window, &self.custom_registry, &self.editing_caret);
        let caret_shown = self.sync_editing_caret(&tree, window, cx);
        self.retain.begin_frame(crate::retain::Sources {
            tree: &tree,
            hovered: pointer.chains().0,
            hover_paint: pointer.take_paint_pending(),
            active: pointer.chains().1,
            focus: &focus_styles,
            focusable: &self.focus_handles,
            scrolls: &self.scroll_handles,
            measured: self.measurements.take_changed(),
            links: crate::accessibility::links::take_changed(tree.id()),
            commanded,
            stacking_runs: self.stacking_runs(),
            relevance: tree.relevance.pending(),
            customs: self.custom_registry.retain_states(),
            motion: running_motion(&tree, &self.motion_states, None, (&self.css_animations, &self.css_transitions), &self.keyframes, now),
            dormant: &|id| dormancy.holds(id),
            clock_due: &|id| {
                self.custom_registry.clock_due(id)
                    || self.editing_caret.due(id, caret_shown)
                    || match value_bindings {
                        Some(index) => self.motion_values.element_due(index, id),
                        None => motion_value_due(&self.motion_values, &tree, id),
                    }
            },
            verdicts: self.dormancy_verdicts(&tree, window),
            selection: self.selection.lock().identity(),
            pass: window.draw_pass(),
            tally: crate::retain::gate::Tally::of(&window.retained_counters()),
            relocations: window.retained_counters().relocations,
            reference: window.is_retention_reference(),
            layout_only: window.is_layout_pass(),
        });
        // The elements left dormant keep their animations on time without a build: their clocks
        // move here, and what they ask of the window goes to a tick that draws nothing.
        let moves = self.retain.take_dormant_moves();
        for &id in &moves.left {
            for id in with_shapes(&tree, id) {
                self.css_animations.leave_dormant(id);
                self.css_transitions.leave_dormant(id);
            }
        }
        for &id in &moves.entered {
            for id in with_shapes(&tree, id) {
                self.css_animations.enter_dormant(id);
                self.css_transitions.enter_dormant(id);
            }
        }
        if !window.is_retention_reference() {
            self.css_animations.advance_dormant(now);
            self.css_transitions.advance_dormant(now);
        }
        let result = match tree.root_id {
            Some(root_id) => {
                let mut ctx = self.build_ctx(
                    &tree,
                    &callback,
                    &activation,
                    &pointer,
                    &mut highlight_events,
                    Fonts::of(cx),
                    BuildStart {
                        inherited: Inherited::root(
                            &theme,
                            window.appearance(),
                            self.frameless,
                            window.viewport_size(),
                        )
                        .with_registered_properties(&tree),
                        doc_path: Vec::new(),
                        doc_hosts: Arc::from([]),
                        now,
                        stacking_root: true,
                        stacking_item: false,
                        placed_by_parent: false,
                        text_box_trim: Default::default(),
                        focus_styles,
                        control_styles: Default::default(),
                        scroller: None,
                    },
                );
                build_element(root_id, &mut ctx, window, cx)
            }
            None => gpui::Empty.into_any_element(),
        };
        tree.note_frame_built();
        self.retain.finish_frame();
        self.retain.publish_anchors(&tree);
        drop(pointer);
        self.custom_registry
            .load_hidden_images(&tree, &callback, window, cx);
        // Flushed after the root build so a `setState` in the handler cannot
        // re-enter this build.
        emit_highlight_events(&callback, &highlight_events);
        emit_motion_settled(&callback, &tree, &motion_settled);
        emit_motion_value_events(&callback, &motion_value_frame.events);
        self.emit_css_events(&callback, &tree);
        emit_layout_events(&callback, &tree, self.layout_flips.take_events());
        let transitions_running = self.css_transitions.take_active();
        let animations_running = self.css_animations.take_active();
        let transitions_active = transitions_running | animations_running;
        let (motion_awake, dormant_motion) = self.note_motion_split(&tree, motion_animating, now);
        let motion_active = !motion_awake.is_empty();
        // What a frame that changed nothing but a scroll offset is told from: the paint of the pointer frame asks.
        let viewport = window.viewport_size();
        let layout_animating = crate::motion::take_layout_animating(
            &mut self.css_transitions,
            &mut self.css_animations,
            &self.motion_states,
            &motion_awake,
            &self.layout_flips,
            now,
        );
        self.hover_after_scroll.note_build(
            tree.revision(),
            (f32::from(viewport.width), f32::from(viewport.height)),
            layout_animating,
        );
        if !window.is_layout_pass() {
            self.layout_flips.note_ticking(transitions_active || motion_active);
        }
        self.emit_selection_change(&callback);

        // The frame reset must paint BEFORE any text, so it is the first child of
        // the root wrapper. Without it the selection registry accumulates stale
        // entries across frames and a drag resolves against elements that are no
        // longer on screen.
        let observing = !tree.geometry_ids.is_empty() || self.paint_reports.borrow().observers.is_observing();
        let result = {
            use gpui::prelude::*;
            let drag_move_view = cx.weak_entity();
            let drag_end_view = drag_move_view.clone();
            let editing_pointer = crate::editing::pointer::EditingPointer::new(self.editing_pointer.clone(), tree_arc.clone(), callback.clone());
            let mut root = gpui::div()
                .size_full()
                .on_modifiers_changed(crate::events::keyboard::note_modifiers(self.routing.clone()))
                .on_painted(self.measurements.frame_counter());
            root.text_style().tab_size = Some(crate::css::tab_size::DEFAULT);
            crate::css::word_break::set_defaults(root.text_style());
            root.text_style().hang_trailing_spaces =
                Some(crate::text::white_space::WhiteSpace::default().hangs_trailing_spaces());
            crate::events::clipboard::with_actions(
                with_window_menu_actions(root),
                self.selection.clone(),
                callback.clone(),
            )
                .child(crate::events::listeners::pointer_frame(
                    cx.weak_entity(),
                    crate::events::listeners::PointerDispatch {
                        pointer: self.pointer.clone(),
                        activation: activation.clone(),
                        window_actions: self.simulated_window_actions.clone(),
                        resync_by_frame: self.resync_by_frame,
                        editing: editing_pointer.clone(),
                    },
                    self.pointer.borrow().observed(),
                    self.hover_after_scroll.clone(),
                ))
                .child(crate::events::keyboard::window_input_listeners(
                    tree_arc.clone(),
                    callback.clone(),
                    self.routing.clone(),
                    self.pointer.clone(),
                ))
                .child(selection_frame_reset(
                    self.selection.clone(),
                    editing_pointer,
                    move |window, position, app| {
                        // This listener can run inside an update of GpuixView (an
                        // accessibility activation does). A nested update panics, so wait.
                        let drag_move_view = drag_move_view.clone();
                        app.defer(move |app| {
                            drag_move_view
                                .update(app, |view, cx| view.on_selection_mouse_move(window, position, cx))
                                .ok();
                        });
                    },
                    move |app| {
                        let drag_end_view = drag_end_view.clone();
                        app.defer(move |app| {
                            drag_end_view
                                .update(app, |view, _cx| view.stop_selection_scroll())
                                .ok();
                        });
                    },
                ))
                .child(crate::automation::bounds_frame_reset())
                .child(crate::observers::frame_sweep(
                    self.paint_reports.clone(),
                    tree_arc.clone(),
                    tree.relevance.clone(),
                    callback.clone(),
                    observing,
                ))
                .child(result)
                .into_any_element()
        };

        // Sync scroll handles to thread_local so napi methods (scrollTo,
        // getScrollOffset) can access them without an App context.
        let window_id = window.window_handle().window_id();
        SCROLL_HANDLES.with(|cell| {
            let mut cell = cell.borrow_mut();
            let handles = cell.of_mut(window_id);
            handles.clear();
            for (&id, handle) in &self.scroll_handles {
                if !crate::scroll::has_scrolling_box(&tree, id) {
                    continue;
                }
                handles.insert(id, handle.clone());
            }
        });
        VIRTUAL_LIST_STATES.with(|cell| {
            let mut cell = cell.borrow_mut();
            let states = cell.of_mut(window_id);
            states.clear();
            for (&id, entry) in &self.virtual_lists {
                states.insert(id, entry.state.clone());
            }
        });
        // One-shot: a queued scroll for a list that did not build this frame
        // would otherwise fire on some later frame, against child indices that
        // no longer match what JS meant.
        PENDING_VIRTUAL_LIST_SCROLLS.with(|cell| cell.borrow_mut().clear(window_id));
        VIRTUAL_LIST_REPORTERS.with(|cell| {
            let mut cell = cell.borrow_mut();
            let reporters = cell.of_mut(window_id);
            reporters.clear();
            for (&id, entry) in &self.virtual_lists {
                reporters.insert(id, entry.reporter.clone());
            }
        });
        VIRTUAL_LIST_STATES.with(|states| {
            VIRTUAL_LIST_REPORTERS.with(|reporters| {
                crate::scroll_write::settle_lists(window_id, states.borrow().of(window_id), reporters.borrow().of(window_id))
            })
        });

        let motion_value_demand = motion_value_demand(&tree, &self.motion_values, &self.retain);
        let asks_next_frame = motion_active
            || transitions_active
            || motion_value_demand == crate::motion::Demand::Frame
            || scroll_animating;
        self.retain.note_clock_asked(crate::retain::Asked {
            transitions: transitions_running,
            other: animations_running || motion_active || motion_value_demand == crate::motion::Demand::Frame || scroll_animating,
        });
        if asks_next_frame {
            self.request_next_frame(window, scroll_animating);
        } else {
            let wake = self.dormant_clock_wake(&tree).merge(dormant_motion);
            self.wake_dormant(wake, window, cx);
        }

        result
    }
}

// ── Element builders ─────────────────────────────────────────────────

static EMPTY_STYLE: std::sync::LazyLock<StyleDesc> = std::sync::LazyLock::new(StyleDesc::default);

/// What an element that has no box in the layout is built as. It has the id of the element, like
/// every host does, and not the id-less `Empty`: a retained root names its layout node by its
/// path, and an element without an id of its own is named by its parent's, which is the node of
/// whatever else under that parent has none. It is `display: none` all the same: a block would be
/// an item of a flex or grid parent, with the gap around it.
fn absent_host(id: u64) -> gpui::AnyElement {
    use gpui::{InteractiveElement, IntoElement, Styled};
    gpui::div().id(crate::events::ids::host_element_id(id)).hidden().into_any_element()
}

pub(crate) fn build_element(
    id: u64,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> gpui::AnyElement {
    build_element_in(id, ctx, window, cx, None)
}

/// `build_element`, for the subtree gpui asked for after the frame was built if `prekeyed`: the
/// key the frame that deferred it entered it with.
fn build_element_in(
    id: u64,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
    prekeyed: Option<crate::retain::EnterKey>,
) -> gpui::AnyElement {
    let mut unit = None;
    let mut patch_root_env = None;
    let mut box_root_env = None;
    let mut anchor_env = None;
    let mut scroll_env = None;
    if let Some(known) = ctx.tree.elements.get(&id) {
        let plain = ctx.baseline_probe.is_none()
            && ctx.inline_line.is_none()
            && ctx.doc_hosts.is_empty()
            && ctx.containing_heights.is_empty()
            && ctx.atomic_extracted.is_none()
            && !crate::text::atomic::is_collecting();
        let boxed = !matches!(
            crate::layout::table::part(known),
            Some(
                crate::layout::table::Part::RowGroup(_)
                    | crate::layout::table::Part::Row
                    | crate::layout::table::Part::Column
                    | crate::layout::table::Part::ColumnGroup
            )
        );
        let patch_root =
            ctx.retain.can_be_patch_root(ctx.tree, id, &ctx.inherited.colors, &ctx.inherited.lengths, ctx.inherited.visibility_set, &ctx.control_styles);
        let box_root = ctx.retain.makes_box_roots() && crate::layout::box_root::is_candidate(ctx.tree, known);
        let skip = ctx.retain.enter(crate::retain::Entry {
            id,
            revision: known.subtree_revision,
            inherited: &ctx.inherited,
            stacking_root: ctx.stacking_root,
            stacking_item: ctx.stacking_item,
            placed_by_parent: ctx.placed_by_parent,
            atomic_root: ctx.atomic_root,
            contents_overlay: ctx.contents_overlay.is_some().then_some(ctx.contents_key),
            anchor_scope: ctx.anchor_scope.is_some(),
            text_box_trim: ctx.text_box_trim,
            plain,
            container: container_key(known, ctx),
            boxed,
            prekeyed,
            scroller: ctx.scroller,
            lift_run: &|| {
                opacity_runs(known, ctx.css_animations, ctx.css_transitions, ctx.motion_states, ctx.motion_values, ctx.now)
                    || transform_runs(known, ctx.css_animations, ctx.css_transitions, ctx.motion_states, ctx.motion_values, ctx.now)
            },
            patch_root,
            box_root,
        });
        if let Some(skip) = skip {
            ctx.contents_overlay = None;
            ctx.contents_dynamic = 0;
            ctx.anchor_scope = None;
            return retained_root(id, skip, ctx, window, cx);
        }
        scroll_env = ctx.retain.scroll_root_entry().map(|enter| FrameEnv {
            start: BuildStart::of(ctx),
            enter,
            relocatable: true,
            forced: ctx.retain.in_forced_content(),
        });
        unit = ctx.retain.begin_unit(plain && boxed && prekeyed.is_none()).map(|enter| FrameEnv {
            start: BuildStart::of(ctx),
            enter,
            relocatable: false,
            forced: false,
        });
        if unit.is_none() {
            let scrolls = known.style.as_deref().is_some_and(|style| crate::scroll::Axes::of(style).scrolls_for_user());
            // A scroller is never recorded as a root (it is excluded), so what a patch root would make of it is
            // only that nothing in it is recorded: an anchor is tried first, and keeps what is in it.
            if scrolls {
                anchor_env = ctx.retain.begin_anchor(plain && boxed && prekeyed.is_none()).map(|enter| FrameEnv {
                    start: BuildStart::of(ctx),
                    enter,
                    relocatable: false,
                    forced: false,
                });
            }
            if anchor_env.is_none() {
                patch_root_env = ctx.retain.begin_patch_root().map(|enter| FrameEnv {
                    start: BuildStart::of(ctx),
                    enter,
                    relocatable: false,
                    forced: false,
                });
                if patch_root_env.is_none() {
                    box_root_env = ctx.retain.begin_box_root().map(|enter| FrameEnv {
                        start: BuildStart::of(ctx),
                        enter,
                        relocatable: false,
                        forced: false,
                    });
                }
            }
        }
    }
    // After the retained decision: what the `display: contents` ancestors pass down is covered by
    // `contents_key`, and a deferred build of the subtree enters it again.
    let outside = enter_contents(ctx);
    let element = build_element_unpumped(id, ctx, window, cx);
    if let Some(outside) = outside {
        ctx.inherited = outside;
    }
    let unit = unit.and_then(|env| ctx.retain.end_unit().map(|(subtree, lift_z)| (env, subtree, lift_z)));
    let unit_is_box_root = unit.is_some() && ctx.retain.unit_is_box_root();
    // Every style resolves while its element is built, and a virtual-list row is
    // built in list layout, so this is the one place that sees both.
    crate::background_images::pump(window, cx);
    let anchor = anchor_env.and_then(|env| ctx.retain.end_anchor().map(|subtree| (env, subtree)));
    let unrecorded_box = if patch_root_env.is_some() || box_root_env.is_some() { ctx.retain.unrecorded_box_root() } else { None };
    let recording = if let Some(known) = ctx.tree.elements.get(&id) {
        ctx.retain.costly(|| crate::retain::costly(ctx.tree, known));
        ctx.retain.exit()
    } else {
        None
    };
    match (unit, recording) {
        (Some((env, subtree, lift_z)), _) => unit_root(id, env, subtree, lift_z, unit_is_box_root, element, ctx),
        (None, _) if anchor.is_some() => {
            let (env, subtree) = anchor.expect("checked");
            anchor_root(id, env, subtree, element, ctx)
        }
        (None, Some(recording)) => recorded_root(id, recording, patch_root_env, box_root_env, scroll_env, element, ctx),
        (None, None) => crate::layout::box_root::wrap_unrecorded(id, unrecorded_box, patch_root_env.or(box_root_env), element, ctx),
    }
}

/// What the build of an element starts from, as the build around it hands it down.
#[derive(Clone)]
pub(crate) struct BuildStart {
    inherited: Inherited,
    doc_path: Vec<u32>,
    doc_hosts: Arc<[crate::text::selection::Host]>,
    now: web_time::Instant,
    stacking_root: bool,
    stacking_item: bool,
    placed_by_parent: bool,
    text_box_trim: gpui::TextBoxTrim,
    focus_styles: crate::focus::FocusStyles,
    control_styles: crate::retained_tree::ControlStyles,
    scroller: Option<crate::retain::Scroller>,
}

impl BuildStart {
    /// The start of a build of a child that comes in as the child of the element `start` was noted for, at `index` among its siblings,
    /// in the frame being drawn now.
    pub(crate) fn for_entering(
        mut self,
        index: u32,
        now: web_time::Instant,
        focus_styles: crate::focus::FocusStyles,
        viewport: gpui::Size<gpui::Pixels>,
    ) -> Self {
        self.now = now;
        *self.doc_path.last_mut().expect("a child of a scroller's content has a place among its siblings") = index;
        self.focus_styles = focus_styles;
        self.inherited.lengths = self.inherited.lengths.with_viewport(f64::from(f32::from(viewport.width)), f64::from(f32::from(viewport.height)));
        self
    }

    /// Where the element this starts the build of sits in the document.
    fn doc_path(&self) -> crate::text::selection::DocPath {
        crate::text::selection::DocPath::new(self.doc_hosts.clone(), self.doc_path.as_slice().into())
    }

    /// What `ctx` hands the element it is about to build, left as it is: the element takes the
    /// flags itself.
    fn of(ctx: &BuildCtx) -> Self {
        Self {
            inherited: ctx.inherited.clone(),
            doc_path: ctx.doc_path.clone(),
            doc_hosts: ctx.doc_hosts.clone(),
            now: ctx.now,
            stacking_root: ctx.stacking_root,
            stacking_item: ctx.stacking_item,
            placed_by_parent: ctx.placed_by_parent,
            text_box_trim: ctx.text_box_trim,
            focus_styles: ctx.focus_styles.clone(),
            control_styles: ctx.control_styles.clone(),
            scroller: ctx.scroller,
        }
    }
}

/// What a build of a subtree after the frame needs of the build around the element, which is
/// over by then.
#[derive(Clone)]
pub(crate) struct FrameEnv {
    start: BuildStart,
    enter: crate::retain::EnterKey,
    /// Whether the subtree is recorded to be put elsewhere by its scroller.
    relocatable: bool,
    /// Whether the subtree is inside the content a read of geometry forced.
    forced: bool,
}

impl FrameEnv {
    /// The build of a root a scroll builds again, in the frame being drawn: where it is among its siblings now, and what a frame reads
    /// at its start (see [`BuildStart::for_entering`]).
    pub(crate) fn for_scroll(
        mut self,
        index: u32,
        now: web_time::Instant,
        focus_styles: crate::focus::FocusStyles,
        viewport: gpui::Size<gpui::Pixels>,
    ) -> Self {
        self.start = self.start.for_entering(index, now, focus_styles, viewport);
        self
    }

    pub(crate) fn doc_path(&self) -> crate::text::selection::DocPath {
        self.start.doc_path()
    }
}

#[cfg(test)]
impl FrameEnv {
    pub(crate) fn for_test(inherited: Inherited, enter: crate::retain::EnterKey, now: web_time::Instant) -> Self {
        Self {
            start: BuildStart {
                inherited,
                doc_path: Vec::new(),
                doc_hosts: Arc::from([]),
                now,
                stacking_root: false,
                stacking_item: false,
                placed_by_parent: false,
                text_box_trim: Default::default(),
                focus_styles: Default::default(),
                control_styles: Default::default(),
                scroller: None,
            },
            enter,
            relocatable: false,
            forced: false,
        }
    }
}

/// The element standing for a subtree the frame found unchanged. gpui builds the subtree from
/// `GpuixView::build_subtree` if it cannot use what it recorded of it, and until then it is as if
/// it had been built: its effects outside the frame are repeated, and the registries it writes
/// are filled from its tape when gpui replays it.
fn retained_root(
    id: u64,
    skip: crate::retain::Skip,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> gpui::AnyElement {
    use gpui::IntoElement;

    for effect in skip.effects.iter().flat_map(|effects| effects.iter()) {
        match effect {
            crate::tape::BuildEffect::Measured(id) => ctx.measurements.keep(*id),
            crate::tape::BuildEffect::Image(key, url) => crate::background_images::request(*key, url),
            crate::tape::BuildEffect::ContainerRead(container, axes) => {
                if let Some(scope) = ctx.inherited.container_chain() {
                    scope.repeat_read(*container, *axes);
                }
            }
        }
    }
    crate::background_images::pump(window, cx);
    ctx.subtree.merge(skip.subtree);
    let start = BuildStart::of(ctx);
    ctx.stacking_root = false;
    ctx.stacking_item = false;
    ctx.placed_by_parent = false;
    ctx.text_box_trim = Default::default();
    let doc = ctx.doc_path();
    let env = FrameEnv { start, enter: skip.enter, relocatable: skip.overscan.is_some(), forced: ctx.retain.in_forced_content() };
    let patch_root_env = env.clone();
    let scroll_env = skip.scroll_root.then(|| env.clone());
    let mut patch = crate::retain::scroll_roots::RootPatch::None;
    let view = cx.weak_entity();
    let mut retained = gpui::retained(
        retained_id(id),
        skip.token,
        move |window, cx| {
            view.update(cx, |view, cx| view.build_subtree(id, env, window, cx))
                .expect("the view of a window lives as long as the window draws")
        },
    )
    .on_replay_translated(replay_hook(id, ctx.tapes.clone(), ctx.measurements.clone(), doc));
    if let Some(overscan) = skip.overscan {
        retained = retained.relocatable(overscan);
    }
    if skip.ignores_text_color {
        retained = retained.ignoring_text_color();
    }
    retained = retained.cull_outset(skip.subtree.outset());
    if let Some(z) = skip.lift_z {
        retained = retained.lift_z(z);
    }
    if skip.patch_root {
        if ctx.retain.registers_skipped_patch_root(ctx.tree, id) {
            patch = if skip.box_root { crate::retain::scroll_roots::RootPatch::Relayout } else { crate::retain::scroll_roots::RootPatch::Repaint };
            retained = patch.apply(retained);
            ctx.retain.add_patch_root(crate::retain::Unit { id, env: patch_root_env });
            if skip.box_root {
                ctx.retain.note_box_root(id);
            }
        }
    } else if skip.box_root {
        patch = crate::retain::scroll_roots::RootPatch::Relayout;
        retained = patch.apply(retained);
        ctx.retain.add_box_root(crate::retain::Unit { id, env: patch_root_env });
    }
    if let (Some(env), Some(overscan)) = (scroll_env, skip.overscan) {
        let shape = crate::retain::scroll_roots::RootShape {
            token: skip.token,
            overscan,
            ignores_text_color: skip.ignores_text_color,
            subtree: skip.subtree,
            lift_z: skip.lift_z,
            patch,
        };
        ctx.retain.add_scroll_root(id, crate::retain::scroll_roots::ScrollRoot { shape, env });
    }
    retained.into_any_element()
}

/// `element`, the build of the root `id`, with the tape that goes with what gpui records of it: the
/// tape of the recording of a presented frame, or in a pass that only lays out the tape of its layout
/// record, which is kept apart so that the recording that stands keeps its own.
fn taped(tapes: &crate::tape::Tapes, id: u64, element: gpui::AnyElement, window: &gpui::Window, doc: crate::text::selection::DocPath) -> gpui::AnyElement {
    use gpui::IntoElement;

    if window.retention_records() {
        let tape = tapes.renew(id, doc);
        crate::tape::Taped::new(element, tape).into_any_element()
    } else if window.is_layout_pass() && window.retention_allowed() {
        let tape = crate::tape::Tape::laid_out(doc);
        tapes.set_laid_out(id, tape.clone());
        crate::tape::Taped::laid_out(element, tape).into_any_element()
    } else {
        element
    }
}

pub(crate) fn retained_id(id: u64) -> gpui::ElementId {
    gpui::ElementId::NamedInteger(gpui::SharedString::new_static("gpuix-retained"), id)
}

/// The element a retained root of [`retained_id`] was built for.
pub(crate) fn retained_root_of(id: &gpui::GlobalElementId) -> Option<u64> {
    retained_name_root_of(id.last()?)
}

/// [`retained_root_of`] for the id a root was built with, which is the last of its global id.
pub(crate) fn retained_name_root_of(id: &gpui::ElementId) -> Option<u64> {
    match id {
        gpui::ElementId::NamedInteger(name, element) if name.as_ref() == "gpuix-retained" => Some(*element),
        _ => None,
    }
}

/// What a replay of the retained root `id` does outside the frame: the registries it wrote are
/// written again from its tape. `doc` is where the visit that makes the hook found the root in the document. The hook does not
/// keep it: gpui keeps a lifted root that is no relocatable as a hole in the recording of the root around it, and paints the
/// hole with the hook it had when that recording was made, which a later frame may paint after something was inserted before
/// that root. The text goes under the path the root has when the hook runs ([`crate::tape::TapeStore::doc_of`]).
pub(crate) fn replay_hook(
    id: u64,
    tapes: crate::tape::Tapes,
    measurements: crate::motion::measure::Measurements,
    doc: crate::text::selection::DocPath,
) -> impl Fn(gpui::RetainedPhase, gpui::Point<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static {
    tapes.visited(id, doc);
    replayed_hook(id, tapes, measurements)
}

/// [`replay_hook`] for a root the frame visited already.
pub(crate) fn replayed_hook(
    id: u64,
    tapes: crate::tape::Tapes,
    measurements: crate::motion::measure::Measurements,
) -> impl Fn(gpui::RetainedPhase, gpui::Point<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static {
    move |phase, delta, window, _| {
        let phase = match phase {
            gpui::RetainedPhase::Prepaint => {
                measurements.republish_parent_content(id, window);
                crate::tape::Phase::Prepaint
            }
            gpui::RetainedPhase::Paint => {
                measurements.republish_parent_content(id, window);
                crate::tape::Phase::Paint
            }
            gpui::RetainedPhase::Layout => crate::tape::Phase::Layout,
            gpui::RetainedPhase::LayoutRecorded => crate::tape::Phase::LayoutRecorded,
            gpui::RetainedPhase::LayoutPaint => crate::tape::Phase::LayoutPaint,
            gpui::RetainedPhase::LiftedBegin(rel) => return tapes.begin_lifted(id, rel),
            gpui::RetainedPhase::LiftedEnd => return tapes.end_lifted(id),
            gpui::RetainedPhase::LiftedPaint(rel) => crate::tape::Phase::Lifted(rel),
            gpui::RetainedPhase::Scrolled(shift) => return tapes.shift(window.window_handle().window_id(), id, shift),
        };
        tapes.replay(window.window_handle().window_id(), id, phase, delta, &tapes.doc_of(id));
    }
}

/// `element`, just built whole as the unit `id` (see `Retain::begin_unit`), as a patchable retained
/// root that is recorded in every frame and replayed in none, for gpui to leave what a tick needs
/// to repaint it alone: its key is not the one of the frame before. The root hands over the
/// element built, and keeps `env` for building it again.
fn unit_root(
    id: u64,
    env: FrameEnv,
    subtree: crate::layout::cull::Subtree,
    lift_z: Option<i32>,
    box_root: bool,
    element: gpui::AnyElement,
    ctx: &mut BuildCtx,
) -> gpui::AnyElement {
    use gpui::IntoElement;

    let hook = replay_hook(id, ctx.tapes.clone(), ctx.measurements.clone(), ctx.doc_path());
    let mut retained = gpui::retained(retained_id(id), ctx.retain.unit_key(), taped_build(id, element, ctx.tapes.clone(), ctx.doc_path()))
        .on_replay_translated(hook)
        .cull_outset(subtree.outset());
    if let Some(z) = lift_z {
        retained = retained.lift_z(z);
    }
    retained = if box_root { retained.patchable_relayout() } else { retained.patchable() };
    ctx.retain.add_unit(crate::retain::Unit { id, env });
    if box_root {
        ctx.retain.note_box_root(id);
    }
    retained.into_any_element()
}

/// `element`, the scroller `id` built whole, as a retained root that gpui records in every frame as a
/// source for a patch that lays it out again (`Retained::patchable_relayout`) and never replays: its key
/// is not the one of the frame before, as a unit's is not, and the scroller stays an element every frame
/// builds. What is in it keeps the roots it has. The root keeps `env` for building the scroller again.
fn anchor_root(
    id: u64,
    env: FrameEnv,
    subtree: crate::layout::cull::Subtree,
    element: gpui::AnyElement,
    ctx: &mut BuildCtx,
) -> gpui::AnyElement {
    use gpui::IntoElement;

    let hook = replay_hook(id, ctx.tapes.clone(), ctx.measurements.clone(), ctx.doc_path());
    let retained = gpui::retained(retained_id(id), ctx.retain.unit_key(), taped_build(id, element, ctx.tapes.clone(), ctx.doc_path()))
        .on_replay_translated(hook)
        .cull_outset(subtree.outset())
        .patchable_relayout();
    ctx.retain.add_anchor(crate::retain::Unit { id, env });
    retained.into_any_element()
}

/// `element`, just built whole, as the root gpui records in this frame for the next to replay
/// (`Retain::exit`): the key is the one the record this build leaves has, so the frame after enters
/// the element with a key that gpui has a recording of, and builds nothing, where a root that is
/// first recorded by the build that follows would be built twice.
fn recorded_root(
    id: u64,
    recording: crate::retain::Recording,
    patch_root_env: Option<FrameEnv>,
    box_root_env: Option<FrameEnv>,
    scroll_env: Option<FrameEnv>,
    element: gpui::AnyElement,
    ctx: &mut BuildCtx,
) -> gpui::AnyElement {
    use crate::retain::scroll_roots::RootPatch;
    use gpui::IntoElement;

    let hook = replay_hook(id, ctx.tapes.clone(), ctx.measurements.clone(), ctx.doc_path());
    let mut patch = RootPatch::None;
    let mut retained = gpui::retained(retained_id(id), recording.token, taped_build(id, element, ctx.tapes.clone(), ctx.doc_path()))
        .on_replay_translated(hook)
        .cull_outset(recording.subtree.outset());
    if let Some(overscan) = recording.overscan {
        retained = retained.relocatable(overscan);
    }
    if recording.ignores_text_color {
        retained = retained.ignoring_text_color();
    }
    if let Some(z) = recording.lift_z {
        retained = retained.lift_z(z);
    }
    if let Some(env) = patch_root_env.or(box_root_env) {
        match (recording.patch_root, recording.box_root) {
            // A box root that is a patch root is one root: a patch lays it out again when a commit edits it.
            (true, true) => {
                patch = RootPatch::Relayout;
                retained = patch.apply(retained);
                ctx.retain.add_patch_root(crate::retain::Unit { id, env });
                ctx.retain.note_box_root(id);
            }
            (true, false) => {
                patch = RootPatch::Repaint;
                retained = patch.apply(retained);
                ctx.retain.add_patch_root(crate::retain::Unit { id, env });
            }
            (false, true) => {
                patch = RootPatch::Relayout;
                retained = patch.apply(retained);
                ctx.retain.add_box_root(crate::retain::Unit { id, env });
            }
            (false, false) => {}
        }
    }
    if let (Some(env), Some(overscan)) = (scroll_env, recording.overscan) {
        let shape = crate::retain::scroll_roots::RootShape {
            token: recording.token,
            overscan,
            ignores_text_color: recording.ignores_text_color,
            subtree: recording.subtree,
            lift_z: recording.lift_z,
            patch,
        };
        ctx.retain.add_scroll_root(id, crate::retain::scroll_roots::ScrollRoot { shape, env });
    }
    retained.into_any_element()
}

/// What a retained root hands gpui for a subtree built already: the element, with the tape of what
/// its prepaint and paint write into the registries when gpui records it.
pub(crate) fn taped_build(
    id: u64,
    element: gpui::AnyElement,
    tapes: crate::tape::Tapes,
    doc: crate::text::selection::DocPath,
) -> impl FnOnce(&mut gpui::Window, &mut gpui::App) -> gpui::AnyElement {
    move |window, _| taped(&tapes, id, element, window, doc)
}

/// Takes the query containers and custom properties of the `display: contents` ancestors a
/// spliced child comes from into `ctx.inherited`, before its own `@container` blocks are
/// evaluated, and returns what to put back afterwards. The rest of what such an ancestor passes
/// down is the overlay the child's style is filled from.
fn enter_contents(ctx: &mut BuildCtx) -> Option<Inherited> {
    let levels = ctx.contents_overlay.as_ref()?.contents_levels.clone()?;
    let outside = ctx.inherited.clone();
    for level in levels.iter() {
        if let Some(custom) = &level.custom {
            ctx.inherited.custom = ctx.inherited.custom.descend(custom);
        }
        if let Some((id, declaration)) = &level.declaration {
            ctx.inherited = ctx.inherited.clone().enter_children();
            ctx.inherited.self_container = Some(Arc::new(crate::layout::container::ContainerScope::without_size(
                *id,
                declaration.clone(),
                ctx.inherited.lengths,
                ctx.inherited.custom.clone(),
                ctx.inherited.containers.clone(),
            )));
        }
    }
    Some(outside)
}

/// What `animate_style` starts from.
pub(crate) struct StyleInputs<'a> {
    /// The style with the `@container` blocks folded in: what the stages ask whether they apply to.
    pub(crate) declared: Option<&'a StyleDesc>,
    /// `declared` as the style table's own `Arc`, when no `@container` block changed it.
    pub(crate) shared: Option<&'a Arc<StyleDesc>>,
    /// `declared` with the state styles (`hover`, `focus`, ...) folded in.
    pub(crate) base: Option<&'a StyleDesc>,
    pub(crate) before_transition: Option<&'a StyleDesc>,
    pub(crate) pointer_states: crate::events::state_styles::PointerStates,
    /// Until every container above has been laid out once, the style is a guess that the next
    /// pass replaces. It must not seed a transition or an animation: the correct style would
    /// then animate in from the guess.
    pub(crate) provisional: bool,
    /// Whether a `display: none` that a transition produces ends the build: only an element with
    /// a box has one to end.
    pub(crate) may_hide: bool,
}

/// An element's style in this frame, after the stages that move with time. Owned, so that the
/// build of an element and the overlay of a `display: contents` element that is never built read
/// the one result.
pub(crate) struct Animated {
    /// A `display` transition has hidden the element: no stage after it ran.
    hidden: bool,
    // Boxed: `StyleDesc` is ~13 KB and an `Option` of it is moved whole into this struct even when
    // it is `None`, which is nearly always.
    transitioned: Option<Box<crate::motion::DeclaredStyle>>,
    moved: Option<Box<StyleDesc>>,
    bound: Option<Box<StyleDesc>>,
    animated: Option<Box<StyleDesc>>,
    /// What the animations of an `<svg>` write on its root, for its shapes to inherit.
    svg_css: Vec<(&'static str, String)>,
    /// Whether the element is measured (and wrapped to be).
    measured: bool,
    measurement: Option<crate::motion::measure::Measurement>,
    /// What runs on the element now, as `retain::Dynamic` bits.
    dynamic: u8,
}

impl Animated {
    /// The style before `motion`, motion values and keyframes.
    fn declared<'s>(&'s self, base: Option<&'s StyleDesc>) -> Option<&'s StyleDesc> {
        self.transitioned.as_ref().map(|declared| &*declared.style).or(base)
    }

    pub(crate) fn current<'s>(&'s self, base: Option<&'s StyleDesc>) -> Option<&'s StyleDesc> {
        self.animated
            .as_deref()
            .or(self.bound.as_deref())
            .or(self.moved.as_deref())
            .or_else(|| self.declared(base))
    }

    /// Whether `current` is another style than `base`.
    fn restyled(&self) -> bool {
        self.transitioned.is_some() || self.moved.is_some() || self.bound.is_some() || self.animated.is_some()
    }
}

/// Steps what moves an element's style to `ctx.now`, in the order the cascade has it: CSS
/// transitions on the state-folded style, then `motion` (an `animate` value is an inline style and
/// beats a transition), then motion values, then CSS animations, which beat every normal
/// declaration except on a property a transition is running on, as a transition beats an
/// animation.
///
/// It advances the state of the element (`CssTransitions`, `CssAnimations`), so it runs once per
/// frame for an element, and says what it found to the caller instead of noting it in `ctx.retain`:
/// the element being built is not always the one that was stepped.
fn animate_style(
    ctx: &mut BuildCtx,
    window: &gpui::Window,
    element: &crate::retained_tree::RetainedElement,
    input: StyleInputs,
) -> Animated {
    let id = element.id;
    if input.provisional || !crate::layout::content_visibility::is_forced_by_ancestor(ctx.tree, element) {
        ctx.css_animations.release(id);
        ctx.css_transitions.release(id);
        let steps = !input.provisional;
        return animate_style_at(ctx, window, element, input, steps);
    }
    // Content forced for a read shows what its animations are at this instant, and nothing of them
    // moves on: the runs, the clocks, the events and the wakes are what they were, so the frames
    // that skip the content find it as the last of them left it.
    let animations_wanted = ctx.css_animations.wants(id, input.declared);
    let transitions_wanted = ctx.css_transitions.wants(id, input.declared);
    let animations = ctx.css_animations.rewind_point(id);
    let transitions = ctx.css_transitions.rewind_point(id);
    let mut animated = animate_style_at(ctx, window, element, input, false);
    ctx.css_animations.rewind(animations, ctx.now);
    ctx.css_transitions.rewind(transitions);
    // Chrome styles the element for the read and its animations and transitions run from there,
    // whether or not it is ever rendered: the clock keeps them on time, and the DOM hears of them
    // when the content renders (`CssAnimations::hold`). This is after the rewind, which puts back
    // the wakes of the element.
    if animations_wanted {
        ctx.css_animations.hold(id);
    }
    if transitions_wanted {
        ctx.css_transitions.hold(id);
    }
    if animated.dynamic != 0 {
        ctx.tree.relevance.note_timed_read(ctx.now);
    }
    // The build is not dynamic for the frames that skip it.
    animated.dynamic &= crate::retain::Dynamic::Motion as u8 | crate::retain::Dynamic::MotionValues as u8;
    animated
}

/// `steps`: the element is built for a frame, so what it runs counts (it marks the build dynamic, it
/// is an effect group or has a transform for as long as it runs, and its measurement is kept). An
/// element built for a read of skipped content or provisionally only has its values.
pub(crate) fn animate_style_at(
    ctx: &mut BuildCtx,
    window: &gpui::Window,
    element: &crate::retained_tree::RetainedElement,
    input: StyleInputs,
    steps: bool,
) -> Animated {
    use crate::retain::Dynamic;

    let id = element.id;
    let props = element.custom_props();
    let has_motion = props.contains_key("motion");
    let motion_binding = props.get("motionValues");
    let moves = !input.provisional;
    let transitions_wanted = moves && ctx.css_transitions.wants(id, input.declared);
    let animations_wanted = moves && ctx.css_animations.wants(id, input.declared);
    // A plain element has no measurement to read: it is not wrapped below, and
    // the root render prunes the measurement of any element that was not.
    let reads_measurement = has_motion || transitions_wanted || animations_wanted;
    let measured = has_motion || (steps && reads_measurement);
    // Motion and bound values resolve their colours when they are stepped, before the build, so the
    // `currentColor` of one is not read as it is built.
    if has_motion || motion_binding.is_some() {
        ctx.inherited.colors.note_read();
    }
    let measurement = reads_measurement.then(|| ctx.measurements.get(id)).flatten();
    let svg = (element.element_type == "svg").then(|| crate::motion::SvgSource { own: props, ancestors: &[] });
    // An `<svg>` that declares its first transition in the update that changes an SVG prop starts
    // from the prop it had.
    let props_before = (svg.is_some() && transitions_wanted && !ctx.css_transitions.tracks(id))
        .then(|| element.custom_props_before())
        .filter(|before| matches!(before, std::borrow::Cow::Owned(_)));
    let svg_before = props_before
        .as_deref()
        .map(|own| crate::motion::SvgSource { own, ancestors: &[] });
    let mut dynamic = 0;
    if has_motion && ctx.motion_states.get(&id).is_some_and(|state| state.is_animating(ctx.now)) {
        dynamic |= Dynamic::Motion as u8;
    }
    if motion_binding.is_some() {
        dynamic |= Dynamic::MotionValues as u8;
    }
    let transitioned = (transitions_wanted || animations_wanted).then(|| {
        let focus = ctx.focus_styles.layers(id, ctx.focus_handles.contains_key(&id));
        Box::new(crate::motion::resolve_declared_style(
            transitions_wanted.then_some(&mut *ctx.css_transitions),
            animations_wanted.then_some((&mut *ctx.css_animations, ctx.keyframes)),
            input.before_transition,
            svg.as_ref().map(|source| (source, crate::motion::PropTarget::SvgHost)),
            svg_before.as_ref().map(|source| (source, crate::motion::PropTarget::SvgHost)),
            &ctx.inherited.colors,
            &ctx.inherited.parent_values(),
            input.pointer_states,
            ctx.motion_states.get(&id),
            id,
            input
                .shared
                .map_or_else(|| input.declared.unwrap_or(&EMPTY_STYLE).into(), crate::motion::StyleRef::from),
            focus,
            measurement.as_ref(),
            ctx.inherited.interpolate_size,
            crate::motion::Scope::Element,
            ctx.now,
        ))
    });
    // A `display` transition with `allow-discrete` kept the box until now.
    if input.may_hide
        && crate::layout::box_generation::declares_display_none(element)
        && transitioned
            .as_ref()
            .is_none_or(|declared| declared.style.display.as_deref() == Some("none"))
    {
        return Animated {
            hidden: true,
            transitioned: None,
            moved: None,
            bound: None,
            animated: None,
            svg_css: Vec::new(),
            measured,
            measurement,
            dynamic: dynamic
                | if animations_wanted
                    && crate::motion::CssAnimations::declares(transitioned.as_ref().map(|declared| &*declared.style))
                {
                    Dynamic::Animation as u8
                } else {
                    0
                },
        };
    }
    // A paused transition holds its value over an instant that no clock moves, so it is no run that a recording of the element is
    // wrong about later (`CssTransitions::moves`); the style it gives is still applied.
    if transitioned.as_ref().is_some_and(|declared| declared.transitions.is_some()) && ctx.css_transitions.moves(id) {
        dynamic |= Dynamic::Transition as u8;
    }
    let declared_style = transitioned.as_ref().map(|declared| &*declared.style).or(input.base);
    let moved = if has_motion {
        ctx.motion_states
            .get(&id)
            .and_then(|state| state.visible_style(ctx.now))
            .map(|style| {
                // `Arc<StyleDesc>` is shared, so the animated frame is applied to a
                // copy. Mutating through the pointer would restyle every element
                // that declared the same style.
                let mut resolved = Box::new(declared_style.cloned().unwrap_or_default());
                style.apply_to(&mut resolved);
                resolved
            })
    } else {
        None
    };
    // Motion values are inline style as well, and come after `motion`.
    let bound = motion_binding.map(|binding| {
        let mut resolved = Box::new(moved.as_deref().or(declared_style).cloned().unwrap_or_default());
        ctx.motion_values.apply(binding, &mut resolved, &ctx.inherited.parent_values());
        resolved
    });
    let underlying_style = bound.as_deref().or(moved.as_deref()).or(declared_style);
    let css_values = animations_wanted
        .then(|| {
            let beneath = underlying_style.unwrap_or(&EMPTY_STYLE);
            let subject = if element.element_type == "svg" {
                crate::motion::Subject::svg_host(beneath, element.custom_props())
            } else {
                crate::motion::Subject::element(beneath)
            };
            ctx.css_animations.update(
                id,
                declared_style.unwrap_or(&EMPTY_STYLE),
                &subject,
                &ctx.inherited.colors,
                &ctx.inherited.parent_values(),
                measurement.as_ref(),
                ctx.inherited.interpolate_size,
                crate::motion::Scope::Element,
                ctx.now,
            )
        })
        .flatten();
    // Decided from the style as resolved and the state the update kept: a held `animation*` that
    // came to no animation (`animation: var(--a)` with `--a: none`) has nothing to run.
    if animations_wanted && ctx.css_animations.wants(id, declared_style) {
        dynamic |= Dynamic::Animation as u8;
    }
    // What the transitions and animations of an `<svg>` write on its root, for its shapes to inherit.
    let running = transitioned.as_ref().and_then(|declared| declared.transitions.as_ref());
    let mut svg_css = css_values.as_ref().map(|values| values.svg_attributes_beneath(running)).unwrap_or_default();
    svg_css.extend(running.map(crate::motion::TransitionStyle::svg_attributes).unwrap_or_default());
    let animated = css_values.map(|values| {
        let mut resolved = Box::new(underlying_style.cloned().unwrap_or_default());
        values.apply_to(
            &mut resolved,
            transitioned
                .as_ref()
                .and_then(|declared| declared.transitions.as_ref()),
        );
        resolved
    });
    let (mut transitioned, mut moved, mut bound, mut animated) = (transitioned, moved, bound, animated);
    // An element built as forced content (or provisionally) is not a step of the clocks of its
    // states: it is not an effect group or a transform for the frames that skip it, whatever they say.
    if steps {
        let opacity = opacity_runs(element, ctx.css_animations, ctx.css_transitions, ctx.motion_states, ctx.motion_values, ctx.now);
        let transform = ctx.css_animations.animates_transform(element.id) || ctx.css_transitions.animates_transform(element.id);
        let in_motion = transform_runs(element, ctx.css_animations, ctx.css_transitions, ctx.motion_states, ctx.motion_values, ctx.now);
        if opacity || in_motion {
            // The one `Animated::current` picks: each of the others is made from a copy of the ones below it.
            let current = animated
                .as_deref_mut()
                .or(bound.as_deref_mut())
                .or(moved.as_deref_mut())
                .or_else(|| transitioned.as_deref_mut().map(|declared| Arc::make_mut(&mut declared.style)))
                .expect("an animation that runs has the style it runs on");
            current.animating_opacity |= opacity;
            current.animating_transform |= transform;
            current.transform_in_motion |= in_motion;
        }
    }
    Animated {
        hidden: false,
        transitioned,
        moved,
        bound,
        animated,
        svg_css,
        measured,
        measurement,
        dynamic,
    }
}

/// Whether an animation or a transition of the `opacity` of `element` is current: a CSS animation or
/// transition, `motion`, or a motion value that is moving. For as long as one is, the element is an
/// effect group at every opacity it samples (`StyleDesc::animating_opacity`).
fn opacity_runs(
    element: &crate::retained_tree::RetainedElement,
    animations: &crate::motion::CssAnimations,
    transitions: &crate::motion::CssTransitions,
    motion_states: &HashMap<u64, crate::motion::MotionState>,
    motion_values: &crate::motion::MotionValueStore,
    now: web_time::Instant,
) -> bool {
    let props = element.custom_props();
    animations.animates_opacity(element.id)
        || transitions.animates_opacity(element.id)
        || (props.contains_key("motion")
            && motion_states.get(&element.id).is_some_and(|state| state.animates_opacity(now)))
        || props.get("motionValues").is_some_and(|binding| motion_values.animates_opacity(binding))
}

/// Whether a CSS animation or transition, a `motion` track or a motion value that moves, scales or turns
/// `element` is moving. Only the CSS ones keep a transform at every value they sample
/// (`StyleDesc::animating_transform`): Motion writes `transform` each frame, `none` at its defaults.
/// All of them make the element lifted for as long as the run does (`Entry::lift_run`).
fn transform_runs(
    element: &crate::retained_tree::RetainedElement,
    animations: &crate::motion::CssAnimations,
    transitions: &crate::motion::CssTransitions,
    motion_states: &HashMap<u64, crate::motion::MotionState>,
    motion_values: &crate::motion::MotionValueStore,
    now: web_time::Instant,
) -> bool {
    let props = element.custom_props();
    animations.animates_transform(element.id)
        || transitions.animates_transform(element.id)
        || (props.contains_key("motion") && motion_states.get(&element.id).is_some_and(|state| state.animates_transform(now)))
        || props.get("motionValues").is_some_and(|binding| motion_values.animates_transform(binding))
}

/// What a `display: contents` element handed down in a frame, kept for the other children spliced
/// out of it.
struct ContentsFrame {
    now: web_time::Instant,
    /// The style it showed, for the elements below it that resolve against it.
    style: Option<Arc<StyleDesc>>,
    handed: crate::layout::contents::Handed,
}

/// Sets the overlay of `child_id`, a child of `parent` spliced out of the `display: contents`
/// elements between them, and what runs on those elements, in `ctx`. They are never built, so
/// their motion, motion values, transitions and keyframes are stepped here, once a frame for each
/// (`ctx.contents_styles`), by the same `animate_style` as an element that is built. What they
/// pass down is the style they show now, and a `display: contents` element that runs something
/// marks the build of each child it hands that to as dynamic, so a frame builds it, and the way
/// up to the `display: contents` element, while it runs.
fn splice_overlay(
    ctx: &mut BuildCtx,
    window: &gpui::Window,
    parent: &crate::retained_tree::RetainedElement,
    child_id: u64,
) {
    ctx.contents_overlay = None;
    ctx.contents_key = 0;
    ctx.contents_dynamic = 0;
    let Some(wrappers) = crate::layout::contents::contents_between(ctx.tree, parent, child_id) else {
        return;
    };
    if wrappers.is_empty() {
        return;
    }
    let mut frames: Vec<Arc<ContentsFrame>> = Vec::with_capacity(wrappers.len());
    for (ix, wrapper) in wrappers.iter().enumerate() {
        let frame = match ctx.contents_styles.get(&wrapper.id).filter(|frame| frame.now == ctx.now) {
            Some(frame) => frame.clone(),
            None => {
                let frame = Arc::new(contents_frame(ctx, window, &wrappers[..ix], &frames, wrapper));
                ctx.contents_styles.insert(wrapper.id, frame.clone());
                frame
            }
        };
        frames.push(frame);
    }
    if let Some(overlay) = crate::layout::contents::overlay_of(frames.iter().map(|frame| &frame.handed)) {
        ctx.contents_overlay = Some(overlay.style);
        ctx.contents_key = overlay.key;
        ctx.contents_dynamic = overlay.dynamic;
    }
}

/// `wrapper`, a `display: contents` element inside `above` (outermost first, with the frames they
/// showed), as it shows in this frame.
fn contents_frame(
    ctx: &mut BuildCtx,
    window: &gpui::Window,
    above: &[&crate::retained_tree::RetainedElement],
    frames: &[Arc<ContentsFrame>],
    wrapper: &crate::retained_tree::RetainedElement,
) -> ContentsFrame {
    let declared = wrapper.style.as_deref();
    let moves = wrapper.custom_props().contains_key("motion")
        || wrapper.custom_props().contains_key("motionValues")
        || ctx.css_transitions.wants(wrapper.id, declared)
        || ctx.css_animations.wants(wrapper.id, declared);
    let reads_vars = declared.is_some_and(crate::css::var_substitution::reads_vars);
    if !moves && !reads_vars {
        return ContentsFrame {
            now: ctx.now,
            style: wrapper.style.clone(),
            handed: crate::layout::contents::Handed::new(wrapper.id, declared, 0),
        };
    }
    // It inherits from the elements around it as they show now: `em`, `currentColor` and the
    // colours a transition starts from.
    let inside = above.iter().zip(frames).fold(ctx.inherited.clone(), |inherited, (above, frame)| {
        inherited.descend(frame.style.as_deref(), above.has_inert_prop())
    });
    let outside = std::mem::replace(&mut ctx.inherited, inside);
    let var_style = declared.and_then(|style| {
        let custom = ctx.focus_styles.custom_of(wrapper.id, style, false, &ctx.inherited.custom);
        crate::css::var_substitution::resolve(style, &custom)
    });
    if var_style.is_some() {
        crate::css::custom_properties::reads::note();
    }
    let base = var_style.as_deref().or(declared);
    if !moves {
        ctx.inherited = outside;
        return ContentsFrame {
            now: ctx.now,
            style: base.map(|style| Arc::new(style.clone())),
            handed: crate::layout::contents::Handed::new(wrapper.id, base, 0),
        };
    }
    let animated = animate_style(
        ctx,
        window,
        wrapper,
        StyleInputs {
            declared,
            shared: wrapper.style.as_ref(),
            base,
            before_transition: wrapper.style_before_transition(),
            pointer_states: Default::default(),
            provisional: false,
            may_hide: false,
        },
    );
    ctx.inherited = outside;
    let shown = animated.current(base);
    ContentsFrame {
        now: ctx.now,
        style: if animated.restyled() || var_style.is_some() {
            shown.map(|style| Arc::new(style.clone()))
        } else {
            wrapper.style.clone()
        },
        handed: crate::layout::contents::Handed::new(wrapper.id, shown, animated.dynamic),
    }
}

fn build_element_unpumped(
    id: u64,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> gpui::AnyElement {
    // Copy the tree reference out of `ctx`, so `element` borrows the tree and
    // not the build context, which the children below need mutably.
    let tree = ctx.tree;
    let stacking_root = std::mem::take(&mut ctx.stacking_root);
    let stacking_item = std::mem::take(&mut ctx.stacking_item);
    let placed_by_parent = std::mem::take(&mut ctx.placed_by_parent);
    let atomic_root = std::mem::take(&mut ctx.atomic_root);
    let passed_trim = std::mem::take(&mut ctx.text_box_trim);
    // Meant for this element, and not for the next one built when it returns early.
    let contents_overlay = ctx.contents_overlay.take();
    let contents_dynamic = std::mem::take(&mut ctx.contents_dynamic);
    let anchor_scope = ctx.anchor_scope.take();
    let Some(element) = tree.elements.get(&id) else {
        return absent_host(id);
    };
    // The states of a generated box (`.btn:hover::before`) are those of the element it belongs to.
    let state_id = crate::layout::generated::state_owner(id);
    crate::perf_counters::element_built();
    if contents_dynamic != 0 {
        ctx.retain.dynamic_bits(id, contents_dynamic | crate::retain::Dynamic::Spliced as u8);
    }

    // `@container` blocks fold into the declared style before anything reads it, so state
    // styles, transitions and motion all see the style the containers above select.
    let containers = ctx.inherited.chain();
    let container_style = element
        .style
        .as_deref()
        .and_then(|style| crate::layout::container::fold(style, &containers));
    let declared = container_style.as_ref().or(element.style.as_deref());
    // The style it had before it declared a transition went through the same containers.
    let before_transition = element
        .style_before_transition()
        .and_then(|before| crate::layout::container::fold(before, &containers));
    // A parent builds its children by whether this element has a box and by its `order`, before
    // this element is built, so what it assumed has to be what the folded style says.
    if element.style.as_deref().is_some_and(|style| style.container_rules.is_some())
        && crate::layout::container::settle(element, declared)
    {
        window.request_redraw_before_present();
    }
    // Its container units read the axes their containers contain.
    let reads_containers = element.style.as_deref().is_some_and(StyleDesc::reads_containers);
    if let (Some(style), Some(scope)) = (element.style.as_deref(), ctx.inherited.container_chain()) {
        scope.note_reads_from(style.container_unit_axes);
    }
    // Until every container above has been laid out once, the style is a guess that the next
    // pass replaces. It must not seed a transition or an animation: the correct style would
    // then animate in from the guess.
    let provisional = reads_containers
        && ctx.inherited.container_chain().is_some_and(|scope| !scope.is_known());
    if crate::layout::box_generation::is_display_none(element) {
        tree.resolved.borrow_mut().forget(id);
        ctx.css_transitions.hide(tree, id, ctx.now);
        ctx.css_animations.hide(tree, id, ctx.now);
        ctx.retain.absent();
        return absent_host(id);
    }
    ctx.css_transitions.show(id);
    ctx.css_animations.show(id);

    // `hover`, `active`, `groupHover`, `groupActive` and `groupFocusWithin` are
    // folded into the base here, before motion, so the GPUI element never sees them: the dispatcher
    // decides who is hovered.
    let pointer_states = declared
        .map(|style| ctx.pointer_states(state_id, style, element.has_inert_prop()))
        .unwrap_or_default();
    let state_style = declared.and_then(|style| {
        pointer_states
            .any()
            .then(|| crate::events::state_styles::resolve_pointer_states(style, pointer_states))
    });
    let base_style = state_style.as_ref().or(declared);
    // A `var()` reads the custom properties the element computes to, its own included, and those
    // of the focus variants that apply to it. It is substituted before anything reads the style, so inheritance, transitions, animations and
    // motion see what the element declares.
    let (var_style, own_custom) = ctx.substitute_vars(state_id, base_style);
    if var_style.is_some() {
        crate::css::custom_properties::reads::note();
    }
    let base_style = var_style.as_deref().or(base_style);
    ctx.retain.pointer(pointer_states);
    ctx.retain.focus(&ctx.focus_styles, state_id, ctx.focus_handles.contains_key(&state_id));
    if let Some(links) = crate::accessibility::links_key(id) {
        ctx.retain.shape(links);
    }

    let layout_source = element.custom_props().get("layout");
    let animated = animate_style(
        ctx,
        window,
        element,
        StyleInputs {
            declared,
            shared: element.style.as_ref().filter(|_| container_style.is_none()),
            base: base_style,
            before_transition: before_transition.as_ref().or(element.style_before_transition()),
            pointer_states,
            provisional,
            may_hide: true,
        },
    );
    ctx.retain.measurement(animated.measurement.as_ref());
    ctx.retain.dynamic_bits(id, animated.dynamic);
    if animated.dynamic & crate::retain::Dynamic::OWN != 0 {
        let paints_only = runs_paint_only(
            tree,
            element,
            ctx.css_animations,
            ctx.css_transitions,
            ctx.motion_states,
            ctx.keyframes,
            ctx.now,
        );
        ctx.retain.paints_only(paints_only);
        tree.relevance.note_layout_run(id, !paints_only);
    } else {
        tree.relevance.note_layout_run(id, false);
    }
    if layout_source.is_some() {
        ctx.retain.exclude(crate::retain::Exclusion::LayoutAnimation);
    }
    if animated.hidden {
        tree.resolved.borrow_mut().forget(id);
        ctx.css_transitions.hide(tree, id, ctx.now);
        ctx.css_animations.hide(tree, id, ctx.now);
        ctx.retain.absent();
        return absent_host(id);
    }
    let measured = animated.measured;
    let declared_style = animated.declared(base_style);
    // A focus variant that resets a property is folded in here, where a variant that only sets
    // fields is laid over the element by the builders (`focus::apply_focus_styles`): over what motion
    // moved, as the builders lay it.
    let focus_reset_style = animated
        .current(base_style)
        .and_then(|style| {
            let focusable = ctx.focus_handles.contains_key(&state_id);
            // A box has no focus handle for the builders to lay a variant over it with.
            if state_id == id {
                ctx.focus_styles.folded_for_resets(id, style, focusable)
            } else {
                ctx.focus_styles.folded_for_box(state_id, style, focusable)
            }
        });
    let current_style = focus_reset_style.as_deref().or(animated.current(base_style));
    // An atomic inline's overlay is laid over its style after it has descended (below): what the boxes around it
    // declare is in `ctx.inherited` already.
    let overlaid_style = contents_overlay
        .as_ref()
        .filter(|_| !atomic_root)
        .map(|overlay| current_style.unwrap_or(&EMPTY_STYLE).with_inherited_overlay(overlay));
    let style = overlaid_style.as_deref().or(current_style);
    let anchored_style = anchor_scope.and_then(|anchored_id| {
        style.and_then(|style| crate::layout::anchor_size::resolve(window.window_handle().window_id(), anchored_id, style))
    });
    let style = anchored_style.as_ref().or(style);
    let natural_width_style = (measured
        && crate::motion::wants_natural_width(
            ctx.motion_states.get(&id),
            declared_style,
            ctx.inherited.interpolate_size,
            ctx.keyframes,
            ctx.now,
        ))
    .then(|| StyleDesc {
        measure_natural_width: true,
        ..style.cloned().unwrap_or_default()
    });
    let style = natural_width_style.as_ref().or(style);
    // Only a z-index differs for an item, and it is the rare style that has one, in the style or in
    // a focus variant, which is laid over the element when it is built.
    let item_style = (stacking_item && style.is_some_and(StyleDesc::declares_z_index)).then(|| {
        StyleDesc {
            flex_or_grid_item: true,
            ..style.cloned().unwrap_or_default()
        }
    });
    let style = item_style.as_ref().or(style);
    // The list prepaints a row inside a lift barrier, which hands nothing to the context around the
    // list: the root of a row does not lift, whatever its position, `z-index` or composite, as
    // `stacking::lifted_z` says of the retained tree.
    let lift_absorbed = crate::layout::stacking::absorbs_lift(tree, element, stacking_root);
    // An underline sits where the box that declares it says, and that box inherits
    // its offset.
    let offset_style = style.and_then(|style| {
        crate::css::text_underline_offset::with_inherited(style, ctx.inherited.underline_offset.clone())
    });
    let style = offset_style.as_ref().or(style);
    let contained_style = style.and_then(crate::layout::content_visibility::contained);
    let style = contained_style.as_ref().or(style);

    if style.is_some_and(StyleDesc::lays_out_unstably) {
        ctx.retain.exclude(crate::retain::Exclusion::UnstableLayout);
    }
    let position = style.and_then(|style| style.position.as_deref());
    let places_absolute = crate::layout::containing_block::is_placed_absolute(element, position, placed_by_parent);
    // A box its parent places is not placed by one outside it, so what holds it holds its containing block.
    // Not in the pass of a read that forces skipped content: a root recorded there replays a tape that
    // republishes boxes of the content the frames skip, so it stays the escape it was.
    let escapes = position == Some("absolute") && !(places_absolute && !tree.relevance.any_forced());
    ctx.retain.containing_block(position.is_some_and(|position| position != "static"), escapes);
    if let Some(reason) = crate::retain::Exclusion::of_position(position) {
        ctx.retain.exclude(reason);
    }

    // Inheritable style resolves once here so both built-ins and custom
    // elements see the same cascade.
    debug_assert!(
        style.is_none_or(|style| style.var_declarations.is_none()),
        "a held var() declaration reached the build unresolved"
    );
    // Children inherit what the element computes to with its focus variants laid over it, which
    // is the style a transitioning element already has (motion folds them), so with or without a
    // transition `.card:focus-within { color: red }` reaches the text below.
    let descend_style = style.map(|style| ctx.focus_styles.folded(state_id, style, ctx.focus_handles.contains_key(&state_id)));
    let mut descended = ctx
        .inherited
        .clone()
        .descend_with_custom(descend_style.as_deref(), element.has_inert_prop(), own_custom);
    descended.visibility_set |= crate::events::hover_paint::runs_motion(element);
    let atomic_overlaid = contents_overlay
        .filter(|_| atomic_root)
        .map(|overlay| style.unwrap_or(&EMPTY_STYLE).with_inherited_overlay(&overlay).into_owned());
    // The lengths of the boxes around an atomic are in `descended` already, but the text colour GPUI paints with is the
    // one a style declares (`ColorContext::declared`): the colour of the boxes around it reaches it only through the
    // overlay.
    if let Some(overlaid) = &atomic_overlaid {
        descended.colors = ctx
            .inherited
            .colors
            .descend(&ctx.focus_styles.folded(state_id, overlaid, ctx.focus_handles.contains_key(&state_id)));
    }
    let parent_inherited = std::mem::replace(&mut ctx.inherited, descended);
    let style = atomic_overlaid.as_ref().or(style);
    crate::layout::table::enter(&mut ctx.inherited.table_row, &mut ctx.inherited.table_cell, element);
    // The start of a logical inline pair is the right side in an rtl element.
    let rtl_style = style
        .filter(|_| ctx.inherited.direction.direction.is_rtl())
        .and_then(StyleDesc::mirrored_inline_pairs);
    let style = rtl_style.as_ref().or(style);
    // An atomic inline's margin and percentage width are the paragraph's to lay out. They
    // resolve against the font of the box, which is known now.
    let atomic_style = atomic_root.then(|| {
        let (stripped, extracted) = crate::text::atomic::strip(
            style.unwrap_or(&EMPTY_STYLE),
            &ctx.inherited.lengths,
            ctx.atomic_height_definite,
        );
        ctx.atomic_extracted = Some(extracted);
        stripped
    });
    let style = atomic_style.as_ref().or(style);
    // What the walks over the retained tree read (`resolved_style`): the style as painted, with
    // the focus variants, which the builders lay over the element, folded in.
    let focus_folded = style.map(|style| {
        ctx.focus_styles
            .folded(state_id, style, ctx.focus_handles.contains_key(&state_id))
    });
    let resolved = crate::resolved_style::Resolved::of(
        element,
        focus_folded.as_deref(),
        &ctx.inherited.colors,
        &ctx.inherited.lengths,
    );
    tree.resolved.borrow_mut().record(id, resolved);
    ctx.retain.lift_run(
        style.is_some_and(|style| style.animating_opacity)
            || transform_runs(element, ctx.css_animations, ctx.css_transitions, ctx.motion_states, ctx.motion_values, ctx.now),
    );
    let pseudo_context = ctx.retain.forms_pseudo_context(
        tree,
        id,
        &resolved,
        stacking_item,
        style,
        stacking_root || lift_absorbed,
        &ctx.inherited,
        &ctx.control_styles,
    );
    ctx.retain.stacking(|| {
        (
            if lift_absorbed { None } else { crate::layout::stacking::lift_z(&resolved, stacking_item) },
            stacking_root
                || pseudo_context
                || focus_folded
                    .as_deref()
                    .is_some_and(|style| crate::layout::stacking::creates_context(&resolved, style.flex_or_grid_item)),
        )
    });
    // The table this is a part of reads these to share the edges of its grid, and it was built first.
    if ctx.inherited.table.collapse && crate::layout::table::part(element).is_some() {
        tree.resolved.borrow_mut().record_borders(
            id,
            crate::css::border::sides(
                focus_folded.as_deref().unwrap_or(&EMPTY_STYLE),
                &ctx.inherited.colors,
                &ctx.inherited.lengths,
            ),
        );
    }
    // After the fold above: a group is its descendants' to follow, so the
    // element's own `groupHover` reads the groups outside it.
    if let Some(name) = style.and_then(StyleDesc::declared_group) {
        ctx.inherited.groups = Some(Arc::new(GroupScope {
            name,
            state: GroupState {
                hovered: ctx.pointer.is_hovered(id),
                active: ctx.pointer.is_active(id),
                focused_within: ctx.focus_styles.within.contains(&id),
            },
            parent: ctx.inherited.groups.take(),
        }));
    }

    // An element with a `containerType` or a `containerName` is a query container for what is built
    // below it. Its children see it, its own style does not (`Inherited::enter_children`).
    if let (Some(declaration), Some(sized)) = (
        style.and_then(crate::layout::container::declared),
        crate::layout::container::can_be_sized(element),
    ) {
        let parent_lengths = ctx.inherited.lengths;
        let custom = ctx.inherited.custom.clone();
        let above = ctx.inherited.containers.clone();
        ctx.inherited.self_container = Some(Arc::new(if sized {
            crate::layout::container::ContainerScope::new(
                id,
                declaration,
                ctx.containers.get(id),
                parent_lengths,
                custom,
                above,
            )
        } else {
            crate::layout::container::ContainerScope::without_size(id, declaration, parent_lengths, custom, above)
        }));
    }

    // A `highlight` here replaces any ancestor's: the nearest declaration wins,
    // and `GroupList::collect` skips nested declarations so an ancestor never
    // resolves or counts matches that will not paint.
    if let Some(value) = element.custom_props().get("highlight") {
        ctx.retain.exclude(crate::retain::Exclusion::Highlight);
        let has_listener = element.events().contains("highlight");
        let resolved = resolve_highlight(
            ctx.highlights,
            ctx.tree,
            id,
            value,
            &Theme::dark(),
            has_listener,
        );
        if let Some((_, Some(total))) = &resolved {
            ctx.highlight_events.push((id, *total));
        }
        ctx.inherited.highlight = resolved.map(|(context, _)| context);
    }

    // What the element holds is its own to say; the element above hears it once it is built.
    let enclosing = std::mem::replace(&mut ctx.subtree, crate::layout::cull::Subtree::empty());
    let built = match element.element_type.as_str() {
        // A separate builder per host type meant every interaction prop on the shared `Props`
        // type (onClick, hover, focus, tabIndex) type-checked, registered a JS listener, and
        // then silently did nothing. `<span>` is the same box as `<div>`; it only differs in
        // being inline inside a paragraph.
        host if crate::text::inline::is_host_type(host) => {
            ctx.custom_registry.destroy_unless(id, host);
            if crate::layout::contents::is_display_contents(element) {
                ctx.retain.exclude(crate::retain::Exclusion::DisplayContents);
                build_contents_container(element, style, stacking_root, ctx, window, cx)
            } else {
                ctx.text_box_trim = crate::css::text_box::requested(
                    style,
                    passed_trim,
                    &ctx.inherited.colors,
                    &ctx.inherited.lengths,
                );
                build_host_container(element, style, stacking_root || pseudo_context, lift_absorbed, places_absolute, ctx, window, cx)
            }
        }
        "virtual-list" => {
            ctx.custom_registry.destroy(id);
            ctx.subtree.block();
            ctx.retain.exclude(crate::retain::Exclusion::VirtualList);
            build_virtual_list(element, lift_absorbed, ctx, window, cx)
        }

        // Polymorphic dispatch for all custom elements.
        custom_type => {
            // An `<svg>` paints its shape children as one image, so they are
            // serialised instead of built.
            let is_svg = custom_type == "svg";
            if custom_type == "anchored" {
                ctx.retain.exclude(crate::retain::Exclusion::Anchored);
            }
            let svg_markup = is_svg
                .then(|| {
                    let font = ctx.inherited.parent_values();
                    ctx.svg_trees.markup(
                        ctx.tree,
                        id,
                        crate::custom_elements::svg_tree::Frame {
                            motion_states: ctx.motion_states,
                            animations: &mut *ctx.css_animations,
                            transitions: &mut *ctx.css_transitions,
                            keyframes: ctx.keyframes,
                            colors: &ctx.inherited.colors,
                            font: &font,
                            host: animated.svg_css.clone(),
                            now: ctx.now,
                        },
                    )
                })
                .flatten();
            let running_shapes = if is_svg {
                let running = shapes_running(
                    ctx.tree,
                    element,
                    (&*ctx.css_animations, &*ctx.css_transitions),
                    ctx.motion_states,
                    ctx.keyframes,
                    ctx.now,
                );
                if running != 0 {
                    ctx.retain.dynamic_bits(id, running);
                    ctx.retain.paints_only(runs_paint_only(
                        ctx.tree,
                        element,
                        ctx.css_animations,
                        ctx.css_transitions,
                        ctx.motion_states,
                        ctx.keyframes,
                        ctx.now,
                    ));
                }
                running != 0
            } else {
                false
            };
            let sized_style = is_svg
                .then(|| crate::custom_elements::svg_tree::sized_style(style, element.custom_props()))
                .flatten();
            let style = sized_style.as_ref().or(style);
            if custom_type == "anchored" {
                crate::layout::anchor_size::begin_build(window.window_handle().window_id(), tree, element);
            }
            crate::layout::container::settle_children(
                ctx.tree,
                element,
                &ctx.inherited.chain(),
                window,
            );
            let child_ids = crate::layout::contents::flatten(ctx.tree, &element.children);
            let custom_children: Vec<gpui::AnyElement> = if is_svg {
                Vec::new()
            } else {
                child_ids
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(_, child_id)| {
                        crate::layout::box_generation::generates_box(ctx.tree, *child_id)
                    })
                    .map(|(ix, child_id)| {
                        splice_overlay(ctx, window, element, child_id);
                        if custom_type == "anchored" {
                            ctx.anchor_scope = Some(id);
                            ctx.stacking_item = resolved.lays_out_items;
                        }
                        ctx.doc_path.push(ix as u32);
                        let child = build_element(child_id, ctx, window, cx);
                        ctx.doc_path.pop();
                        child
                    })
                    .collect()
            };
            let svg_drawn = svg_markup.clone();
            // The image of an `<svg>` is fitted to its box, so what draws outside it is what its own
            // style adds, as for a box. The shapes are not built, nothing below it needs a walk. A
            // checkbox or a radio paints nothing in its box (`input_choice`), so it is the same.
            let own_subtree = (is_svg || crate::custom_elements::input_choice::choice_of(element).is_some()).then(|| {
                crate::layout::cull::Subtree::of_element(
                    crate::layout::cull::Subtree::empty(),
                    style,
                    &ctx.inherited.colors,
                    &ctx.inherited.lengths,
                )
            });
            let click_path = click_path(ctx.tree, element);
            if !ctx.inherited.inert {
                ctx.retain.shape(click_path.len() as u64);
            }
            ctx.paint_reports
                .borrow_mut()
                .observers
                .note_clip_origin(id, element.events(), None);
            let inherited = &ctx.inherited;
            let render_ctx = CustomRenderContext {
                fonts: ctx.fonts.clone(),
                id,
                doc_path: ctx.doc_path(),
                events: element.events(),
                event_callback: ctx.event_callback,
                focus_handle: ctx.focus_handles.get(&id),
                focus_styles: ctx.focus_styles.clone(),
                click_path,
                activation: ctx.activation,
                style,
                colors: inherited.colors,
                lengths: inherited.lengths,
                font_features: inherited.font_features.clone(),
                font_variations: inherited.font_variations.clone(),
                children: custom_children,
                svg_markup,
                shapes_run: running_shapes,
                cull_outset: own_subtree.and_then(|subtree| subtree.outset()),
                selection: ctx.selection.clone(),
                selectable: inherited.selectable,
                inert: inherited.inert,
                selection_wash: inherited.selection_wash,
                highlight_set: inherited.highlight.clone(),
                props: element.custom_props(),
                pointer_events_none: inherited.pointer_events_none,
                app_region: inherited.app_region,
                stacking_root,
                lift_absorbed,
                resolved,
                toggled: crate::custom_elements::input_choice::toggled_of(ctx.tree, element),
                range: crate::custom_elements::input_range::reading_of(ctx.tree, element),
            };
            // What an adapter paints is not read by the build: it takes its text colour, and the
            // `currentColor` of its icons, when gpui paints it.
            inherited.colors.note_read();
            let built = ctx
                .custom_registry
                .render(custom_type, element.custom_props(), render_ctx, window, cx);
            if ctx.custom_registry.follows_clock(id, window, cx) {
                ctx.retain.blinks();
            }
            // What the adapter keeps for itself is the part of its build the tree cannot show. An
            // adapter that cannot name it is rebuilt every frame.
            let retain_state = ctx.custom_registry.retain_state(id);
            ctx.retain.custom_built(id, retain_state);
            match retain_state {
                Some(state) => ctx.retain.shape(state),
                // Its box is its style and its document (both in the key), whether or not a paint
                // has shown it yet: only a pass that paints needs the raster state to settle.
                None if is_svg && window.is_layout_pass() => ctx.retain.shape(0),
                None => {
                    ctx.retain.exclude(if is_svg {
                        crate::retain::Exclusion::Svg
                    } else {
                        crate::retain::Exclusion::CustomElement
                    });
                    ctx.retain.explain_exclusion(|| ctx.custom_registry.unretained_because(id));
                }
            }
            if is_svg {
                // A big document that moves is drawn a paint late, by a job: a tick cannot show it.
                if running_shapes && !ctx.custom_registry.draws_changes_at_once(id) {
                    ctx.retain.exclude(crate::retain::Exclusion::Svg);
                    ctx.retain.explain_exclusion(|| "shapes run on a document too big to rasterise in paint");
                }
                ctx.retain.shape(ctx.svg_trees.generation(id));
                ctx.retain.digest(|| format!("{svg_drawn:?}"));
            }
            // It draws and is hit as it likes, and paints and prepaints for itself, except an `<svg>`
            // or a choice control that can be culled.
            match own_subtree {
                Some(subtree) => ctx.subtree = subtree,
                None => ctx.subtree.block(),
            }
            built
        }
    };

    ctx.inherited = parent_inherited;
    // Motion and CSS transitions read layout back one frame later, so only the
    // elements they drive pay for the measurement. It wraps every kind of
    // element here, because the custom ones and `virtual-list` build their
    // GPUI element out of reach of `build_host_container`.
    let built = if measured {
        ctx.measurements.wrap(
            id,
            crate::motion::measure::Containment {
                percent_height_resolves: ctx.inherited.container.resolves_percent_height(style),
                flex_main: ctx.inherited.container.flex_main(),
            },
            built,
        )
    } else {
        built
    };
    let built = match layout_source {
        Some(source) => {
            // It moves the element by an offset of its own.
            ctx.subtree.block();
            ctx.layout_flips.wrap(id, source, built, ctx.now, ctx.motion_values)
        }
        None => built,
    };
    // An open popover draws in the top layer, outside its box in the tree.
    let built = match crate::html::popover::top_layer_priority(element) {
        Some(priority) => {
            ctx.subtree.block();
            crate::html::popover::into_top_layer(built, priority)
        }
        None => built,
    };
    #[cfg(feature = "test-support")]
    ctx.retain.check_declared(tree, element, style);
    let below = std::mem::replace(&mut ctx.subtree, enclosing);
    ctx.retain.subtree(below);
    ctx.subtree.merge(below);
    built
}

fn build_virtual_list(
    element: &crate::retained_tree::RetainedElement,
    lift_absorbed: bool,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> gpui::AnyElement {
    use gpui::prelude::*;

    let child_ids: Vec<u64> = element
        .children
        .iter()
        .copied()
        .filter(|child_id| ctx.tree.elements.contains_key(child_id))
        .collect();
    let child_revisions: Vec<u64> = child_ids
        .iter()
        .filter_map(|child_id| {
            ctx.tree
                .elements
                .get(child_id)
                .map(|child| child.subtree_revision)
        })
        .collect();
    let focusable_rows: HashSet<u64> = ctx
        .focus_handles
        .keys()
        .filter_map(|element_id| virtual_row_ancestor(ctx.tree, element.id, *element_id))
        .collect();
    let focused_row = ctx
        .focus_handles
        .iter()
        .find_map(|(element_id, handle)| {
            handle
                .is_focused(window)
                .then(|| virtual_row_ancestor(ctx.tree, element.id, *element_id))
                .flatten()
        })
        .or_else(|| {
            ctx.focus_handles.keys().find_map(|element_id| {
                ctx.tree
                    .elements
                    .get(element_id)
                    .is_some_and(|element| element.auto_focus)
                    .then(|| virtual_row_ancestor(ctx.tree, element.id, *element_id))
                    .flatten()
            })
        });
    let config = VirtualListConfig::from_element(element);
    let window_start = if config.item_count.is_some() {
        window_start_from_element(element)
    } else {
        0
    };
    let (list_state, reporter) = match ctx.virtual_lists.entry(element.id) {
        std::collections::hash_map::Entry::Occupied(mut entry) => {
            let changed = entry.get_mut().sync(
                config,
                window_start,
                child_ids.clone(),
                child_revisions,
                &focusable_rows,
                cx,
            );
            let entry = entry.into_mut();
            if changed {
                entry.declare_sizes(ctx.tree);
            }
            entry.sizes.set_scale(window.scale_factor());
            if let Some(row_id) = focused_row.filter(|row_id| !entry.seen_rows.contains(row_id)) {
                if let Some(index) = entry.logical_index_of(row_id) {
                    crate::scroll::scroll_list_to_row(window.window_handle().window_id(), &entry.state, gpui::ListOffset {
                        item_ix: index,
                        offset_in_item: gpui::px(0.0),
                    });
                }
            }
            (entry.state.clone(), entry.reporter.clone())
        }
        std::collections::hash_map::Entry::Vacant(entry) => {
            let row_focus_handles = child_ids
                .iter()
                .map(|id| focusable_rows.contains(id).then(|| cx.focus_handle()))
                .collect();
            let entry = entry.insert(VirtualListEntry::new(
                element.id,
                config,
                window_start,
                child_ids.clone(),
                child_revisions,
                row_focus_handles,
            ));
            entry.declare_sizes(ctx.tree);
            entry.sizes.set_scale(window.scale_factor());
            if let Some(row_id) = focused_row {
                if let Some(index) = entry.logical_index_of(row_id) {
                    crate::scroll::scroll_list_to_row(window.window_handle().window_id(), &entry.state, gpui::ListOffset {
                        item_ix: index,
                        offset_in_item: gpui::px(0.0),
                    });
                }
            }
            (entry.state.clone(), entry.reporter.clone())
        }
    };

    // Queued scrolls apply here, after `sync` spliced this frame's child
    // changes, so the indices JS computed against its committed child list are
    // the indices the splice-adjusted ListState sees.
    let queued_scroll =
        PENDING_VIRTUAL_LIST_SCROLLS.with(|cell| cell.borrow_mut().remove(window.window_handle().window_id(), element.id));
    let listens = element.events().contains("visibleRange");
    reporter.listen(&ctx.event_callback, listens);
    let range_report = queued_scroll.filter(|_| listens).map(|_| {
        let reporter = reporter.clone();
        let state = list_state.clone();
        let report: crate::automation::PaintReporter = Rc::new(move |_, _, window, _| {
            if !window.is_layout_pass() {
                reporter.report_laid_out(&state);
            }
        });
        report
    });
    if let Some(offset) = queued_scroll {
        crate::scroll::scroll_list_to_row(window.window_handle().window_id(), &list_state, offset);
        reporter.await_layout();
    }
    if listens {
        let reporter = reporter.clone();
        list_state.set_scroll_handler(move |event, _window, _cx| reporter.report(event.visible_range.clone()));
    }

    let list_id = element.id;
    // Cloned, not copied: gpui runs this processor once per requested row, so
    // the captured value must survive every call.
    let inherited = ctx.inherited.clone();
    let list_path = ctx.doc_path.clone();
    let list_hosts = ctx.doc_hosts.clone();
    let list_shape = ctx.retain.current_shape();
    // Read here: while the list lays out and asks for a row, its state is borrowed.
    let list_viewport = list_state.viewport_bounds().size;
    let render_item = cx.processor(move |view, index: usize, window, cx| {
        let Some(entry) = view.virtual_lists.get(&list_id) else {
            return unmounted_virtual_row(1.0);
        };
        let Some(child_id) = entry.child_at(index) else {
            // Empty measures as 0 and poisons ListState. Keep the estimate.
            return unmounted_virtual_row(entry.config.estimated_item_height.unwrap_or(1.0));
        };
        view.build_virtual_child(list_id, index, child_id, list_shape, list_viewport, list_path.clone(), list_hosts.clone(), inherited.clone(), window, cx)
    });
    let scroll_state = list_state.clone();
    // The list inserts its own hitbox under this id, so a host id makes it a
    // target. Under `pointer-events: none` it stays a GPUI detail: the list's
    // hitbox cannot pass the pointer through.
    let list_element_id = if ctx.inherited.pointer_events_none {
        gpui::ElementId::Name(gpui::SharedString::from(format!(
            "__gpuix_virtual_list_{}",
            element.id
        )))
    } else {
        crate::events::ids::host_element_id(element.id)
    };
    let mut list = gpui::list(list_state, render_item)
        .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
        .id(list_element_id);
    if let Some(style) = element.style.as_deref() {
        list = apply_styles(list, style, &ctx.inherited.colors, &ctx.inherited.lengths, &ctx.fonts).overscroll_behavior(
            gpui::OverscrollBehavior::Auto,
            crate::scroll::overscroll_y(style),
        );
        if let Some(features) = ctx.inherited.font_features.clone() {
            list = list.font_features(features);
        }
        if let Some(variations) = ctx.inherited.font_variations.clone() {
            list = list.font_variations(variations);
        }
    }
    list = crate::layout::stacking::absorb_lift(list, lift_absorbed);
    if let Some(scope) = ctx.inherited.self_container.clone().filter(|scope| scope.is_sized()) {
        list = crate::layout::container::contain(list, scope, ctx.containers.clone());
    }
    let list = apply_accessibility(list, element.id, element.custom_props(), None);
    // The box of the list is recorded like a host element's: the rows are not in its layout, so
    // it has no scrollable overflow of its own to measure, and no selection region.
    ctx.paint_reports
        .borrow_mut()
        .observers
        .note_clip_origin(element.id, element.events(), None);
    // Only the frame that applies the scroll has the reporter, and it paints without a patch.
    if range_report.is_some() {
        ctx.retain.exclude(crate::retain::Exclusion::PaintReporter);
    }
    let list = crate::automation::track_host_bounds(list, element.id, None, false, false, range_report);
    let default_style = StyleDesc::default();
    crate::scrollbar::attach_to_list(
        list,
        window.window_handle().window_id(),
        element.id,
        crate::scrollbar::Source::List(scroll_state, reporter.clone()),
        element.style.as_deref().unwrap_or(&default_style),
        &ctx.inherited.colors,
    )
    .into_any_element()
}

fn unmounted_virtual_row(height: f32) -> gpui::AnyElement {
    use gpui::prelude::*;
    gpui::div().h(gpui::px(height.max(1.0))).w_full().into_any()
}

fn virtual_row_ancestor(tree: &RetainedTree, list_id: u64, element_id: u64) -> Option<u64> {
    let mut current = element_id;
    loop {
        let parent = tree.elements.get(&current)?.parent?;
        if parent == list_id {
            return Some(current);
        }
        current = parent;
    }
}

/// What the build of `element` reads of the layout and the frames before that its key has to
/// carry: the size layout gave it as a query container, and whether its `content-visibility`
/// skips. Nothing above the element has them.
fn container_key(element: &crate::retained_tree::RetainedElement, ctx: &BuildCtx) -> Option<u64> {
    let container = element
        .style
        .as_deref()
        .filter(|style| style.container_rules.is_some() || crate::layout::container::declared(style).is_some())
        .map(|_| ctx.containers.key(element.id));
    let declared = element.style.as_deref().and_then(|style| style.content_visibility).unwrap_or_default();
    let visibility = ctx.tree.relevance.key(element.id, declared);
    match (container, visibility) {
        (Some(container), Some(visibility)) => Some(container ^ visibility.rotate_left(32)),
        (container, visibility) => container.or(visibility),
    }
}

/// The one builder for `<div>` and `<span>`.
///
/// Both get the same stable GPUI id, so gpui keeps their interactive element
/// state (hover, active, pointer capture, scroll, accessibility node) across
/// frames, and both wire the whole shared `Props` surface.
pub(crate) fn build_host_container(
    element: &crate::retained_tree::RetainedElement,
    style: Option<&StyleDesc>,
    forced_context: bool,
    lift_absorbed: bool,
    places_absolute: bool,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> gpui::AnyElement {
    use gpui::prelude::*;

    // Every host element has a hitbox under an id that is its retained id and
    // nothing else, so the dispatcher can map GPUI's hit chain back to elements.
    // Text instances are the exception: the DOM has no box for a text node, so the
    // pointer is over the element holding it.
    let mut host = gpui::div().id(crate::events::ids::host_element_id(element.id));
    // Everything up to the children goes through the slot: the element is 1.6 KB, and a helper
    // that took and returned it copied it twice.
    let mut el = crate::slot::Slot::new(&mut host);
    if !crate::text::inline::is_raw_text(element) {
        el = crate::events::ids::host_hitbox(el, ctx.inherited.pointer_events_none);
        el = crate::events::app_region::mark(el, ctx.inherited.app_region);
    }

    // An inert subtree takes no pointer input at all: no listener, no hover
    // or active style (both need a hitbox), no occluding hitbox.
    let inert = ctx.inherited.inert;
    let inert_style;
    let style = match style {
        Some(style) if inert => {
            inert_style = style.without_pointer_states();
            Some(&*inert_style)
        }
        style => style,
    };

    if let Some(style) = style {
        el = crate::css::style_cache::apply(el, element.style.as_ref(), style, &ctx.inherited.colors, &ctx.inherited.lengths, &ctx.fonts);
        if places_absolute {
            el = crate::layout::containing_block::place_by_parent(el);
        }

        if let Some(features) = ctx.inherited.font_features.clone() {
            el = el.font_features(features);
        }
        if let Some(variations) = ctx.inherited.font_variations.clone() {
            el = el.font_variations(variations);
        }
    }
    ctx.inherited.direction.apply(&mut el);
    if let Some(scope) = ctx.inherited.self_container.clone().filter(|scope| scope.is_sized()) {
        el = crate::layout::container::contain(el, scope, ctx.containers.clone());
    }
    // After the container, whose size containment may leave an axis out: a skipped box has both.
    let content_visibility = style.and_then(|style| style.content_visibility).unwrap_or_default();
    let remembers_size = style.is_some_and(crate::layout::content_visibility::remembers_size);
    ctx.tree.relevance.join_read(
        element.id,
        element.style.as_deref().and_then(|style| style.content_visibility).unwrap_or_default(),
        content_visibility,
    );
    let skipped = crate::layout::content_visibility::skips(&ctx.tree.relevance, content_visibility, element.id);
    ctx.tree.relevance.built(
        element.id,
        content_visibility == crate::layout::content_visibility::ContentVisibility::Auto,
        remembers_size,
        skipped,
    );
    if crate::layout::content_visibility::contains_size(&ctx.tree.relevance, content_visibility, element.id) {
        // The content of a host that contains size is built only when a read forces it, and the draws
        // that skip it keep what that left of it (the layout nodes, the states, the layout records).
        el = el.locked_content(skipped);
        if !skipped {
            ctx.retain.forced_host();
        }
        if let Some(style) = style {
            el = crate::layout::content_visibility::contain_skipped(
                el,
                element.id,
                style,
                &ctx.inherited.lengths,
                &ctx.tree.relevance,
            );
        }
    }
    if skipped {
        for id in ctx.retain.skip_content(ctx.tree, element.id) {
            ctx.css_animations.leave_dormant(id);
            ctx.css_transitions.leave_dormant(id);
        }
    } else {
        ctx.retain.show_content(element.id);
    }
    if remembers_size {
        ctx.retain.watches_relevance();
        // The matches of a search in the content it skips are numbered where the element is.
        let skipped_matches = ctx
            .inherited
            .highlight
            .clone()
            .filter(|_| skipped && content_visibility == crate::layout::content_visibility::ContentVisibility::Auto)
            .map(|highlight| (highlight, crate::text::selection::DocPos::new(ctx.doc_path(), 0)));
        el = crate::layout::content_visibility::watch(el, element.id, ctx.tree.relevance.clone(), skipped_matches);
    }

    let collapsed_table = ctx.inherited.table.collapse
        && crate::layout::table::part(element) == Some(crate::layout::table::Part::Table);
    let used_from = ctx.collapsed.used_len();
    if collapsed_table {
        ctx.retain.collapsed_table();
        resolve_collapsed_borders(ctx, CollapsedTable::Element(element, style), window.scale_factor());
    }
    el = crate::layout::table::apply(el, ctx.tree, element, style, &ctx.inherited.table, &ctx.collapsed);
    el = crate::scroll::apply_container(el, window.window_handle().window_id(), element.id, style, &ctx.inherited.colors, ctx.scroll_handles);
    if ctx.scroll_handles.contains_key(&element.id) {
        el = crate::scroll::on_translated(el, window.window_handle().window_id(), element.id, ctx.tree_handle.clone());
    }
    let outer_scroller = ctx.scroller;
    if let Some(handle) = ctx.scroll_handles.get(&element.id) {
        // Its offset is part of what the build read (the key sees it move), and so is where its
        // children are. A hidden one is only moved by script, and that is a change like any other.
        let offset = handle.offset();
        ctx.retain.scroll(offset);
        let declared = style.map(crate::scroll::Axes::of).map_or(
            gpui::point(false, false),
            |axes| gpui::point(axes.x.scrolls_for_user(), axes.y.scrolls_for_user()),
        );
        if declared.x || declared.y {
            ctx.retain.exclude(crate::retain::Exclusion::Scroller);
        }
        ctx.scroller =
            crate::retain::Scroller::of(handle, window.window_handle().window_id(), window.viewport_size(), declared)
                .or(ctx.scroller);
    }

    // If a FocusHandle was pre-created for this element (by sync_focus_handles),
    // attach it via track_focus. This makes the element focusable — clicking it
    // or tabbing to it gives it keyboard focus. The handle persists across renders
    // because it's stored in GpuixView::focus_handles.
    if style.and_then(|style| style.position.as_deref()).is_none() {
        el.style().position = Some(gpui::Position::Static);
    }
    // The inert root claims its box as a non-selectable start region; below it,
    // a descendant's `userSelect: "text"` must not reopen one.
    let selection_start = if element.has_inert_prop() {
        Some(false)
    } else if inert {
        selection_start_flag(style).map(|_| false)
    } else {
        selection_start_flag(style)
    };
    let scroll_report = scroll_reporter(element.id, element.events(), ctx);
    if scroll_report.is_some() {
        ctx.retain.exclude(crate::retain::Exclusion::PaintReporter);
    }
    ctx.paint_reports
        .borrow_mut()
        .observers
        .note_clip_origin(element.id, element.events(), None);
    el = crate::automation::track_host_bounds(
        el,
        element.id,
        selection_start,
        ctx.scroll_handles.contains_key(&element.id),
        collapsed_table,
        scroll_report,
    );
    if let Some(handle) = ctx.focus_handles.get(&element.id) {
        el = el.track_focus(handle);
        el = crate::focus::apply_focus_styles(
            el,
            element.id,
            style,
            &ctx.inherited.colors,
            &ctx.inherited.lengths,
            &ctx.fonts,
            &ctx.focus_styles,
        );
    } else {
        el = crate::focus::apply_focus_within(
            el,
            element.id,
            style,
            &ctx.inherited.colors,
            &ctx.inherited.lengths,
            &ctx.fonts,
            &ctx.focus_styles,
        );
    }
    el = crate::layout::stacking::absorb_lift(el, lift_absorbed);

    let is_label = element.element_type == "label";
    // Skipped content is in the accessibility tree, as Chrome has it: the element hosts a node for
    // each element below it that has one.
    let a11y_active = window.is_a11y_active();
    let exposed = if skipped && a11y_active {
        crate::accessibility::skipped::exposed(ctx.tree, element)
    } else {
        Vec::new()
    };
    // Planned once: the text below and the children further down read the same
    // paragraphs. A node with no children paints its own `content` instead.
    if !skipped {
        crate::layout::container::settle_children(
            ctx.tree,
            element,
            &ctx.inherited.chain(),
            window,
        );
    }
    // A skipped element is still read out, though its paragraphs are not built.
    let reads_text = !skipped || (a11y_active && crate::accessibility::carries_text(element));
    let planned = (!crate::layout::generated::childless(ctx.tree, element) && reads_text).then(|| crate::text::plan_cache::planned(ctx.tree, element));
    // Only a screen reader reads it, and the retained replay key has `a11y_active`.
    let text = if a11y_active && reads_text {
        crate::accessibility::read_text(element, planned.as_deref())
    } else {
        None
    };
    let default_role = crate::accessibility::role_without_props(ctx.tree, element, text.as_deref());
    el = if exposed.is_empty() {
        crate::accessibility::apply_element(el, element, default_role, false)
    } else {
        crate::accessibility::skipped::host(crate::accessibility::apply_element(el, element, default_role, true), exposed)
    };
    el = crate::accessibility::describe_text(el, element, default_role, text);
    if is_label && !inert {
        el = crate::accessibility::label::describe(el, element.id);
    }

    // Pointer, mouse, click and wheel events are not wired here: the window-level
    // dispatcher (`crate::events`) finds the target and runs them along the
    // retained tree. What is left are the events GPUI still owns.
    if !inert {
        let path = click_path(ctx.tree, element);
        ctx.retain.shape(path.len() as u64);
        el = apply_a11y_click(el, path, ctx.activation);
    }

    // Key and focus events are not wired per element either: one event per keystroke
    // goes to the focused element and bubbles along its path in JS (`events::keyboard`),
    // and focus events come from `GpuixView::observe_focus`. The wheel is a window-level
    // input like the pointer's (`events::listeners`).

    let list_marker = if skipped { None } else { crate::layout::list_marker_paint::build(element, style, ctx) };
    let outer_inside_marker = std::mem::replace(
        &mut ctx.inside_marker,
        list_marker.as_ref().and_then(|marker| marker.inside.clone().map(|room| (element.id, room))),
    );
    forget_scroll_content_state(element, ctx);
    #[cfg_attr(target_family = "wasm", allow(unused_mut))]
    let (mut content, mut placements, containing_heights) = if skipped {
        // The trim passed down is meant for what is built below.
        ctx.text_box_trim = Default::default();
        Default::default()
    } else {
        build_content(element, planned.as_ref().map_or(&[], |planned| &planned.children), ctx, window, cx)
    };
    ctx.inside_marker = outer_inside_marker;
    if collapsed_table {
        let key = crate::layout::table_grid::BoxKey::Element(element.id);
        settle_collapsed_borders(ctx, key, used_from, window);
        el = crate::layout::table::repainted(el, &ctx.collapsed, key);
    }
    ctx.scroller = outer_scroller;
    crate::text::atomic::report_containing_height(el, containing_heights);
    let focus_folded = style.map(|style| {
        ctx.focus_styles
            .folded(
                crate::layout::generated::state_owner(element.id),
                style,
                ctx.focus_handles.contains_key(&crate::layout::generated::state_owner(element.id)),
            )
    });
    if crate::layout::stacking::forms_context(
        focus_folded.as_deref(),
        forced_context,
        &ctx.inherited.colors,
        &ctx.inherited.lengths,
    ) {
        host = host.stacking_context();
    }
    ctx.subtree = crate::layout::cull::Subtree::of_element(
        ctx.subtree,
        style,
        &ctx.inherited.colors,
        &ctx.inherited.lengths,
    );
    // The borders of a collapsed table are painted by the table over its cells.
    if ctx.inherited.table.collapse {
        ctx.subtree.block();
    }
    if content_visibility == crate::layout::content_visibility::ContentVisibility::Auto {
        // An `auto` element in a culled subtree is known not to be near because the subtree is
        // culled: that holds if the subtree is culled only past the margin.
        ctx.subtree.reach(crate::layout::content_visibility::proximity_reach(
            ctx.inherited.lengths.viewport_width,
            ctx.inherited.lengths.viewport_height,
        ));
    }
    if let Some(outset) = ctx.subtree.outset() {
        host = host.cullable(outset);
    }
    // The record the walks over the retained tree read is part of what the build made.
    let absent_children = ctx.retain.absent_children();
    ctx.retain.digest(|| {
        let resolved = ctx.tree.resolved_of(element, &ctx.inherited.colors, &ctx.inherited.lengths);
        let present: Vec<Placement> = placements
            .iter()
            .enumerate()
            .filter(|(index, _)| !absent_children.contains(index))
            .map(|(_, placement)| *placement)
            .collect();
        format!(
            "{:?} {} {:?} {:?} {:?} {:?}",
            host.style(),
            content.len() - absent_children.len(),
            present.iter().map(|placement| placement.rank).collect::<Vec<_>>(),
            Placement::document_order(&present),
            resolved,
            list_marker.as_ref().map(|marker| &marker.key)
        )
    });
    // After the digest above, which the indices of the absent children are of the content without it.
    // The browser build has no native surfaces: there a `<nativeview>` is a `div`.
    #[cfg(not(target_family = "wasm"))]
    if element.element_type == "nativeview" && !skipped {
        content.insert(0, nativeview_layer(element, style, ctx));
        placements.insert(0, Placement { rank: 0, document: 0 });
    }
    if let Some(marker) = list_marker {
        content.insert(0, marker.element);
        placements.insert(0, Placement { rank: 0, document: 0 });
    }
    if !skipped {
        if let Some(input) =
            crate::editing::input_handler::layer(&ctx.shared_tree, ctx.tree, element.id, ctx.focus_handles, ctx.event_callback, window)
        {
            content.push(input);
            placements.push(Placement { rank: 0, document: u32::MAX });
        }
    }
    host.extend(content);
    if placements.iter().any(|placement| placement.rank != 0) {
        host = host.paint_ranks(placements.iter().map(|placement| placement.rank).collect());
    }
    if let Some(positions) = Placement::document_order(&placements) {
        host = host.document_order(positions);
    }

    host.into_any_element()
}

/// The first child of a `<nativeview>`, which paints the native layer in its padding box. The
/// registry holds the state of the element, which a host container has none of.
#[cfg(not(target_family = "wasm"))]
fn nativeview_layer(
    element: &crate::retained_tree::RetainedElement,
    style: Option<&StyleDesc>,
    ctx: &mut BuildCtx,
) -> gpui::AnyElement {
    let overflow = ctx.tree.overflow_of(element);
    let layer = crate::custom_elements::nativeview::layer(crate::custom_elements::nativeview::LayerRequest {
        tree: ctx.tree,
        registry: &mut *ctx.custom_registry,
        element,
        style,
        colors: &ctx.inherited.colors,
        lengths: &ctx.inherited.lengths,
        clips: overflow.x.clips() || overflow.y.clips(),
        pointer_events_none: ctx.inherited.pointer_events_none,
        event_callback: ctx.event_callback,
    });
    ctx.retain.custom_built(element.id, ctx.custom_registry.retain_state(element.id));
    layer
}

/// The table a collapsed border is resolved for.
enum CollapsedTable<'a> {
    Element(&'a crate::retained_tree::RetainedElement, Option<&'a StyleDesc>),
    /// The anonymous table around these table parts, which has no style of its own.
    Anonymous(crate::layout::table_grid::BoxKey, &'a [u64]),
}

/// Resolves the collapsed borders of `table` for its cells and itself, and hands them to `ctx.collapsed`.
fn resolve_collapsed_borders(ctx: &mut BuildCtx, table: CollapsedTable, scale: f32) {
    use crate::css::border::{LineStyle, SideBorder};
    use crate::layout::table_grid::{BoxKey, Grid};

    /// The borders of `element` and, below a table, row group, row or column group, of its children, each read
    /// with the colours and lengths it inherits. A child is built after the table, so its borders are the ones
    /// its last build painted, transitions, animations and `motion` included, else the ones it declares with the
    /// pointer's states folded in. The table builds again when a child is painted with other widths or styles, and
    /// paints the colours its children were painted with (`settle_collapsed_borders`).
    fn walk(
        ctx: &BuildCtx,
        element: &crate::retained_tree::RetainedElement,
        style: Option<&StyleDesc>,
        inherited: &Inherited,
        is_table: bool,
        sides: &mut HashMap<u64, [SideBorder; 4]>,
    ) {
        sides.insert(
            element.id,
            crate::css::border::sides(style.unwrap_or(&EMPTY_STYLE), &inherited.colors, &inherited.lengths),
        );
        use crate::layout::table::Part;
        if !is_table && !matches!(crate::layout::table::part(element), Some(Part::RowGroup(_) | Part::Row | Part::ColumnGroup)) {
            return;
        }
        let children = crate::layout::order::children_in_order(ctx.tree, element);
        for child in children.iter().filter_map(|id| ctx.tree.elements.get(id)) {
            walk_child(ctx, child, inherited, sides);
        }
    }

    fn walk_child(
        ctx: &BuildCtx,
        child: &crate::retained_tree::RetainedElement,
        inherited: &Inherited,
        sides: &mut HashMap<u64, [SideBorder; 4]>,
    ) {
        if crate::layout::box_generation::is_display_none(child) {
            return;
        }
        let states = child
            .style
            .as_deref()
            .map(|style| ctx.pointer_states(child.id, style, child.has_inert_prop()))
            .unwrap_or_default();
        let folded = child
            .style
            .as_deref()
            .filter(|_| states.any())
            .map(|style| crate::events::state_styles::resolve_pointer_states(style, states));
        let child_style = folded.as_ref().or(child.style.as_deref());
        let child_inherited = inherited.clone().descend(child_style, child.has_inert_prop());
        walk(ctx, child, child_style, &child_inherited, false, sides);
        if let Some(painted) = ctx.tree.resolved.borrow().borders_of(child.id) {
            sides.insert(child.id, painted);
        }
    }

    let none = || SideBorder { style: LineStyle::None, width: gpui::px(0.0), color: gpui::transparent_black() };
    let mut sides = HashMap::new();
    let (key, grid, own) = match table {
        CollapsedTable::Element(element, style) => {
            walk(ctx, element, style, &ctx.inherited, true, &mut sides);
            // A table whose width is definite lays its columns out fixed when it says so, and keeps the columns no
            // cell starts in.
            let fixed = style.is_some_and(|style| {
                style.table_layout == Some(crate::css::table::TableLayout::Fixed)
                    && style.width.as_ref().is_some_and(|width| !matches!(width, crate::style::DimensionValue::Auto))
            });
            (
                BoxKey::Element(element.id),
                Grid::build(ctx.tree, element, !fixed),
                sides[&element.id],
            )
        }
        CollapsedTable::Anonymous(key, parts) => {
            for part in parts.iter().filter_map(|id| ctx.tree.elements.get(id)) {
                walk_child(ctx, part, &ctx.inherited, &mut sides);
            }
            (key, Grid::build_anonymous(ctx.tree, parts, true), [none(); 4])
        }
    };
    let table_id = match table {
        CollapsedTable::Element(element, _) => Some(element.id),
        CollapsedTable::Anonymous(..) => None,
    };
    let resolved = crate::layout::collapse::resolve(grid, table_id, own, scale, ctx.inherited.direction.direction.is_rtl(), &|id| sides.get(&id).copied().unwrap_or([none(); 4]));
    if let Some(resolved) = resolved {
        ctx.collapsed.insert(key, resolved);
    }
    ctx.collapsed.note_used(sides.into_iter().filter(|(id, _)| Some(*id) != table_id));
}

/// Settles the collapsed borders of the table `key` once its parts are built, which came after the table resolved them
/// with the borders their last build painted. The colours are the ones they are painted with now: the table paints the
/// edges with them. A part painted with other widths or styles has moved the lines the table laid out by, so the table
/// builds again before it is presented. `used_from` is [`Collapsed::used_len`](crate::layout::table::Collapsed) before
/// the table resolved them.
fn settle_collapsed_borders(ctx: &mut BuildCtx, key: crate::layout::table_grid::BoxKey, used_from: usize, window: &mut gpui::Window) {
    let used = ctx.collapsed.used_since(used_from);
    let resolved = ctx.tree.resolved.borrow();
    if used.iter().any(|(id, used)| {
        resolved.borders_of(*id).is_some_and(|painted| !crate::layout::collapse::same_geometry(&painted, used))
    }) {
        window.request_redraw_before_present();
    }
    ctx.collapsed.repaint(key, &|id| resolved.borders_of(id));
}

/// Where a child of a host element paints, and where it sits in the document.
#[derive(Clone, Copy, Debug)]
struct Placement {
    /// The `z-index` order of the child among its siblings.
    rank: i32,
    /// The child's position among the children of its parent in the document, which flex and
    /// grid `order` moves it away from in the built list. Tab order follows it.
    document: u32,
}

impl Placement {
    /// The document positions of `placements`, or `None` when they are in the order the children
    /// were built in.
    fn document_order(placements: &[Placement]) -> Option<Vec<u32>> {
        placements
            .windows(2)
            .any(|pair| pair[0].document > pair[1].document)
            .then(|| placements.iter().map(|placement| placement.document).collect())
    }
}

/// A parent that is no longer inside a `div` scroller, or no longer has an absolute child placed by it, is found out by a build that
/// does not note it again: this runs for every build of the element, whatever it builds of its children (content skipped by
/// `content-visibility` included).
///
/// The builds that return before it are those of an element that is `display: none` or hidden by an animation, which builds no
/// children and has no box in the frame: its entries stay until its next build, and that is harmless. A child that comes in under it is
/// built by a scroll only beside a neighbor that is a root of the frame shown (`retain::entering`), and the frame shown has none under
/// an element that is not there.
fn forget_scroll_content_state(element: &crate::retained_tree::RetainedElement, ctx: &mut BuildCtx) {
    ctx.retain.forget_entry_start(element.id);
    ctx.tree.forget_scroll_content_parent(element.id);
}

/// What a host element holds, in paint order, with the placement of each, and the cells its
/// atomic inlines read the content height of the element from.
fn build_content(
    element: &crate::retained_tree::RetainedElement,
    plan: &[(crate::text::inline::Child, u32)],
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> (Vec<gpui::AnyElement>, Vec<Placement>, Vec<Rc<Cell<gpui::Pixels>>>) {
    let outer_heights = std::mem::take(&mut ctx.containing_heights);
    // Text content — selectable, same as a string child.
    // An empty string paints no glyphs, so it must take no space: gpui's text
    // layout still reserves a full line for "", and Solid's universal renderer
    // creates an empty placeholder text node for every dynamic hole (`<Show>`,
    // `{cond && x}`). Emitting those as full-height lines inflated every
    // conditional row. React never sends empty text, so this is a no-op there.
    let mut content_elements = Vec::new();
    let mut placements = Vec::new();
    let trim = std::mem::take(&mut ctx.text_box_trim);
    if crate::layout::generated::childless(ctx.tree, element) {
        if let Some(content) = crate::text::search::leaf_text(ctx.tree, element) {
            ctx.retain.text();
            ctx.inherited.colors.note_read();
            ctx.retain.digest(|| content.to_string());
            content_elements.push(text_content(element, &content, trim, ctx));
            ctx.subtree.merge(crate::layout::cull::Subtree::of_text(
                ctx.inherited.lengths.font_size as f32,
                ctx.inherited.underline_reach,
            ));
            placements.push(Placement { rank: 0, document: 0 });
        }
    }

    // Children. Consecutive inline children are one paragraph, see
    // `text::inline`; the rest are elements of their own.
    if !crate::layout::generated::childless(ctx.tree, element) {
        // The baseline of an `inline-flex` or `inline-grid` box is its first item's.
        let probe = ctx
            .baseline_probe
            .as_ref()
            .filter(|probe| probe.container == element.id)
            .map(crate::text::atomic::Probe::clone_handle);
        let label_paragraphs = crate::accessibility::labels_paragraphs(window.is_a11y_active(), element, plan);
        build_plan(element, plan, trim, probe.as_ref(), label_paragraphs, true, &mut 0, &mut content_elements, &mut placements, ctx, window, cx);
    }
    let containing_heights = std::mem::replace(&mut ctx.containing_heights, outer_heights);
    (content_elements, placements, containing_heights)
}

/// Builds the children `plan` of `element` into `content_elements`, with the placement of each.
/// `anonymous` counts the anonymous cells and tables of `element` built so far.
fn build_plan(
    element: &crate::retained_tree::RetainedElement,
    plan: &[(crate::text::inline::Child, u32)],
    trim: gpui::TextBoxTrim,
    probe: Option<&crate::text::atomic::Probe>,
    label_paragraphs: bool,
    // Whether the blocks of `plan` are built into the box of `element` itself, and not into an anonymous cell or table in it.
    in_box: bool,
    anonymous: &mut usize,
    content_elements: &mut Vec<gpui::AnyElement>,
    placements: &mut Vec<Placement>,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) {
    use gpui::prelude::*;

    let in_flow = |child: &crate::text::inline::Child| match child {
        crate::text::inline::Child::Block(child_id) => !ctx
            .tree
            .elements
            .get(child_id)
            .and_then(|child| child.style.as_deref())
            .and_then(|style| style.position.as_deref())
            .is_some_and(|position| matches!(position, "absolute" | "fixed")),
        _ => true,
    };
    let first_in_flow = plan.iter().position(|(child, _)| in_flow(child));
    let last_in_flow = plan.iter().rposition(|(child, _)| in_flow(child));
    for (index, (child, at)) in plan.iter().enumerate() {
        let at = *at;
        let child_trim = gpui::TextBoxTrim {
            start: trim.start && Some(index) == first_in_flow,
            end: trim.end && Some(index) == last_in_flow,
        };
        // The cell is no element: what it holds sits at its own document positions.
        match child {
            crate::text::inline::Child::AnonymousCell(cell) => {
                let mut inside = Vec::new();
                let mut inside_placements = Vec::new();
                let key = crate::layout::table_grid::BoxKey::Anonymous { container: element.id, ordinal: *anonymous };
                *anonymous += 1;
                let outside = ctx.inherited.table_cell;
                ctx.inherited.table_cell = ctx
                    .inherited
                    .table_row
                    .map(|row| crate::text::selection::TableCell { row, cell: key.token() });
                build_plan(element, cell, gpui::TextBoxTrim::default(), probe, label_paragraphs, false, &mut 0, &mut inside, &mut inside_placements, ctx, window, cx);
                ctx.inherited.table_cell = outside;
                let halves = ctx.inherited.table.collapse.then(|| ctx.collapsed.cell(key));
                let mut cell = crate::layout::table::anonymous_cell(halves);
                ctx.inherited.direction.apply(&mut cell);
                if inside_placements.iter().any(|placement| placement.rank != 0) {
                    cell = cell.paint_ranks(inside_placements.iter().map(|placement| placement.rank).collect());
                }
                if let Some(positions) = Placement::document_order(&inside_placements) {
                    cell = cell.document_order(positions);
                }
                placements.push(Placement { rank: 0, document: at });
                content_elements.push(cell.children(inside).into_any_element());
                continue;
            }
            crate::text::inline::Child::AnonymousTable(parts) => {
                let key = crate::layout::table_grid::BoxKey::Anonymous { container: element.id, ordinal: *anonymous };
                *anonymous += 1;
                let used_from = ctx.collapsed.used_len();
                if ctx.inherited.table.collapse {
                    ctx.retain.collapsed_table();
                    let ids: Vec<u64> = parts.iter().map(|(id, _)| *id).collect();
                    resolve_collapsed_borders(ctx, CollapsedTable::Anonymous(key, &ids), window.scale_factor());
                }
                let blocks: Vec<_> = parts.iter().map(|(id, at)| (crate::text::inline::Child::Block(*id), *at)).collect();
                let mut inside = Vec::new();
                let mut inside_placements = Vec::new();
                let outside = (ctx.inherited.table_row, ctx.inherited.table_cell);
                (ctx.inherited.table_row, ctx.inherited.table_cell) = (Some(key.token()), None);
                build_plan(element, &blocks, gpui::TextBoxTrim::default(), probe, label_paragraphs, false, &mut 0, &mut inside, &mut inside_placements, ctx, window, cx);
                (ctx.inherited.table_row, ctx.inherited.table_cell) = outside;
                settle_collapsed_borders(ctx, key, used_from, window);
                let mut table = crate::layout::table::anonymous_table(&ctx.inherited.table, ctx.collapsed.table(key));
                ctx.inherited.direction.apply(&mut table);
                if inside_placements.iter().any(|placement| placement.rank != 0) {
                    table = table.paint_ranks(inside_placements.iter().map(|placement| placement.rank).collect());
                }
                if let Some(positions) = Placement::document_order(&inside_placements) {
                    table = table.document_order(positions);
                }
                placements.push(Placement { rank: 0, document: at });
                content_elements.push(table.children(inside).into_any_element());
                continue;
            }
            _ => {}
        }
        ctx.doc_path.push(at);
        match child {
            crate::text::inline::Child::Block(child_id) => {
                let child_id = *child_id;
                let item = crate::layout::stacking::is_flex_or_grid_container(ctx.tree, element);
                let child_element = ctx.tree.elements.get(&child_id);
                placements.push(Placement {
                    document: at,
                    rank: crate::layout::stacking::paint_rank(
                        &child_element
                            .and_then(|child| child.style.as_deref())
                            .map_or(crate::resolved_style::Resolved::UNSTYLED, |style| {
                                crate::resolved_style::Resolved::of_style(style, &ctx.inherited.colors, &ctx.inherited.lengths)
                            }),
                        item,
                    ),
                });
                splice_overlay(ctx, window, element, child_id);
                ctx.stacking_item = item;
                ctx.placed_by_parent =
                    in_box && child_element.is_some_and(|child| crate::layout::containing_block::is_placed_by(ctx.tree, element, child));
                ctx.text_box_trim = child_trim;
                let out_of_flow = child_element.is_some_and(|child| {
                    matches!(
                        child.style.as_deref().and_then(|style| style.position.as_deref()),
                        Some("absolute" | "fixed")
                    )
                });
                if out_of_flow && ctx.placed_by_parent && ctx.scroller.is_some_and(|scroller| scroller.div) && ctx.retain.wants_entry_start(element.id) {
                    // What a frame that moves the content of the scroller builds a child that comes in from.
                    let shape = ctx.retain.current_shape();
                    let start = BuildStart::of(ctx);
                    ctx.retain.note_entry_start(element.id, start, shape);
                    ctx.tree.note_scroll_content_parent(element.id);
                }
                // A block of a box is a line of its own.
                let outer_line = ctx.inline_line.take();
                let built = if out_of_flow {
                    crate::text::atomic::out_of_flow(|| build_element(child_id, ctx, window, cx))
                } else {
                    build_element(child_id, ctx, window, cx)
                };
                ctx.inline_line = outer_line;
                if ctx.retain.take_exited_absent() {
                    ctx.retain.absent_child(content_elements.len());
                }
                let built = if !out_of_flow
                    && crate::text::atomic::is_collecting()
                    && child_element.is_some_and(|child| crate::text::atomic::is_scroll_block(ctx.tree, element, child))
                {
                    crate::text::atomic::scroll_block(built)
                } else {
                    built
                };
                content_elements.push(match probe {
                    Some(probe) if !out_of_flow && probe.is_open() => probe.watch(child_id, built),
                    _ => built,
                });
            }
            crate::text::inline::Child::Paragraph(paragraph) => {
                if let Some(probe) = probe {
                    probe.first_is_text();
                }
                placements.push(Placement { rank: 0, document: at });
                // A span's container units are fractions of the container it sits in, which
                // may be this element.
                // Only a query container changes what the paragraph's boxes inherit.
                let outside = ctx.inherited.self_container.is_some().then(|| {
                    let entered = ctx.inherited.clone().enter_children();
                    std::mem::replace(&mut ctx.inherited, entered)
                });
                // A span is not built by `build_element`, so the paragraph reports the
                // containers its boxes' units read.
                if let Some(scope) = ctx.inherited.containers.as_deref() {
                    for id in paragraph.pieces.iter().flat_map(|piece| piece.boxes.iter()) {
                        if let Some(style) = ctx.tree.elements.get(id).and_then(|span| span.style.as_deref()) {
                            scope.note_reads_from(style.container_unit_axes);
                        }
                    }
                }
                let (paragraph_element, subtree) = paragraph_content(paragraph, child_trim, ctx, window, cx);
                let label = label_paragraphs
                    .then(|| crate::text::inline::accessible_text(std::iter::once(child)))
                    .flatten();
                content_elements.push(match label {
                    Some(text) => crate::accessibility::paragraph_label(paragraph.anchor, text).child(paragraph_element).into_any_element(),
                    None => paragraph_element,
                });
                ctx.subtree.merge(subtree);
                if let Some(outside) = outside {
                    ctx.inherited = outside;
                }
            }
            crate::text::inline::Child::EmptyLine | crate::text::inline::Child::BlankLine => {
                placements.push(Placement { rank: 0, document: at });
                let caret = crate::editing::caret::held_by_empty_line(&ctx.editing_caret, ctx.tree, ctx.focus_handles, element.id, plan, index, window);
                let line = matches!(child, crate::text::inline::Child::BlankLine).then(crate::editing::caret::blank_line);
                content_elements.push(match caret {
                    Some(caret) => {
                        caret.follow_clock(&mut ctx.retain, cx);
                        crate::editing::caret::empty_line(caret, line)
                    }
                    None => line.unwrap_or_else(|| gpui::div().into_any_element()),
                });
            }
            crate::text::inline::Child::AnonymousCell(_) | crate::text::inline::Child::AnonymousTable(_) => {
                unreachable!("handled before")
            }
        }
        ctx.doc_path.pop();
    }
}

/// A `display: contents` element that has no parent to splice into: the root, or
/// a virtual-list row. It generates no box, so it has no hitbox or bounds.
/// Its children lay out in an anonymous block in its place, and keep the text
/// style it passes down. The block carries the element's accessibility node
/// (role, `aria-*`), as Chrome keeps one for a `display: contents` element: its
/// id is not a host id, so the block is never a pointer target.
fn build_contents_container(
    element: &crate::retained_tree::RetainedElement,
    style: Option<&StyleDesc>,
    stacking_root: bool,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> gpui::AnyElement {
    use gpui::prelude::*;

    let mut el = gpui::div().id(gpui::ElementId::Name(gpui::SharedString::from(format!(
        "__gpuix_contents_{}",
        element.id
    ))));
    el.style().position = Some(gpui::Position::Static);
    if stacking_root {
        el = el.stacking_context();
    }
    if let Some(style) = style {
        el = apply_styles(el, &style.inheritable_part(), &ctx.inherited.colors, &ctx.inherited.lengths, &ctx.fonts);
    }
    el = apply_accessibility(el, element.id, element.custom_props(), None);
    ctx.inherited.direction.apply(&mut el);
    if let Some(features) = ctx.inherited.font_features.clone() {
        el = el.font_features(features);
    }
    crate::layout::container::settle_children(
        ctx.tree,
        element,
        &ctx.inherited.chain(),
        window,
    );
    if let Some(variations) = ctx.inherited.font_variations.clone() {
        el = el.font_variations(variations);
    }
    let planned = (!crate::layout::generated::childless(ctx.tree, element)).then(|| crate::text::plan_cache::planned(ctx.tree, element));
    forget_scroll_content_state(element, ctx);
    let (content, placements, containing_heights) =
        build_content(element, planned.as_ref().map_or(&[], |planned| &planned.children), ctx, window, cx);
    el = crate::text::atomic::report_containing_height(el, containing_heights);
    if ctx.inherited.table.collapse {
        ctx.subtree.block();
    }
    if let Some(outset) = ctx.subtree.outset() {
        el = el.cullable(outset);
    }
    el.extend(content);
    if placements.iter().any(|placement| placement.rank != 0) {
        el = el.paint_ranks(placements.iter().map(|placement| placement.rank).collect());
    }
    if let Some(positions) = Placement::document_order(&placements) {
        el = el.document_order(positions);
    }
    el.into_any_element()
}

/// A selectable text run owned by `element`. Runs are left to gpui so the
/// text keeps inheriting colour, weight and family from ancestor styles.
///
/// The run's group is its parent host element, because React makes a separate
/// host node for every interpolated string. `<div>Hello {name}!</div>` is one
/// logical line painted as three runs that all share the parent's id.
/// A `userSelect: "none"` run still paints highlight washes, because a browser
/// still finds that text with Ctrl+F. Element chrome that must never be found,
/// such as a code gutter, uses `chrome_text` instead.
fn text_content(
    element: &crate::retained_tree::RetainedElement,
    content: &str,
    text_box_trim: gpui::TextBoxTrim,
    ctx: &BuildCtx,
) -> gpui::AnyElement {
    selectable_text(crate::text::SelectableText {
        text_box_trim,
        group: crate::text::search::group_id(ctx.tree, element.id),
        line: ctx.inline_line.clone(),
        cell: ctx.inherited.table_cell,
        selectable: ctx.inherited.selectable,
        highlight: ctx
            .inherited
            .highlight
            .clone()
            .map(crate::text::HighlightSource::Resolved),
        cull_outset: crate::layout::cull::Subtree::of_text(
            ctx.inherited.lengths.font_size as f32,
            ctx.inherited.underline_reach,
        )
        .outset(),
        ..crate::text::SelectableText::new(
            element.id,
            0,
            ctx.doc_path(),
            gpui::SharedString::from(content.to_string()),
            None,
            ctx.selection.clone(),
            ctx.inherited.selection_wash,
        )
    })
}

/// One paragraph of inline content: a single string with a run per text node,
/// selected, searched and copied as one line of text. It has no group, so two
/// paragraphs never join into one copied line.
fn paragraph_content(
    paragraph: &crate::text::inline::Paragraph,
    text_box_trim: gpui::TextBoxTrim,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> (gpui::AnyElement, crate::layout::cull::Subtree) {
    let motion = ctx.inline_styles(paragraph);
    ctx.inherited.colors.note_read();
    if ctx.retain.recording() {
        ctx.retain.text();
        let inline_pointer = {
            let states = ctx.inline_states();
            let mut mixed = 0;
            for (index, id) in paragraph.pieces.iter().flat_map(|piece| piece.boxes.iter()).enumerate() {
                if let Some(style) = ctx.tree.elements.get(id).and_then(|span| span.style.as_deref()) {
                    mixed = crate::retain::mix_pointer(mixed, index, states(*id, style));
                }
            }
            mixed
        };
        ctx.retain.inline_pointer(inline_pointer);
        if motion.is_active() {
            ctx.retain.dynamic(crate::retain::Dynamic::InlineMotion);
        }
    }
    let styles = {
        let ctx = &*ctx;
        crate::text::paragraph::styles(
            ctx.tree,
            paragraph,
            &ctx.inherited.colors,
            &ctx.inherited.lengths,
            &ctx.inherited.font_state,
            &ctx.inherited.underline_offset,
            &ctx.fonts,
            &ctx.inline_states(),
            &motion,
        )
    };
    let node_wash: Vec<std::ops::Range<usize>> = ctx.tree.node_selection.wash_range(paragraph).into_iter().collect();
    let caret = crate::editing::caret::held_by(&ctx.editing_caret, ctx.tree, ctx.focus_handles, paragraph, window);
    if let Some(caret) = &caret {
        caret.follow_clock(&mut ctx.retain, cx);
    }
    ctx.retain.digest(|| format!("{} {:?} {node_wash:?} {:?}", paragraph.text, styles.runs, caret.as_ref().map(|caret| (caret.byte, caret.shown, caret.state.anchor()))));
    // A box in the paragraph, or the paragraph being inline content of a box, puts the texts around
    // and inside the boxes on one line for copy.
    let line = ctx
        .inline_line
        .take()
        .or_else(|| (paragraph.atomics().next().is_some() || paragraph.has_placeholder() || paragraph.has_generated()).then(|| paragraph.key()));
    let (aligned_boxes, atomics, atomics_subtree) = build_atomics(paragraph, &styles, &motion, line.as_ref(), ctx, window, cx);
    let verifying = ctx.retain.verifying();
    let (paragraph_element, subtree, boxes_digest) = {
        let ctx = &*ctx;
        let states = ctx.inline_states();
        let insets = crate::text::inline_insets::InsetSpec::of_moving(
            ctx.tree,
            paragraph,
            &ctx.inherited.colors,
            &ctx.inherited.lengths,
            &states,
            &motion,
            ctx.inherited.direction.direction.is_rtl(),
        );
        let inline_decorations = crate::text::inline_decoration::of(
            ctx.tree,
            paragraph,
            &ctx.inherited.colors,
            &ctx.inherited.lengths,
            &states,
            &motion,
            &insets,
        );
        // The edges of a decoration share the spec and its memo of the last width, which is no part of what was built.
        let boxes_digest = verifying.then(|| {
            let decorations: Vec<_> = inline_decorations
                .iter()
                .map(|decoration| (&decoration.range, decoration.group, &decoration.outline, &decoration.paint))
                .collect();
            format!("{} {decorations:?}", insets.digest())
        });
        let inline_cursors = crate::text::inline_cursor::of(
            ctx.tree,
            paragraph,
            ctx.inherited.pointer_events_none,
            ctx.inherited.inert,
            &states,
            &motion,
            &insets,
        );
        let inline_regions = if ctx.inherited.frameless {
            crate::text::inline_region::of(ctx.tree, paragraph, ctx.inherited.app_region, &states, &motion, &insets)
        } else {
            Vec::new()
        };
        let inline_focus = focusable_inline_boxes(paragraph, ctx);
        // Text draws inside the boxes of its lines, and so does an atomic inline: they are the
        // boxes of the line. What a box around part of the text paints, an inline element in
        // the line, is not bounded by them, and neither is where the cursors and regions put
        // their hitboxes. A focusable inline box stays out: its anchor paints nothing, but its tab stop
        // is recorded in a lifted cell when the paragraph is built and in the frame's own when it is
        // culled, and a replay across the two differs under the retention verifier.
        let plain = inline_decorations.is_empty()
            && inline_cursors.is_empty()
            && inline_regions.is_empty()
            && inline_focus.is_empty()
            && !insets.takes_space_along_the_line();
        let subtree = if plain {
            let mut subtree = crate::layout::cull::Subtree::of_text(
                ctx.inherited.lengths.font_size as f32,
                ctx.inherited.underline_reach.max(crate::text::paragraph::line_reach(&styles.runs)),
            );
            subtree.merge(atomics_subtree);
            subtree
        } else {
            crate::layout::cull::Subtree::blocked()
        };
        let cull_outset = subtree.outset();
        let paragraph_element = selectable_text(crate::text::SelectableText {
            text_box_trim,
            group: None,
            line,
            cell: ctx.inherited.table_cell,
            holes: paragraph.generated_ranges().into(),
            selectable: ctx.inherited.selectable,
            highlight: ctx
                .inherited
                .highlight
                .clone()
                .map(crate::text::HighlightSource::Resolved),
            run_styles: styles.runs,
            node_wash,
            caret,
            opacity_groups: styles.groups,
            aligned_boxes,
            atomics,
            inline_targets: crate::text::inline_hit::Targets::of(
                ctx.tree,
                paragraph,
                ctx.inherited.pointer_events_none,
                ctx.inherited.inert,
                &states,
                &motion,
                &insets,
            )
            .map(Arc::new),
            inline_boxes: inline_boxes(paragraph, ctx, &insets),
            inline_focus,
            inline_decorations,
            inline_cursors,
            inline_regions,
            inline_insets: insets.takes_space_along_the_line().then(|| insets.clone()),
            leading_marker: ctx
                .inside_marker
                .as_ref()
                .filter(|(item, _)| *item == paragraph.container && paragraph.index == 0)
                .map(|(_, advance)| advance.clone()),
            cull_outset,
            ..crate::text::SelectableText::new(
                paragraph.container,
                paragraph.index,
                ctx.doc_path(),
                gpui::SharedString::from(paragraph.text.clone()),
                None,
                ctx.selection.clone(),
                ctx.inherited.selection_wash,
            )
        });
        (paragraph_element, subtree, boxes_digest)
    };
    if let Some(boxes) = boxes_digest {
        ctx.retain.digest(|| boxes);
    }
    (paragraph_element, subtree)
}

/// The atomic inlines of `paragraph`, built as the elements they are, and the inline boxes the
/// line layout aligns them and the text around them to.
fn build_atomics(
    paragraph: &crate::text::inline::Paragraph,
    styles: &crate::text::paragraph::Styles,
    motion: &crate::motion::InlineStyles,
    line: Option<&Arc<str>>,
    ctx: &mut BuildCtx,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<GpuixView>,
) -> (Vec<crate::text::paragraph::BoxStyle>, Vec<gpui::AtomicInline>, crate::layout::cull::Subtree) {
    use crate::css::vertical_align::ResolvedVerticalAlign;

    let tree = ctx.tree;
    // The block container the paragraph is in, which `position: relative` offsets are of; the
    // boxes around the atomic below it are inline and make no containing block.
    let height_definite = ctx.inherited.container.height_is_definite();
    // What each atomic inherits from the boxes around it, and how it is aligned.
    struct Around {
        inherited: Inherited,
        overlay: Option<Box<StyleDesc>>,
        align: ResolvedVerticalAlign,
        line_height: Option<gpui::Pixels>,
    }
    let around: Vec<(u64, &crate::text::inline::Piece, Around)> = paragraph
        .atomics()
        .map(|(id, piece)| {
            let states = ctx.inline_states();
            let chain: Vec<StyleDesc> = piece
                .boxes
                .iter()
                .filter_map(|box_id| {
                    let base = motion.declared_by(tree, *box_id)?;
                    Some(motion.declared(*box_id, base, states(*box_id, base)).into_owned())
                })
                .collect();
            let mut inherited = ctx.inherited.clone();
            for (box_id, declared) in piece
                .boxes
                .iter()
                .filter(|box_id| motion.declared_by(tree, **box_id).is_some())
                .zip(&chain)
            {
                let inert = tree
                    .elements
                    .get(box_id)
                    .is_some_and(crate::retained_tree::RetainedElement::has_inert_prop);
                inherited = inherited.descend(Some(declared), inert);
                // A box that is not atomic cannot be size contained, but a query still finds it.
                if let Some(declaration) = crate::layout::container::declared(declared) {
                    inherited.self_container = Some(Arc::new(crate::layout::container::ContainerScope::without_size(
                        *box_id,
                        declaration,
                        inherited.lengths,
                        inherited.custom.clone(),
                        inherited.containers.clone(),
                    )));
                }
            }
            let overlay = (!chain.is_empty()).then(|| {
                let mut overlay = StyleDesc::inherited_through(&chain);
                if overlay.font_size.is_some() || inherited.lengths.font_size != ctx.inherited.lengths.font_size {
                    // Resolved here: `em` means the font of the box that declared it. A size that only the monospace
                    // family scaled is not declared by any box, and the atomic still inherits it.
                    overlay.font_size = Some(crate::css::length::LinearLength::px(inherited.lengths.font_size));
                }
                Box::new(overlay)
            });
            let own = tree.elements.get(&id).and_then(|element| element.style.as_deref());
            let declared = own.map(|base| {
                let declared = crate::events::state_styles::folded(base, states(id, base));
                match crate::css::var_substitution::resolve(&declared, &inherited.custom_of(Some(&*declared))) {
                    Some(resolved) => {
                        crate::css::custom_properties::reads::note();
                        std::borrow::Cow::Owned(*resolved)
                    }
                    None => declared,
                }
            });
            let lengths = inherited
                .lengths
                .descend_style(declared.as_deref(), false);
            let line_height = declared
                .as_ref()
                .and_then(|style| style.line_height.clone())
                .or(overlay.as_ref().and_then(|overlay| overlay.line_height.clone()));
            let align = declared
                .as_ref()
                .and_then(|style| style.vertical_align.as_ref())
                .map_or(ResolvedVerticalAlign::Baseline, |align| align.resolve(&lengths));
            (
                id,
                piece,
                Around {
                    inherited: inherited.clone(),
                    overlay,
                    align,
                    line_height: crate::text::atomic::line_height(line_height.as_ref(), &lengths),
                },
            )
        })
        .collect();

    let shifted: HashSet<u64> = around
        .iter()
        .filter(|(_, _, around)| around.align != ResolvedVerticalAlign::Baseline)
        .map(|(id, _, _)| *id)
        .collect();
    let listed = crate::text::paragraph::listed_boxes(paragraph, &styles.boxes, &shifted);

    let mut atomics = Vec::with_capacity(around.len());
    let mut atomics_subtree = crate::layout::cull::Subtree::empty();
    let containing_height = Rc::new(Cell::new(gpui::Pixels::ZERO));
    for (id, piece, around) in around {
        let atomic_element = tree.elements.get(&id);
        let kind = crate::text::atomic::kind(
            atomic_element.and_then(|element| element.display()).as_deref(),
            atomic_element.and_then(|element| element.style.as_deref()),
        );
        let probe = matches!(kind, crate::text::atomic::Kind::FirstItem { .. })
            .then(|| crate::text::atomic::Probe::new(id));
        let outer = (
            std::mem::replace(&mut ctx.inherited, around.inherited),
            std::mem::replace(&mut ctx.baseline_probe, probe.as_ref().map(crate::text::atomic::Probe::clone_handle)),
        );
        ctx.contents_overlay = around.overlay;
        // An atomic inline is never a root, so nothing reads the key of its boxes' styles.
        ctx.contents_key = 0;
        ctx.atomic_root = true;
        ctx.atomic_extracted = None;
        ctx.atomic_height_definite = height_definite;
        // The text in the box falls in the paragraph at its placeholder, for selection and find.
        let hosts = ctx.doc_path().host(paragraph.index, piece.range.start);
        let outer_hosts = std::mem::replace(&mut ctx.doc_hosts, hosts);
        ctx.inline_line = line.cloned();
        let enclosing = std::mem::replace(&mut ctx.subtree, crate::layout::cull::Subtree::empty());
        let (built, collected) = crate::text::atomic::collecting(|| build_element(id, ctx, window, cx));
        let atomic_subtree = std::mem::replace(&mut ctx.subtree, enclosing);
        ctx.inline_line = None;
        ctx.doc_hosts = outer_hosts;
        ctx.inherited = outer.0;
        ctx.baseline_probe = outer.1;
        // A box that built nothing (a `display` transition is hiding it) has no margin.
        let extracted = ctx
            .atomic_extracted
            .take()
            .unwrap_or_else(crate::text::atomic::Extracted::none);
        let mut inline = gpui::AtomicInline::new(piece.range.start, built);
        inline.margin = extracted.margin;
        inline.width = extracted.width;
        inline.offset = extracted.offset;
        atomics_subtree.merge(crate::layout::cull::Subtree::of_atomic(atomic_subtree, &inline.offset, &inline.margin));
        if crate::text::atomic::is_of_containing_height(inline.offset.y) {
            inline.containing_height = containing_height.clone();
            if !ctx.containing_heights.iter().any(|cell| Rc::ptr_eq(cell, &containing_height)) {
                ctx.containing_heights.push(containing_height.clone());
            }
        }
        inline.vertical_align = crate::text::paragraph::vertical_align(around.align);
        inline.line_height = around.line_height;
        inline.parent = piece
            .boxes
            .iter()
            .rev()
            .find_map(|box_id| listed.iter().position(|listed| listed.id == *box_id));
        inline.baseline = crate::text::atomic::baseline(tree, kind, &collected, probe.as_ref());
        atomics.push(inline);
    }
    (listed, atomics, atomics_subtree)
}

/// The inline elements of a paragraph that report their own box.
///
/// An inline element paints in its paragraph's container, which clips it and what reaches it,
/// and the spans in between have no box to clip it, whatever their `overflow`: that is what
/// an `IntersectionObserver` on it needs to know of the paragraph.
fn inline_boxes(
    paragraph: &crate::text::inline::Paragraph,
    ctx: &BuildCtx,
    insets: &Rc<crate::text::inline_insets::InsetSpec>,
) -> Vec<crate::text::inline_bounds::InlineBox> {
    let mut reports = ctx.paint_reports.borrow_mut();
    paragraph
        .boxes
        .iter()
        .map(|(id, range)| {
            if let Some(element) = ctx.tree.elements.get(id) {
                reports.observers.note_clip_origin(*id, element.events(), Some(paragraph.container));
            }
            crate::text::inline_bounds::InlineBox {
                id: *id,
                range: range.clone(),
                edges: insets.edges_of(*id),
            }
        })
        .collect()
}

/// The inline elements of a paragraph that are focusable, with the handle
/// `sync_focus_handles` made for them.
fn focusable_inline_boxes(
    paragraph: &crate::text::inline::Paragraph,
    ctx: &BuildCtx,
) -> Vec<crate::text::inline_focus::FocusableBox> {
    crate::text::inline_focus::in_tree_order(paragraph, |id| ctx.focus_handles.get(&id))
        .into_iter()
        .filter_map(|(id, handle)| {
            let props = ctx.tree.elements.get(&id)?.custom_props().clone();
            Some(crate::text::inline_focus::FocusableBox {
                id,
                handle: handle.clone(),
                accessibility: Box::new(move |anchor| {
                    crate::accessibility::apply_accessibility(anchor, id, &props, None)
                }),
            })
        })
        .collect()
}

/// Explicit `userSelect` on this node. `None` means inherit; the ancestor
/// that set the value already owns the start region.
fn selection_start_flag(style: Option<&StyleDesc>) -> Option<bool> {
    match style.and_then(|style| style.user_select.as_deref()) {
        Some("none") => Some(false),
        Some("text") | Some("auto") => Some(true),
        _ => None,
    }
}

// ── Style application ────────────────────────────────────────────────

/// The lines of `decoration` on the text style `el` passes down. A line that
/// is not declared leaves the inherited one alone, as in CSS, where `none` on a
/// descendant takes nothing off.
fn apply_text_decoration<E: gpui::Styled>(
    mut el: E,
    decoration: &crate::css::text_decoration::TextDecoration,
    colors: &crate::color::ColorContext,
    lengths: &crate::css::length::LengthContext,
) -> E {
    let color = decoration.resolve_color(colors);
    let text_style = el.text_style();
    if decoration.underline {
        text_style.underline = Some(decoration.underline_style(color, lengths));
    }
    if decoration.line_through {
        text_style.strikethrough = Some(decoration.strikethrough_style(color, lengths));
    }
    if decoration.overline {
        text_style.overline = Some(decoration.overline_style(color, lengths));
    }
    el
}

/// The base styles of a stateful GPUI root.
///
/// `hover`, `active`, `groupHover`, `groupActive` and `groupFocusWithin` are not
/// applied here: `build_element` folds them into `style` before any builder
/// runs, for the elements the pointer dispatcher says are hovered or pressed and
/// those in a focused group. `focusVisible` and `focusWithin` need the focus state, so
/// `apply_focus_styles` applies it where the element calls `track_focus`.
pub(crate) fn apply_interactive_styles<E>(
    el: E,
    style: &StyleDesc,
    colors: &crate::color::ColorContext,
    lengths: &LengthContext,
    fonts: &Fonts,
) -> E
where
    E: gpui::Styled + gpui::StatefulInteractiveElement,
{
    apply_styles(el, style, colors, lengths, fonts)
}

/// A state refinement: the base colours that follow `currentColor` first, so a
/// state that changes `color` repaints them, then the state's own styles.
/// `colors` and `lengths` are the refinement's, from `for_state`.
pub(crate) fn apply_state_styles<E: gpui::Styled>(
    mut refinement: E,
    base: &StyleDesc,
    state: &StyleDesc,
    colors: &crate::color::ColorContext,
    lengths: &LengthContext,
    fonts: &Fonts,
) -> E {
    if let Some(followers) = base.colors_following_current(state, lengths) {
        refinement = apply_styles(refinement, &followers, colors, lengths, fonts);
    }
    let fill = state.resolved_fill(colors, lengths);
    let mut refined = if crate::css::border::declares_widths(state, colors) {
        let merged = crate::events::state_styles::overlay(base, state);
        apply_styles_taking_borders_from(refinement, state, &merged, colors, lengths, fonts, fill)
    } else {
        apply_styles_with_fill(refinement, state, colors, lengths, fonts, fill)
    };
    // An outline needs a style, a width and a colour, and the state may give only some of them
    // (a focus ring that sets `outlineWidth` over a base `outline`), or change the `color` the
    // base's colour follows. So it is the merged style's outline that the state refines with.
    // A refinement cannot unset the base's, so "none" is a zero-width outline.
    if state.declares_outline() || (state.color.is_some() && base.declares_outline()) {
        let merged = crate::events::state_styles::overlay(base, state);
        refined.style().outline = Some(crate::css::border::outline(&merged, colors, lengths).unwrap_or(gpui::Outline {
            width: gpui::px(0.0),
            color: gpui::transparent_black(),
            offset: gpui::px(0.0),
            style: gpui::BorderStyle::Solid,
        }));
    }
    refined
}

/// `colors` and `lengths` are the context of the element `style` belongs to: its
/// own computed `color`, so `currentColor` in a border or shadow means what CSS
/// says, and its computed `font-size`, which is the text size `style.font_size`
/// declares once resolved.
pub(crate) fn apply_styles<E: gpui::Styled>(
    el: E,
    style: &StyleDesc,
    colors: &crate::color::ColorContext,
    lengths: &LengthContext,
    fonts: &Fonts,
) -> E {
    let fill = style.resolved_fill(colors, lengths);
    apply_styles_with_fill(el, style, colors, lengths, fonts, fill)
}

/// `fill` must be `style.resolved_fill(colors, lengths)`.
pub(crate) fn apply_styles_with_fill<E: gpui::Styled>(
    el: E,
    style: &StyleDesc,
    colors: &crate::color::ColorContext,
    lengths: &LengthContext,
    fonts: &Fonts,
    fill: crate::style::Fill,
) -> E {
    apply_styles_taking_borders_from(el, style, style, colors, lengths, fonts, fill)
}

/// [`apply_styles_with_fill`] with the border widths read from `widths_from`. A state
/// refinement has to size its border from the base it sits on: the used width of a
/// side needs its style, which the state may leave to the base.
fn apply_styles_taking_borders_from<E: gpui::Styled>(
    mut el: E,
    style: &StyleDesc,
    widths_from: &StyleDesc,
    colors: &crate::color::ColorContext,
    lengths: &LengthContext,
    fonts: &Fonts,
    fill: crate::style::Fill,
) -> E {
    el = crate::layout::style::apply(el, style, colors, lengths);
    match style.effective_flex_wrap() {
        Some("wrap") => el = el.flex_wrap(),
        Some("wrap-reverse") => el = el.flex_wrap_reverse(),
        Some("nowrap") => el = el.flex_nowrap(),
        _ => {}
    }
    if let Some(grow) = style.effective_flex_grow() {
        el.style().flex_grow = Some(grow as f32);
    }
    if let Some(shrink) = style.effective_flex_shrink() {
        el.style().flex_shrink = Some(shrink as f32);
    }
    match style.effective_align_items() {
        Some("center") => el = el.items_center(),
        Some("start") | Some("flex-start") => el = el.items_start(),
        Some("end") | Some("flex-end") => el = el.items_end(),
        Some("stretch") => el = el.items_stretch(),
        Some("baseline") => el = el.items_baseline(),
        _ => {}
    }
    match style.effective_align_content() {
        Some("center") => el = el.content_center(),
        Some("start") | Some("flex-start") => el = el.content_start(),
        Some("end") | Some("flex-end") => el = el.content_end(),
        Some("between") | Some("space-between") => el = el.content_between(),
        Some("around") | Some("space-around") => el = el.content_around(),
        Some("evenly") | Some("space-evenly") => el = el.content_evenly(),
        Some("stretch") => el = el.content_stretch(),
        Some("normal") => el = el.content_normal(),
        _ => {}
    }
    match style.effective_justify_content() {
        Some("center") => el = el.justify_center(),
        Some("start") | Some("flex-start") => el = el.justify_start(),
        Some("end") | Some("flex-end") => el = el.justify_end(),
        Some("between") | Some("space-between") => el = el.justify_between(),
        Some("around") | Some("space-around") => el = el.justify_around(),
        Some("evenly") | Some("space-evenly") => el = el.justify_evenly(),
        _ => {}
    }
    match style.effective_align_self() {
        Some("center") => {
            el.style().align_self = Some(gpui::AlignItems::Center);
        }
        Some("start") | Some("flex-start") => {
            el.style().align_self = Some(gpui::AlignItems::FlexStart);
        }
        Some("end") | Some("flex-end") => {
            el.style().align_self = Some(gpui::AlignItems::FlexEnd);
        }
        Some("stretch") => {
            el.style().align_self = Some(gpui::AlignItems::Stretch);
        }
        Some("baseline") => {
            el.style().align_self = Some(gpui::AlignItems::Baseline);
        }
        _ => {}
    }
    if let Some(ratio) = style.aspect_ratio.and_then(|ratio| ratio.ratio()) {
        el = el.aspect_ratio(ratio as f32);
    }
    match fill.color {
        Some(background) => el = el.bg(background),
        None if style.keeps_background_quad() => el = el.bg(gpui::transparent_black()),
        None => {}
    }
    if style.keeps_background_quad() {
        el.style().keep_transparent_background = Some(true);
    }
    // An empty list is `background-image: none`, which a state style needs in
    // order to clear the base layers.
    if !fill.layers.is_empty() || style.declares_background_layers() {
        el.style().background_layers = Some(fill.layers);
    }
    if let Some(color) = colors.declared() {
        el = el.text_color(color);
    }
    if lengths.sets_font_size(style) {
        el = el.text_size(gpui::px(lengths.font_size as f32));
    }
    if let Some(ref family) = style.font_family {
        let resolved = fonts.resolve(family);
        el = el.font_family(resolved.family);
        el.text_style().font_fallbacks = Some(resolved.fallbacks);
    }
    if let Some(ref weight) = style.font_weight {
        el = el.font_weight(parse_font_weight(weight));
    }
    if let Some(font_style) = style.font_style.as_deref().and_then(parse_font_style) {
        el.text_style().font_style = Some(font_style);
    }
    if let Some(smoothing) = style.webkit_font_smoothing {
        el.text_style().font_smoothing = Some(smoothing.to_gpui());
    }
    // `textAlign` was in the style type but implemented nowhere.
    match style.text_align.as_deref() {
        Some("center") => el = el.text_center(),
        Some("right") => el = el.text_right(),
        Some("left") => el = el.text_left(),
        // `start` and `end` depend on the direction of the element: `Inherited::direction`.
        _ => {}
    }
    // Collapsing is the paragraph builder's (`text::inline`); gpui wraps and hangs.
    if let Some(white_space) = style
        .white_space
        .as_deref()
        .and_then(crate::text::white_space::WhiteSpace::parse)
    {
        el = el.white_space(white_space);
    }
    if let Some(tab_size) = &style.tab_size {
        el.text_style().tab_size = Some(tab_size.to_gpui(lengths));
    }
    if let Some(edge) = crate::css::text_box::of(style).edge {
        el.text_style().text_box_edge = Some(edge.to_gpui());
    }
    crate::css::word_break::apply(el.text_style(), style.word_break, style.overflow_wrap);
    // After `white-space`: the mode is its longhand and wins on the same element.
    crate::css::text_wrap::apply(
        el.text_style(),
        style.text_wrap,
        style.text_wrap_mode,
        style.text_wrap_style,
    );
    match style.text_overflow.as_deref() {
        Some("ellipsis") => el = el.text_ellipsis(),
        Some("ellipsis-start") => el = el.text_ellipsis_start(),
        _ => {}
    }
    if let Some(clamp) = style.line_clamp {
        if clamp >= 1.0 {
            el = el.line_clamp(clamp as usize);
        }
    }
    // CSS draws the decoration of a box over the inline boxes in it, and not into an atomic inline.
    if style.atomic_inline {
        el.text_style().reset_decorations = Some(true);
    }
    if let Some(decoration) = crate::css::text_decoration::of(style) {
        el = apply_text_decoration(el, &decoration, colors, lengths);
    }
    if let Some(line_height) = &style.line_height {
        el.text_style().line_height = Some(line_height.text_style_value(lengths));
    }
    if let Some(radii) = &style.border_radius {
        el = el
            .rounded_tl(radii.0.top_left.resolve(lengths))
            .rounded_tr(radii.0.top_right.resolve(lengths))
            .rounded_br(radii.0.bottom_right.resolve(lengths))
            .rounded_bl(radii.0.bottom_left.resolve(lengths));
    }
    // Apply corner longhands after the shorthand so the explicit corner wins.
    if let Some(radius) = &style.border_top_left_radius {
        el = el.rounded_tl(radius.resolve(lengths));
    }
    if let Some(radius) = &style.border_top_right_radius {
        el = el.rounded_tr(radius.resolve(lengths));
    }
    if let Some(radius) = &style.border_bottom_left_radius {
        el = el.rounded_bl(radius.resolve(lengths));
    }
    if let Some(radius) = &style.border_bottom_right_radius {
        el = el.rounded_br(radius.resolve(lengths));
    }
    el = crate::css::border::apply_colors(el, style, colors);
    el = crate::css::border::apply_widths(el, widths_from, colors, lengths);
    el = crate::css::border::apply_styles(el, style, colors);
    if let Some(ref shadows) = style.box_shadow {
        // A shadow whose colour does not parse is dropped on its own, so one
        // bad entry does not take the rest of a list with it.
        // CSS paints the first layer on top; gpui paints later ones on top.
        let shadows: Vec<gpui::BoxShadow> = shadows
            .as_slice()
            .iter()
            .rev()
            .filter_map(|shadow| {
                let color = colors.resolve(&shadow.color)?;
                // The CSS blur radius is two standard deviations; gpui's shadow
                // shaders take the standard deviation itself.
                let length = |length: &crate::css::length::LinearLength| lengths.resolve(length, 0.0);
                let built = gpui::BoxShadow::new(
                    gpui::px(length(&shadow.offset_x) as f32),
                    gpui::px(length(&shadow.offset_y) as f32),
                    color.into(),
                )
                .blur_radius(gpui::px((length(&shadow.blur_radius).max(0.0) / 2.0) as f32))
                .spread_radius(gpui::px(length(&shadow.spread_radius) as f32));
                Some(if shadow.inset { built.inset() } else { built })
            })
            .collect();
        if !shadows.is_empty() {
            el = el.shadow(shadows);
        }
    }
    if let Some(outline) = crate::css::border::outline(style, colors, lengths) {
        el = el.outline(outline);
    }
    match style.visibility.as_deref() {
        Some("hidden") => el = el.invisible(),
        Some("visible") => el = el.visible(),
        _ => {}
    }
    if let Some(opacity) = style.opacity {
        el = el.opacity(opacity as f32);
    }
    if style.animating_opacity {
        el = el.has_active_opacity_animation();
    }
    // Some(empty) is `none`, which a state style needs in order to clear the base transform too.
    if let Some(transform) = crate::css::transform::of(style, lengths) {
        el.style().transform = Some(transform);
    }
    // The depth properties are not inherited and a state style is folded into this style, so only what
    // is declared needs setting: `none`, `flat` and `visible` are what the style starts as.
    if let Some(distance) = crate::css::transform::perspective_of(style, lengths).flatten() {
        el.style().perspective = Some(distance);
    }
    if let Some(origin) = crate::css::transform::perspective_origin_of(style, lengths) {
        el.style().perspective_origin = Some(origin);
    }
    if crate::css::transform::declared_preserve_3d(style) == Some(true)
        && !crate::layout::stacking::groups_descendants(style, colors, lengths)
    {
        el.style().transform_style_preserve_3d = Some(true);
    }
    if crate::css::transform::declared_backface_hidden(style) == Some(true) {
        el.style().backface_hidden = Some(true);
    }
    // Some(empty) is `none`, which a state style needs in order to clear the base filter.
    if let Some(filters) = style
        .filter
        .as_deref()
        .and_then(|value| crate::css::filter::parse_resolved(value, colors, lengths))
    {
        el.style().filter = Some(filters);
    }
    if let Some(filters) = style
        .backdrop_filter
        .as_deref()
        .and_then(|value| crate::css::filter::parse_resolved(value, colors, lengths))
    {
        el.style().backdrop_filter = Some(filters);
    }
    if let Some(layers) = style.resolved_mask(colors, lengths) {
        el.style().mask_layers = Some(layers);
    }
    if let Some(border) = style.resolved_mask_border(colors, lengths) {
        el.style().mask_border = Some(border);
    }
    // `Some(None)` is `none`, which a state style needs in order to clear the base clip path.
    if let Some(clip_path) = style
        .clip_path
        .as_deref()
        .and_then(|value| crate::css::clip_path::parse(value, lengths))
    {
        el.style().clip_path = Some(clip_path.into());
    }
    if let Some(cursor) = style.cursor.as_deref().and_then(crate::style::parse_cursor) {
        el = el.cursor(cursor);
    }
    // `hidden` and `clip` are on the Styled trait; scrolling needs a stateful
    // element and is applied by `scroll::apply_container`.
    {
        use crate::scroll::Overflow;
        let axes = crate::scroll::Axes::declared(style);
        let hides = |overflow| matches!(overflow, Overflow::Clip | Overflow::Hidden);
        if axes.x == Overflow::Clip && axes.y == Overflow::Clip {
            // Not `hidden`: a box that only clips is no scroll container, so a flex or grid item
            // of it keeps the content-based minimum size it has when `overflow` is `visible`.
            el = el.overflow_x_clip().overflow_y_clip();
        } else if hides(axes.x) && hides(axes.y) {
            el = el.overflow_hidden();
        } else if axes.x == Overflow::Clip && axes.y == Overflow::Visible {
            // `clip` beside `visible` leaves the visible axis visible, which GPUI's `Hidden`
            // does not: it computes the visible axis to `auto`, as CSS does for `hidden`.
            el = el.overflow_x_clip();
        } else if axes.y == Overflow::Clip && axes.x == Overflow::Visible {
            el = el.overflow_y_clip();
        } else if hides(axes.x) {
            el = el.overflow_x_hidden();
        } else if hides(axes.y) {
            el = el.overflow_y_hidden();
        }
    }

    el
}

// ── Event emission ───────────────────────────────────────────────────

/// Convert GPUI MouseButton to our u32 encoding: 0=left, 1=middle, 2=right.
pub(crate) fn mouse_button_to_u32(button: gpui::MouseButton) -> u32 {
    match button {
        gpui::MouseButton::Left => 0,
        gpui::MouseButton::Middle => 1,
        gpui::MouseButton::Right => 2,
        gpui::MouseButton::Navigate(_) => 3,
    }
}

/// `onScroll`: registers the scroller at paint, for the frame steps to report (`frame_steps`). An
/// offset that this paint shows and the steps did not report (layout clamped it, anchoring moved
/// it) asks for a frame whose steps do. `None` for an element that listens for nothing or has no
/// scroll handle.
///
/// `onLayout` and the observers are not here: they are read from the published boxes after
/// the draw, see `observers::frame_sweep`.
fn scroll_reporter(
    id: u64,
    events: &HashSet<String>,
    ctx: &BuildCtx,
) -> Option<crate::automation::PaintReporter> {
    if !events.contains("scroll") {
        return None;
    }
    let handle = ctx.scroll_handles.get(&id)?.clone();
    let reports = ctx.paint_reports.clone();
    Some(Rc::new(move |_, _, window, _| {
        // A layout-only pass paints nothing, and the event of the offset it left is the next
        // frame's, as the DOM's is: an anchoring adjustment of a forced layout runs it a frame later.
        if window.is_layout_pass() {
            reports.borrow_mut().scrolls.note_laid_out(id);
            return;
        }
        if reports.borrow_mut().scrolls.note_painted(id, &handle) {
            window.request_animation_frame();
        }
    }))
}

/// The retained path a non-pointer click on `element` bubbles along. Empty when
/// nothing would receive it, which is also when it is never read: nothing
/// listens for a click and the element is not a label that activates a control
/// or a button or link, which have an activation of their own,
/// or the element is in a disabled form control, which an accessibility click
/// does nothing on.
pub(crate) fn click_path(tree: &RetainedTree, element: &crate::retained_tree::RetainedElement) -> Vec<u64> {
    let activates = element.events().contains("click") || crate::html::is_activatable(element);
    if (!activates && element.element_type != "label") || tree.in_disabled_form_control(element.id) {
        return Vec::new();
    }
    let path = crate::events::path::event_path(tree, element.id);
    if activates || crate::accessibility::label::activated_control(tree, &path).is_some() {
        path
    } else {
        Vec::new()
    }
}

/// General-purpose event emitter. Builds a default EventPayload, lets the
/// caller customize it via a closure, then sends it through the callback.
/// Production: queues on Node.js event loop via ThreadsafeFunction.
/// Tests: pushes to a synchronous Vec for drainEvents().
pub(crate) fn emit_event_full(
    callback: &Option<EventCallback>,
    element_id: u64,
    event_type: &str,
    build: impl FnOnce(&mut EventPayload),
) {
    if let Some(cb) = callback {
        let mut payload = EventPayload {
            element_id: element_id as f64,
            event_type: event_type.to_string(),
            ..Default::default()
        };
        build(&mut payload);
        cb(payload);
    }
}

// ── Batch processing ─────────────────────────────────────────────

/// A batch failure. The message names the op index, so it survives the trip
/// back to JS as a plain `Error`.
pub type BatchResult<T> = std::result::Result<T, String>;

/// Turn one raw `setStyle` or `setUniversalStyle` payload into a shared style.
fn intern_style_payload(
    styles: &mut StyleTable,
    payload: &str,
) -> BatchResult<InternedStyle> {
    styles.intern(payload.trim().as_bytes())
}

/// The styles a batch's payloads resolved to, in op order.
struct ResolvedStyles {
    /// One per `setStyle`.
    elements: Vec<InternedStyle>,
    /// One per `setUniversalStyle`; `None` clears the layer.
    universal: Vec<Option<InternedStyle>>,
}

/// Resolve every `setStyle` and `setUniversalStyle` payload in the batch, in op
/// order. The two are one grammar: the layer is a style like any element's.
///
/// This is the last fallible step, so it runs before the apply loop and borrows
/// only the style table. The borrow checker then proves no element was touched
/// when it returns `Err`, which is what makes a batch atomic. An earlier
/// version interned inside the apply loop, so a malformed style at the end of a
/// batch left everything before it applied and then threw.
fn resolve_styles(styles: &mut StyleTable, ops: &[BatchOp<'_>]) -> BatchResult<ResolvedStyles> {
    let mut resolved = ResolvedStyles {
        elements: Vec::new(),
        universal: Vec::new(),
    };
    for (index, op) in ops.iter().enumerate() {
        match op {
            BatchOp::SetStyle { style, .. } => {
                let shared = intern_style_payload(styles, style)
                    .map_err(|error| format!("Batch op {index} setStyle parse error: {error}"))?;
                resolved.elements.push(shared);
            }
            BatchOp::SetUniversalStyle { style } => {
                let shared = style
                    .map(|style| intern_style_payload(styles, style))
                    .transpose()
                    .map_err(|error| {
                        format!("Batch op {index} setUniversalStyle parse error: {error}")
                    })?;
                resolved.universal.push(shared);
            }
            _ => {}
        }
    }
    Ok(resolved)
}

/// Apply a batch of mutations to a RetainedTree.
/// Shared between GpuixRenderer::apply_batch and TestGpuixRenderer::apply_batch.
/// Returns accumulated destroyed IDs (as f64) from all destroyElement ops.
///
/// ATOMIC: the batch is decoded and every style is resolved before a single
/// element is touched. If any op is malformed the tree is left unchanged and an
/// error is returned. Nothing after that point can fail, so JS and Rust cannot
/// desync when a batch is retried.
///
/// Batch format: the binary wire format of `crate::batch::wire`, specified in
/// `docs/reference.md` ("Wire format").
///
/// Public so `examples/bench_serde.rs` times this exact function. A replica in
/// the bench would drift, and the numbers would then describe code nobody runs.
pub fn apply_batch_to_tree(tree: &mut RetainedTree, bytes: &[u8]) -> BatchResult<Vec<f64>> {
    // Phase 1: decode. No mutation.
    let parsed = crate::batch::wire::decode(bytes).map_err(|error| error.to_string())?;

    // Phase 2: resolve styles. Touches the style table only; a failure here
    // sweeps back out whatever this call interned.
    let resolved =
        resolve_styles(&mut tree.styles, &parsed).inspect_err(|_| tree.styles.sweep())?;
    let mut styles = resolved.elements.into_iter();
    let mut universal_styles = resolved.universal.into_iter();

    // Phase 3: apply. Cannot fail.
    let mut destroyed_ids: Vec<f64> = Vec::new();
    let mut node_selection = None;
    let mut reshaped = false;
    for batch_op in parsed {
        reshaped |= matches!(
            batch_op,
            BatchOp::DestroyElement { .. }
                | BatchOp::DetachChild { .. }
                | BatchOp::AppendChild { .. }
                | BatchOp::InsertBefore { .. }
                | BatchOp::SetText { .. }
        );
        match batch_op {
            BatchOp::CreateElement { id, element_type } => {
                tree.create_element(id, element_type);
            }
            BatchOp::DestroyElement { id } => {
                let destroyed = tree.destroy_element(id);
                destroyed_ids.extend(destroyed.iter().map(|&id| id as f64));
            }
            BatchOp::DetachChild { id } => {
                tree.detach_child(id);
            }
            BatchOp::AppendChild {
                parent_id,
                child_id,
            } => {
                tree.append_child(parent_id, child_id);
            }
            BatchOp::InsertBefore {
                parent_id,
                child_id,
                before_id,
            } => {
                tree.insert_before(parent_id, child_id, before_id);
            }
            BatchOp::SetStyle { id, .. } => {
                let shared = styles.next().expect("one resolved style per setStyle op");
                tree.set_style(id, shared);
            }
            BatchOp::SetText { id, content } => {
                tree.set_text(id, content);
            }
            BatchOp::SetEventListener {
                id,
                event_type,
                has_handler,
            } => {
                tree.set_event_listener(id, event_type, has_handler);
            }
            BatchOp::SetRoot { id } => {
                tree.set_root(id);
            }
            BatchOp::SetKeyboardFocusDim { enabled } => {
                tree.set_keyboard_focus_dim(enabled);
            }
            BatchOp::SetNodeSelection { selection } => {
                node_selection = Some(selection);
            }
            BatchOp::SetUniversalStyle { .. } => {
                let shared = universal_styles
                    .next()
                    .expect("one resolved style per setUniversalStyle op");
                tree.set_universal_style(shared.map(InternedStyle::into_arc));
            }
            BatchOp::SetCustomProp { id, key, value } => {
                tree.set_custom_prop(id, key, value);
            }
            BatchOp::SetAttribute { id, name, value } => {
                tree.set_attribute(id, name, value.map(str::to_owned));
            }
            BatchOp::SetStyleSheet { sheet_id, text } => {
                tree.set_style_sheet(sheet_id, text);
            }
            BatchOp::SetAdoptedStyleSheets { sheet_ids } => {
                tree.set_adopted_style_sheets(sheet_ids);
            }
        }
    }

    // Every mutation above only noted what the sheets must match again; this is where they do.
    tree.flush_styles();

    // After the last change to the tree: the paragraphs a selection reaches are the ones that are there now.
    match node_selection {
        Some(selection) => crate::editing::node_selection::set(tree, selection, reshaped),
        None if reshaped => crate::editing::node_selection::refresh(tree),
        None => {}
    }

    // Release styles nothing references any more. Without this a dragged
    // element, which produces a distinct style every frame, would grow the
    // table for as long as the app runs. The element count is what catches the
    // opposite case, a batch that destroyed most of the tree.
    let live_elements = tree.elements.len();
    tree.styles.maybe_sweep(live_elements);

    Ok(destroyed_ids)
}

// ── Types ────────────────────────────────────────────────────────────

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
type PathPromptReceiver = oneshot::Receiver<anyhow::Result<Option<Vec<std::path::PathBuf>>>>;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
type PathPromptResolver = Box<dyn FnOnce(Env) -> Result<Option<Vec<String>>> + Send>;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
type PathPromptDeferred = JsDeferred<Option<Vec<String>>, PathPromptResolver>;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn path_prompt_result(
    result: anyhow::Result<Option<Vec<std::path::PathBuf>>>,
) -> Result<Option<Vec<String>>> {
    result
        .map_err(|error| Error::from_reason(error.to_string()))?
        .filter(|paths| !paths.is_empty())
        .map(|paths| {
            paths
                .into_iter()
                .map(|path| {
                    path.into_os_string()
                        .into_string()
                        .map_err(|_| Error::from_reason("The selected path is not valid Unicode"))
                })
                .collect()
        })
        .transpose()
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn settle_path_prompt(
    executor: gpui::BackgroundExecutor,
    receiver: PathPromptReceiver,
    deferred: PathPromptDeferred,
) {
    executor
        .spawn(async move {
            let result = receiver
                .await
                .map_err(|_| Error::from_reason("The path prompt closed without a result"))
                .and_then(path_prompt_result);
            match result {
                Ok(paths) => deferred.resolve(Box::new(move |_env| Ok(paths))),
                Err(error) => deferred.reject(error),
            }
        })
        .detach();
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct PathPromptOptions {
    /// Select files. Defaults to true unless `directories` is true.
    pub files: Option<bool>,
    /// Select directories. Defaults to false.
    pub directories: Option<bool>,
    /// Allow several paths. Defaults to false.
    pub multiple: Option<bool>,
    /// Label for the picker confirmation button.
    pub prompt: Option<String>,
    /// Restrict the selectable files with the HTML `accept` syntax, such as
    /// ".png,.jpg,image/*,application/pdf". Directories are never filtered.
    pub accept: Option<String>,
}

impl PathPromptOptions {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(crate) fn to_gpui(options: Option<Self>) -> Result<gpui::PathPromptOptions> {
        let options = options.unwrap_or_default();
        let directories = options.directories.unwrap_or(false);
        let files = options.files.unwrap_or(!directories);
        if !files && !directories {
            return Err(Error::from_reason(
                "promptForPaths requires files or directories",
            ));
        }
        if files && directories && !cfg!(target_os = "macos") {
            return Err(Error::from_reason(
                "Selecting files and directories together is only supported on macOS",
            ));
        }
        let filters = match options.accept {
            Some(accept) => crate::platform::file_filter::parse_accept(&accept)
                .map_err(Error::from_reason)?,
            None => Vec::new(),
        };
        Ok(gpui::PathPromptOptions {
            files,
            directories,
            multiple: options.multiple.unwrap_or(false),
            prompt: options.prompt.map(Into::into),
            filters,
        })
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub struct PromptForPathsTask {
    receiver: Option<Result<PathPromptReceiver>>,
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl PromptForPathsTask {
    pub(crate) fn new(receiver: Result<PathPromptReceiver>) -> Self {
        Self {
            receiver: Some(receiver),
        }
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[napi]
impl Task for PromptForPathsTask {
    type Output = Option<Vec<String>>;
    type JsValue = Option<Vec<String>>;

    fn compute(&mut self) -> Result<Self::Output> {
        let receiver = self
            .receiver
            .take()
            .ok_or_else(|| Error::from_reason("Path prompt was already awaited"))??;
        let result = futures::executor::block_on(receiver)
            .map_err(|_| Error::from_reason("The path prompt closed without a result"))?;
        path_prompt_result(result)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WindowSize {
    pub width: f64,
    pub height: f64,
}

/// A window's top-left corner in CSS px, in the global space of `getAllDisplays()`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WindowPosition {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct EdgeInsets {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WindowInsets {
    pub safe_area: EdgeInsets,
    pub ime: EdgeInsets,
    pub effective: EdgeInsets,
}

impl WindowInsets {
    fn from_gpui(insets: gpui::WindowInsets) -> Self {
        let effective = insets.effective();
        Self {
            safe_area: EdgeInsets::from_gpui(insets.safe_area),
            ime: EdgeInsets::from_gpui(insets.ime),
            effective: EdgeInsets::from_gpui(effective),
        }
    }
}

impl EdgeInsets {
    fn from_gpui(insets: gpui::Edges<gpui::Pixels>) -> Self {
        Self {
            top: f32::from(insets.top) as f64,
            right: f32::from(insets.right) as f64,
            bottom: f32::from(insets.bottom) as f64,
            left: f32::from(insets.left) as f64,
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn edge_insets_js(
    insets: gpui::Edges<gpui::Pixels>,
) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
    let object = js_sys::Object::new();
    for (key, value) in [
        ("top", insets.top),
        ("right", insets.right),
        ("bottom", insets.bottom),
        ("left", insets.left),
    ] {
        js_sys::Reflect::set(
            &object,
            &wasm_bindgen::JsValue::from_str(key),
            &wasm_bindgen::JsValue::from_f64(f32::from(value) as f64),
        )?;
    }
    Ok(object.into())
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn window_insets_js(
    insets: gpui::WindowInsets,
) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
    let effective = insets.effective();
    let object = js_sys::Object::new();
    for (key, value) in [
        ("safeArea", edge_insets_js(insets.safe_area)?),
        ("ime", edge_insets_js(insets.ime)?),
        ("effective", edge_insets_js(effective)?),
    ] {
        js_sys::Reflect::set(&object, &wasm_bindgen::JsValue::from_str(key), &value)?;
    }
    Ok(object.into())
}

/// Last box of a host element, as layout computed it: fractional, in 1/64 of a pixel, as
/// `getBoundingClientRect` reports it, and not the box snapped to device pixels that is painted.
/// The box of a transformed element, or one inside a transformed element, is the smallest box that
/// holds its corners after the transforms.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct ElementBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The DOM's `clientLeft` and `clientTop`: the left and top border widths, rounded to whole
    /// pixels as the DOM does.
    pub client_left: f64,
    pub client_top: f64,
    /// The border box's size before any transform, which `offsetWidth` and `offsetHeight` round:
    /// `width` and `height` are the box after the transforms.
    pub layout_width: f64,
    pub layout_height: f64,
}

/// A [`WebAnimationInfo`] with the element the run is of, for a read that spans elements.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct ElementWebAnimationInfo {
    pub element_id: f64,
    pub info: WebAnimationInfo,
}

fn unknown_web_animation(id: u64) -> String {
    format!("No running CSS animation or transition has the id {id}")
}

/// A CSS animation or transition, or an animation of the motion engine, as `Animation.currentTime`,
/// `playbackRate` and `playState` show it. `animationName` is set for a CSS animation and
/// `transitionProperty` for a CSS transition; an animation of the motion engine has neither.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WebAnimationInfo {
    /// Unique among the animations and transitions of the process, and the same
    /// for one run from its start to its end.
    pub id: f64,
    /// `"animation"`, `"transition"` or `"script"`.
    pub kind: String,
    /// The `animation-name`.
    pub animation_name: Option<String>,
    /// The CSS name of the transitioned property, `background-color`.
    pub transition_property: Option<String>,
    /// Milliseconds from the start of the animation, the delay inside it, as of
    /// the last frame.
    pub current_time: f64,
    /// Milliseconds where the effect ends, the delay inside it: what
    /// `currentTime` is at the end of a transition that finished. `Infinity`
    /// for an animation that repeats forever.
    pub end_time: f64,
    pub playback_rate: f64,
    /// `"running"`, `"paused"`, `"finished"`, or `"idle"` for a run that was
    /// cancelled (`currentTime` is not meant then).
    pub play_state: String,
    /// A play or pause waits for the next frame.
    pub pending: bool,
    /// The `startTime`: milliseconds on the renderer's clock since its origin, as the timeline
    /// of the animations reads (`getAnimationTimelineTime`). `null` while it has none.
    pub start_time: Option<f64>,
    /// The run is a script's on an element that is not in the tree: it runs on with the clock and shows again if the
    /// element is made again. Read from the tree when asked, so a removal or an insertion not yet swept by a frame is
    /// seen. Only `getAnimation` says; a listing is of elements in the tree.
    pub orphaned: bool,
}

/// What `getTiming()` and `getComputedTiming()` read of a CSS animation or transition, in
/// milliseconds.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WebAnimationEffectInfo {
    pub delay: f64,
    /// `null` is `"auto"`.
    pub duration: Option<f64>,
    pub end_delay: f64,
    pub fill: String,
    pub iteration_start: f64,
    /// `Infinity` for an effect that repeats for ever.
    pub iterations: f64,
    pub direction: String,
    pub easing: String,
    pub end_time: f64,
    pub active_duration: f64,
    /// `null` for a run that was cancelled, which has no current time.
    pub local_time: Option<f64>,
    /// `null` outside the active phase when no fill holds the effect, and for a cancelled run.
    pub progress: Option<f64>,
    pub current_iteration: Option<f64>,
}

impl From<crate::motion::effect::EffectInfo> for WebAnimationEffectInfo {
    fn from(info: crate::motion::effect::EffectInfo) -> Self {
        Self {
            delay: info.delay,
            duration: info.duration,
            end_delay: info.end_delay,
            fill: info.fill.to_string(),
            iteration_start: info.iteration_start,
            iterations: info.iterations,
            direction: info.direction.to_string(),
            easing: info.easing,
            end_time: info.end_time,
            active_duration: info.active_duration,
            local_time: info.local_time,
            progress: info.progress,
            current_iteration: info.current_iteration.map(|iteration| iteration as f64),
        }
    }
}

/// One property of a keyframe of a CSS animation or transition, as `getKeyframes()` has it.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WebAnimationKeyframeValue {
    /// The camelCase name, `marginLeft`.
    pub property: String,
    /// The computed value as Chrome writes it: `16px`, `rgb(255, 0, 0)`.
    pub value: String,
}

/// One keyframe of a CSS animation or transition, as `getKeyframes()` has it.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WebAnimationKeyframeInfo {
    /// The `computedOffset`.
    pub computed_offset: f64,
    /// `null` for a keyframe of an animation of the motion engine that was given no offset or time.
    pub offset: Option<f64>,
    pub easing: String,
    /// `"auto"`, `"replace"`, `"add"` or `"accumulate"`.
    pub composite: String,
    pub values: Vec<WebAnimationKeyframeValue>,
}

impl From<crate::motion::effect::KeyframeInfo> for WebAnimationKeyframeInfo {
    fn from(info: crate::motion::effect::KeyframeInfo) -> Self {
        Self {
            computed_offset: info.offset,
            offset: info.written.then_some(info.offset),
            easing: info.easing,
            composite: info.composite.to_string(),
            values: info
                .values
                .into_iter()
                .map(|(property, value)| WebAnimationKeyframeValue { property, value })
                .collect(),
        }
    }
}

/// What `updateTiming()` sets, checked by JS: milliseconds, and the names of the DOM. A member
/// left out is left as it is.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WebAnimationTimingUpdate {
    pub delay: Option<f64>,
    /// `"auto"` or a number.
    pub duration: Option<napi::Either<f64, String>>,
    pub end_delay: Option<f64>,
    pub fill: Option<String>,
    pub iteration_start: Option<f64>,
    /// `Infinity` repeats for ever.
    pub iterations: Option<f64>,
    pub direction: Option<String>,
    pub easing: Option<String>,
}

impl WebAnimationTimingUpdate {
    fn into_update(self) -> std::result::Result<crate::motion::effect::TimingUpdate, String> {
        use crate::motion::effect::{DurationUpdate, TimingUpdate, TYPE_ERROR};
        let duration = match self.duration {
            None => None,
            Some(napi::Either::A(millis)) => Some(DurationUpdate::Seconds(millis)),
            Some(napi::Either::B(text)) if text == "auto" => Some(DurationUpdate::Auto),
            Some(napi::Either::B(text)) => return Err(format!("{TYPE_ERROR}`{text}` is not a duration")),
        };
        TimingUpdate::parse(
            self.delay,
            duration,
            self.end_delay,
            self.fill.as_deref(),
            self.iteration_start,
            self.iterations,
            self.direction.as_deref(),
            self.easing.as_deref(),
        )
    }
}

/// What the controls of a motion value's animation read, in seconds.
#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct MotionValuePlayback {
    /// Since the delay ended. Not held at the end of the last repeat: Motion's `time` goes on
    /// counting, and a seek past the end reads back as set.
    pub time: f64,
    /// The pace: 1 is real time, negative runs backwards.
    pub speed: f64,
    /// One iteration, without the delay or the repeats. `Infinity` for a spring
    /// that has not come to rest in 20 seconds.
    pub duration: f64,
    /// `duration` plus the delay.
    pub iteration_duration: f64,
    /// `"running"`, `"paused"` or `"finished"`.
    pub state: String,
    /// Motion's `startTime`: milliseconds on the renderer's clock since its origin, `null` before
    /// the animation starts and once it has finished.
    pub start_time: Option<f64>,
}

impl MotionValuePlayback {
    /// `now_ms` is the renderer's clock at the instant the info was read at.
    pub(crate) fn at(info: crate::motion::PlaybackInfo, now_ms: f64) -> Self {
        use crate::motion::StartTime;
        Self {
            time: info.time,
            speed: info.speed,
            duration: info.duration,
            iteration_duration: info.iteration_duration,
            state: info.phase.name().to_string(),
            start_time: info.start.map(|start| match start {
                StartTime::From(offset) => now_ms + offset,
                StartTime::Origin => 0.0,
            }),
        }
    }
}

impl WebAnimationInfo {
    /// `clock` is the renderer's, which the instant the info was read at is turned into the
    /// timeline time with.
    pub(crate) fn at(info: crate::motion::web_animation::Info, clock: &crate::automation::AutomationClock) -> Self {
        use crate::motion::web_animation::Kind;
        let timeline_time = clock.ms_of(info.at);
        let (animation_name, transition_property) = match info.kind {
            Kind::Animation => (Some(info.name), None),
            Kind::Transition => (None, Some(info.name)),
            Kind::Script => (None, None),
        };
        Self {
            id: info.id as f64,
            kind: info.kind.name().to_string(),
            animation_name,
            transition_property,
            current_time: info.current_time,
            end_time: info.end_time,
            playback_rate: info.playback_rate,
            play_state: info.status.name().to_string(),
            pending: info.pending,
            start_time: info.start_offset.map(|offset| timeline_time + offset),
            orphaned: false,
        }
    }
}

impl ElementBounds {
    pub(crate) fn from_painted(bounds: crate::automation::ElementBounds) -> Self {
        let (x, y, width, height) = bounds.window_box();
        Self {
            x,
            y,
            width,
            height,
            client_left: bounds.client_left.round(),
            client_top: bounds.client_top.round(),
            layout_width: bounds.width,
            layout_height: bounds.height,
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn element_bounds_js(
    bounds: crate::automation::ElementBounds,
) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
    let object = js_sys::Object::new();
    let (x, y, width, height) = bounds.window_box();
    for (key, value) in [
        ("x", x),
        ("y", y),
        ("width", width),
        ("height", height),
        ("clientLeft", bounds.client_left.round()),
        ("clientTop", bounds.client_top.round()),
        ("layoutWidth", bounds.width),
        ("layoutHeight", bounds.height),
    ] {
        js_sys::Reflect::set(
            &object,
            &wasm_bindgen::JsValue::from_str(key),
            &wasm_bindgen::JsValue::from_f64(value),
        )?;
    }
    Ok(object.into())
}

/// Recorded draw times from the debug frame overlay.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[derive(Debug, Clone)]
#[napi(object)]
pub struct DebugFrameOverlayStats {
    pub current_ms: Option<f64>,
    pub p90_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub frames: f64,
    pub samples: f64,
}

/// How ticks were drawn by patching the frame before them, over the life of the window, see
/// `get_patch_counters`.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[derive(Debug, Clone)]
#[napi(object)]
pub struct PatchCounters {
    /// Frames drawn by patching.
    pub patched_frames: f64,
    /// Units painted again by those frames.
    pub patched_units: f64,
    /// Ticks that changed nothing that is drawn (every change was in skipped or sleeping content):
    /// no frame was built or presented.
    pub empty_ticks: f64,
    /// Patches that made the scene's primitives again from its operations instead of writing the
    /// changed ones in place.
    pub scene_rebuilds: f64,
    /// Of the patches, the ones that left the scene to the list translate that follows in the same
    /// draw, which makes it again once from the operations both wrote.
    pub deferred_scene_rebuilds: f64,
    /// Primitives that patches wrote over their place in the scene.
    pub in_place_primitives: f64,
    /// Thumbs of a list's scrollbar that a tick painted another alpha in the frame shown, with the rows
    /// as they were and no frame built (a step of the bar's fade).
    pub thumb_repaints: f64,
    /// Scrollers that patches laid out again and repainted (contained-layout patches), counted by gpui
    /// when it accepts one.
    pub relayout_patches: f64,
    /// Of the patches that laid out again, the ones after which gpui rewrote the recording of the root, so
    /// the next patch or replay finds one.
    pub rewritten_recordings: f64,
    /// JSON object: ticks gpui drew whole after the patcher tried, by reason (`PatchDecline`).
    pub declines: String,
    /// JSON object: ticks gpuix did not try to patch, by kind (`Unpatchable`, and the units it
    /// could not build).
    pub unpatchable: String,
    /// How the frames drawn after a list scroll were drawn, or would have been, by translating
    /// the rows of the frame before them.
    pub scroll_patch: ScrollPatchCounters,
}

/// The frames drawn after a list scroll that could be a pure translate of the rows, those that
/// were (`patched`), and the first reason the others could not (`gpui::ScrollPatchReason`).
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
#[derive(Debug, Clone)]
#[napi(object)]
pub struct ScrollPatchCounters {
    /// Frames drawn after a list scroll.
    pub frames: f64,
    /// Of those, the ones that would have been a pure translate.
    pub eligible: f64,
    /// Of the eligible ones, the ones whose build was not what the classifier predicted.
    pub mispredicted: f64,
    /// Of the frames whose first reason is the hover (the pointer moved since the frame shown), the ones
    /// nothing else stops: eligible with the pointer where the frame shown had it.
    pub hover_only: f64,
    /// Of the eligible ones, the ones drawn by moving the rows of the frame shown.
    pub patched: f64,
    /// Of those, the ones that built rows that came in or took out rows that left.
    pub membership_frames: f64,
    /// The rows those frames built: the ones that came in, and the ones that stayed and were built again because their recording no longer fits the list's clip.
    pub rows_built: f64,
    /// Of those, the rows that stayed.
    pub rows_rebuilt: f64,
    /// The rows those frames took out of the frame.
    pub rows_removed: f64,
    /// The roots of a `div` scroller that those frames built again where they were, because the scroll put a culled one into reach.
    pub runs_rebuilt: f64,
    /// Of those, the roots whose recording ran out of its region where culling would keep them: the others were culled roots that came into reach.
    pub runs_uncovered: f64,
    /// The roots whose recording does not cover where the scroll put them and that stayed clear of the clip, which the frames moved as they were.
    pub runs_apart: f64,
    /// The presentations whose damage carried a shift, not the copies made: a platform may draw such a frame whole
    /// (a window that is not opaque, a composed window, a target that is not valid, a shift that does not fit the target).
    pub shifted: f64,
    /// How the virtual lists of the window found the size of the rows they measured, summed over the
    /// lists that are mounted: by building and laying the row out, or from the size its style declares
    /// (`list_sizes`). A list that is made again counts from zero.
    pub rows_measured_by_layout: f64,
    pub rows_measured_by_declaration: f64,
    /// Rows that showed at another size than their style declared: a declaration that is wrong.
    pub declaration_mismatches: f64,
    /// Of the translates, the ones that a patch drawn in the same draw came first of: the rows were moved from the frame the patch left.
    pub composed: f64,
    /// The eligible ones drawn whole, by why the translate declined before it wrote anything
    /// (`gpui::ScrollApplyDecline`).
    pub apply_declines: std::collections::HashMap<String, f64>,
    /// The others, by the first reason they were not.
    pub reasons: std::collections::HashMap<String, f64>,
    /// The same frames, by every reason that held for them, first or not, and by what lay behind a reason (`NotRelocatable.noRun`,
    /// `NotRelocatable.noRecording`, `NotRelocatable.unmovable`, `Region.top`, `Region.bottom`,
    /// `Region.side`, `Thumb.size`, `Thumb.alpha`, `Thumb.appear`, `Thumb.track`, `Membership.settles`,
    /// `Membership.unmeasured`, `Membership.unmeasuredOverdraw`, `Membership.disjoint`, `Membership.noBuilder`).
    pub held: std::collections::HashMap<String, f64>,
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn patch_counters_js(view: &GpuixView, window: &gpui::Window) -> PatchCounters {
    let counters = window.patch_counters();
    let object = |entries: Vec<(String, u64)>| {
        serde_json::Value::Object(entries.into_iter().map(|(key, count)| (key, count.into())).collect()).to_string()
    };
    PatchCounters {
        patched_frames: counters.patched_frames as f64,
        patched_units: counters.patched_units as f64,
        empty_ticks: counters.empty_ticks as f64,
        scene_rebuilds: counters.scene_rebuilds as f64,
        deferred_scene_rebuilds: counters.deferred_scene_rebuilds as f64,
        in_place_primitives: counters.in_place_primitives as f64,
        thumb_repaints: counters.thumb_repaints as f64,
        relayout_patches: counters.relayout_patches as f64,
        rewritten_recordings: counters.rewritten_recordings as f64,
        declines: object(
            gpui::PatchDecline::ALL
                .into_iter()
                .map(|reason| (format!("{reason:?}"), counters.declines(reason)))
                .collect(),
        ),
        unpatchable: object(view.patch.declines().iter().map(|(kind, count)| (kind.to_string(), *count)).collect()),
        scroll_patch: {
            let scroll = window.scroll_patch_counters();
            let measures: Vec<gpui::ListMeasureCounters> =
                view.virtual_lists.values().map(|entry| entry.state.measure_counters()).collect();
            ScrollPatchCounters {
                frames: scroll.frames as f64,
                eligible: scroll.eligible as f64,
                mispredicted: scroll.mispredicted as f64,
                hover_only: scroll.hover_only as f64,
                patched: scroll.patched as f64,
                membership_frames: scroll.membership_frames as f64,
                rows_built: scroll.rows_built as f64,
                rows_rebuilt: scroll.rows_rebuilt as f64,
                rows_removed: scroll.rows_removed as f64,
                runs_rebuilt: scroll.runs_rebuilt as f64,
                runs_uncovered: scroll.runs_uncovered as f64,
                runs_apart: scroll.runs_apart as f64,
                shifted: scroll.shifted as f64,
                rows_measured_by_layout: measures.iter().map(|measure| measure.by_layout).sum::<u64>() as f64,
                rows_measured_by_declaration: measures.iter().map(|measure| measure.by_exact_size).sum::<u64>() as f64,
                declaration_mismatches: measures.iter().map(|measure| measure.exact_size_mismatches).sum::<u64>() as f64,
                composed: scroll.composed as f64,
                apply_declines: gpui::ScrollApplyDecline::ALL
                    .into_iter()
                    .map(|reason| (format!("{reason:?}"), scroll.apply_declines(reason) as f64))
                    .collect(),
                reasons: gpui::ScrollPatchReason::ALL
                    .into_iter()
                    .map(|reason| (format!("{reason:?}"), scroll.reasons(reason) as f64))
                    .collect(),
                held: gpui::ScrollPatchReason::ALL
                    .into_iter()
                    .map(|reason| (format!("{reason:?}"), scroll.held(reason) as f64))
                    .chain(gpui::ScrollPatchCause::ALL.into_iter().map(|cause| {
                        (format!("{:?}.{}", cause.reason(), cause.name()), scroll.held_cause(cause) as f64)
                    }))
                    .collect(),
            }
        },
    }
}

/// Wayland `wlr-layer-shell` surface options. Linux/Wayland only; ignored on
/// every other platform. When present on `WindowOptions`, the window is opened
/// as a compositor-anchored surface (a bar, dock, notification overlay or
/// wallpaper) with no native titlebar instead of a normal floating window.
/// `width` / `height` then only constrain the axis the surface is not
/// stretched along by its `anchor`.
#[derive(Debug, Clone, Default)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct LayerShellOptions {
    /// Compositor surface namespace, used for window rules. Cannot be changed
    /// after the surface is created. Defaults to the empty string.
    pub namespace: Option<String>,
    /// `"background"` | `"bottom"` | `"top"` | `"overlay"`. Defaults to `"top"`.
    pub layer: Option<String>,
    /// Screen edges to anchor to: any combination of `"top"`, `"bottom"`,
    /// `"left"`, `"right"`. Anchoring two opposite edges stretches the surface
    /// across that axis. Defaults to `["top", "left", "right"]` (a top bar).
    pub anchor: Option<Vec<String>>,
    /// Logical pixels to reserve along the anchored edge so other windows do
    /// not overlap the surface. `0` lets the compositor decide, a negative
    /// value asks it not to reserve any space.
    pub exclusive_zone: Option<f64>,
    /// Which edge the exclusive zone applies to when it cannot be inferred from
    /// a single-edge `anchor`. Same values as one `anchor` entry.
    pub exclusive_edge: Option<String>,
    /// Gap between the surface and its anchor edge(s), in CSS order:
    /// `[top, right, bottom, left]`. Must have exactly four entries or it is
    /// ignored.
    pub margin: Option<Vec<f64>>,
    /// `"none"` | `"on-demand"` | `"exclusive"`. Defaults to `"none"`: a bar or
    /// overlay that never takes keyboard focus.
    pub keyboard_interactivity: Option<String>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), napi(object))]
pub struct WindowOptions {
    pub title: Option<String>,
    /// The name used inside the macOS "Hide" and "Quit" menu items. Defaults to
    /// `title`. It does NOT set the title of the application menu itself: macOS
    /// takes that from the executable, and only a `.app` bundle changes it.
    pub app_name: Option<String>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// Where the window's top-left corner opens, in CSS px in the global space
    /// `getAllDisplays()` reports (origin at the primary display's top-left, y down).
    /// The display that contains the point, else the nearest, is the one the window
    /// opens on. Both `x` and `y` are needed; otherwise the window is centred, as in
    /// Electron. Ignored by `TestGpuixRenderer`.
    pub x: Option<f64>,
    /// See `x`.
    pub y: Option<f64>,
    pub min_width: Option<f64>,
    pub min_height: Option<f64>,
    pub resizable: Option<bool>,
    pub fullscreen: Option<bool>,
    /// Plain alpha transparency. Prefer `window_background` when you need blur.
    pub transparent: Option<bool>,
    /// Hide the native titlebar so the app can draw chrome under the traffic lights.
    pub titlebar_transparent: Option<bool>,
    /// `"opaque"` | `"transparent"` | `"blurred"`. `transparent: true` is the
    /// same as `"transparent"` when this is unset.
    pub window_background: Option<String>,
    /// `"system"` | `"light"` | `"dark"`. Defaults to `"system"`: follow the OS
    /// setting. Applies to the whole app on macOS and is ignored elsewhere.
    pub appearance: Option<String>,
    pub traffic_light_x: Option<f64>,
    pub traffic_light_y: Option<f64>,
    /// Give the window key focus when it opens. `false` opens it behind the
    /// active app, like `open -g`. Ignored on Linux.
    pub focus: Option<bool>,
    /// Show the window when it opens. `false` opens it hidden; call
    /// `activateWindow()` to reveal it. Ignored on Linux.
    pub show: Option<bool>,
    /// Application id: Wayland `app_id` / X11 `WM_CLASS`. Desktop environments
    /// use it to group windows and match window rules. Required in practice for
    /// a `layerShell` surface a compositor is meant to target by rule.
    pub app_id: Option<String>,
    /// Open the window as a Wayland `wlr-layer-shell` surface instead of a
    /// normal window. Linux/Wayland only; ignored elsewhere.
    pub layer_shell: Option<LayerShellOptions>,
    /// `"normal"` (default) | `"panel"`. A panel is a normal window that can be key without
    /// activating the app, for captures that need the key look while another app stays
    /// frontmost. macOS only; elsewhere it is a normal window. Anything else throws.
    #[cfg_attr(
        not(all(target_arch = "wasm32", target_os = "unknown")),
        napi(ts_type = "'normal' | 'panel'")
    )]
    pub kind: Option<String>,
}

impl WindowOptions {
    /// The window has no titlebar of its own, so the app marks what drags it (`appRegion`).
    pub(crate) fn frameless(&self) -> bool {
        self.titlebar_transparent.unwrap_or(false)
    }
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: Some("GPUIX".to_string()),
            app_name: None,
            width: Some(800.0),
            height: Some(600.0),
            x: None,
            y: None,
            min_width: None,
            min_height: None,
            resizable: Some(true),
            fullscreen: Some(false),
            transparent: Some(false),
            titlebar_transparent: Some(false),
            window_background: None,
            appearance: None,
            traffic_light_x: None,
            traffic_light_y: None,
            focus: Some(true),
            show: Some(true),
            app_id: None,
            layer_shell: None,
            kind: None,
        }
    }
}

#[cfg(target_os = "linux")]
fn layer_shell_anchor_bit(name: &str) -> gpui::layer_shell::Anchor {
    use gpui::layer_shell::Anchor;
    match name.trim().to_ascii_lowercase().as_str() {
        "top" => Anchor::TOP,
        "bottom" => Anchor::BOTTOM,
        "left" => Anchor::LEFT,
        "right" => Anchor::RIGHT,
        _ => Anchor::empty(),
    }
}

#[cfg(target_os = "linux")]
fn to_layer_shell_options(options: &LayerShellOptions) -> gpui::layer_shell::LayerShellOptions {
    use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer};

    let layer = match options.layer.as_deref() {
        Some("background") => Layer::Background,
        Some("bottom") => Layer::Bottom,
        Some("overlay") => Layer::Overlay,
        _ => Layer::Top,
    };
    let anchor = match options.anchor.as_deref() {
        Some(names) if !names.is_empty() => names.iter().fold(Anchor::empty(), |acc, name| {
            acc | layer_shell_anchor_bit(name)
        }),
        _ => Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
    };
    let keyboard_interactivity = match options.keyboard_interactivity.as_deref() {
        Some("on-demand") => KeyboardInteractivity::OnDemand,
        Some("exclusive") => KeyboardInteractivity::Exclusive,
        _ => KeyboardInteractivity::None,
    };
    let margin = options.margin.as_ref().and_then(|m| match m.as_slice() {
        [top, right, bottom, left] => Some((
            gpui::px(*top as f32),
            gpui::px(*right as f32),
            gpui::px(*bottom as f32),
            gpui::px(*left as f32),
        )),
        _ => None,
    });

    gpui::layer_shell::LayerShellOptions {
        namespace: options.namespace.clone().unwrap_or_default(),
        layer,
        anchor,
        exclusive_zone: options.exclusive_zone.map(|z| gpui::px(z as f32)),
        exclusive_edge: options
            .exclusive_edge
            .as_deref()
            .map(layer_shell_anchor_bit),
        margin,
        keyboard_interactivity,
    }
}

/// `Ok(None)` is `"system"`: no override, GPUI tracks the OS setting.
pub(crate) fn parse_window_appearance(
    value: &str,
) -> std::result::Result<Option<gpui::WindowAppearance>, String> {
    match value {
        "system" => Ok(None),
        "light" => Ok(Some(gpui::WindowAppearance::Light)),
        "dark" => Ok(Some(gpui::WindowAppearance::Dark)),
        other => Err(format!(
            "Invalid appearance {other:?}: expected \"system\", \"light\" or \"dark\""
        )),
    }
}

/// The vibrant variants are the same light/dark choice with a translucent
/// material, which JS has no use for.
pub(crate) fn color_scheme_of(appearance: gpui::WindowAppearance) -> crate::color::Scheme {
    match appearance {
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => {
            crate::color::Scheme::Light
        }
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => {
            crate::color::Scheme::Dark
        }
    }
}

pub(crate) fn appearance_name(appearance: gpui::WindowAppearance) -> &'static str {
    match appearance {
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => "light",
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => "dark",
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn appearance_override(
    options: &WindowOptions,
) -> std::result::Result<Option<gpui::WindowAppearance>, String> {
    match options.appearance.as_deref() {
        Some(value) => parse_window_appearance(value),
        None => Ok(None),
    }
}

/// `centred` gives the size, and the origin when `x` and `y` are not both set. With both set the
/// window opens on the display that contains the point (else the nearest), at the point's offset
/// from that display's top-left, which is what GPUI reads `window_bounds.origin` as when
/// `display_id` is set. With no displays to place it on (`displays` empty) the origin is the point.
/// `kind` is `window_kind::window_kind(options)`, which the renderer's constructor has already
/// checked.
pub(crate) fn to_gpui_window_options(
    options: &WindowOptions,
    kind: gpui::WindowKind,
    centred: gpui::Bounds<gpui::Pixels>,
    displays: &[crate::screen::Display],
) -> gpui::WindowOptions {
    let title = options.title.clone().unwrap_or_else(|| "GPUIX".to_string());
    let titlebar_transparent = options.frameless();
    let traffic_light_position = match (options.traffic_light_x, options.traffic_light_y) {
        (Some(x), Some(y)) => Some(gpui::point(gpui::px(x as f32), gpui::px(y as f32))),
        _ => None,
    };
    let window_background = match options.window_background.as_deref() {
        Some("transparent") => gpui::WindowBackgroundAppearance::Transparent,
        Some("blurred") => gpui::WindowBackgroundAppearance::Blurred,
        Some("opaque") => gpui::WindowBackgroundAppearance::Opaque,
        _ if options.transparent.unwrap_or(false) => gpui::WindowBackgroundAppearance::Transparent,
        _ => gpui::WindowBackgroundAppearance::Opaque,
    };
    let window_min_size = match (options.min_width, options.min_height) {
        (Some(width), Some(height)) => {
            Some(gpui::size(gpui::px(width as f32), gpui::px(height as f32)))
        }
        _ => None,
    };
    let (bounds, display_id) = match (options.x, options.y) {
        (Some(x), Some(y)) => match crate::screen::display_for_point(displays, x, y) {
            Some(display) => (
                gpui::Bounds {
                    origin: gpui::point(
                        gpui::px((x - display.bounds.x) as f32),
                        gpui::px((y - display.bounds.y) as f32),
                    ),
                    size: centred.size,
                },
                Some(gpui::DisplayId::new(u64::from(display.id))),
            ),
            None => (
                gpui::Bounds {
                    origin: gpui::point(gpui::px(x as f32), gpui::px(y as f32)),
                    size: centred.size,
                },
                None,
            ),
        },
        _ => (centred, None),
    };
    let window_bounds = if options.fullscreen.unwrap_or(false) {
        gpui::WindowBounds::Fullscreen(bounds)
    } else {
        gpui::WindowBounds::Windowed(bounds)
    };
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut gpui_options = gpui::WindowOptions {
        window_bounds: Some(window_bounds),
        display_id,
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: titlebar_transparent,
            traffic_light_position,
        }),
        // AppKit would otherwise drag the window from the top strip itself and hold back clicks
        // there to tell a double click apart, and Electron only drags `appRegion` boxes.
        app_owns_titlebar_drag: titlebar_transparent,
        is_resizable: options.resizable.unwrap_or(true),
        window_background,
        window_min_size,
        kind,
        // A visible window that is not key animates at the display rate. A hidden one gets no
        // frames because its display link is stopped.
        inactive_frame_interval: None,
        focus: options.focus.unwrap_or(true),
        show: options.show.unwrap_or(true),
        app_id: options.app_id.clone(),
        ..Default::default()
    };

    // A layer-shell surface has no titlebar and is placed by the compositor
    // from its anchor, not by `window_bounds.origin`. The `WindowKind` variant
    // only exists on a Wayland-enabled Linux gpui build.
    #[cfg(target_os = "linux")]
    if let Some(layer_shell) = &options.layer_shell {
        gpui_options.titlebar = None;
        gpui_options.kind = gpui::WindowKind::LayerShell(to_layer_shell_options(layer_shell));
    }

    gpui_options
}

#[cfg(test)]
mod highlight_cache_tests {
    use super::*;

    fn tree_with_text() -> RetainedTree {
        let mut tree = RetainedTree::new();
        tree.create_element(1, "div".to_string());
        tree.create_element(2, "#text".to_string());
        tree.append_child(1, 2);
        tree.set_text(2, "a fox and a fox".to_string());
        tree
    }

    fn query(text: &str) -> serde_json::Value {
        serde_json::json!({ "query": text })
    }

    fn declare(tree: &mut RetainedTree, value: &serde_json::Value) {
        tree.set_custom_prop(1, "highlight".to_string(), value.clone());
    }

    /// The whole reason `search_revision` exists. `highlight` is a custom prop,
    /// so keying the group list on `subtree_revision` means every keystroke
    /// re-walks and re-folds the subtree. The pointer comparison is the proof;
    /// a timing budget over a realistic app is far too coarse to catch it.
    #[test]
    fn a_query_change_reuses_the_group_list() {
        let theme = Theme::dark();
        let mut tree = tree_with_text();
        let mut cache = HashMap::new();

        declare(&mut tree, &query("f"));
        resolve_highlight(&mut cache, &tree, 1, &query("f"), &theme, false).expect("resolves");
        let first = Arc::as_ptr(&cache[&1].groups);

        declare(&mut tree, &query("fo"));
        resolve_highlight(&mut cache, &tree, 1, &query("fo"), &theme, false).expect("resolves");
        assert_eq!(
            Arc::as_ptr(&cache[&1].groups),
            first,
            "a query change must not rebuild the group list"
        );
    }

    /// Moving a find cursor changes no text and no matcher, so it must re-use
    /// the located matches. Colours and ordinals are decided at paint.
    #[test]
    fn a_cursor_move_reuses_the_located_matches() {
        let theme = Theme::dark();
        let mut tree = tree_with_text();
        let mut cache = HashMap::new();
        let spec = |active: u64| serde_json::json!({ "query": "fox", "activeIndex": active });

        declare(&mut tree, &spec(0));
        resolve_highlight(&mut cache, &tree, 1, &spec(0), &theme, true).expect("resolves");
        let matches = Arc::as_ptr(&cache[&1].context.matches);

        declare(&mut tree, &spec(1));
        let (context, changed) =
            resolve_highlight(&mut cache, &tree, 1, &spec(1), &theme, true).expect("resolves");
        assert_eq!(Arc::as_ptr(&context.matches), matches, "no rescan");
        assert_eq!(changed, None, "a cursor move is not a new result");
        assert_eq!(
            context.set.specs[0].active_index,
            Some(1),
            "spec still swapped"
        );
    }

    /// Editing the text must invalidate, or the wash paints over stale offsets.
    #[test]
    fn a_text_change_rebuilds_the_group_list() {
        let theme = Theme::dark();
        let mut tree = tree_with_text();
        let mut cache = HashMap::new();

        declare(&mut tree, &query("fox"));
        resolve_highlight(&mut cache, &tree, 1, &query("fox"), &theme, true).expect("resolves");
        let first = Arc::as_ptr(&cache[&1].groups);

        tree.set_text(2, "one fox only".to_string());
        let (_, changed) =
            resolve_highlight(&mut cache, &tree, 1, &query("fox"), &theme, true).expect("resolves");
        assert_ne!(Arc::as_ptr(&cache[&1].groups), first);
        assert_eq!(changed, Some(1), "two matches became one");
    }

    /// A review caught this: `reported` used to be written even with no
    /// listener, so mounting without `onHighlight` and adding it later reported
    /// nothing, forever.
    #[test]
    fn adding_the_listener_later_still_reports() {
        let theme = Theme::dark();
        let mut tree = tree_with_text();
        let mut cache = HashMap::new();

        declare(&mut tree, &query("fox"));
        let (_, changed) = resolve_highlight(&mut cache, &tree, 1, &query("fox"), &theme, false)
            .expect("resolves");
        assert_eq!(changed, None, "nothing to report without a listener");

        let (_, changed) =
            resolve_highlight(&mut cache, &tree, 1, &query("fox"), &theme, true).expect("resolves");
        assert_eq!(changed, Some(2), "the listener gets the current count");

        let (_, changed) =
            resolve_highlight(&mut cache, &tree, 1, &query("fox"), &theme, true).expect("resolves");
        assert_eq!(changed, None, "and only once");
    }
}

/// The `applyBatch` protocol. This is the surface JS talks to, so every rule it
/// relies on is asserted here against real wire bytes (written from JSON tuples
/// by `batch::test_json`) rather than through a hand-built `Vec<BatchOp>`. What the
/// decoder refuses is tested in `batch::wire`.
#[cfg(test)]
mod batch_tests {
    use super::*;

    fn apply(tree: &mut RetainedTree, json: &str) -> BatchResult<Vec<f64>> {
        crate::batch::test_json::apply(tree, json)
    }

    /// Everything a mutation can reach, so an unwanted partial apply shows up
    /// as a diff instead of hiding in a field the test forgot to read.
    fn describe(tree: &RetainedTree) -> String {
        let mut ids: Vec<_> = tree.elements.keys().copied().collect();
        ids.sort_unstable();
        let mut out = format!("root={:?}\n", tree.root_id);
        for id in ids {
            let element = &tree.elements[&id];
            let mut events: Vec<_> = element.events().iter().cloned().collect();
            events.sort();
            let mut props: Vec<_> = element.custom_props().iter().collect();
            props.sort_by(|(a, _), (b, _)| a.cmp(b));
            out += &format!(
                "{id} type={} text={:?} style={:?} children={:?} parent={:?} events={events:?} props={props:?} rev={}/{}\n",
                element.element_type,
                element.content,
                element.style.as_deref(),
                element.children,
                element.parent,
                element.subtree_revision,
                element.search_revision,
            );
        }
        out
    }

    /// Whether the batch left something a frame would draw differently. The
    /// window is only woken for these, so a wrong `false` is a stale screen and
    /// a wrong `true` is a wasted frame.
    fn dirty_after(tree: &mut RetainedTree, json: &str) -> Dirty {
        apply(tree, json).expect("valid batch");
        tree.take_dirty()
    }

    const MOUNT: &str = r##"[
        ["createElement",1,"div"],["createElement",2,"#text"],["createElement",3,"div"],
        ["appendChild",1,2],["appendChild",1,3],["setRoot",1],
        ["setStyle",1,{"width":100,"backgroundColor":"#112233"}],
        ["setStyle",3,{"height":10}],
        ["setText",2,"hello"],
        ["setEventListener",3,"click",true],
        ["setCustomProp",3,"aria-label","row"],
        ["setCustomProp",3,"testId","row"],
        ["setCustomProp",3,"autoFocus",true]
    ]"##;

    #[test]
    fn giving_an_element_autofocus_is_requested_once_per_batch() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        assert!(tree.take_auto_focus_request());
        assert!(!tree.take_auto_focus_request());

        // A re-render resends the prop; only a prop that turns on is a request.
        apply(&mut tree, r#"[["setCustomProp",3,"autoFocus",true]]"#).expect("valid batch");
        assert!(!tree.take_auto_focus_request());
        apply(&mut tree, r#"[["setCustomProp",3,"autoFocus",false]]"#).expect("valid batch");
        assert!(!tree.take_auto_focus_request());
        apply(&mut tree, r#"[["setCustomProp",3,"autoFocus",true]]"#).expect("valid batch");
        assert!(tree.take_auto_focus_request());
    }

    #[test]
    fn mounting_marks_the_tree_dirty() {
        let mut tree = RetainedTree::new();
        assert_eq!(dirty_after(&mut tree, MOUNT), Dirty::Layout);
    }

    #[test]
    fn resending_everything_unchanged_is_not_dirty() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        tree.take_dirty();

        // The same ops again, with the style keys reordered: interning keys on
        // raw bytes, so this reaches `set_style` as a different `Arc`.
        let resend = r##"[
            ["setRoot",1],
            ["setStyle",1,{"backgroundColor":"#112233","width":100}],
            ["setStyle",3,{"height":10}],
            ["setText",2,"hello"],
            ["setEventListener",3,"click",true],
            ["setCustomProp",3,"aria-label","row"],
            ["setCustomProp",3,"testId","row"],
            ["setCustomProp",3,"autoFocus",true],
            ["setKeyboardFocusDim",true],
            ["setCustomProp",3,"missing",null]
        ]"##;
        assert_eq!(dirty_after(&mut tree, resend), Dirty::Clean);
    }

    #[test]
    fn each_kind_of_change_is_dirty() {
        let changes = [
            r#"[["setStyle",3,{"height":11}]]"#,
            r#"[["setText",2,"changed"]]"#,
            r#"[["setEventListener",3,"click",false]]"#,
            r#"[["setEventListener",3,"mouseDown",true]]"#,
            r#"[["setCustomProp",3,"aria-label","other"]]"#,
            r#"[["setCustomProp",3,"aria-label",null]]"#,
            r#"[["setCustomProp",3,"testId","other"]]"#,
            r#"[["setCustomProp",3,"autoFocus",false]]"#,
            r#"[["setKeyboardFocusDim",false]]"#,
            r#"[["createElement",4,"div"]]"#,
            r#"[["destroyElement",3]]"#,
            r#"[["insertBefore",1,3,2]]"#,
            r#"[["setRoot",3]]"#,
        ];
        for change in changes {
            let mut tree = RetainedTree::new();
            apply(&mut tree, MOUNT).expect("valid batch");
            tree.take_dirty();
            assert_eq!(dirty_after(&mut tree, change), Dirty::Layout, "{change} must lay out");
        }
    }

    const PAINT_ONLY: [(&str, &str, &str); 12] = [
        ("opacity", "0.5", "0.6"),
        ("boxShadow", r##""0 0 4px #000000""##, r##""0 0 8px #000000""##),
        ("color", r##""#111111""##, r##""#222222""##),
        ("backgroundColor", r##""#111111""##, r##""#222222""##),
        ("borderColor", r##""#111111""##, r##""#111111 #222222""##),
        ("borderTopColor", r##""#111111""##, r##""#222222""##),
        ("borderLeftColor", r##""#111111""##, r##""#222222""##),
        ("outlineColor", r##""#111111""##, r##""#222222""##),
        ("textDecorationColor", r##""#111111""##, r##""#222222""##),
        ("scrollbarColor", r##""#111111 #333333""##, r##""#222222 #333333""##),
        ("selectionColor", r##""#111111""##, r##""#222222""##),
        ("borderBottomColor", r##""#111111""##, r##""#222222""##),
    ];

    #[test]
    fn a_change_of_keys_that_only_paint_is_dirty_for_paint_alone() {
        for (key, before, after) in PAINT_ONLY {
            let mut tree = RetainedTree::new();
            apply(&mut tree, MOUNT).expect("valid batch");
            apply(&mut tree, &format!(r#"[["setStyle",3,{{"height":10,"{key}":{before}}}]]"#)).expect("valid batch");
            tree.take_dirty();
            assert_eq!(
                dirty_after(&mut tree, &format!(r#"[["setStyle",3,{{"height":10,"{key}":{after}}}]]"#)),
                Dirty::Paint,
                "{key} changed"
            );
            assert_eq!(
                dirty_after(&mut tree, r#"[["setStyle",3,{"height":10}]]"#),
                Dirty::Paint,
                "{key} removed"
            );
            assert_eq!(
                dirty_after(&mut tree, &format!(r#"[["setStyle",3,{{"height":10,"{key}":{after}}}]]"#)),
                Dirty::Paint,
                "{key} added"
            );
        }
    }

    #[test]
    fn a_restyle_that_a_patch_follows_is_patchable_and_the_others_are_dirty_for_paint() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        tree.set_commit_patching(true);
        let row = |style: &str| format!(r##"[["setStyle",3,{style}]]"##);
        // The mailbox row: the selected one has a background and a hover background of its own.
        let unselected = r##"{"height":10,"hover":{"backgroundColor":"#F4F4F5"}}"##;
        let selected = r##"{"height":10,"backgroundColor":"#DBEAFE","hover":{"backgroundColor":"#DBEAFE"}}"##;
        dirty_after(&mut tree, &row(unselected));
        tree.take_restyles();
        assert_eq!(dirty_after(&mut tree, &row(selected)), Dirty::PaintPatchable, "a state style that paints is a paint change");
        assert_eq!(tree.pending_restyles(), [3]);
        assert_eq!(dirty_after(&mut tree, &row(unselected)), Dirty::PaintPatchable);
        let barrier = tree.patch_barrier();
        // A refinement taken away is a layout change: no restyle a root repaints, and the element is noted for the anchor
        // that may hold it (`pending_structure`), where the barrier is for a change no element is named for.
        tree.take_structure();
        dirty_after(&mut tree, &row(r##"{"height":10}"##));
        assert_eq!(tree.patch_barrier(), barrier);
        assert_eq!(tree.pending_structure(), [3]);
        // A background that appears where the element keeps no quad adds an operation: paint, not patchable.
        assert_eq!(dirty_after(&mut tree, &row(r##"{"height":10,"backgroundColor":"#112233"}"##)), Dirty::Paint);
        // A colour that a transition of colours runs on is a change a patch follows: it starts the run and builds it again.
        dirty_after(&mut tree, &row(r##"{"height":10,"backgroundColor":"#112233","transition":"background-color 1s"}"##));
        assert_eq!(
            dirty_after(&mut tree, &row(r##"{"height":10,"backgroundColor":"#223344","transition":"background-color 1s"}"##)),
            Dirty::PaintPatchable
        );
        // So is a colour under a list that names more than colours: it starts a transition of the colour only.
        dirty_after(&mut tree, &row(r##"{"height":10,"backgroundColor":"#112233","transition":"all 1s"}"##));
        assert_eq!(
            dirty_after(&mut tree, &row(r##"{"height":10,"backgroundColor":"#223344","transition":"all 1s"}"##)),
            Dirty::PaintPatchable
        );
        // An opacity that crosses 1, an opacity that a list names, and a group are not.
        for (before, after) in [
            (r##"{"height":10,"backgroundColor":"#112233"}"##, r##"{"height":10,"backgroundColor":"#112233","opacity":0.5}"##),
            (
                r##"{"height":10,"opacity":0.5,"transition":"all 1s"}"##,
                r##"{"height":10,"opacity":0.8,"transition":"all 1s"}"##,
            ),
            (
                r##"{"height":10,"backgroundColor":"#112233","group":true}"##,
                r##"{"height":10,"backgroundColor":"#223344","group":true}"##,
            ),
        ] {
            dirty_after(&mut tree, &row(before));
            assert_eq!(dirty_after(&mut tree, &row(after)), Dirty::Paint, "{after}");
        }
        // Anything that moves a box is layout whatever else changed with it, and a batch takes the greatest.
        let both = r##"[["setStyle",3,{"height":10,"backgroundColor":"#111111"}],["setStyle",1,{"width":101,"backgroundColor":"#112233"}]]"##;
        dirty_after(&mut tree, &row(unselected));
        assert_eq!(dirty_after(&mut tree, both), Dirty::Layout);
        dirty_after(&mut tree, &row(unselected));
        let mixed = r##"[["setStyle",3,{"height":10,"backgroundColor":"#111111","hover":{"backgroundColor":"#111111"}}],["setStyle",1,{"width":101,"backgroundColor":"#112233","opacity":0.4}]]"##;
        assert_eq!(dirty_after(&mut tree, mixed), Dirty::Paint, "one that is not patchable makes the batch not");
    }

    #[test]
    fn a_change_the_anchors_of_the_frame_can_hold_is_layout_patchable_and_a_change_no_element_is_named_for_is_not() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        tree.set_commit_patching(true);
        tree.take_dirty();
        // No frame has made an anchor: a tick has nothing to say whether anchors hold the change.
        assert_eq!(dirty_after(&mut tree, r#"[["setText",2,"words"]]"#), Dirty::Layout);
        tree.take_structure();
        tree.set_anchors([3].into_iter().collect(), tree.revision());
        // A text, a created and attached element and a removed one are attributed to the element they change.
        assert_eq!(dirty_after(&mut tree, r#"[["setText",2,"more"]]"#), Dirty::LayoutPatchable);
        assert_eq!(tree.pending_structure(), [2]);
        assert_eq!(tree.anchor_holding(2), None, "the text is beside the anchor 3, not in it");
        tree.take_structure();
        let created = r#"[["createElement",4,"div"],["setStyle",4,{"height":3}],["appendChild",3,4]]"#;
        assert_eq!(dirty_after(&mut tree, created), Dirty::LayoutPatchable);
        assert_eq!(tree.anchor_holding(4), Some(3));
        let removed = r#"[["detachChild",4],["destroyElement",4]]"#;
        assert_eq!(dirty_after(&mut tree, removed), Dirty::LayoutPatchable);
        // `testId` and `autoFocus` change nothing a frame draws.
        tree.take_structure();
        assert_eq!(dirty_after(&mut tree, r#"[["setCustomProp",3,"testId","other"]]"#), Dirty::Layout);
        // What no element is named for moves the barrier, and the batch is not patchable.
        assert_eq!(dirty_after(&mut tree, r#"[["setRoot",3]]"#), Dirty::Layout);
        assert!(tree.patch_barrier() > 0);
        // A batch that mixes a paint-only change with one that moves boxes moves boxes.
        assert_eq!(Dirty::LayoutPatchable.merge(Dirty::Paint), Dirty::Layout);
        assert_eq!(Dirty::LayoutPatchable.merge(Dirty::PaintPatchable), Dirty::LayoutPatchable);
    }

    #[test]
    fn destroying_an_element_a_batch_detached_leaves_the_frame_as_it_was() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        tree.set_commit_patching(true);
        tree.take_dirty();
        tree.set_anchors([3].into_iter().collect(), tree.revision());
        let created = r#"[["createElement",4,"div"],["setStyle",4,{"height":3}],["appendChild",3,4]]"#;
        assert_eq!(dirty_after(&mut tree, created), Dirty::LayoutPatchable);
        assert_eq!(dirty_after(&mut tree, r#"[["detachChild",4]]"#), Dirty::LayoutPatchable);
        // The cleanup of a framework destroys what the handler's batch detached, in a batch of its own.
        assert_eq!(dirty_after(&mut tree, r#"[["destroyElement",4]]"#), Dirty::Clean);
        // One that was in the tree when it was destroyed changed the frame.
        let placed = r#"[["createElement",5,"div"],["appendChild",3,5]]"#;
        assert_eq!(dirty_after(&mut tree, placed), Dirty::LayoutPatchable);
        assert_eq!(dirty_after(&mut tree, r#"[["destroyElement",5]]"#), Dirty::LayoutPatchable);
    }

    #[test]
    fn a_style_change_that_is_not_only_paint_is_dirty_for_layout() {
        let changes = [
            r#"{"height":11}"#,
            r#"{"height":10,"width":5}"#,
            r#"{"height":10,"padding":2}"#,
            r#"{"height":10,"display":"none"}"#,
            r#"{"height":10,"fontSize":20}"#,
            r#"{"height":10,"borderWidth":2}"#,
            r#"{"height":10,"border":"1px solid red"}"#,
            r#"{"height":10,"outline":"2px solid red"}"#,
            r#"{"height":10,"outlineWidth":2}"#,
            r#"{"height":10,"transition":"opacity 1s"}"#,
            r#"{"height":10,"borderRadius":4}"#,
            r#"{"height":10,"position":"absolute"}"#,
            r##"{"height":10,"hover":{"backgroundColor":"#222222"}}"##,
            r##"{"height":10,"backgroundColor":"#222222","width":5}"##,
        ];
        for change in changes {
            let mut tree = RetainedTree::new();
            apply(&mut tree, MOUNT).expect("valid batch");
            tree.take_dirty();
            assert_eq!(
                dirty_after(&mut tree, &format!(r#"[["setStyle",3,{change}]]"#)),
                Dirty::Layout,
                "{change}"
            );
        }
    }

    #[test]
    fn a_custom_property_alone_is_paint_until_a_container_rule_could_read_it() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        tree.take_dirty();
        assert_eq!(dirty_after(&mut tree, r##"[["setStyle",3,{"height":10,"--tone":"#222222"}]]"##), Dirty::Paint, "added");
        assert_eq!(dirty_after(&mut tree, r##"[["setStyle",3,{"height":10,"--tone":"#333333"}]]"##), Dirty::Paint, "changed");
        assert_eq!(dirty_after(&mut tree, r##"[["setStyle",3,{"height":10}]]"##), Dirty::Paint, "removed");
        assert_eq!(
            dirty_after(&mut tree, r##"[["setStyle",3,{"height":10,"--tone":"#333333","width":5}]]"##),
            Dirty::Layout,
            "beside a layout key"
        );
        apply(
            &mut tree,
            r##"[["createElement",4,"div"],["appendChild",1,4],
                ["setStyle",4,{"@container":{"style(--tone: #222222)":{"width":300}}}]]"##,
        )
        .expect("valid batch");
        tree.take_dirty();
        assert_eq!(
            dirty_after(&mut tree, r##"[["setStyle",3,{"height":10,"--tone":"#222222"}]]"##),
            Dirty::Layout,
            "a style() query somewhere in the tree"
        );
    }

    #[test]
    fn a_paint_only_style_change_beside_any_other_change_is_dirty_for_layout() {
        let beside = [
            r#"["setText",2,"changed"]"#,
            r#"["setCustomProp",3,"aria-label","other"]"#,
            r#"["setEventListener",3,"click",false]"#,
            r#"["createElement",4,"div"]"#,
            r##"["setStyle",1,{"width":101,"backgroundColor":"#112233"}]"##,
        ];
        for other in beside {
            for order in 0..2 {
                let mut tree = RetainedTree::new();
                apply(&mut tree, MOUNT).expect("valid batch");
                tree.take_dirty();
                let paint = r##"["setStyle",3,{"height":10,"backgroundColor":"#445566"}]"##;
                let batch = if order == 0 { format!("[{paint},{other}]") } else { format!("[{other},{paint}]") };
                assert_eq!(dirty_after(&mut tree, &batch), Dirty::Layout, "{batch}");
            }
        }
    }

    #[test]
    fn a_universal_layer_of_colours_is_dirty_for_paint_alone() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        apply(&mut tree, r##"[["setUniversalStyle",{"color":"#111111"}]]"##).expect("valid batch");
        tree.take_dirty();
        assert_eq!(
            dirty_after(&mut tree, r##"[["setUniversalStyle",{"color":"#222222"}]]"##),
            Dirty::Paint
        );
        assert_eq!(
            dirty_after(&mut tree, r##"[["setUniversalStyle",{"color":"#222222","fontSize":20}]]"##),
            Dirty::Layout
        );
    }

    #[test]
    fn a_rejected_batch_does_not_leave_the_tree_dirty() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, MOUNT).expect("valid batch");
        tree.take_dirty();

        apply(&mut tree, r#"[["setText",2,"changed"],["setStyle",2,123]]"#)
            .expect_err("malformed style");

        assert_eq!(tree.take_dirty(), Dirty::Clean);
    }

    /// The regression test for batch atomicity. `intern_style_payload` used to
    /// run inside the apply loop, so this batch created the element, set its
    /// text, and only then threw — leaving JS to retry against a tree that had
    /// already moved.
    #[test]
    fn a_malformed_style_applies_nothing_at_all() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, r#"[["createElement",1,"div"],["setRoot",1]]"#).expect("valid batch");
        let before = describe(&tree);
        let styles_before = tree.styles.len();

        let error = apply(
            &mut tree,
            r#"[["createElement",2,"div"],["setText",2,"changed"],["setStyle",2,123]]"#,
        )
        .expect_err("a malformed style must reject the batch");

        assert_eq!(describe(&tree), before, "the tree must be untouched");
        assert_eq!(
            tree.styles.len(),
            styles_before,
            "the failed batch must not leave styles interned"
        );
        assert!(error.contains("setStyle"), "{error}");
    }

    /// A style that fails halfway through a long batch is unfindable without
    /// its index; serde reports a byte offset, which names nothing.
    #[test]
    fn a_style_error_names_its_op_index() {
        let mut tree = RetainedTree::new();
        let error = apply(
            &mut tree,
            r#"[["createElement",1,"div"],["setStyle",1,{"color":"red"}],["setStyle",1,5]]"#,
        )
        .expect_err("a style that is not an object rejects the batch");
        assert!(
            error.starts_with("Batch op 2 setStyle parse error:"),
            "{error}"
        );
    }

    /// `null` is not "no style". Treating it as `{}` would silently clear every
    /// declared property instead of telling JS it sent something wrong.
    #[test]
    fn a_null_style_is_an_error() {
        let mut tree = RetainedTree::new();
        let error = apply(
            &mut tree,
            r#"[["createElement",1,"div"],["setStyle",1,null]]"#,
        )
        .expect_err("null is not a style");
        assert!(
            error.contains("Batch op 1 setStyle parse error:"),
            "{error}"
        );
        assert!(tree.elements.is_empty(), "and the batch stays atomic");
    }

    /// Interning keys on raw bytes, so re-ordered keys are two `Arc`s. They are
    /// still the same style, and a repaint per key order would be a real cost
    /// on any app that builds style objects conditionally. A shorthand and a
    /// longhand it covers are the exception: the later one wins, so the order is
    /// part of the style.
    #[test]
    fn a_reordered_style_does_not_repaint() {
        let mut tree = RetainedTree::new();
        apply(
            &mut tree,
            r#"[["createElement",1,"div"],["setStyle",1,{"color":"red","left":10}]]"#,
        )
        .expect("valid batch");
        let revision = tree.elements[&1].subtree_revision;

        apply(&mut tree, r#"[["setStyle",1,{"left":10,"color":"red"}]]"#).expect("valid batch");
        assert_eq!(
            tree.elements[&1].subtree_revision, revision,
            "the same style in another key order is not a change"
        );
    }

    #[test]
    fn reordering_a_shorthand_and_a_longhand_it_covers_repaints() {
        let mut tree = RetainedTree::new();
        apply(
            &mut tree,
            r#"[["createElement",1,"div"],["setStyle",1,{"padding":8,"paddingLeft":4}]]"#,
        )
        .expect("valid batch");
        let revision = tree.elements[&1].subtree_revision;

        apply(&mut tree, r#"[["setStyle",1,{"paddingLeft":4,"padding":8}]]"#).expect("valid batch");
        assert_ne!(
            tree.elements[&1].subtree_revision, revision,
            "the later of a shorthand and a longhand wins, so another order is another style"
        );
    }

    /// Three ways an interned style loses its last element reference.
    #[test]
    fn a_style_is_released_when_nothing_references_it() {
        let mut tree = RetainedTree::new();
        apply(&mut tree, r#"[["createElement",1,"div"]]"#).expect("valid batch");

        // Set on an id that does not exist: nothing keeps the style alive.
        apply(&mut tree, r#"[["setStyle",99,{"color":"red"}]]"#).expect("missing ids are ignored");
        tree.styles.sweep();
        assert_eq!(tree.styles.len(), 0, "a style nobody took must be released");

        apply(&mut tree, r#"[["setStyle",1,{"color":"red"}]]"#).expect("valid batch");
        tree.styles.sweep();
        assert_eq!(tree.styles.len(), 1);

        // Replaced.
        apply(&mut tree, r#"[["setStyle",1,{"color":"blue"}]]"#).expect("valid batch");
        tree.styles.sweep();
        assert_eq!(tree.styles.len(), 1, "the replaced style must be released");

        // Destroyed.
        apply(&mut tree, r#"[["destroyElement",1]]"#).expect("valid batch");
        tree.styles.sweep();
        assert_eq!(tree.styles.len(), 0);
    }
}

#[cfg(test)]
mod path_prompt_options_tests {
    use super::*;

    #[test]
    fn defaults_to_one_file_and_maps_directory_prompts() {
        let defaults = PathPromptOptions::to_gpui(None).expect("default prompt");
        assert!(defaults.files);
        assert!(!defaults.directories);
        assert!(!defaults.multiple);
        assert!(defaults.prompt.is_none());
        assert!(defaults.filters.is_empty());

        let directories = PathPromptOptions::to_gpui(Some(PathPromptOptions {
            directories: Some(true),
            multiple: Some(true),
            prompt: Some("Choose folder".to_string()),
            ..PathPromptOptions::default()
        }))
        .expect("directory prompt");
        assert!(!directories.files);
        assert!(directories.directories);
        assert!(directories.multiple);
        assert_eq!(directories.prompt.as_deref(), Some("Choose folder"));
    }

    #[test]
    fn accept_becomes_filters_and_a_typo_is_an_error() {
        let options = PathPromptOptions::to_gpui(Some(PathPromptOptions {
            accept: Some(".png,image/*".to_string()),
            ..PathPromptOptions::default()
        }))
        .expect("accept prompt");
        assert_eq!(
            options.filters,
            vec![
                gpui::PathPromptFilter::Extension("png".into()),
                gpui::PathPromptFilter::MimeType("image/*".into())
            ]
        );

        let error = PathPromptOptions::to_gpui(Some(PathPromptOptions {
            accept: Some("png".to_string()),
            ..PathPromptOptions::default()
        }))
        .expect_err("a bare word is not an accept token");
        assert!(error.reason.contains("Invalid accept token"));
    }

    #[test]
    fn rejects_a_prompt_that_selects_nothing() {
        let error = PathPromptOptions::to_gpui(Some(PathPromptOptions {
            files: Some(false),
            directories: Some(false),
            ..PathPromptOptions::default()
        }))
        .expect_err("an empty path prompt must fail");
        assert!(error.reason.contains("requires files or directories"));
    }

    #[test]
    fn mixed_selection_matches_platform_support() {
        let result = PathPromptOptions::to_gpui(Some(PathPromptOptions {
            files: Some(true),
            directories: Some(true),
            ..PathPromptOptions::default()
        }));
        if cfg!(target_os = "macos") {
            assert!(result.is_ok());
        } else {
            assert!(result
                .expect_err("mixed selection must fail")
                .reason
                .contains("only supported on macOS"));
        }
    }

    #[test]
    fn an_empty_platform_selection_is_cancellation() {
        assert_eq!(path_prompt_result(Ok(Some(Vec::new()))).unwrap(), None);
    }
}

#[cfg(test)]
mod window_options_tests {
    use super::*;

    fn mapped(options: WindowOptions) -> gpui::WindowOptions {
        mapped_on(options, &[])
    }

    fn mapped_on(
        options: WindowOptions,
        displays: &[crate::screen::Display],
    ) -> gpui::WindowOptions {
        let bounds = gpui::Bounds {
            origin: gpui::point(gpui::px(0.0), gpui::px(0.0)),
            size: gpui::size(gpui::px(800.0), gpui::px(600.0)),
        };
        let kind = crate::window_kind::window_kind(&options).expect("a valid kind");
        to_gpui_window_options(&options, kind, bounds, displays)
    }

    #[test]
    fn the_kind_option_is_the_gpui_window_kind() {
        let kind = |value: Option<&str>| {
            mapped(WindowOptions {
                kind: value.map(str::to_string),
                ..WindowOptions::default()
            })
            .kind
        };
        assert_eq!(kind(None), gpui::WindowKind::Normal);
        assert_eq!(kind(Some("normal")), gpui::WindowKind::Normal);
        assert_eq!(kind(Some("panel")), gpui::WindowKind::Panel);
    }

    #[test]
    fn a_panel_keeps_the_titlebar_and_sizing_options_of_a_normal_window() {
        let options = |kind: Option<&str>| WindowOptions {
            kind: kind.map(str::to_string),
            title: Some("T".to_string()),
            resizable: Some(false),
            titlebar_transparent: Some(true),
            window_background: Some("blurred".to_string()),
            ..WindowOptions::default()
        };
        let normal = mapped(options(None));
        let panel = mapped(options(Some("panel")));
        assert_eq!(panel.is_resizable, normal.is_resizable);
        assert_eq!(panel.is_minimizable, normal.is_minimizable);
        assert_eq!(panel.window_background, normal.window_background);
        assert_eq!(
            panel.titlebar.as_ref().map(|titlebar| titlebar.appears_transparent),
            normal.titlebar.as_ref().map(|titlebar| titlebar.appears_transparent)
        );
        assert_eq!(panel.app_owns_titlebar_drag, normal.app_owns_titlebar_drag);
        assert_eq!(panel.focus, normal.focus);
    }

    #[test]
    fn defaults_open_a_focused_visible_window() {
        let gpui_options = mapped(WindowOptions::default());
        assert!(gpui_options.focus);
        assert!(gpui_options.show);
    }

    #[test]
    fn an_unfocused_window_is_not_throttled() {
        assert_eq!(
            mapped(WindowOptions::default()).inactive_frame_interval,
            None
        );
    }

    #[test]
    fn unset_focus_and_show_still_default_to_true() {
        let gpui_options = mapped(WindowOptions {
            focus: None,
            show: None,
            ..WindowOptions::default()
        });
        assert!(gpui_options.focus);
        assert!(gpui_options.show);
    }

    #[test]
    fn focus_false_leaves_the_window_visible() {
        let gpui_options = mapped(WindowOptions {
            focus: Some(false),
            ..WindowOptions::default()
        });
        assert!(!gpui_options.focus);
        assert!(gpui_options.show);
    }

    #[test]
    fn show_false_keeps_focus_independent() {
        let gpui_options = mapped(WindowOptions {
            show: Some(false),
            ..WindowOptions::default()
        });
        assert!(!gpui_options.show);
        assert!(gpui_options.focus);
    }

    #[test]
    fn existing_options_are_still_mapped() {
        let gpui_options = mapped(WindowOptions {
            title: Some("Background".to_string()),
            resizable: Some(false),
            window_background: Some("blurred".to_string()),
            min_width: Some(320.0),
            min_height: Some(240.0),
            focus: Some(false),
            ..WindowOptions::default()
        });
        let titlebar = gpui_options.titlebar.expect("titlebar options");
        assert_eq!(titlebar.title.as_deref(), Some("Background"));
        assert!(!gpui_options.is_resizable);
        assert_eq!(
            gpui_options.window_background,
            gpui::WindowBackgroundAppearance::Blurred
        );
        assert_eq!(
            gpui_options.window_min_size,
            Some(gpui::size(gpui::px(320.0), gpui::px(240.0)))
        );
    }

    #[test]
    fn appearance_parses_system_light_and_dark() {
        assert_eq!(parse_window_appearance("system"), Ok(None));
        assert_eq!(
            parse_window_appearance("light"),
            Ok(Some(gpui::WindowAppearance::Light))
        );
        assert_eq!(
            parse_window_appearance("dark"),
            Ok(Some(gpui::WindowAppearance::Dark))
        );
    }

    #[test]
    fn appearance_rejects_anything_else() {
        for value in ["", "Dark", "auto", "vibrantDark"] {
            assert!(parse_window_appearance(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn missing_appearance_option_follows_the_system() {
        assert_eq!(appearance_override(&WindowOptions::default()), Ok(None));
        let invalid = WindowOptions {
            appearance: Some("sepia".to_string()),
            ..WindowOptions::default()
        };
        assert!(appearance_override(&invalid).is_err());
    }

    #[test]
    fn vibrant_appearances_collapse_to_light_and_dark() {
        use gpui::WindowAppearance::*;
        assert_eq!(appearance_name(Light), "light");
        assert_eq!(appearance_name(VibrantLight), "light");
        assert_eq!(appearance_name(Dark), "dark");
        assert_eq!(appearance_name(VibrantDark), "dark");
    }

    fn two_displays() -> Vec<crate::screen::Display> {
        vec![
            crate::screen::test_display(1, 0.0, 0.0, 1512.0, 982.0),
            crate::screen::test_display(2, 1512.0, -200.0, 2560.0, 1440.0),
        ]
    }

    fn placed(x: Option<f64>, y: Option<f64>) -> WindowOptions {
        WindowOptions {
            x,
            y,
            ..WindowOptions::default()
        }
    }

    fn window_origin(options: &gpui::WindowOptions) -> (f32, f32) {
        let bounds = match options.window_bounds {
            Some(gpui::WindowBounds::Windowed(bounds) | gpui::WindowBounds::Fullscreen(bounds)) => {
                bounds
            }
            other => panic!("expected windowed or fullscreen bounds, got {other:?}"),
        };
        (bounds.origin.x.into(), bounds.origin.y.into())
    }

    #[test]
    fn a_point_on_the_second_display_opens_there_relative_to_it() {
        let gpui_options = mapped_on(placed(Some(1612.0), Some(-100.0)), &two_displays());
        assert_eq!(gpui_options.display_id, Some(gpui::DisplayId::new(2)));
        assert_eq!(window_origin(&gpui_options), (100.0, 100.0));
        assert!(matches!(
            gpui_options.window_bounds,
            Some(gpui::WindowBounds::Windowed(bounds))
                if bounds.size == gpui::size(gpui::px(800.0), gpui::px(600.0))
        ));
    }

    #[test]
    fn a_point_on_the_primary_opens_there() {
        let gpui_options = mapped_on(placed(Some(40.0), Some(60.0)), &two_displays());
        assert_eq!(gpui_options.display_id, Some(gpui::DisplayId::new(1)));
        assert_eq!(window_origin(&gpui_options), (40.0, 60.0));
    }

    #[test]
    fn a_point_on_no_display_opens_on_the_nearest_relative_to_it() {
        let gpui_options = mapped_on(placed(Some(-50.0), Some(300.0)), &two_displays());
        assert_eq!(gpui_options.display_id, Some(gpui::DisplayId::new(1)));
        assert_eq!(window_origin(&gpui_options), (-50.0, 300.0));

        let gpui_options = mapped_on(placed(Some(4500.0), Some(-300.0)), &two_displays());
        assert_eq!(gpui_options.display_id, Some(gpui::DisplayId::new(2)));
        assert_eq!(window_origin(&gpui_options), (2988.0, -100.0));
    }

    #[test]
    fn only_x_or_only_y_centres_the_window() {
        for options in [placed(Some(1612.0), None), placed(None, Some(-100.0))] {
            let gpui_options = mapped_on(options, &two_displays());
            assert_eq!(gpui_options.display_id, None);
            assert_eq!(window_origin(&gpui_options), (0.0, 0.0));
        }
    }

    #[test]
    fn fullscreen_with_a_point_goes_fullscreen_on_that_display() {
        let gpui_options = mapped_on(
            WindowOptions {
                fullscreen: Some(true),
                ..placed(Some(1612.0), Some(-100.0))
            },
            &two_displays(),
        );
        assert_eq!(gpui_options.display_id, Some(gpui::DisplayId::new(2)));
        assert!(matches!(
            gpui_options.window_bounds,
            Some(gpui::WindowBounds::Fullscreen(_))
        ));
        assert_eq!(window_origin(&gpui_options), (100.0, 100.0));
    }

    #[test]
    fn a_point_with_no_displays_is_the_origin_on_no_display() {
        let gpui_options = mapped_on(placed(Some(1612.0), Some(-100.0)), &[]);
        assert_eq!(gpui_options.display_id, None);
        assert_eq!(window_origin(&gpui_options), (1612.0, -100.0));
    }

    #[test]
    fn unplaced_windows_have_no_display() {
        let gpui_options = mapped_on(WindowOptions::default(), &two_displays());
        assert_eq!(gpui_options.display_id, None);
        assert_eq!(window_origin(&gpui_options), (0.0, 0.0));
    }

    #[test]
    fn app_id_is_forwarded() {
        let gpui_options = mapped(WindowOptions {
            app_id: Some("kite-panel".to_string()),
            ..WindowOptions::default()
        });
        assert_eq!(gpui_options.app_id.as_deref(), Some("kite-panel"));
    }

    #[test]
    fn without_layer_shell_the_window_is_normal_with_a_titlebar() {
        let gpui_options = mapped(WindowOptions::default());
        assert_eq!(gpui_options.kind, gpui::WindowKind::Normal);
        assert!(gpui_options.titlebar.is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn layer_shell_options_map_to_a_layer_shell_window_kind() {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer};

        let gpui_options = mapped(WindowOptions {
            app_id: Some("kite-panel".to_string()),
            layer_shell: Some(LayerShellOptions {
                namespace: Some("kite-panel".to_string()),
                layer: Some("top".to_string()),
                anchor: Some(vec![
                    "top".to_string(),
                    "left".to_string(),
                    "right".to_string(),
                ]),
                exclusive_zone: Some(34.0),
                exclusive_edge: Some("top".to_string()),
                margin: Some(vec![0.0, 0.0, 0.0, 0.0]),
                keyboard_interactivity: Some("none".to_string()),
            }),
            ..WindowOptions::default()
        });

        assert!(gpui_options.titlebar.is_none());
        match gpui_options.kind {
            gpui::WindowKind::LayerShell(opts) => {
                assert_eq!(opts.namespace, "kite-panel");
                assert_eq!(opts.layer, Layer::Top);
                assert_eq!(opts.anchor, Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
                assert_eq!(opts.exclusive_zone, Some(gpui::px(34.0)));
                assert_eq!(opts.exclusive_edge, Some(Anchor::TOP));
                assert_eq!(
                    opts.margin,
                    Some((gpui::px(0.0), gpui::px(0.0), gpui::px(0.0), gpui::px(0.0)))
                );
                assert_eq!(opts.keyboard_interactivity, KeyboardInteractivity::None);
            }
            other => panic!("expected a layer-shell window kind, got {other:?}"),
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn layer_shell_anchor_defaults_to_a_top_bar() {
        use gpui::layer_shell::Anchor;

        let gpui_options = mapped(WindowOptions {
            layer_shell: Some(LayerShellOptions::default()),
            ..WindowOptions::default()
        });
        match gpui_options.kind {
            gpui::WindowKind::LayerShell(opts) => {
                assert_eq!(opts.anchor, Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
            }
            other => panic!("expected a layer-shell window kind, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod inherited_var_tests {
    use super::*;

    fn root() -> Inherited {
        Inherited::root(&Theme::dark(), gpui::WindowAppearance::Dark, true, TEST_VIEWPORT)
    }

    fn declared(json: &str) -> StyleDesc {
        crate::css::var_substitution::parse(json.as_bytes()).unwrap()
    }

    #[test]
    fn a_var_color_and_font_size_are_inherited_once_the_style_is_resolved() {
        let style = declared(r##"{"fontSize":"var(--s)","color":"var(--c)","--s":"20px","--c":"#ff0000"}"##);
        let parent = root();
        let custom = parent.custom_of(Some(&style));
        let resolved = crate::css::var_substitution::resolve(&style, &custom).expect("it holds vars");
        let below = parent.clone().descend_with_custom(Some(&resolved), false, custom);
        assert_eq!(below.lengths.font_size, 20.0);
        assert_eq!(below.colors.resolve("currentColor"), below.colors.resolve("#ff0000"));

        let unresolved = parent.descend(Some(&style), false);
        assert_ne!(unresolved.lengths.font_size, 20.0);
    }

    #[test]
    fn descend_computes_the_custom_properties_the_element_computes_to() {
        let style = declared(r#"{"--a":"1px","width":"var(--a)"}"#);
        let parent = root();
        assert_eq!(parent.custom_of(Some(&style)), parent.clone().descend(Some(&style), false).custom);
        assert_eq!(parent.custom_of(None), parent.custom);
    }
}

#[cfg(test)]
mod inherited_pointer_events_tests {
    use super::*;

    fn style(pointer_events: &str) -> StyleDesc {
        StyleDesc {
            pointer_events: Some(pointer_events.to_string()),
            ..Default::default()
        }
    }

    fn root() -> Inherited {
        Inherited::root(&Theme::dark(), gpui::WindowAppearance::Dark, true, TEST_VIEWPORT)
    }

    #[test]
    fn auto_reopens_a_pointer_events_none_subtree() {
        let below_none = root().descend(Some(&style("none")), false);
        assert!(below_none.pointer_events_none);
        assert!(!below_none.descend(Some(&style("auto")), false).pointer_events_none);
    }

    #[test]
    fn auto_does_not_reopen_an_inert_subtree() {
        let below_inert = root().descend(None, true);
        assert!(below_inert.pointer_events_none);
        let below_auto = below_inert.descend(Some(&style("auto")), false);
        assert!(below_auto.pointer_events_none);
        assert!(below_auto.descend(None, false).pointer_events_none);
    }

    #[test]
    fn an_inert_element_with_pointer_events_auto_is_not_hit_itself() {
        assert!(root().descend(Some(&style("auto")), true).pointer_events_none);
    }
}

#[cfg(test)]
mod inherited_app_region_tests {
    use super::*;

    fn style(app_region: &str) -> StyleDesc {
        StyleDesc {
            app_region: Some(app_region.to_string()),
            ..Default::default()
        }
    }

    fn frameless() -> Inherited {
        Inherited::root(&Theme::dark(), gpui::WindowAppearance::Dark, true, TEST_VIEWPORT)
    }

    #[test]
    fn a_region_reaches_every_descendant_and_the_nearest_one_wins() {
        let drag = frameless().descend(Some(&style("drag")), false);
        assert_eq!(drag.app_region, Some(AppRegion::Drag));
        let no_drag = drag.descend(Some(&style("no-drag")), false);
        assert_eq!(no_drag.app_region, Some(AppRegion::NoDrag));
        assert_eq!(
            no_drag.clone().descend(None, false).app_region,
            Some(AppRegion::NoDrag)
        );
        assert_eq!(
            no_drag.descend(Some(&style("drag")), false).app_region,
            Some(AppRegion::Drag)
        );
    }

    #[test]
    fn an_invalid_value_leaves_the_inherited_one() {
        let drag = frameless().descend(Some(&style("drag")), false);
        assert_eq!(
            drag.descend(Some(&style("none")), false).app_region,
            Some(AppRegion::Drag)
        );
        assert_eq!(
            frameless().descend(Some(&style("grab")), false).app_region,
            None
        );
    }

    #[test]
    fn a_window_with_a_titlebar_has_no_regions() {
        let framed = Inherited::root(&Theme::dark(), gpui::WindowAppearance::Dark, false, TEST_VIEWPORT);
        assert_eq!(framed.descend(Some(&style("drag")), false).app_region, None);
    }

    #[test]
    fn an_inert_subtree_keeps_its_region() {
        // `inert` is about input to the page; the window still moves from it, as in Electron.
        let inert = frameless().descend(Some(&style("drag")), true);
        assert_eq!(inert.app_region, Some(AppRegion::Drag));
    }
}


#[cfg(test)]
const TEST_VIEWPORT: gpui::Size<gpui::Pixels> = gpui::Size {
    width: gpui::px(800.0),
    height: gpui::px(600.0),
};

/// The computed `font-size` through a real build, read back as the height of a line of text: with
/// `line-height: normal` the test renderer's font makes a line as tall as its ascent and descent,
/// 1.025em and 0.275em, each rounded to a whole pixel.
#[cfg(test)]
mod font_size_cascade_tests {
    use super::*;

    /// A height is rounded to the pixel grid.
    const TOLERANCE: f64 = 0.5;

    /// The scale of the windows the test platform opens, which the metrics of a font are rounded at.
    const WINDOW_SCALE: f64 = 2.0;

    /// The height of a `normal` line of the test renderer's font at `size`: the ascent and the
    /// descent are each rounded to a device pixel of the window.
    fn normal_line(size: f64) -> f64 {
        let rounded = |length: f64| (length * WINDOW_SCALE + 0.5).floor() / WINDOW_SCALE;
        rounded(1025.0 * size / 1000.0) + rounded(275.0 * size / 1000.0)
    }

    struct Node {
        id: u64,
        element_type: &'static str,
        parent: Option<u64>,
        style: &'static str,
    }

    fn node(id: u64, parent: Option<u64>, style: &'static str) -> Node {
        Node { id, element_type: "div", parent, style }
    }

    fn virtual_list(id: u64, parent: Option<u64>, style: &'static str) -> Node {
        Node { id, element_type: "virtual-list", parent, style }
    }

    fn probe(id: u64) -> u64 {
        id + 20_000
    }

    struct Page {
        tree: Arc<Mutex<RetainedTree>>,
        window: gpui::WindowHandle<GpuixView>,
    }

    impl Page {
        /// The first node is the root. Each node gets a style-less line of text
        /// that inherits whatever size the node computes.
        fn new(cx: &mut gpui::TestAppContext, nodes: &[Node]) -> Self {
            let tree = Arc::new(Mutex::new(RetainedTree::new()));
            let root = nodes[0].id;
            {
                let mut tree = tree.lock().unwrap();
                for node in nodes {
                    let style: StyleDesc = serde_json::from_str(node.style).unwrap();
                    tree.create_element(node.id, node.element_type.to_owned());
                    tree.set_style_desc(node.id, style);
                    tree.create_element(probe(node.id), "div".to_owned());
                    tree.create_element(probe(node.id) + 10_000, "#text".to_owned());
                    tree.set_text(probe(node.id) + 10_000, "m".to_owned());
                    tree.append_child(probe(node.id), probe(node.id) + 10_000);
                    tree.append_child(node.id, probe(node.id));
                    if let Some(parent) = node.parent {
                        tree.append_child(parent, node.id);
                    }
                }
                tree.set_root(root);
            }
            let view_tree = tree.clone();
            let window = cx.add_window(|window, _| {
                crate::events::enable_dom_hit_testing(window);
                crate::layout::container::allow_redraw_passes(window);
                GpuixView::new(
                    view_tree,
                    None,
                    "test".to_owned(),
                    SharedSelection::default(),
                    crate::events::state::PointerRequests::default(),
                )
            });
            let page = Self { tree, window };
            page.draw(cx);
            page
        }

        fn draw(&self, cx: &mut gpui::TestAppContext) {
            cx.update_window(self.window.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
            })
            .unwrap();
        }

        fn bounds(&self, id: u64) -> crate::automation::ElementBounds {
            crate::automation::get_bounds(self.window.window_id(), id)
                .unwrap_or_else(|| panic!("element {id} was not painted"))
        }

        fn height(&self, id: u64) -> f64 {
            self.bounds(id).height
        }

        /// Each node computes its size if its probe is as tall as a line of text of that size.
        fn assert_font_sizes(&self, expected: &[(u64, f64)]) {
            for (id, size) in expected {
                let (measured, line) = (self.height(probe(*id)), normal_line(*size));
                assert!(
                    (measured - line).abs() <= TOLERANCE,
                    "node {id} should compute {size}px, a line of {line}px, but its probe is {measured}px"
                );
            }
        }

        fn set_style(&self, cx: &mut gpui::TestAppContext, id: u64, style: &str) {
            let style: StyleDesc = serde_json::from_str(style).unwrap();
            self.tree.lock().unwrap().set_style_desc(id, style);
            self.draw(cx);
        }
    }

    #[gpui::test]
    fn a_page_without_a_font_size_uses_the_default(cx: &mut gpui::TestAppContext) {
        let page = Page::new(cx, &[node(1, None, "{}"), node(2, Some(1), "{}")]);
        page.assert_font_sizes(&[(2, crate::css::length::INITIAL_FONT_SIZE)]);
    }

    #[gpui::test]
    fn em_is_relative_to_the_parent_and_compounds(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, r#"{"fontSize": 10}"#),
                node(2, Some(1), r#"{"fontSize": "2em"}"#),
                node(3, Some(2), r#"{"fontSize": "1.5em"}"#),
                node(4, Some(3), "{}"),
            ],
        );
        // A child that declares nothing inherits the computed size.
        page.assert_font_sizes(&[(1, 10.0), (2, 20.0), (3, 30.0), (4, 30.0)]);
    }

    #[gpui::test]
    fn a_percentage_is_a_fraction_of_the_parents_size(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, r#"{"fontSize": 20}"#),
                node(2, Some(1), r#"{"fontSize": "150%"}"#),
                node(3, Some(2), r#"{"fontSize": "50%"}"#),
            ],
        );
        page.assert_font_sizes(&[(2, 30.0), (3, 15.0)]);
    }

    #[gpui::test]
    fn rem_is_the_initial_size_until_the_root_sets_one(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                node(2, Some(1), r#"{"fontSize": "2rem"}"#),
                node(3, Some(2), r#"{"fontSize": "0.5rem"}"#),
            ],
        );
        page.assert_font_sizes(&[(2, 32.0), (3, 8.0)]);
    }

    #[gpui::test]
    fn rem_follows_the_font_size_the_root_sets(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, r#"{"fontSize": "10px"}"#),
                node(2, Some(1), r#"{"fontSize": "3rem"}"#),
                node(3, Some(2), r#"{"fontSize": "1rem"}"#),
            ],
        );
        page.assert_font_sizes(&[(2, 30.0), (3, 10.0)]);
    }

    #[gpui::test]
    fn the_roots_own_rem_is_the_initial_size(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[node(1, None, r#"{"fontSize": "2rem"}"#), node(2, Some(1), r#"{"fontSize": "1rem"}"#)],
        );
        page.assert_font_sizes(&[(1, 32.0), (2, 32.0)]);
    }

    #[gpui::test]
    fn viewport_units_in_a_font_size_follow_a_resize(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                node(2, Some(1), r#"{"fontSize": "calc(1rem + 2vw)"}"#),
                node(3, Some(2), r#"{"fontSize": "10vh"}"#),
            ],
        );
        let width = cx
            .update_window(page.window.into(), |_, window, _| f64::from(f32::from(window.viewport_size().width)))
            .unwrap();
        page.assert_font_sizes(&[(2, 16.0 + width * 0.02)]);
        cx.simulate_window_resize(page.window.into(), gpui::size(gpui::px(500.0), gpui::px(300.0)));
        page.draw(cx);
        page.assert_font_sizes(&[(2, 16.0 + 500.0 * 0.02), (3, 30.0)]);
    }

    #[gpui::test]
    fn a_new_style_changes_the_size_children_resolve_against(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[node(1, None, r#"{"fontSize": 20}"#), node(2, Some(1), r#"{"fontSize": "2em"}"#)],
        );
        page.assert_font_sizes(&[(2, 40.0)]);
        page.set_style(cx, 1, r#"{"fontSize": 10}"#);
        page.assert_font_sizes(&[(2, 20.0)]);
    }

    #[gpui::test]
    fn a_hover_font_size_changes_what_the_children_resolve_against(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, r#"{"fontSize": 20}"#),
                node(2, Some(1), r#"{"fontSize": "1em", "hover": {"fontSize": "2em"}}"#),
                node(3, Some(2), r#"{"fontSize": "1.5em"}"#),
            ],
        );
        page.assert_font_sizes(&[(2, 20.0), (3, 30.0)]);
        let bounds = crate::automation::get_bounds(page.window.window_id(), 2).unwrap();
        let inside = gpui::point(
            gpui::px((bounds.x + bounds.width / 2.0) as f32),
            gpui::px((bounds.y + 1.0) as f32),
        );
        gpui::VisualTestContext::from_window(page.window.into(), cx).simulate_mouse_move(
            inside,
            None,
            Default::default(),
        );
        page.draw(cx);
        page.assert_font_sizes(&[(2, 40.0), (3, 60.0)]);
    }

    /// The height of node `id`'s one-line probe, which is its line height.
    fn assert_line_heights(page: &Page, expected: &[(u64, f64)]) {
        for (id, height) in expected {
            let measured = page.height(probe(*id));
            assert!(
                (measured - height).abs() <= TOLERANCE,
                "node {id} should have a {height}px line height but measures {measured}px"
            );
        }
    }

    #[gpui::test]
    fn a_line_height_number_multiplies_the_font_size(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                node(2, Some(1), r#"{"fontSize": 10, "lineHeight": 2}"#),
                node(3, Some(1), r#"{"fontSize": 10, "lineHeight": "1.5"}"#),
                node(4, Some(1), r#"{"fontSize": 10, "lineHeight": 0.5}"#),
            ],
        );
        assert_line_heights(&page, &[(2, 20.0), (3, 15.0), (4, 5.0)]);
    }

    #[gpui::test]
    fn a_line_height_length_resolves_against_the_elements_own_font_size(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, r#"{"fontSize": 40}"#),
                node(2, Some(1), r#"{"fontSize": 10, "lineHeight": "24px"}"#),
                node(3, Some(1), r#"{"fontSize": 10, "lineHeight": "150%"}"#),
                node(4, Some(1), r#"{"fontSize": 10, "lineHeight": "1.5em"}"#),
                node(5, Some(1), r#"{"fontSize": "0.5em", "lineHeight": "2em"}"#),
                node(6, Some(1), r#"{"fontSize": "0.5em", "lineHeight": "200%"}"#),
                node(7, Some(1), r#"{"lineHeight": "1.5em"}"#),
                node(8, Some(1), r#"{"fontSize": 10, "lineHeight": "calc(1em + 2rem)"}"#),
            ],
        );
        assert_line_heights(&page, &[(2, 24.0), (3, 15.0), (4, 15.0), (5, 40.0), (6, 40.0), (7, 60.0), (8, 90.0)]);
    }

    #[gpui::test]
    fn a_multiplier_is_inherited_as_a_multiplier_and_a_length_as_px(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                node(2, Some(1), r#"{"fontSize": 10, "lineHeight": 2}"#),
                node(3, Some(2), r#"{"fontSize": 20}"#),
                node(4, Some(1), r#"{"fontSize": 10, "lineHeight": "24px"}"#),
                node(5, Some(4), r#"{"fontSize": 20}"#),
                node(6, Some(1), r#"{"fontSize": 10, "lineHeight": "150%"}"#),
                node(7, Some(6), r#"{"fontSize": 20}"#),
                node(8, Some(1), r#"{"fontSize": 10, "lineHeight": "1.5em"}"#),
                node(9, Some(8), r#"{"fontSize": "3em"}"#),
            ],
        );
        assert_line_heights(&page, &[(3, 40.0), (5, 24.0), (7, 15.0), (9, 15.0)]);
    }

    #[gpui::test]
    fn a_normal_line_height_undoes_what_a_parent_set(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, r#"{"fontSize": 10}"#),
                node(2, Some(1), r#"{"lineHeight": "24px"}"#),
                node(3, Some(2), r#"{"lineHeight": "normal"}"#),
                node(4, Some(1), "{}"),
                node(5, Some(1), r#"{"lineHeight": 3}"#),
                node(6, Some(5), r#"{"lineHeight": "normal"}"#),
            ],
        );
        let default = page.height(probe(4));
        assert_line_heights(&page, &[(2, 24.0), (3, default), (5, 30.0), (6, default)]);
    }

    #[gpui::test]
    fn changing_a_line_height_relays_the_text_out(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[node(1, None, "{}"), node(2, Some(1), r#"{"fontSize": 10, "lineHeight": 2}"#)],
        );
        assert_line_heights(&page, &[(2, 20.0)]);
        page.set_style(cx, 2, r#"{"fontSize": 10, "lineHeight": "30px"}"#);
        assert_line_heights(&page, &[(2, 30.0)]);
        // No line height is `normal`: the font is 13px tall at 10px, its ascent of 10.25px and
        // descent of 2.75px rounded to whole pixels.
        page.set_style(cx, 2, r#"{"fontSize": 10}"#);
        assert_line_heights(&page, &[(2, 13.0)]);
    }

    #[gpui::test]
    fn a_hover_line_height_applies_while_hovered(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                node(
                    2,
                    Some(1),
                    r#"{"fontSize": 10, "lineHeight": 2, "hover": {"lineHeight": "3em"}}"#,
                ),
            ],
        );
        assert_line_heights(&page, &[(2, 20.0)]);
        let bounds = crate::automation::get_bounds(page.window.window_id(), 2).unwrap();
        let inside = gpui::point(
            gpui::px((bounds.x + bounds.width / 2.0) as f32),
            gpui::px((bounds.y + 1.0) as f32),
        );
        gpui::VisualTestContext::from_window(page.window.into(), cx).simulate_mouse_move(
            inside,
            None,
            Default::default(),
        );
        page.draw(cx);
        assert_line_heights(&page, &[(2, 30.0)]);
    }

    fn custom(id: u64, parent: u64, element_type: &'static str, style: &'static str) -> Node {
        Node { id, element_type, parent: Some(parent), style }
    }

    fn element_height(page: &Page, id: u64) -> f64 {
        crate::automation::get_bounds(page.window.window_id(), id)
            .unwrap_or_else(|| panic!("element {id} was not painted"))
            .height
    }

    #[gpui::test]
    fn a_code_block_rows_follow_the_line_height(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                custom(2, 1, "code-block", r#"{"fontSize": 10, "lineHeight": 2}"#),
                custom(3, 1, "code-block", r#"{"fontSize": 10, "lineHeight": "30px"}"#),
                custom(4, 1, "code-block", r#"{"fontSize": 10, "lineHeight": "3em"}"#),
            ],
        );
        for id in [2, 3, 4] {
            page.tree.lock().unwrap().set_custom_prop(id, "code".to_owned(), serde_json::json!("a\nb"));
        }
        page.draw(cx);
        assert_eq!(element_height(&page, 2), 40.0);
        assert_eq!(element_height(&page, 3), 60.0);
        assert_eq!(element_height(&page, 4), 60.0);
    }

    #[gpui::test]
    fn a_textarea_row_follows_the_line_height(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                custom(2, 1, "textarea", r#"{"fontSize": 10, "lineHeight": 2}"#),
                custom(3, 1, "textarea", r#"{"fontSize": 10, "lineHeight": "30px"}"#),
                custom(4, 1, "textarea", r#"{"fontSize": 10, "lineHeight": "3em"}"#),
                custom(5, 1, "textarea", r#"{"fontSize": 10}"#),
                custom(6, 1, "textarea", r#"{"fontSize": 10, "lineHeight": "normal"}"#),
            ],
        );
        assert_eq!(element_height(&page, 2), 20.0);
        assert_eq!(element_height(&page, 3), 30.0);
        assert_eq!(element_height(&page, 4), 30.0);
        assert_eq!(element_height(&page, 6), element_height(&page, 5));
    }

    #[gpui::test]
    fn a_virtual_list_row_resolves_viewport_units_in_the_current_window(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                node(1, None, "{}"),
                virtual_list(2, Some(1), r#"{"height": 300}"#),
                node(3, Some(2), r#"{"fontSize": "10vh"}"#),
            ],
        );
        let height = cx
            .update_window(page.window.into(), |_, window, _| f64::from(f32::from(window.viewport_size().height)))
            .unwrap();
        page.assert_font_sizes(&[(3, height * 0.1)]);
        cx.simulate_window_resize(page.window.into(), gpui::size(gpui::px(500.0), gpui::px(300.0)));
        page.draw(cx);
        page.assert_font_sizes(&[(3, 30.0)]);
    }
}

/// Lengths of every unit and `calc()` on the size, margin and inset properties,
/// resolved through a real layout and read back as bounds.
#[cfg(test)]
mod dimension_length_tests {
    use super::*;

    struct Page {
        tree: Arc<Mutex<RetainedTree>>,
        window: gpui::WindowHandle<GpuixView>,
    }

    /// `nodes` are `(id, parent, style)`; the first is the root.
    impl Page {
        fn new(cx: &mut gpui::TestAppContext, nodes: &[(u64, Option<u64>, &str)]) -> Self {
            Self::with_events(cx, nodes, &[], None)
        }

        /// `listeners` are `(id, event type)`; `callback` receives what they emit.
        fn with_events(
            cx: &mut gpui::TestAppContext,
            nodes: &[(u64, Option<u64>, &str)],
            listeners: &[(u64, &str)],
            callback: Option<EventCallback>,
        ) -> Self {
            let tree = Arc::new(Mutex::new(RetainedTree::new()));
            {
                let mut tree = tree.lock().unwrap();
                for (id, parent, style) in nodes {
                    let style: StyleDesc = serde_json::from_str(style).unwrap();
                    tree.create_element(*id, "div".to_owned());
                    tree.set_style_desc(*id, style);
                    if let Some(parent) = parent {
                        tree.append_child(*parent, *id);
                    }
                }
                for (id, event_type) in listeners {
                    tree.set_event_listener(*id, (*event_type).to_owned(), true);
                }
                tree.set_root(nodes[0].0);
            }
            let view_tree = tree.clone();
            let window = cx.add_window(|window, _| {
                crate::events::enable_dom_hit_testing(window);
                crate::layout::container::allow_redraw_passes(window);
                GpuixView::new(
                    view_tree,
                    callback,
                    "test".to_owned(),
                    SharedSelection::default(),
                    crate::events::state::PointerRequests::default(),
                )
            });
            // These tests count lines of text in whole pixels (a line is 20px tall). Lines are
            // measured in device pixels, and a 16px line is 21px tall at the scale 2 that the test
            // platform opens windows at, so the page is laid out at scale 1.
            cx.update_window(window.into(), |_, window, _| window.set_scale_factor(1.))
                .unwrap();
            let page = Self { tree, window };
            page.draw(cx);
            page
        }

        fn draw(&self, cx: &mut gpui::TestAppContext) {
            cx.update_window(self.window.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
            })
            .unwrap();
        }

        fn set_style(&self, cx: &mut gpui::TestAppContext, id: u64, style: &str) {
            let style: StyleDesc = serde_json::from_str(style).unwrap();
            self.tree.lock().unwrap().set_style_desc(id, style);
            self.draw(cx);
        }

        /// A text node `id` with `content` inside `parent`.
        fn add_text(&self, cx: &mut gpui::TestAppContext, id: u64, parent: u64, content: &str) {
            {
                let mut tree = self.tree.lock().unwrap();
                tree.create_element(id, "#text".to_owned());
                tree.set_text(id, content.to_owned());
                tree.append_child(parent, id);
            }
            self.draw(cx);
        }

        fn bounds(&self, id: u64) -> crate::automation::ElementBounds {
            crate::automation::get_bounds(self.window.window_id(), id).unwrap_or_else(|| panic!("element {id} was not painted"))
        }

        /// `(width, height)` of `id`.
        fn size(&self, id: u64) -> (f64, f64) {
            let bounds = self.bounds(id);
            (bounds.width, bounds.height)
        }

        /// `(x, y)` of `id` from the top left of `from`.
        fn offset(&self, id: u64, from: u64) -> (f64, f64) {
            let (bounds, origin) = (self.bounds(id), self.bounds(from));
            (bounds.x - origin.x, bounds.y - origin.y)
        }
    }

    fn near(actual: (f64, f64), expected: (f64, f64)) {
        assert!(
            (actual.0 - expected.0).abs() < 0.01 && (actual.1 - expected.1).abs() < 0.01,
            "expected {expected:?} but got {actual:?}"
        );
    }

    const PARENT: &str = r#"{"width": 200, "height": 200}"#;

    #[gpui::test]
    fn a_percentage_with_a_length_is_resolved_against_the_containing_block(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, PARENT),
                (2, Some(1), r#"{"width": "calc(100% - 20px)", "height": "calc(50% + 1rem)"}"#),
            ],
        );
        near(page.size(2), (180.0, 116.0));
    }

    #[gpui::test]
    fn em_follows_the_elements_font_size(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, r#"{"width": 400, "height": 400, "fontSize": 20}"#),
                (2, Some(1), r#"{"width": "10em", "height": "calc(2em + 1rem)"}"#),
                (3, Some(1), r#"{"fontSize": "50%", "width": "10em", "height": "1em"}"#),
            ],
        );
        // The root's own 20px is the `rem` too.
        near(page.size(2), (200.0, 60.0));
        near(page.size(3), (100.0, 10.0));
    }

    #[gpui::test]
    fn rem_is_the_roots_size_and_the_absolute_units_ignore_the_font_size(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, r#"{"width": 400, "height": 400, "fontSize": 30}"#),
                (2, Some(1), r#"{"fontSize": 10, "width": "2rem", "height": "1in"}"#),
                (3, Some(1), r#"{"width": "72pt", "height": "calc(2.54cm + 1in)"}"#),
            ],
        );
        near(page.size(2), (60.0, 96.0));
        near(page.size(3), (96.0, 192.0));
    }

    #[gpui::test]
    fn viewport_units_follow_a_resize(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[(1, None, "{}"), (2, Some(1), r#"{"width": "50vw", "height": "calc(10vh + 5vmin)"}"#)],
        );
        let viewport = cx
            .update_window(page.window.into(), |_, window, _| window.viewport_size())
            .unwrap();
        let (width, height) = (f64::from(f32::from(viewport.width)), f64::from(f32::from(viewport.height)));
        near(page.size(2), (width * 0.5, height * 0.1 + width.min(height) * 0.05));
        cx.simulate_window_resize(page.window.into(), gpui::size(gpui::px(500.0), gpui::px(300.0)));
        page.draw(cx);
        near(page.size(2), (250.0, 30.0 + 15.0));
    }

    #[gpui::test]
    fn min_and_max_sizes_clamp_with_a_calc(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, PARENT),
                (2, Some(1), r#"{"width": 190, "height": 10, "flexShrink": 0, "maxWidth": "calc(100% - 50px)", "minHeight": "calc(25% + 1em)"}"#),
                (3, Some(1), r#"{"width": 10, "height": 400, "flexShrink": 0, "minWidth": "calc(50% + 10px)", "maxHeight": "calc(50% - 1rem)"}"#),
                (4, Some(1), r#"{"width": 400, "height": 10, "flexShrink": 0, "maxWidth": "10em"}"#),
            ],
        );
        near(page.size(2), (150.0, 66.0));
        near(page.size(3), (110.0, 84.0));
        near(page.size(4), (160.0, 10.0));
    }

    #[gpui::test]
    fn a_calc_margin_shifts_the_sibling_by_its_px_and_percentage(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, r#"{"display": "flex", "flexDirection": "row", "width": 400, "height": 200}"#),
                (2, Some(1), r#"{"width": 50, "height": 20, "margin": "calc(5% + 4px)"}"#),
                (3, Some(1), r#"{"width": 50, "height": 20}"#),
            ],
        );
        // 5% of the containing block's width (400) is 20, so each margin is 24.
        near(page.offset(2, 1), (24.0, 24.0));
        near(page.offset(3, 1), (24.0 + 50.0 + 24.0, 0.0));
        page.set_style(cx, 2, r#"{"width": 50, "height": 20, "marginLeft": "2em", "marginTop": "2rem"}"#);
        near(page.offset(2, 1), (32.0, 32.0));
    }

    #[gpui::test]
    fn an_absolute_child_resolves_calc_insets_against_its_containing_block(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, r#"{"position": "relative", "width": 200, "height": 200}"#),
                (
                    2,
                    Some(1),
                    r#"{"position": "absolute", "width": 10, "height": 10, "top": "calc(100% - 30px)", "left": "calc(50% + 1em)"}"#,
                ),
            ],
        );
        near(page.offset(2, 1), (116.0, 170.0));
    }

    #[gpui::test]
    fn a_hover_style_resolves_its_lengths_too(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, PARENT),
                (2, Some(1), r#"{"width": 20, "height": 20, "hover": {"width": "calc(100% - 20px)"}}"#),
            ],
        );
        near(page.size(2), (20.0, 20.0));
        let bounds = page.bounds(2);
        gpui::VisualTestContext::from_window(page.window.into(), cx).simulate_mouse_move(
            gpui::point(gpui::px((bounds.x + 5.0) as f32), gpui::px((bounds.y + 5.0) as f32)),
            None,
            Default::default(),
        );
        page.draw(cx);
        near(page.size(2), (180.0, 20.0));
    }

    /// Element 1 is a 400px root and 2 a grid with `style` and two 10px-high items, 3 and 4.
    fn grid(cx: &mut gpui::TestAppContext, root: &str, style: &str) -> Page {
        Page::new(
            cx,
            &[
                (1, None, root),
                (2, Some(1), style),
                (3, Some(2), r#"{"height": 10}"#),
                (4, Some(2), r#"{"height": 10}"#),
            ],
        )
    }

    const GRID_ROOT: &str = r#"{"width": 400, "height": 400}"#;

    #[gpui::test]
    fn grid_tracks_in_em_follow_the_font_size_of_the_grid(cx: &mut gpui::TestAppContext) {
        let page = grid(
            cx,
            GRID_ROOT,
            r#"{"display": "grid", "width": 400, "fontSize": 10, "gridTemplateColumns": "repeat(2, 5em)"}"#,
        );
        near(page.size(3), (50.0, 10.0));
        near(page.offset(4, 2), (50.0, 0.0));
        page.set_style(
            cx,
            2,
            r#"{"display": "grid", "width": 400, "fontSize": 20, "gridTemplateColumns": "repeat(2, 5em)"}"#,
        );
        near(page.size(3), (100.0, 10.0));
        near(page.offset(4, 2), (100.0, 0.0));
    }

    #[gpui::test]
    fn grid_tracks_in_rem_follow_the_root_font_size(cx: &mut gpui::TestAppContext) {
        let page = grid(
            cx,
            r#"{"width": 400, "height": 400, "fontSize": 30}"#,
            r#"{"display": "grid", "width": 400, "fontSize": 10, "gridTemplateColumns": "minmax(2rem, 1fr) 1em"}"#,
        );
        near(page.size(3), (390.0, 10.0));
        near(page.size(4), (10.0, 10.0));
        page.set_style(cx, 2, r#"{"display": "grid", "width": 400, "gridTemplateColumns": "minmax(2rem, 1fr) 1em"}"#);
        near(page.size(4), (30.0, 10.0));
    }

    #[gpui::test]
    fn a_grid_track_calc_with_a_percentage_is_of_the_grid_width(cx: &mut gpui::TestAppContext) {
        let page = grid(
            cx,
            GRID_ROOT,
            r#"{"display": "grid", "width": 400, "gridTemplateColumns": "calc(100% - 20px) 20px"}"#,
        );
        near(page.size(3), (380.0, 10.0));
        near(page.size(4), (20.0, 10.0));
        page.set_style(cx, 2, r#"{"display": "grid", "width": 200, "gridTemplateColumns": "calc(100% - 20px) 20px"}"#);
        near(page.size(3), (180.0, 10.0));
    }

    #[gpui::test]
    fn a_grid_track_in_viewport_units_follows_a_resize(cx: &mut gpui::TestAppContext) {
        let page = grid(
            cx,
            GRID_ROOT,
            r#"{"display": "grid", "width": 400, "gridTemplateColumns": "10vw calc(5vh + 1px)"}"#,
        );
        let viewport = cx
            .update_window(page.window.into(), |_, window, _| window.viewport_size())
            .unwrap();
        let (width, height) = (f64::from(f32::from(viewport.width)), f64::from(f32::from(viewport.height)));
        near(page.size(3), (width * 0.1, 10.0));
        near(page.size(4), (height * 0.05 + 1.0, 10.0));
        cx.simulate_window_resize(page.window.into(), gpui::size(gpui::px(500.0), gpui::px(300.0)));
        page.draw(cx);
        near(page.size(3), (50.0, 10.0));
        near(page.size(4), (16.0, 10.0));
    }

    #[gpui::test]
    fn grid_auto_tracks_resolve_relative_units_but_a_number_stays_px(cx: &mut gpui::TestAppContext) {
        let page = grid(
            cx,
            r#"{"width": 400, "height": 400, "fontSize": 30}"#,
            r#"{"display": "grid", "width": 400, "fontSize": 10, "gridAutoRows": "2rem"}"#,
        );
        near(page.offset(4, 2), (0.0, 60.0));
        page.set_style(
            cx,
            2,
            r#"{"display": "grid", "width": 400, "fontSize": 10, "gridAutoFlow": "column", "gridAutoColumns": 30}"#,
        );
        near(page.size(3), (30.0, 10.0));
        near(page.offset(4, 2), (30.0, 0.0));
        page.set_style(
            cx,
            2,
            r#"{"display": "grid", "width": 400, "fontSize": 10, "gridAutoFlow": "column", "gridAutoColumns": "3em"}"#,
        );
        near(page.size(3), (30.0, 10.0));
    }

    /// Element 1 is a 200px root; element 2 has `style` and a 10px child, 3.
    fn padded(cx: &mut gpui::TestAppContext, style: &str) -> Page {
        Page::new(
            cx,
            &[
                (1, None, PARENT),
                (2, Some(1), style),
                (3, Some(2), r#"{"width": 10, "height": 10}"#),
            ],
        )
    }

    #[gpui::test]
    fn padding_with_a_percentage_is_of_the_containing_block_width(cx: &mut gpui::TestAppContext) {
        let page = padded(cx, r#"{"width": 100, "height": 100, "padding": "calc(10% + 4px)"}"#);
        near(page.offset(3, 2), (24.0, 24.0));
        page.set_style(cx, 2, r#"{"width": 100, "height": 100, "padding": "10%", "paddingTop": "calc(50% - 1em)"}"#);
        near(page.offset(3, 2), (20.0, 84.0));
    }

    #[gpui::test]
    fn padding_in_em_and_rem_follows_the_font_sizes(cx: &mut gpui::TestAppContext) {
        let page = padded(cx, r#"{"width": 100, "height": 100, "fontSize": 20, "padding": "2em"}"#);
        near(page.offset(3, 2), (40.0, 40.0));
        page.set_style(
            cx,
            2,
            r#"{"width": 100, "height": 100, "fontSize": 20, "paddingLeft": "1rem", "paddingTop": "0.5em"}"#,
        );
        near(page.offset(3, 2), (16.0, 10.0));
    }

    #[gpui::test]
    fn each_padding_side_beats_the_shorthand(cx: &mut gpui::TestAppContext) {
        let page = padded(
            cx,
            r#"{"width": 100, "height": 100, "padding": "1in", "paddingLeft": 3, "paddingTop": "2px"}"#,
        );
        near(page.offset(3, 2), (3.0, 2.0));
        near(page.size(2), (100.0, 100.0));
    }

    #[gpui::test]
    fn a_hover_padding_resolves_in_the_hover_font_size(cx: &mut gpui::TestAppContext) {
        let page = padded(
            cx,
            r#"{"width": 100, "height": 100, "fontSize": 20, "hover": {"padding": "1em"}}"#,
        );
        near(page.offset(3, 2), (0.0, 0.0));
        let bounds = page.bounds(2);
        gpui::VisualTestContext::from_window(page.window.into(), cx).simulate_mouse_move(
            gpui::point(gpui::px((bounds.x + 90.0) as f32), gpui::px((bounds.y + 90.0) as f32)),
            None,
            Default::default(),
        );
        page.draw(cx);
        near(page.offset(3, 2), (20.0, 20.0));
    }

    /// Element 2 is a 100px wide flex container with `style` and children 3, 4, 5
    /// of 40 by 20.
    fn flowing(cx: &mut gpui::TestAppContext, style: &str) -> Page {
        let item = r#"{"width": 40, "height": 20}"#;
        Page::new(
            cx,
            &[
                (1, None, PARENT),
                (2, Some(1), style),
                (3, Some(2), item),
                (4, Some(2), item),
                (5, Some(2), item),
            ],
        )
    }

    #[gpui::test]
    fn gap_is_a_length_between_the_children(cx: &mut gpui::TestAppContext) {
        let page = flowing(
            cx,
            r#"{"display": "flex", "flexDirection": "column", "width": 100, "fontSize": 10, "gap": "calc(1em + 2px)"}"#,
        );
        near(page.offset(4, 2), (0.0, 20.0 + 12.0));
        near(page.offset(5, 2), (0.0, 2.0 * (20.0 + 12.0)));
    }

    #[gpui::test]
    fn the_later_of_gap_and_row_gap_column_gap_wins(cx: &mut gpui::TestAppContext) {
        let page = flowing(
            cx,
            r#"{"display": "flex", "flexWrap": "wrap", "alignContent": "flex-start", "width": 100, "fontSize": 10,
                "gap": 100, "rowGap": "1rem", "columnGap": "2em"}"#,
        );
        near(page.offset(4, 2), (60.0, 0.0));
        near(page.offset(5, 2), (0.0, 20.0 + 16.0));

        page.set_style(
            cx,
            2,
            r#"{"display": "flex", "flexWrap": "wrap", "alignContent": "flex-start", "width": 100, "fontSize": 10,
                "columnGap": "2em", "gap": "1em"}"#,
        );
        near(page.offset(4, 2), (50.0, 0.0));
        near(page.offset(5, 2), (0.0, 30.0));
    }

    fn basis(cx: &mut gpui::TestAppContext, item: &str) -> Page {
        Page::new(
            cx,
            &[
                (1, None, r#"{"display": "flex", "width": 200, "height": 50}"#),
                (2, Some(1), item),
            ],
        )
    }

    #[gpui::test]
    fn flex_basis_takes_a_length_percentage_or_calc(cx: &mut gpui::TestAppContext) {
        let page = basis(cx, r#"{"flexBasis": "50%", "flexShrink": 0}"#);
        near(page.size(2), (100.0, 50.0));
        page.set_style(cx, 2, r#"{"flexBasis": "calc(100% - 40px)", "flexShrink": 0}"#);
        near(page.size(2), (160.0, 50.0));
        page.set_style(cx, 2, r#"{"flexBasis": "2em", "fontSize": 15}"#);
        near(page.size(2), (30.0, 50.0));
        page.set_style(cx, 2, r#"{"flexBasis": 70}"#);
        near(page.size(2), (70.0, 50.0));
    }

    #[gpui::test]
    fn flex_basis_auto_uses_the_main_size(cx: &mut gpui::TestAppContext) {
        let page = basis(cx, r#"{"width": 30, "flexBasis": "auto"}"#);
        near(page.size(2), (30.0, 50.0));
        page.set_style(cx, 2, r#"{"width": 30, "flexBasis": 80, "flexShrink": 0}"#);
        near(page.size(2), (80.0, 50.0));
    }

    #[gpui::test]
    fn a_resize_observer_content_box_excludes_the_resolved_padding(cx: &mut gpui::TestAppContext) {
        let payloads = Arc::new(Mutex::new(Vec::<EventPayload>::new()));
        let sink = payloads.clone();
        let page = Page::with_events(
            cx,
            &[
                (1, None, PARENT),
                (2, Some(1), r#"{"width": 100, "height": 100, "fontSize": 20, "padding": "1em", "paddingLeft": "calc(10% + 1em)"}"#),
            ],
            &[(2, crate::observers::RESIZE_EVENT)],
            Some(Arc::new(move |payload| sink.lock().unwrap().push(payload))),
        );
        page.draw(cx);
        cx.run_until_parked();
        let payloads = payloads.lock().unwrap();
        let observation = payloads
            .iter()
            .find_map(|payload| payload.observation.as_ref())
            .expect("the observer reported");
        assert_eq!((observation.padding_left, observation.padding_top), (40.0, 20.0));
        assert_eq!((observation.content_width, observation.content_height), (100.0 - 40.0 - 20.0, 60.0));
    }

    /// `padded` with the fields of `style` added to element 2's 100px box.
    fn bordered(cx: &mut gpui::TestAppContext, style: &str) -> Page {
        padded(cx, &format!(r#"{{"width": 100, "height": 100, {style}}}"#))
    }

    fn border_of(page: &Page, id: u64) -> (f64, f64, f64, f64) {
        let bounds = page.bounds(id);
        (bounds.client_left, bounds.client_top, bounds.border_right, bounds.border_bottom)
    }

    #[gpui::test]
    fn a_border_width_in_em_shrinks_the_content_box_by_the_font_size(cx: &mut gpui::TestAppContext) {
        let page = bordered(cx, r#""fontSize": 20, "borderWidth": "0.5em", "borderStyle": "solid""#);
        near(page.offset(3, 2), (10.0, 10.0));
        near(page.size(2), (100.0, 100.0));
        assert_eq!(border_of(&page, 2), (10.0, 10.0, 10.0, 10.0));
    }

    #[gpui::test]
    fn each_border_side_takes_its_own_length_and_beats_the_shorthand(cx: &mut gpui::TestAppContext) {
        let page = bordered(
            cx,
            r#""fontSize": 10, "borderWidth": "1in", "borderTopWidth": "calc(1px + 1rem)", "borderLeftWidth": 2,
               "borderRightWidth": "2em", "borderBottomWidth": "calc(1em - 2px)", "borderStyle": "solid""#,
        );
        assert_eq!(border_of(&page, 2), (2.0, 17.0, 20.0, 8.0));
        near(page.offset(3, 2), (2.0, 17.0));
    }

    #[gpui::test]
    fn a_negative_border_width_is_none(cx: &mut gpui::TestAppContext) {
        let page = bordered(cx, r#""borderWidth": 3, "borderTopWidth": "-1em", "borderLeftWidth": -2, "borderStyle": "solid""#);
        assert_eq!(border_of(&page, 2), (0.0, 0.0, 3.0, 3.0));
    }

    #[gpui::test]
    fn the_keywords_are_one_three_and_five_px(cx: &mut gpui::TestAppContext) {
        let page = bordered(
            cx,
            r#""borderLeftWidth": "thin", "borderTopWidth": "medium", "borderRightWidth": "thick", "borderBottomWidth": "Thick", "borderStyle": "solid""#,
        );
        assert_eq!(border_of(&page, 2), (1.0, 3.0, 5.0, 5.0));
        page.set_style(cx, 2, r#"{"width": 100, "height": 100, "border": "thick solid red", "borderTop": "thin dashed blue"}"#);
        assert_eq!(border_of(&page, 2), (5.0, 1.0, 5.0, 5.0));
        page.set_style(cx, 2, r#"{"width": 100, "height": 100, "border": "solid"}"#);
        assert_eq!(border_of(&page, 2), (3.0, 3.0, 3.0, 3.0));
    }

    #[gpui::test]
    fn a_border_shorthand_resolves_em_in_the_elements_font_size(cx: &mut gpui::TestAppContext) {
        let page = bordered(cx, r#""fontSize": 20, "border": "0.25em solid red", "borderBottom": "calc(1em + 1px) dashed""#);
        assert_eq!(border_of(&page, 2), (5.0, 5.0, 5.0, 21.0));
        near(page.offset(3, 2), (5.0, 5.0));
    }

    #[gpui::test]
    fn a_hover_border_resolves_in_the_hover_font_size(cx: &mut gpui::TestAppContext) {
        let page = bordered(
            cx,
            r#""fontSize": 20, "border": "0.25em solid red", "hover": {"fontSize": 40}"#,
        );
        assert_eq!(border_of(&page, 2), (5.0, 5.0, 5.0, 5.0));
        let bounds = page.bounds(2);
        gpui::VisualTestContext::from_window(page.window.into(), cx).simulate_mouse_move(
            gpui::point(gpui::px((bounds.x + 90.0) as f32), gpui::px((bounds.y + 90.0) as f32)),
            None,
            Default::default(),
        );
        page.draw(cx);
        assert_eq!(border_of(&page, 2), (10.0, 10.0, 10.0, 10.0));
    }

    #[gpui::test]
    fn a_hover_border_width_in_em_replaces_the_base_one(cx: &mut gpui::TestAppContext) {
        let page = bordered(
            cx,
            r#""fontSize": 20, "borderWidth": 1, "borderLeftWidth": "0.5em", "borderStyle": "solid", "hover": {"borderWidth": "1em"}"#,
        );
        assert_eq!(border_of(&page, 2), (10.0, 1.0, 1.0, 1.0));
        let bounds = page.bounds(2);
        gpui::VisualTestContext::from_window(page.window.into(), cx).simulate_mouse_move(
            gpui::point(gpui::px((bounds.x + 90.0) as f32), gpui::px((bounds.y + 90.0) as f32)),
            None,
            Default::default(),
        );
        page.draw(cx);
        assert_eq!(border_of(&page, 2), (20.0, 20.0, 20.0, 20.0));
    }

    #[gpui::test]
    fn a_border_with_no_style_takes_no_space(cx: &mut gpui::TestAppContext) {
        for style in [
            r#""borderWidth": 4"#,
            r#""borderWidth": 4, "borderColor": "red""#,
            r#""borderLeftWidth": 4, "borderTopWidth": "1em""#,
            r#""border": "4px red""#,
            r#""borderLeft": "thick", "borderBottom": "2px red""#,
            r#""borderWidth": 4, "borderStyle": "none""#,
            r#""borderWidth": 4, "borderStyle": "hidden""#,
        ] {
            let page = bordered(cx, style);
            assert_eq!(border_of(&page, 2), (0.0, 0.0, 0.0, 0.0), "{style}");
            near(page.offset(3, 2), (0.0, 0.0));
        }
    }

    #[gpui::test]
    fn a_border_style_gives_the_width_its_space_side_by_side(cx: &mut gpui::TestAppContext) {
        let page = bordered(cx, r#""borderWidth": 4, "borderStyle": "solid""#);
        assert_eq!(border_of(&page, 2), (4.0, 4.0, 4.0, 4.0));
        near(page.offset(3, 2), (4.0, 4.0));

        let page = bordered(cx, r#""borderBottomWidth": 2, "borderBottomStyle": "solid""#);
        assert_eq!(border_of(&page, 2), (0.0, 0.0, 0.0, 2.0));

        let page = bordered(cx, r#""borderWidth": 4, "borderStyle": "solid none""#);
        assert_eq!(border_of(&page, 2), (0.0, 4.0, 0.0, 4.0));
    }

    #[gpui::test]
    fn a_visible_border_style_without_a_width_is_medium(cx: &mut gpui::TestAppContext) {
        let page = bordered(cx, r#""borderStyle": "solid""#);
        assert_eq!(border_of(&page, 2), (3.0, 3.0, 3.0, 3.0));
        let page = bordered(cx, r#""borderTopStyle": "dashed""#);
        assert_eq!(border_of(&page, 2), (0.0, 3.0, 0.0, 0.0));
    }

    #[gpui::test]
    fn a_hover_width_sizes_the_border_the_base_style_makes_visible(cx: &mut gpui::TestAppContext) {
        let page = bordered(cx, r#""borderStyle": "solid", "borderWidth": 1, "hover": {"borderWidth": 3}"#);
        assert_eq!(border_of(&page, 2), (1.0, 1.0, 1.0, 1.0));
        hover(&page, cx, 2);
        assert_eq!(border_of(&page, 2), (3.0, 3.0, 3.0, 3.0));
    }

    #[gpui::test]
    fn a_hover_style_makes_a_border_visible_or_not(cx: &mut gpui::TestAppContext) {
        let page = bordered(cx, r#""borderWidth": 2, "hover": {"borderStyle": "solid"}"#);
        assert_eq!(border_of(&page, 2), (0.0, 0.0, 0.0, 0.0));
        hover(&page, cx, 2);
        assert_eq!(border_of(&page, 2), (2.0, 2.0, 2.0, 2.0));

        let page = bordered(cx, r#""border": "2px solid red", "hover": {"borderStyle": "none"}"#);
        assert_eq!(border_of(&page, 2), (2.0, 2.0, 2.0, 2.0));
        hover(&page, cx, 2);
        assert_eq!(border_of(&page, 2), (0.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn a_state_refinement_sizes_its_border_from_the_base_it_sits_on() {
        fn widths(base: &str, state: &str) -> [Option<f32>; 4] {
            let base: StyleDesc = serde_json::from_str(base).unwrap();
            let state: StyleDesc = serde_json::from_str(state).unwrap();
            let colors = crate::color::ColorContext::root(crate::color::Scheme::Light);
            let lengths = LengthContext::initial(800.0, 600.0);
            let refinement = apply_state_styles(gpui::StyleRefinement::default(), &base, &state, &colors, &lengths, &Fonts::for_tests());
            let edges = refinement.border_widths;
            [edges.top, edges.right, edges.bottom, edges.left]
                .map(|width| width.map(|width| f32::from(width.to_pixels(gpui::px(16.0)))))
        }
        assert_eq!(widths(r#"{"borderStyle": "solid"}"#, r#"{"borderWidth": 2}"#), [Some(2.0); 4]);
        assert_eq!(widths(r#"{"borderWidth": 1}"#, r#"{"borderWidth": 2}"#), [Some(0.0); 4]);
        assert_eq!(widths(r#"{"borderWidth": 1}"#, r#"{"borderStyle": "solid"}"#), [Some(1.0); 4]);
        assert_eq!(
            widths(r#"{"border": "4px solid red"}"#, r#"{"borderLeftStyle": "none"}"#),
            [Some(4.0), Some(4.0), Some(4.0), Some(0.0)]
        );
        assert_eq!(widths(r#"{"border": "4px solid red"}"#, r#"{"borderColor": "blue"}"#), [None; 4]);
    }

    #[test]
    fn the_outline_resolves_in_the_elements_font_size() {
        let style: StyleDesc =
            serde_json::from_str(r#"{"outlineWidth": "0.1em", "outlineStyle": "solid", "outlineOffset": "calc(0.5em + 1px)", "outlineColor": "red"}"#).unwrap();
        let lengths = LengthContext::initial(800.0, 600.0).descend(Some(&crate::css::length::LinearLength::px(20.0)), true);
        let refinement = apply_styles(
            gpui::StyleRefinement::default(),
            &style,
            &crate::color::ColorContext::root(crate::color::Scheme::Light),
            &lengths,
            &Fonts::for_tests(),
        );
        let outline = refinement.outline.expect("the outline is applied");
        assert_eq!((outline.width, outline.offset), (gpui::px(2.0), gpui::px(11.0)));
    }

    fn refine_in_20px_font(style: &str) -> gpui::StyleRefinement {
        let style: StyleDesc = serde_json::from_str(style).unwrap();
        let lengths = LengthContext::initial(800.0, 600.0)
            .descend(Some(&crate::css::length::LinearLength::px(10.0)), true)
            .descend(Some(&crate::css::length::LinearLength::px(20.0)), false);
        apply_styles(
            gpui::StyleRefinement::default(),
            &style,
            &crate::color::ColorContext::root(crate::color::Scheme::Light),
            &lengths,
            &Fonts::for_tests(),
        )
    }

    #[test]
    fn string_values_resolve_in_the_elements_font_size_and_the_viewport() {
        let refinement = refine_in_20px_font(
            r#"{
                "boxShadow": "0 0 1em red, 1rem -10vh 0 2px blue",
                "filter": "blur(0.5em) drop-shadow(1em 0 calc(1rem + 2px) red)",
                "backgroundImage": "linear-gradient(red calc(1em + 10%), blue 2rem)",
                "backgroundSize": "calc(100% - 1em) 3rem",
                "backgroundPosition": "1em 10vw",
                "clipPath": "inset(1em calc(2rem + 5%))"
            }"#,
        );

        // CSS paints the first shadow on top, so gpui has them reversed, and takes half the blur.
        let shadows = refinement.box_shadow.expect("the shadows are applied");
        assert_eq!(shadows.len(), 2);
        assert_eq!((shadows[0].offset.x, shadows[0].offset.y), (gpui::px(10.0), gpui::px(-60.0)));
        assert_eq!(shadows[0].spread_radius, gpui::px(2.0));
        assert_eq!(shadows[1].blur_radius, gpui::px(10.0));

        let filters = refinement.filter.expect("the filter is applied");
        assert_eq!(filters[0], gpui::FilterFunction::Blur(gpui::px(10.0)));
        let gpui::FilterFunction::DropShadow { offset, blur, .. } = filters[1] else {
            panic!("not a drop shadow");
        };
        assert_eq!((offset.x, blur), (gpui::px(20.0), gpui::px(12.0)));

        let layers = refinement.background_layers.expect("the layers are applied");
        let gpui::BackgroundImage::Gradient(gradient) = &layers[0].image else { panic!("an image layer") };
        let positions: Vec<_> = gradient
            .items
            .iter()
            .map(|item| match item {
                gpui::GradientItem::Stop(stop) => stop.position,
                gpui::GradientItem::Hint(_) => panic!("a hint"),
            })
            .collect();
        assert_eq!(
            positions,
            vec![
                Some(gpui::StopPosition::Calc { length: gpui::px(20.0), fraction: 0.1 }),
                Some(gpui::StopPosition::Length(gpui::px(20.0))),
            ]
        );
        assert_eq!(
            layers[0].size,
            gpui::BackgroundSize::Explicit {
                width: Some(gpui::LengthPercentage::Calc { length: gpui::px(-20.0), percent: 1.0 }),
                height: Some(gpui::LengthPercentage::Length(gpui::px(30.0))),
            }
        );
        assert_eq!(layers[0].position.x.offset, gpui::LengthPercentage::Length(gpui::px(20.0)));
        assert_eq!(layers[0].position.y.offset, gpui::LengthPercentage::Length(gpui::px(80.0)));

        let clip_path = refinement.clip_path.expect("the clip path is applied");
        let gpui::ClipShape::Inset { top, right, .. } = clip_path.shape().expect("a shape").shape else {
            panic!("not an inset");
        };
        assert_eq!(top, gpui::LengthPercentage::Length(gpui::px(20.0)));
        assert_eq!(right, gpui::LengthPercentage::Calc { length: gpui::px(20.0), percent: 0.05 });
    }

    #[test]
    fn a_percentage_where_a_value_has_no_basis_leaves_it_unapplied() {
        let refinement = refine_in_20px_font(
            r#"{"boxShadow": "10% 0 red", "filter": "blur(calc(1em + 10%))", "clipPath": "inset(1ch)"}"#,
        );
        assert!(refinement.box_shadow.is_none());
        assert!(refinement.filter.is_none());
        assert!(refinement.clip_path.is_none());
    }

    #[gpui::test]
    fn a_resize_observer_content_box_excludes_the_resolved_border(cx: &mut gpui::TestAppContext) {
        let payloads = Arc::new(Mutex::new(Vec::<EventPayload>::new()));
        let sink = payloads.clone();
        let page = Page::with_events(
            cx,
            &[
                (1, None, PARENT),
                (2, Some(1), r#"{"width": 100, "height": 100, "fontSize": 20, "borderWidth": "0.5em", "borderLeftWidth": "calc(1em + 1px)", "borderStyle": "solid", "padding": 5}"#),
            ],
            &[(2, crate::observers::RESIZE_EVENT)],
            Some(Arc::new(move |payload| sink.lock().unwrap().push(payload))),
        );
        page.draw(cx);
        cx.run_until_parked();
        let payloads = payloads.lock().unwrap();
        let observation = payloads
            .iter()
            .find_map(|payload| payload.observation.as_ref())
            .expect("the observer reported");
        assert_eq!(
            (observation.content_width, observation.content_height),
            (100.0 - 21.0 - 10.0 - 10.0, 100.0 - 20.0 - 10.0)
        );
    }

    // The test renderer's font is monospace: a character is 0.6em wide, so 9.6px at the default
    // 16px, and a line is 20px high: `line-height: normal` is the ascent and descent of the font,
    // 1.025em and 0.275em, which are 16.4px and 4.4px at 16px and each round to whole pixels.
    // `min-content` is the widest word: the space after it hangs and is not counted, as the text
    // is laid out.
    const CHAR: f64 = 9.6;
    const LINE: f64 = 20.0;
    const HELLO_WORLD: &str = "hello world";
    const LONG: &str = "hello wonderful world";
    const COLUMN: &str = r#"{"width": 600}"#;

    /// The width of the text up to 1/64 of a pixel, as layout has it and as a box reports it.
    fn text_width(characters: usize) -> f64 {
        (characters as f64 * CHAR * 64.0).ceil() / 64.0
    }

    /// `wonderful`, the widest word of [`LONG`]: Chrome measures a word as the difference of the ceils of its edges.
    fn widest_word_of_long() -> f64 {
        text_width(15) - text_width(6)
    }

    /// Element 1 is `parent`, 2 a child with `style` holding the text `content`.
    fn text_box(cx: &mut gpui::TestAppContext, parent: &str, style: &str, content: &str) -> Page {
        let page = Page::new(cx, &[(1, None, parent), (2, Some(1), style)]);
        page.add_text(cx, 3, 2, content);
        page
    }

    fn hover(page: &Page, cx: &mut gpui::TestAppContext, id: u64) {
        let bounds = page.bounds(id);
        gpui::VisualTestContext::from_window(page.window.into(), cx).simulate_mouse_move(
            gpui::point(gpui::px((bounds.x + 2.0) as f32), gpui::px((bounds.y + 2.0) as f32)),
            None,
            Default::default(),
        );
        page.draw(cx);
    }

    #[gpui::test]
    fn max_content_is_the_text_on_one_line_in_a_wider_column(cx: &mut gpui::TestAppContext) {
        let page = text_box(cx, COLUMN, r#"{"width": "max-content"}"#, LONG);
        near(page.size(2), (text_width(21), LINE));
        page.set_style(cx, 2, "{}");
        near(page.size(2), (600.0, LINE));
    }

    #[gpui::test]
    fn min_content_is_the_widest_word(cx: &mut gpui::TestAppContext) {
        let page = text_box(cx, COLUMN, r#"{"width": "min-content"}"#, LONG);
        near(page.size(2), (widest_word_of_long(), 3.0 * LINE));
    }

    #[gpui::test]
    fn fit_content_is_the_available_width_between_min_and_max_content(cx: &mut gpui::TestAppContext) {
        let short = text_box(cx, r#"{"width": 300}"#, r#"{"width": "fit-content"}"#, HELLO_WORLD);
        near(short.size(2), (text_width(11), LINE));
        let long = text_box(cx, r#"{"width": 150}"#, r#"{"width": "fit-content"}"#, LONG);
        near(long.size(2), (150.0, 2.0 * LINE));
        let narrow = text_box(cx, r#"{"width": 40}"#, r#"{"width": "fit-content"}"#, LONG);
        near(narrow.size(2), (widest_word_of_long(), 3.0 * LINE));
    }

    #[gpui::test]
    fn fit_content_with_a_limit_clamps_it_between_min_and_max_content(cx: &mut gpui::TestAppContext) {
        let page = text_box(cx, COLUMN, r#"{"width": "fit-content(100px)"}"#, LONG);
        near(page.size(2), (100.0, 3.0 * LINE));
        page.set_style(cx, 2, r#"{"width": "fit-content(10px)"}"#);
        near(page.size(2), (widest_word_of_long(), 3.0 * LINE));
        page.set_style(cx, 2, r#"{"width": "fit-content(500px)"}"#);
        near(page.size(2), (text_width(21), LINE));
        page.set_style(cx, 2, r#"{"width": "fit-content(calc(50px + 50px))"}"#);
        near(page.size(2), (100.0, 3.0 * LINE));
    }

    #[gpui::test]
    fn a_fit_content_limit_in_percent_is_of_the_containing_block(cx: &mut gpui::TestAppContext) {
        let page = text_box(cx, r#"{"width": 300}"#, r#"{"width": "fit-content(50%)"}"#, LONG);
        near(page.size(2), (150.0, 2.0 * LINE));
        page.set_style(cx, 1, r#"{"width": 500}"#);
        near(page.size(2), (text_width(21), LINE));
    }

    #[gpui::test]
    fn a_fit_content_limit_in_em_follows_the_elements_font_size(cx: &mut gpui::TestAppContext) {
        let page = text_box(cx, COLUMN, r#"{"fontSize": 20, "width": "fit-content(15em)"}"#, LONG);
        // 20px: a character is 12px, min-content 120px, max-content 252px, and 15em is 300px. A line
        // is 27px: the ascent 20.5px and the descent 5.5px round up to 21px and 6px.
        near(page.size(2), (252.0, 27.0));
        page.set_style(cx, 2, r#"{"fontSize": 20, "width": "fit-content(10em)"}"#);
        near(page.size(2), (200.0, 54.0));
        // 10px: 10.25px and 2.75px round to 10px and 3px, a line of 13px.
        page.set_style(cx, 2, r#"{"fontSize": 10, "width": "fit-content(10em)"}"#);
        near(page.size(2), (100.0, 26.0));
    }

    #[gpui::test]
    fn min_width_min_content_keeps_a_narrow_box_from_squeezing_its_text(cx: &mut gpui::TestAppContext) {
        let page = text_box(cx, COLUMN, r#"{"width": 50, "minWidth": "min-content"}"#, LONG);
        near(page.size(2), (widest_word_of_long(), 3.0 * LINE));
    }

    #[gpui::test]
    fn max_width_max_content_caps_a_stretched_block(cx: &mut gpui::TestAppContext) {
        let page = text_box(cx, COLUMN, r#"{"maxWidth": "max-content"}"#, LONG);
        near(page.size(2), (text_width(21), LINE));
        let narrower = text_box(cx, r#"{"width": 100}"#, r#"{"maxWidth": "max-content"}"#, LONG);
        near(narrower.size(2), (100.0, 3.0 * LINE));
    }

    #[gpui::test]
    fn the_keywords_are_auto_in_the_block_axis(cx: &mut gpui::TestAppContext) {
        let plain = text_box(cx, COLUMN, r#"{"width": 120}"#, LONG);
        let expected = plain.size(2);
        for style in [
            r#"{"width": 120, "height": "max-content"}"#,
            r#"{"width": 120, "height": "min-content"}"#,
            r#"{"width": 120, "height": "fit-content(10px)"}"#,
            r#"{"width": 120, "minHeight": "max-content"}"#,
            r#"{"width": 120, "maxHeight": "fit-content"}"#,
        ] {
            let page = text_box(cx, COLUMN, style, LONG);
            near(page.size(2), expected);
        }
    }

    #[gpui::test]
    fn a_hover_width_replaces_a_base_keyword_and_a_hover_keyword_replaces_a_base_width(cx: &mut gpui::TestAppContext) {
        let page = text_box(
            cx,
            COLUMN,
            r#"{"width": "max-content", "hover": {"width": 50}}"#,
            LONG,
        );
        near(page.size(2), (text_width(21), LINE));
        hover(&page, cx, 2);
        assert_eq!(page.size(2).0, 50.0);

        let reverse = text_box(
            cx,
            COLUMN,
            r#"{"width": 50, "hover": {"width": "max-content"}}"#,
            LONG,
        );
        assert_eq!(reverse.size(2).0, 50.0);
        hover(&reverse, cx, 2);
        near(reverse.size(2), (text_width(21), LINE));

        let auto = text_box(
            cx,
            COLUMN,
            r#"{"width": "max-content", "hover": {"width": "auto"}}"#,
            LONG,
        );
        hover(&auto, cx, 2);
        assert_eq!(auto.size(2).0, 600.0);
    }

    fn refine(styles: &[&str]) -> gpui::StyleRefinement {
        let lengths = LengthContext::initial(800.0, 600.0);
        let colors = crate::color::ColorContext::root(crate::color::Scheme::Light);
        styles.iter().fold(gpui::StyleRefinement::default(), |refinement, style| {
            let style: StyleDesc = serde_json::from_str(style).unwrap();
            apply_styles(refinement, &style, &colors, &lengths, &Fonts::for_tests())
        })
    }

    #[test]
    fn a_later_apply_replaces_a_keyword_in_the_same_slot_either_way() {
        let keyword = refine(&[r#"{"width": "max-content", "minWidth": "fit-content(2em)", "maxWidth": "min-content"}"#]);
        assert_eq!(keyword.intrinsic_widths.width, Some(Some(gpui::IntrinsicSize::MaxContent)));
        assert_eq!(
            keyword.intrinsic_widths.min_width,
            Some(Some(gpui::IntrinsicSize::FitContentLimit(gpui::px(32.0).into())))
        );
        assert_eq!(keyword.intrinsic_widths.max_width, Some(Some(gpui::IntrinsicSize::MinContent)));

        let definite = refine(&[
            r#"{"width": "max-content", "minWidth": "max-content", "maxWidth": "max-content"}"#,
            r#"{"width": 50, "minWidth": "10%", "maxWidth": "calc(1em + 1px)"}"#,
        ]);
        assert_eq!(definite.intrinsic_widths.width, Some(None));
        assert_eq!(definite.intrinsic_widths.min_width, Some(None));
        assert_eq!(definite.intrinsic_widths.max_width, Some(None));
        assert_eq!(definite.size.width, Some(gpui::px(50.0).into()));

        let auto = refine(&[r#"{"width": "min-content"}"#, r#"{"width": "auto"}"#]);
        assert_eq!(auto.intrinsic_widths.width, Some(None));
        assert_eq!(auto.size.width, Some(gpui::Length::Auto));

        let back = refine(&[r#"{"width": 50}"#, r#"{"width": "min-content"}"#]);
        assert_eq!(back.intrinsic_widths.width, Some(Some(gpui::IntrinsicSize::MinContent)));
        assert_eq!(back.size.width, Some(gpui::Length::Auto));

        let untouched = refine(&[r#"{"width": "max-content"}"#, r#"{"height": 5}"#]);
        assert_eq!(untouched.intrinsic_widths.width, Some(Some(gpui::IntrinsicSize::MaxContent)));
    }

    #[test]
    fn a_height_keyword_applies_as_auto() {
        let height = refine(&[r#"{"height": "max-content", "minHeight": "min-content", "maxHeight": "fit-content"}"#]);
        assert_eq!(height.size.height, Some(gpui::Length::Auto));
        assert_eq!(height.min_size.height, Some(gpui::Length::Auto));
        assert_eq!(height.max_size.height, Some(gpui::Length::Auto));
        assert_eq!(height.intrinsic_widths, Default::default());
    }

    #[gpui::test]
    fn a_keyword_node_in_a_grid_cell_sizes_to_its_content(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, r#"{"width": 600, "display": "grid", "gridTemplateColumns": "300px 300px", "alignItems": "start"}"#),
                (2, Some(1), r#"{"width": "max-content"}"#),
                (4, Some(1), r#"{"width": "min-content"}"#),
            ],
        );
        page.add_text(cx, 3, 2, LONG);
        page.add_text(cx, 5, 4, LONG);
        near(page.size(2), (text_width(21), LINE));
        near(page.size(4), (widest_word_of_long(), 3.0 * LINE));
        near(page.offset(4, 1), (300.0, 0.0));
    }

    #[gpui::test]
    fn a_keyword_node_in_a_flex_row_leaves_the_rest_to_its_sibling(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, r#"{"width": 600, "display": "flex", "flexDirection": "row"}"#),
                (2, Some(1), r#"{"width": "max-content", "flexShrink": 0}"#),
                (4, Some(1), r#"{"flexGrow": 1}"#),
            ],
        );
        page.add_text(cx, 3, 2, HELLO_WORLD);
        near(page.size(2), (text_width(11), LINE));
        near(page.size(4), (600.0 - text_width(11), LINE));
        near(page.offset(4, 1), (text_width(11), 0.0));
    }

    /// A row of `container`, holding element 2 with `item` and text, then a growing element 4.
    fn basis_row(cx: &mut gpui::TestAppContext, container: &str, item: &str, content: &str) -> Page {
        let page = Page::new(
            cx,
            &[(1, None, container), (2, Some(1), item), (4, Some(1), r#"{"flexGrow": 1}"#)],
        );
        page.add_text(cx, 3, 2, content);
        page
    }

    const ROW: &str = r#"{"width": 600, "display": "flex", "flexDirection": "row"}"#;

    #[gpui::test]
    fn a_max_content_flex_basis_beats_the_width_and_leaves_the_rest_to_a_sibling(cx: &mut gpui::TestAppContext) {
        let page = basis_row(
            cx,
            ROW,
            r#"{"width": 20, "flexBasis": "max-content", "flexShrink": 0}"#,
            HELLO_WORLD,
        );
        near(page.size(2), (text_width(11), LINE));
        near(page.size(4), (600.0 - text_width(11), LINE));
        near(page.offset(4, 1), (text_width(11), 0.0));
    }

    #[gpui::test]
    fn a_min_content_flex_basis_wraps_the_text_to_its_widest_word(cx: &mut gpui::TestAppContext) {
        let page = basis_row(cx, ROW, r#"{"flexBasis": "min-content", "flexShrink": 0}"#, LONG);
        near(page.size(2), (widest_word_of_long(), 3.0 * LINE));
        near(page.offset(4, 1), (widest_word_of_long(), 0.0));
    }

    #[gpui::test]
    fn a_flex_basis_keyword_works_in_a_reversed_row_and_beats_a_width_keyword(cx: &mut gpui::TestAppContext) {
        let reversed = r#"{"width": 600, "display": "flex", "flexDirection": "row-reverse"}"#;
        let page = basis_row(cx, reversed, r#"{"flexBasis": "min-content", "flexShrink": 0}"#, LONG);
        near(page.size(2), (widest_word_of_long(), 3.0 * LINE));
        let both = basis_row(
            cx,
            ROW,
            r#"{"width": "min-content", "flexBasis": "max-content", "flexShrink": 0}"#,
            LONG,
        );
        near(both.size(2), (text_width(21), LINE));
    }

    #[gpui::test]
    fn a_fit_content_flex_basis_is_the_container_width_between_the_content_sizes(cx: &mut gpui::TestAppContext) {
        let page = basis_row(cx, ROW, r#"{"flexBasis": "fit-content", "flexShrink": 0}"#, LONG);
        near(page.size(2), (text_width(21), LINE));

        // Narrower than the longest line it is the container, and an item that cannot shrink stays there.
        let narrow = r#"{"width": 150, "display": "flex"}"#;
        near(basis_row(cx, narrow, r#"{"flexBasis": "fit-content", "flexShrink": 0}"#, LONG).size(2), (150.0, 2.0 * LINE));
        near(basis_row(cx, narrow, r#"{"flexBasis": "fit-content"}"#, LONG).size(2), (150.0, 2.0 * LINE));
        let narrower = r#"{"width": 20, "display": "flex"}"#;
        near(
            basis_row(cx, narrower, r#"{"flexBasis": "fit-content", "flexShrink": 0}"#, LONG).size(2),
            (widest_word_of_long(), 3.0 * LINE),
        );

        // The container's content box less the item's margins.
        let padded = r#"{"width": 190, "paddingLeft": 20, "paddingRight": 20, "display": "flex"}"#;
        near(
            basis_row(cx, padded, r#"{"flexBasis": "fit-content", "flexShrink": 0, "marginLeft": 10}"#, LONG).size(2),
            (140.0, 3.0 * LINE),
        );
    }

    #[gpui::test]
    fn a_fit_content_width_is_the_flex_base_size_of_a_row_item_without_a_basis(cx: &mut gpui::TestAppContext) {
        let narrow = r#"{"width": 150, "display": "flex"}"#;
        let page = basis_row(cx, narrow, r#"{"width": "fit-content", "flexShrink": 0}"#, LONG);
        near(page.size(2), (150.0, 2.0 * LINE));

        // The width is no limit: the item grows from it, sharing the free space with the sibling.
        let growing = basis_row(cx, ROW, r#"{"width": "fit-content", "flexGrow": 1}"#, HELLO_WORLD);
        near(growing.size(2), ((600.0 + text_width(11)) / 2.0, LINE));

        // A basis of its own wins, and the item is held up by its content only.
        let basis = basis_row(cx, narrow, r#"{"width": "fit-content", "flexBasis": 20, "flexShrink": 0}"#, LONG);
        near(basis.size(2), (widest_word_of_long(), 3.0 * LINE));
    }

    #[gpui::test]
    fn a_flex_basis_limit_is_clamped(cx: &mut gpui::TestAppContext) {
        let limited = basis_row(cx, ROW, r#"{"flexBasis": "fit-content(100px)", "flexShrink": 0}"#, LONG);
        near(limited.size(2), (100.0, 3.0 * LINE));
        limited.set_style(cx, 2, r#"{"flexBasis": "fit-content(10px)", "flexShrink": 0}"#);
        near(limited.size(2), (widest_word_of_long(), 3.0 * LINE));
        limited.set_style(cx, 2, r#"{"flexBasis": "fit-content(500px)", "flexShrink": 0}"#);
        near(limited.size(2), (text_width(21), LINE));
        limited.set_style(cx, 2, r#"{"flexBasis": "fit-content(25%)", "flexShrink": 0}"#);
        near(limited.size(2), (150.0, 2.0 * LINE));
    }

    #[gpui::test]
    fn a_content_flex_basis_ignores_the_width_and_is_clamped_by_the_limits(cx: &mut gpui::TestAppContext) {
        let page = basis_row(cx, ROW, r#"{"width": 50, "flexBasis": "content", "flexShrink": 0}"#, LONG);
        near(page.size(2), (text_width(21), LINE));
        page.set_style(cx, 2, r#"{"width": 50, "flexBasis": "content", "flexShrink": 0, "maxWidth": 60}"#);
        near(page.size(2), (60.0, 3.0 * LINE));
        page.set_style(cx, 2, r#"{"width": 50, "flexBasis": "content", "flexShrink": 0, "minWidth": 300}"#);
        near(page.size(2), (300.0, LINE));
        // The basis of a flex item is also read from `flex`.
        page.set_style(cx, 2, r#"{"width": 50, "flex": "0 0 content"}"#);
        near(page.size(2), (text_width(21), LINE));
    }

    #[gpui::test]
    fn a_flex_basis_keyword_is_content_along_a_column_and_nothing_in_a_block(cx: &mut gpui::TestAppContext) {
        let column = r#"{"width": 600, "display": "flex", "flexDirection": "column"}"#;
        let reversed = r#"{"width": 600, "display": "flex", "flexDirection": "column-reverse"}"#;
        for parent in [column, reversed] {
            for keyword in ["content", "min-content", "max-content", "fit-content", "fit-content(50px)"] {
                // The height is not the basis: the content height at the width the item gets is.
                let item = format!(r#"{{"flexBasis": "{keyword}", "height": 100, "flexShrink": 0}}"#);
                let page = text_box(cx, parent, &item, LONG);
                near(page.size(2), (600.0, LINE));
            }
            let auto = text_box(cx, parent, r#"{"flexBasis": "auto", "height": 100, "flexShrink": 0}"#, LONG);
            near(auto.size(2), (600.0, 100.0));
        }
        for keyword in ["content", "min-content", "max-content", "fit-content", "fit-content(50px)"] {
            let item = format!(r#"{{"flexBasis": "{keyword}"}}"#);
            near(text_box(cx, r#"{"width": 600, "display": "block"}"#, &item, LONG).size(2), (600.0, LINE));
        }
    }

    #[gpui::test]
    fn a_column_item_with_a_content_basis_wraps_to_its_width(cx: &mut gpui::TestAppContext) {
        let column = r#"{"width": 150, "display": "flex", "flexDirection": "column"}"#;
        near(text_box(cx, column, r#"{"flexBasis": "content", "flexShrink": 0}"#, LONG).size(2), (150.0, 2.0 * LINE));
    }

    #[gpui::test]
    fn a_hover_flex_basis_replaces_a_base_keyword_and_the_other_way_round(cx: &mut gpui::TestAppContext) {
        let page = basis_row(
            cx,
            ROW,
            r#"{"flexBasis": "max-content", "flexShrink": 0, "hover": {"flexBasis": 120}}"#,
            LONG,
        );
        near(page.size(2), (text_width(21), LINE));
        hover(&page, cx, 2);
        assert_eq!(page.size(2).0, 120.0);

        let reverse = basis_row(
            cx,
            ROW,
            r#"{"flexBasis": 120, "flexShrink": 0, "hover": {"flexBasis": "max-content"}}"#,
            LONG,
        );
        assert_eq!(reverse.size(2).0, 120.0);
        hover(&reverse, cx, 2);
        near(reverse.size(2), (text_width(21), LINE));
    }

    #[gpui::test]
    fn set_style_swaps_a_flex_basis_keyword_for_a_length_and_back(cx: &mut gpui::TestAppContext) {
        let page = basis_row(cx, ROW, r#"{"flexBasis": "min-content", "flexShrink": 0}"#, LONG);
        near(page.size(2), (widest_word_of_long(), 3.0 * LINE));
        page.set_style(cx, 2, r#"{"flexBasis": 120, "flexShrink": 0}"#);
        near(page.size(2), (120.0, 3.0 * LINE));
        page.set_style(cx, 2, r#"{"flexBasis": "max-content", "flexShrink": 0}"#);
        near(page.size(2), (text_width(21), LINE));
        page.set_style(cx, 2, r#"{"flexBasis": "auto", "flexShrink": 0}"#);
        near(page.size(2), (text_width(21), LINE));
        page.set_style(cx, 2, r#"{"flexBasis": "min-content", "flexShrink": 0}"#);
        page.set_style(cx, 2, r#"{"flexShrink": 0}"#);
        near(page.size(2), (text_width(21), LINE));
    }

    #[test]
    fn a_later_apply_replaces_a_flex_basis_keyword_either_way() {
        let keyword = refine(&[r#"{"flexBasis": "fit-content(2em)"}"#]);
        assert_eq!(
            keyword.intrinsic_widths.flex_basis,
            Some(Some(gpui::FlexBasisKeyword::FitContentLimit(gpui::px(32.0).into())))
        );
        assert_eq!(keyword.flex_basis, Some(gpui::Length::Auto));

        for replacement in [r#"{"flexBasis": 50}"#, r#"{"flexBasis": "auto"}"#, r#"{"flexBasis": "calc(1em + 1%)"}"#] {
            let cleared = refine(&[r#"{"flexBasis": "max-content"}"#, replacement]);
            assert_eq!(cleared.intrinsic_widths.flex_basis, Some(None), "{replacement}");
        }
        let back = refine(&[r#"{"flexBasis": 50}"#, r#"{"flexBasis": "min-content"}"#]);
        assert_eq!(back.intrinsic_widths.flex_basis, Some(Some(gpui::FlexBasisKeyword::MinContent)));
        assert_eq!(back.flex_basis, Some(gpui::Length::Auto));

        let untouched = refine(&[r#"{"flexBasis": "max-content"}"#, r#"{"width": 5}"#]);
        assert_eq!(untouched.intrinsic_widths.flex_basis, Some(Some(gpui::FlexBasisKeyword::MaxContent)));
        assert_eq!(untouched.intrinsic_widths.width, Some(None));
    }

    #[gpui::test]
    fn a_resize_observer_and_the_bounds_report_the_resolved_keyword_width(cx: &mut gpui::TestAppContext) {
        let payloads = Arc::new(Mutex::new(Vec::<EventPayload>::new()));
        let sink = payloads.clone();
        let page = Page::with_events(
            cx,
            &[(1, None, COLUMN), (2, Some(1), r#"{"width": "max-content", "padding": 5}"#)],
            &[(2, crate::observers::RESIZE_EVENT)],
            Some(Arc::new(move |payload| sink.lock().unwrap().push(payload))),
        );
        page.add_text(cx, 3, 2, LONG);
        cx.run_until_parked();
        near(page.size(2), (text_width(21) + 10.0, LINE + 10.0));
        let payloads = payloads.lock().unwrap();
        let observation = payloads
            .iter()
            .rev()
            .find_map(|payload| payload.observation.as_ref())
            .expect("the observer reported");
        assert_eq!(
            (observation.content_width, observation.content_height),
            (text_width(21), LINE)
        );
    }

    mod natural_width {
        use super::*;

        const ROW: &str = r#"{"display": "flex", "width": 400, "height": 100}"#;
        const CONTENT: &str = r#"{"width": 120, "height": 10, "flexShrink": 0}"#;
        const OPEN_KEYWORDS: &str = r#""interpolateSize": "allow-keywords""#;

        /// Element 2 holds a 120px box; the clock stands still until `step`.
        fn page(cx: &mut gpui::TestAppContext, style: &str) -> Page {
            let page = Page::new(cx, &[(1, None, ROW), (2, Some(1), style), (3, Some(2), CONTENT)]);
            page.window.update(cx, |view, _, _| view.clock.pause()).unwrap();
            page
        }

        fn set_motion(page: &Page, cx: &mut gpui::TestAppContext, description: serde_json::Value) {
            page.tree.lock().unwrap().set_custom_prop(2, "motion".to_owned(), description);
            page.draw(cx);
        }

        /// Draws a frame `millis` later.
        fn step(page: &Page, cx: &mut gpui::TestAppContext, millis: f64) {
            page.window.update(cx, |view, _, _| view.clock.fast_forward_ms(millis)).unwrap();
            page.draw(cx);
        }

        fn natural_width(page: &Page, cx: &mut gpui::TestAppContext, id: u64) -> Option<f32> {
            page.window
                .update(cx, |view, _, _| {
                    view.measurements
                        .get(id)
                        .expect("the element is measured")
                        .natural_width
                        .map(f32::from)
                })
                .unwrap()
        }

        fn open_width() -> serde_json::Value {
            serde_json::json!({
                "initial": { "width": 0 },
                "animate": { "width": "auto" },
                "transition": { "duration": 1.0, "ease": "linear" }
            })
        }

        #[gpui::test]
        fn a_motion_width_runs_from_zero_to_the_content_width_and_ends_on_auto(cx: &mut gpui::TestAppContext) {
            let page = page(cx, r#"{"display": "flex"}"#);
            set_motion(&page, cx, open_width());
            // The first frame has nothing measured: it holds the start.
            near(page.size(2), (0.0, 100.0));
            // The next one has the width, and the clock started at the style change.
            step(&page, cx, 500.0);
            near(page.size(2), (60.0, 100.0));
            assert_eq!(natural_width(&page, cx, 2), Some(120.0));
            step(&page, cx, 500.0);
            near(page.size(2), (120.0, 100.0));
            step(&page, cx, 500.0);
            near(page.size(2), (120.0, 100.0));
        }

        /// The width at each of two frames 16ms apart after the style changed.
        fn first_frames(page: &Page, cx: &mut gpui::TestAppContext, description: serde_json::Value) -> [f64; 3] {
            set_motion(page, cx, description);
            let mut widths = [page.size(2).0, 0.0, 0.0];
            for width in &mut widths[1..] {
                step(page, cx, 16.0);
                *width = page.size(2).0;
            }
            widths
        }

        fn linear_width(from: serde_json::Value, to: serde_json::Value) -> serde_json::Value {
            serde_json::json!({
                "initial": { "width": from },
                "animate": { "width": to },
                "transition": { "duration": 0.1, "ease": "linear" }
            })
        }

        #[gpui::test]
        fn an_auto_width_animation_is_as_far_along_as_a_px_one_on_the_frame_after_the_change(
            cx: &mut gpui::TestAppContext,
        ) {
            let px = first_frames(&page(cx, r#"{"display": "flex"}"#), cx, linear_width(0.into(), 120.into()));
            let auto = first_frames(&page(cx, r#"{"display": "flex"}"#), cx, linear_width(0.into(), "auto".into()));
            assert_eq!(auto[0], 0.0);
            for (frame, (auto, px)) in auto.iter().zip(px).enumerate() {
                assert!((auto - px).abs() < 0.01, "frame {frame}: auto {auto}, px {px}");
            }
            assert!(auto[1] > 0.0, "the first frame after the change already moved");
        }

        #[gpui::test]
        fn auto_ends_as_the_content_width_when_the_content_changes(cx: &mut gpui::TestAppContext) {
            let page = page(cx, r#"{"display": "flex"}"#);
            set_motion(&page, cx, open_width());
            step(&page, cx, 0.0);
            step(&page, cx, 1000.0);
            near(page.size(2), (120.0, 100.0));
            page.set_style(cx, 3, r#"{"width": 200, "height": 10, "flexShrink": 0}"#);
            near(page.size(2), (200.0, 100.0));
        }

        #[gpui::test]
        fn only_an_element_that_animates_width_toward_auto_is_measured_for_it(cx: &mut gpui::TestAppContext) {
            let page = page(cx, r#"{"display": "flex"}"#);
            set_motion(
                &page,
                cx,
                serde_json::json!({ "initial": { "opacity": 0 }, "animate": { "opacity": 1 }, "transition": { "duration": 1.0 } }),
            );
            step(&page, cx, 10.0);
            assert_eq!(natural_width(&page, cx, 2), None);

            set_motion(
                &page,
                cx,
                serde_json::json!({ "animate": { "width": 100 }, "transition": { "duration": 1.0 } }),
            );
            step(&page, cx, 10.0);
            assert_eq!(natural_width(&page, cx, 2), None);

            set_motion(&page, cx, open_width());
            step(&page, cx, 10.0);
            assert_eq!(natural_width(&page, cx, 2), Some(120.0));

            // Settled on auto, nothing follows it any more.
            step(&page, cx, 2000.0);
            step(&page, cx, 10.0);
            step(&page, cx, 10.0);
            assert_eq!(natural_width(&page, cx, 2), None);
        }

        #[gpui::test]
        fn a_transition_toward_an_auto_width_needs_allow_keywords_to_measure_and_run(cx: &mut gpui::TestAppContext) {
            let closed = format!(r#"{{"display": "flex", "width": 0, {OPEN_KEYWORDS}, "transition": "width 1s linear"}}"#);
            let open = format!(r#"{{"display": "flex", {OPEN_KEYWORDS}, "transition": "width 1s linear"}}"#);
            let page = page(cx, &closed);
            assert_eq!(natural_width(&page, cx, 2), Some(120.0));
            near(page.size(2), (0.0, 100.0));

            page.set_style(cx, 2, &open);
            near(page.size(2), (0.0, 100.0));
            step(&page, cx, 500.0);
            near(page.size(2), (60.0, 100.0));
            step(&page, cx, 500.0);
            near(page.size(2), (120.0, 100.0));
            step(&page, cx, 500.0);
            near(page.size(2), (120.0, 100.0));

            let numeric = r#"{"display": "flex", "width": 0, "transition": "width 1s linear"}"#;
            let page = self::page(cx, numeric);
            assert_eq!(natural_width(&page, cx, 2), None);
            page.set_style(cx, 2, r#"{"display": "flex", "transition": "width 1s linear"}"#);
            step(&page, cx, 500.0);
            near(page.size(2), (120.0, 100.0));
        }

        #[gpui::test]
        fn a_transition_of_another_property_does_not_measure_the_width(cx: &mut gpui::TestAppContext) {
            let page = page(
                cx,
                &format!(r#"{{"display": "flex", {OPEN_KEYWORDS}, "transition": "opacity 1s linear"}}"#),
            );
            assert_eq!(natural_width(&page, cx, 2), None);
        }

        #[gpui::test]
        fn a_css_animation_of_width_runs_to_the_content_width(cx: &mut gpui::TestAppContext) {
            let page = page(cx, r#"{"display": "flex"}"#);
            page.window
                .update(cx, |view, _, _| {
                    view.keyframes
                        .define("open", r#"{ "from": { "width": 0 }, "to": { "width": "auto" } }"#)
                        .unwrap();
                })
                .unwrap();
            page.set_style(
                cx,
                2,
                &format!(r#"{{"display": "flex", {OPEN_KEYWORDS}, "animation": "open 1s linear forwards"}}"#),
            );
            step(&page, cx, 500.0);
            assert_eq!(natural_width(&page, cx, 2), Some(120.0));
            step(&page, cx, 0.0);
            near(page.size(2), (60.0, 100.0));
            step(&page, cx, 600.0);
            near(page.size(2), (120.0, 100.0));
        }
    }

    #[gpui::test]
    fn a_container_query_applies_in_the_first_frame(cx: &mut gpui::TestAppContext) {
        let page = Page::new(
            cx,
            &[
                (1, None, r#"{"width": 500}"#),
                (2, Some(1), r#"{"containerType": "inline-size", "width": "100%"}"#),
                (3, Some(2), r#"{"height": 20, "width": 100, "@container": {"(min-width: 400px)": {"width": 300}}}"#),
            ],
        );
        assert_eq!(page.size(3), (300.0, 20.0));
    }
}

/// A span's `fontSize` and `lineHeight` through a real layout: the height of the
/// container is the sum of the heights of its rows.
#[cfg(test)]
mod inline_run_size_tests {
    use super::*;

    const TOLERANCE: f64 = 0.5;

    /// A container (id 1) of `style` holding `text`, then a span (id 3) of
    /// `span_style` holding `span_text`. Returns the container's height.
    fn height_of(
        cx: &mut gpui::TestAppContext,
        style: &str,
        text: &str,
        span_style: &str,
        span_text: &str,
    ) -> f64 {
        let tree = Arc::new(Mutex::new(RetainedTree::new()));
        {
            let mut tree = tree.lock().unwrap();
            let container: StyleDesc = serde_json::from_str(style).unwrap();
            tree.create_element(1, "div".to_owned());
            tree.set_style_desc(1, container);
            tree.set_root(1);
            tree.create_element(2, "#text".to_owned());
            tree.set_text(2, text.to_owned());
            tree.append_child(1, 2);
            tree.create_element(3, "span".to_owned());
            let span: StyleDesc = serde_json::from_str(span_style).unwrap();
            tree.set_style_desc(3, span);
            tree.append_child(1, 3);
            tree.create_element(4, "#text".to_owned());
            tree.set_text(4, span_text.to_owned());
            tree.append_child(3, 4);
        }
        let window = cx.add_window(|window, _| {
            crate::events::enable_dom_hit_testing(window);
            crate::layout::container::allow_redraw_passes(window);
            GpuixView::new(
                tree,
                None,
                "test".to_owned(),
                SharedSelection::default(),
                crate::events::state::PointerRequests::default(),
            )
        });
        cx.update_window(window.into(), |_, window, app| {
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
        crate::automation::get_bounds(window.window_id(), 1).expect("the container was painted").height
    }

    const CONTAINER: &str = r#"{"width": 120, "fontSize": 10, "lineHeight": 1.5}"#;

    fn assert_height(measured: f64, expected: f64) {
        assert!(
            (measured - expected).abs() <= TOLERANCE,
            "expected a height of {expected}px but measured {measured}px"
        );
    }

    #[gpui::test]
    fn a_larger_span_makes_its_row_as_tall_as_its_own_line_box(cx: &mut gpui::TestAppContext) {
        let plain = height_of(cx, CONTAINER, "a ", r#"{}"#, "b");
        assert_height(plain, 15.0);
        let sized = height_of(cx, CONTAINER, "a ", r#"{"fontSize": 30}"#, "b");
        assert_height(sized, 45.0);
    }

    #[gpui::test]
    fn a_span_line_height_without_a_font_size_sets_its_rows_height(cx: &mut gpui::TestAppContext) {
        let tall = height_of(cx, CONTAINER, "a ", r#"{"lineHeight": 3}"#, "b");
        assert_height(tall, 30.0);
        let length = height_of(cx, CONTAINER, "a ", r#"{"lineHeight": "4em"}"#, "b");
        assert_height(length, 40.0);
    }

    #[gpui::test]
    fn sized_text_wraps_where_it_ends_and_the_rows_add_up(cx: &mut gpui::TestAppContext) {
        let words = "word word word word word word";
        let plain = height_of(cx, CONTAINER, "", r#"{}"#, words);
        let sized = height_of(cx, CONTAINER, "", r#"{"fontSize": 30}"#, words);
        let plain_rows = (plain / 15.0).round();
        let sized_rows = (sized / 45.0).round();
        assert_height(plain, plain_rows * 15.0);
        assert_height(sized, sized_rows * 45.0);
        assert!(
            sized_rows > plain_rows,
            "the large text wraps earlier: {sized_rows} rows against {plain_rows}"
        );
    }

    /// What `spans_painted` measured.
    struct Spans {
        container: crate::automation::ElementBounds,
        spans: Vec<crate::automation::ElementBounds>,
        /// The ascent and descent of the font of the text at each of the sizes asked for, each
        /// rounded to a whole pixel as Chrome does.
        metrics: Vec<(f64, f64)>,
    }

    /// A container (id 1) of `style` that holds `spans`, each a span of its style
    /// around its text, and the bounds the painted spans report.
    fn spans_painted(
        cx: &mut gpui::TestAppContext,
        style: &str,
        spans: &[(&str, &str)],
        sizes: &[f32],
    ) -> Spans {
        let tree = Arc::new(Mutex::new(RetainedTree::new()));
        {
            let mut tree = tree.lock().unwrap();
            let container: StyleDesc = serde_json::from_str(style).unwrap();
            tree.create_element(1, "div".to_owned());
            tree.set_style_desc(1, container);
            tree.set_root(1);
            for (ix, (span_style, text)) in spans.iter().enumerate() {
                let (span, text_id) = (10 + 2 * ix as u64, 11 + 2 * ix as u64);
                tree.create_element(span, "span".to_owned());
                let span_style: StyleDesc = serde_json::from_str(span_style).unwrap();
                tree.set_style_desc(span, span_style);
                tree.append_child(1, span);
                tree.create_element(text_id, "#text".to_owned());
                tree.set_text(text_id, (*text).to_owned());
                tree.append_child(span, text_id);
            }
        }
        let window = cx.add_window(|window, _| {
            crate::events::enable_dom_hit_testing(window);
            crate::layout::container::allow_redraw_passes(window);
            GpuixView::new(
                tree,
                None,
                "test".to_owned(),
                SharedSelection::default(),
                crate::events::state::PointerRequests::default(),
            )
        });
        let metrics = cx
            .update_window(window.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
                let text_system = app.text_system().clone();
                let font = text_system.resolve_font(&window.text_style().font());
                let scale_factor = window.scale_factor();
                sizes
                    .iter()
                    .map(|size| {
                        let size = gpui::px(*size);
                        let line_box = text_system.line_box(font, size, scale_factor);
                        (
                            f64::from(f32::from(line_box.ascent)),
                            f64::from(f32::from(line_box.descent)),
                        )
                    })
                    .collect()
            })
            .unwrap();
        Spans {
            container: crate::automation::get_bounds(window.window_id(), 1).expect("the container was painted"),
            spans: (0..spans.len())
                .map(|ix| {
                    crate::automation::get_bounds(window.window_id(), 10 + 2 * ix as u64)
                        .expect("the span was painted")
                })
                .collect(),
            metrics,
        }
    }

    fn assert_near(measured: f64, expected: f64, what: &str) {
        assert!(
            (measured - expected).abs() <= TOLERANCE,
            "expected {what} of {expected}px but measured {measured}px"
        );
    }

    #[gpui::test]
    fn a_span_with_a_font_size_has_the_content_area_of_its_own_font(cx: &mut gpui::TestAppContext) {
        let painted = spans_painted(
            cx,
            CONTAINER,
            &[(r#"{"fontSize": 30}"#, "big")],
            &[10.0, 30.0],
        );
        let (ascent, descent) = painted.metrics[1];
        let span = painted.spans[0];
        assert_near(span.height, ascent + descent, "a height");
        // The only thing on the row, so its line box is 45px and its font is
        // centred in it, with the half-leading above it rounded down.
        assert_near(
            span.y - painted.container.y,
            ((45.0 - ascent - descent) / 2.0_f64).floor(),
            "a top",
        );
    }

    #[gpui::test]
    fn spans_of_different_sizes_in_one_row_each_keep_their_own_content_area_on_one_baseline(
        cx: &mut gpui::TestAppContext,
    ) {
        let painted = spans_painted(
            cx,
            CONTAINER,
            &[(r#"{"fontSize": 30}"#, "big"), (r#"{}"#, "s")],
            &[10.0, 30.0],
        );
        let ((small_ascent, small_descent), (big_ascent, big_descent)) =
            (painted.metrics[0], painted.metrics[1]);
        let (big, small) = (painted.spans[0], painted.spans[1]);
        assert_near(big.height, big_ascent + big_descent, "the height of the big span");
        assert_near(small.height, small_ascent + small_descent, "the height of the small span");
        assert_near(
            (small.y + small_ascent) - (big.y + big_ascent),
            0.0,
            "the baselines to differ",
        );
        assert_near(
            painted.container.height,
            45.0,
            "the height of the row, which the big span sets",
        );
    }

    /// A container (id 1) of three spans (ids 3, 5 and 7), a large one and two of the
    /// size of the container, each of which is alone on its row after the first.
    /// Returns what `boxes_under` says for each of the points `probe` is given, with the
    /// layout the paragraph was painted in.
    fn hits_over(
        cx: &mut gpui::TestAppContext,
        probe: impl Fn(&gpui::TextLayout, gpui::WindowId) -> Vec<gpui::Point<gpui::Pixels>>,
    ) -> (gpui::TextLayout, Vec<Vec<u64>>) {
        let tree = Arc::new(Mutex::new(RetainedTree::new()));
        {
            let mut tree = tree.lock().unwrap();
            let container: StyleDesc = serde_json::from_str(CONTAINER).unwrap();
            tree.create_element(1, "div".to_owned());
            tree.set_style_desc(1, container);
            tree.set_root(1);
            for (span, style, text) in [
                (3, r#"{"fontSize": 30}"#, "Big "),
                (5, r#"{}"#, "bbbbbbbbbbbbbbbb "),
                (7, r#"{}"#, "cccccccccccccccc"),
            ] {
                tree.create_element(span, "span".to_owned());
                let style: StyleDesc = serde_json::from_str(style).unwrap();
                tree.set_style_desc(span, style);
                tree.append_child(1, span);
                tree.create_element(span + 1, "#text".to_owned());
                tree.set_text(span + 1, text.to_owned());
                tree.append_child(span, span + 1);
            }
        }
        let window = cx.add_window(|window, _| {
            crate::events::enable_dom_hit_testing(window);
            crate::layout::container::allow_redraw_passes(window);
            GpuixView::new(
                tree,
                None,
                "test".to_owned(),
                SharedSelection::default(),
                crate::events::state::PointerRequests::default(),
            )
        });
        cx.update_window(window.into(), |_, window, app| {
            window.refresh();
            window.draw(app).clear(app);
            let id = window.window_handle().window_id();
            let layout = crate::text::inline_hit::painted_layout(id, 1);
            let hits = probe(&layout, id)
                .into_iter()
                .map(|point| {
                    crate::text::inline_hit::boxes_under(id, 1, point)
                        .into_iter()
                        .map(|(id, _)| id)
                        .collect()
                })
                .collect();
            (layout, hits)
        })
        .unwrap()
    }

    #[gpui::test]
    fn the_pointer_is_on_the_span_of_the_row_it_is_in_when_rows_differ_in_height(
        cx: &mut gpui::TestAppContext,
    ) {
        let top = |window, span: u64| crate::automation::get_bounds(window, span).unwrap().y as f32;
        let height = |window, span: u64| crate::automation::get_bounds(window, span).unwrap().height as f32;
        // The pointer over the first glyph of a row, `y` below the top of the window.
        let at = |layout: &gpui::TextLayout, y: f32| {
            gpui::point(layout.bounds().left() + gpui::px(3.0), gpui::px(y))
        };
        let (layout, hits) = hits_over(cx, |layout, window| {
            vec![
                // The large span's content area is in the first, 45px, row. Under
                // rows of 15px, these points are in the rows that follow it.
                at(layout, top(window, 3) + height(window, 3) / 2.0),
                at(layout, top(window, 3) + height(window, 3) - 1.0),
                // Under the content area of the large span, in the line box of its row.
                at(layout, 44.0),
                // The content area of the span of the next row, just past the end of the
                // tall one, and the line box over it.
                at(layout, top(window, 5) + 0.5),
                at(layout, top(window, 5) - 0.5),
                at(layout, top(window, 7) + height(window, 7) / 2.0),
            ]
        });
        let text = layout.text();
        let row_of = |word: &str| {
            // The byte after the first of a row: the first is also the end of the row before.
            layout.row_for_index(text.find(word).unwrap() + 1).unwrap()
        };
        let rows = [row_of("Big"), row_of("bbbb"), row_of("cccc")];
        assert_height(f64::from(f32::from(rows[0].height)), 45.0);
        assert_height(f64::from(f32::from(rows[1].height)), 15.0);
        assert_height(f64::from(f32::from(rows[2].height)), 15.0);
        assert_near(
            f64::from(f32::from(rows[1].top - rows[0].top)),
            45.0,
            "the second row to start under the first",
        );
        assert_near(
            f64::from(f32::from(rows[2].top - rows[1].top)),
            15.0,
            "the third row to start under the second",
        );
        assert_eq!(hits, [vec![3], vec![3], vec![], vec![5], vec![], vec![7]]);
    }

    #[gpui::test]
    fn a_container_line_height_in_px_is_not_scaled_by_a_larger_span(cx: &mut gpui::TestAppContext) {
        let container = r#"{"width": 120, "fontSize": 10, "lineHeight": "24px"}"#;
        let sized = height_of(cx, container, "a ", r#"{"fontSize": 30}"#, "b");
        // The span's 24px line box is centred on its own, larger, font, so the
        // row is taller than 24px by the difference of the baselines, and far
        // from the 45px that a multiplier would give.
        assert!(
            sized >= 24.0 - TOLERANCE && sized < 40.0,
            "expected a row near 24px but measured {sized}px"
        );
    }
}

/// The flags `build_element` sets for stacking, through a real build and paint: the order the
/// text of each box is painted in is the paint order.
#[cfg(test)]
mod stacking_build_tests {
    use super::*;

    fn labelled(tree: &mut RetainedTree, id: u64, parent: u64, style: &str, label: &str) {
        let style: StyleDesc = serde_json::from_str(style).unwrap();
        tree.create_element(id, "div".to_owned());
        tree.set_style_desc(id, style);
        tree.append_child(parent, id);
        tree.create_element(id + 100, "#text".to_owned());
        tree.set_text(id + 100, label.to_owned());
        tree.append_child(id, id + 100);
    }

    /// `1` is the window root with `a`, a 200 box holding `b`, and `c` after it, which overlaps
    /// `a` where `b` is also: the point (150, 150).
    struct Scene {
        window: gpui::WindowHandle<GpuixView>,
        tree: Arc<Mutex<RetainedTree>>,
        painted: Vec<String>,
    }

    impl Scene {
        fn new(cx: &mut gpui::TestAppContext, root: &str, a: &str, b: &str, c: &str) -> Scene {
            Scene::with(cx, root, a, b, c, |_| {})
        }

        /// `extra` adds more nodes under `b` (id 3).
        fn with(
            cx: &mut gpui::TestAppContext,
            root: &str,
            a: &str,
            b: &str,
            c: &str,
            extra: impl FnOnce(&mut RetainedTree),
        ) -> Scene {
            let tree = Arc::new(Mutex::new(RetainedTree::new()));
            {
                let mut tree = tree.lock().unwrap();
                let root: StyleDesc = serde_json::from_str(root).unwrap();
                tree.create_element(1, "div".to_owned());
                tree.set_style_desc(1, root);
                tree.set_root(1);
                labelled(&mut tree, 2, 1, a, "a");
                labelled(&mut tree, 3, 2, b, "b");
                labelled(&mut tree, 4, 1, c, "c");
                extra(&mut tree);
            }
            let window = cx.add_window(|window, _| {
                crate::events::enable_dom_hit_testing(window);
                crate::layout::container::allow_redraw_passes(window);
                GpuixView::new(
                    tree.clone(),
                    None,
                    "test".to_owned(),
                    SharedSelection::default(),
                    crate::events::state::PointerRequests::default(),
                )
            });
            cx.update_window(window.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
            })
            .unwrap();
            Scene { window, tree, painted: crate::text::painted_text(window.window_id()) }
        }

        /// The elements under (150, 150), topmost first, as the hit test of the painted frame
        /// finds them.
        fn hit_chain(&self, cx: &mut gpui::TestAppContext) -> Vec<u64> {
            gpui::VisualTestContext::from_window(self.window.into(), cx).simulate_mouse_move(
                gpui::point(gpui::px(150.0), gpui::px(150.0)),
                None,
                Default::default(),
            );
            cx.update_window(self.window.into(), |_, window, _| {
                crate::events::ids::host_hit_chain(window)
                    .into_iter()
                    .map(|hit| hit.id)
                    .collect()
            })
            .unwrap()
        }

        /// Every element under the same point, topmost first, from the retained tree. Its first
        /// is the target the frame hit tests.
        fn elements_at(&self) -> Vec<u64> {
            let id = self.window.window_id();
            let tree = self.tree.lock().unwrap();
            tree.elements_at(150.0, 150.0, &|element| crate::automation::get_bounds(id, element))
        }
    }

    const ROOT: &str = r#"{"width": 400, "height": 400}"#;
    const A: &str = r#"{"width": 200, "height": 200}"#;
    const FLEX_A: &str = r#"{"display": "flex", "width": 200, "height": 200}"#;
    const GRID_A: &str = r#"{"display": "grid", "width": 200, "height": 200}"#;
    const C: &str = r#"{"width": 200, "height": 200, "marginTop": -100, "marginLeft": 100}"#;

    #[gpui::test]
    fn a_z_indexed_descendant_paints_after_a_later_sibling(cx: &mut gpui::TestAppContext) {
        let b = r#"{"position": "absolute", "zIndex": 5, "left": 120, "top": 120, "width": 100, "height": 100}"#;
        assert_eq!(Scene::new(cx, ROOT, A, b, C).painted, ["a", "c", "b"]);
    }

    #[gpui::test]
    fn a_static_box_with_a_z_index_stays_in_tree_order(cx: &mut gpui::TestAppContext) {
        let b = r#"{"zIndex": 5, "width": 100, "height": 100}"#;
        assert_eq!(Scene::new(cx, ROOT, A, b, C).painted, ["a", "b", "c"]);
    }

    const ITEM: &str = r#"{"zIndex": 5, "width": 180, "height": 180}"#;

    #[gpui::test]
    fn a_flex_item_with_a_z_index_paints_and_hits_above_a_later_sibling_of_its_container(
        cx: &mut gpui::TestAppContext,
    ) {
        let scene = Scene::new(cx, ROOT, FLEX_A, ITEM, C);
        assert_eq!(scene.painted, ["a", "c", "b"]);
        assert_eq!(scene.hit_chain(cx), [3, 2, 1]);
        assert_eq!(scene.elements_at(), [3, 4, 2, 1]);
    }

    #[gpui::test]
    fn a_grid_item_with_a_z_index_paints_and_hits_above_a_later_sibling_of_its_container(
        cx: &mut gpui::TestAppContext,
    ) {
        let scene = Scene::new(cx, ROOT, GRID_A, ITEM, C);
        assert_eq!(scene.painted, ["a", "c", "b"]);
        assert_eq!(scene.hit_chain(cx), [3, 2, 1]);
        assert_eq!(scene.elements_at(), [3, 4, 2, 1]);
    }

    #[gpui::test]
    fn a_flex_item_with_z_index_auto_or_in_a_block_stays_in_tree_order(cx: &mut gpui::TestAppContext) {
        let auto = r#"{"width": 180, "height": 180}"#;
        let scene = Scene::new(cx, ROOT, FLEX_A, auto, C);
        assert_eq!(scene.painted, ["a", "b", "c"]);
        assert_eq!(scene.hit_chain(cx), [4, 1]);
        assert_eq!(scene.elements_at(), [4, 3, 2, 1]);

        let scene = Scene::new(cx, ROOT, A, ITEM, C);
        assert_eq!(scene.painted, ["a", "b", "c"]);
        assert_eq!(scene.hit_chain(cx), [4, 1]);
    }

    #[gpui::test]
    fn a_flex_item_with_a_negative_z_index_paints_below_the_in_flow_boxes(cx: &mut gpui::TestAppContext) {
        let below = r#"{"zIndex": -1, "width": 180, "height": 180}"#;
        let scene = Scene::new(cx, ROOT, FLEX_A, below, C);
        assert_eq!(scene.painted, ["b", "a", "c"]);
        assert_eq!(scene.hit_chain(cx), [4, 1]);
        assert_eq!(scene.elements_at(), [4, 2, 3, 1]);
    }

    #[gpui::test]
    fn a_flex_item_with_a_z_index_traps_what_is_inside_it(cx: &mut gpui::TestAppContext) {
        // x is positioned with the highest index, but belongs to b, which is a context.
        let scene = Scene::with(cx, ROOT, FLEX_A, ITEM, C, |tree| {
            labelled(
                tree,
                5,
                3,
                r#"{"position": "absolute", "zIndex": 100, "left": 0, "top": 0, "width": 20, "height": 20}"#,
                "x",
            );
        });
        assert_eq!(scene.painted, ["a", "c", "b", "x"]);
    }

    const FADED: &str = r#"{"opacity": 0.5, "width": 180, "height": 180}"#;

    #[gpui::test]
    fn a_translucent_static_box_paints_and_hits_in_the_positioned_layer(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, ROOT, A, FADED, C);
        assert_eq!(scene.painted, ["a", "c", "b"]);
        assert_eq!(scene.hit_chain(cx), [3, 2, 1]);
        assert_eq!(scene.elements_at(), [3, 4, 2, 1]);
    }

    #[gpui::test]
    fn a_box_with_full_opacity_stays_in_tree_order(cx: &mut gpui::TestAppContext) {
        let opaque = r#"{"opacity": 1, "width": 180, "height": 180}"#;
        let scene = Scene::new(cx, ROOT, A, opaque, C);
        assert_eq!(scene.painted, ["a", "b", "c"]);
        assert_eq!(scene.hit_chain(cx), [4, 1]);
    }

    #[gpui::test]
    fn a_translucent_box_is_a_context_of_its_own(cx: &mut gpui::TestAppContext) {
        let scene = Scene::with(cx, ROOT, A, FADED, C, |tree| {
            labelled(
                tree,
                5,
                3,
                r#"{"position": "absolute", "zIndex": 100, "left": 0, "top": 0, "width": 20, "height": 20}"#,
                "x",
            );
        });
        // x comes right after b, not after c's positioned peers: it is inside b.
        assert_eq!(scene.painted, ["a", "c", "b", "x"]);
    }

    #[gpui::test]
    fn a_translucent_flex_item_takes_its_z_index(cx: &mut gpui::TestAppContext) {
        // z-index applies to the item, so it is not at 0 with the positioned boxes: c has 1.
        let b = r#"{"opacity": 0.5, "zIndex": -1, "width": 180, "height": 180}"#;
        let c = r#"{"position": "relative", "zIndex": 1, "width": 200, "height": 200, "marginTop": -100, "marginLeft": 100}"#;
        let scene = Scene::new(cx, ROOT, FLEX_A, b, c);
        assert_eq!(scene.painted, ["b", "a", "c"]);
    }

    #[gpui::test]
    fn the_layout_of_a_lifted_box_is_unchanged(cx: &mut gpui::TestAppContext) {
        let plain = Scene::new(cx, ROOT, FLEX_A, r#"{"width": 180, "height": 180}"#, C);
        let id = plain.window.window_id();
        let before = crate::automation::get_bounds(id, 3).unwrap();
        let lifted = Scene::new(cx, ROOT, FLEX_A, ITEM, C);
        let after = crate::automation::get_bounds(lifted.window.window_id(), 3).unwrap();
        assert_eq!((before.x, before.y, before.width, before.height), (after.x, after.y, after.width, after.height));
    }
}

/// A `position` that only a state refinement declares escapes the overflow clip of the ancestors
/// before its containing block, as a base `position` does, and an effect group around an escaped
/// box does not cut it to the clip it started in. Painted through a real view.
#[cfg(test)]
mod state_position_escape_tests {
    use super::*;

    const RED: u32 = 0xff0000;

    /// `nodes` are `(id, parent, style)`; the first is the root, a positioned 400 box.
    struct Page {
        window: gpui::WindowHandle<GpuixView>,
        tree: Arc<Mutex<RetainedTree>>,
    }

    impl Page {
        fn new(cx: &mut gpui::TestAppContext, nodes: &[(u64, Option<u64>, &str)]) -> Self {
            let tree = Arc::new(Mutex::new(RetainedTree::new()));
            let view_tree = tree.clone();
            {
                let mut tree = tree.lock().unwrap();
                for (id, parent, style) in nodes {
                    let style: StyleDesc = serde_json::from_str(style).unwrap();
                    tree.create_element(*id, "div".to_owned());
                    tree.set_style_desc(*id, style);
                    if let Some(parent) = parent {
                        tree.append_child(*parent, *id);
                    }
                }
                tree.set_root(nodes[0].0);
            }
            let window = cx.add_window(|window, _| {
                crate::events::enable_dom_hit_testing(window);
                crate::layout::container::allow_redraw_passes(window);
                GpuixView::new(
                    view_tree,
                    None,
                    "test".to_owned(),
                    SharedSelection::default(),
                    crate::events::state::PointerRequests::default(),
                )
            });
            let page = Self { window, tree };
            page.draw(cx);
            page
        }

        fn draw(&self, cx: &mut gpui::TestAppContext) {
            cx.update_window(self.window.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
            })
            .unwrap();
        }

        fn move_mouse(&self, cx: &mut gpui::TestAppContext, x: f32, y: f32) {
            gpui::VisualTestContext::from_window(self.window.into(), cx).simulate_mouse_move(
                gpui::point(gpui::px(x), gpui::px(y)),
                None,
                Default::default(),
            );
            self.draw(cx);
        }

        /// How far right the red quad reaches and how far right its clip lets it, in px.
        fn red_extent(&self, cx: &mut gpui::TestAppContext) -> (f32, f32) {
            cx.update_window(self.window.into(), |_, window, _| {
                let scale = window.scale_factor();
                let red: gpui::Hsla = gpui::rgb(RED).into();
                let quad = window
                    .painted_quads()
                    .into_iter()
                    .find(|quad| quad.background.as_solid().is_some_and(|color| color == red))
                    .expect("the red box was painted");
                (quad.bounds.right().0 / scale, quad.content_mask.bounds.right().0 / scale)
            })
            .unwrap()
        }

        fn assert_unclipped(&self, cx: &mut gpui::TestAppContext) {
            let (right, clip) = self.red_extent(cx);
            assert_eq!(right, 400.0);
            assert!(clip >= right, "the box reaches {right} but is clipped at {clip}");
        }

        fn assert_clipped_at_the_card(&self, cx: &mut gpui::TestAppContext) {
            let (right, clip) = self.red_extent(cx);
            assert_eq!(clip, 200.0, "the card ends at 200 (box reaches {right})");
        }
    }

    const ROOT: &str = r#"{"position": "relative", "width": 400, "height": 400}"#;
    const CARD: &str = r#"{"marginLeft": 100, "width": 100, "height": 100, "overflow": "hidden"}"#;
    const CARD_GROUP: &str = r#"{"group": true, "marginLeft": 100, "width": 100, "height": 100, "overflow": "hidden"}"#;
    const BOX: &str = r##""width": 50, "height": 50, "backgroundColor": "#ff0000""##;

    fn card_with(cx: &mut gpui::TestAppContext, card: &str, child: &str) -> Page {
        Page::new(cx, &[(1, None, ROOT), (2, Some(1), card), (3, Some(2), child)])
    }

    #[gpui::test]
    fn a_hover_only_absolute_box_escapes_a_static_overflow_clip(cx: &mut gpui::TestAppContext) {
        let child = format!(
            r#"{{{BOX}, "hover": {{"position": "absolute", "left": 100, "top": 0, "width": 300}}}}"#
        );
        let page = card_with(cx, CARD, &child);
        page.assert_clipped_at_the_card(cx);
        page.move_mouse(cx, 102.0, 2.0);
        page.assert_unclipped(cx);
    }

    #[gpui::test]
    fn a_group_hover_only_absolute_box_escapes_a_static_overflow_clip(cx: &mut gpui::TestAppContext) {
        let child = format!(
            r#"{{{BOX}, "groupHover": {{"position": "absolute", "left": 100, "top": 0, "width": 300}}}}"#
        );
        let page = card_with(cx, CARD_GROUP, &child);
        page.move_mouse(cx, 190.0, 90.0);
        page.assert_unclipped(cx);
    }

    #[gpui::test]
    fn a_hover_only_fixed_box_escapes_a_positioned_overflow_clip(cx: &mut gpui::TestAppContext) {
        let card = r#"{"position": "relative", "marginLeft": 100, "width": 100, "height": 100, "overflow": "hidden"}"#;
        let child = format!(
            r#"{{{BOX}, "hover": {{"position": "fixed", "left": 100, "top": 0, "width": 300}}}}"#
        );
        let page = card_with(cx, card, &child);
        page.assert_clipped_at_the_card(cx);
        page.move_mouse(cx, 102.0, 2.0);
        page.assert_unclipped(cx);
    }

    #[gpui::test]
    fn a_hover_that_makes_the_box_static_puts_the_clip_back(cx: &mut gpui::TestAppContext) {
        let child = r##"{"width": 300, "height": 50, "backgroundColor": "#ff0000", "position": "absolute", "left": 100, "top": 0,
            "hover": {"position": "static"}}"##;
        let page = card_with(cx, CARD, child);
        page.assert_unclipped(cx);
        page.move_mouse(cx, 102.0, 2.0);
        page.assert_clipped_at_the_card(cx);
    }

    #[gpui::test]
    fn a_focus_within_only_absolute_box_escapes_a_static_overflow_clip(cx: &mut gpui::TestAppContext) {
        let child = format!(
            r#"{{{BOX}, "focusWithin": {{"position": "absolute", "left": 100, "top": 0, "width": 300}}}}"#
        );
        let page = card_with(cx, CARD, &child);
        page.tree.lock().unwrap().set_custom_prop(3, "tabIndex".to_owned(), serde_json::json!(0));
        page.draw(cx);
        page.assert_clipped_at_the_card(cx);
        assert_eq!(hit_outside_the_card(&page, cx), [1]);
        page.window.update(cx, |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
        page.window.update(cx, |view, window, cx| view.request_focus(3, window, cx)).unwrap();
        page.draw(cx);
        page.draw(cx);
        page.assert_unclipped(cx);
        assert_eq!(hit_outside_the_card(&page, cx), [3, 1]);
    }

    /// How far right each effect group composites, in px.
    fn group_clips(page: &Page, cx: &mut gpui::TestAppContext) -> Vec<f32> {
        cx.update_window(page.window.into(), |_, window, _| {
            let scale = window.scale_factor();
            window.painted_group_masks().iter().map(|mask| mask.bounds.right().0 / scale).collect()
        })
        .unwrap()
    }

    #[gpui::test]
    fn an_opacity_group_does_not_clip_an_escaped_box_to_the_clip_it_started_in(
        cx: &mut gpui::TestAppContext,
    ) {
        let clip = r#"{"marginLeft": 100, "width": 100, "height": 100, "overflow": "hidden"}"#;
        let card = r##"{"opacity": 0.5, "width": 100, "height": 100, "backgroundColor": "#0000ff"}"##;
        let child = r##"{"position": "absolute", "left": 100, "top": 0, "width": 300, "height": 50, "backgroundColor": "#ff0000"}"##;
        let page = Page::new(cx, &[(1, None, ROOT), (2, Some(1), clip), (3, Some(2), card), (4, Some(3), child)]);
        page.window.update(cx, |_, window, _| window.force_effect_groups()).unwrap();
        page.draw(cx);

        page.assert_unclipped(cx);
        let clips = group_clips(&page, cx);
        assert_eq!(clips.len(), 1);
        assert!(clips[0] >= 400.0, "the group composites up to {} but the box reaches 400", clips[0]);
    }

    #[gpui::test]
    fn an_opacity_group_keeps_the_clip_when_nothing_escapes(cx: &mut gpui::TestAppContext) {
        let clip = r#"{"marginLeft": 100, "width": 100, "height": 100, "overflow": "hidden"}"#;
        let card = r##"{"opacity": 0.5, "width": 100, "height": 100, "backgroundColor": "#0000ff"}"##;
        let child = r##"{"width": 300, "height": 50, "backgroundColor": "#ff0000"}"##;
        let page = Page::new(cx, &[(1, None, ROOT), (2, Some(1), clip), (3, Some(2), card), (4, Some(3), child)]);
        page.window.update(cx, |_, window, _| window.force_effect_groups()).unwrap();
        page.draw(cx);

        assert_eq!(group_clips(&page, cx), [200.0]);
    }

    /// The hit test of the retained tree, at a point outside the card.
    fn hit_outside_the_card(page: &Page, _cx: &mut gpui::TestAppContext) -> Vec<u64> {
        let window = page.window.window_id();
        page.tree
            .lock()
            .unwrap()
            .elements_at(350.0, 20.0, &|id| crate::automation::get_bounds(window, id))
    }

    #[gpui::test]
    fn the_retained_hit_test_follows_a_position_a_state_sets(cx: &mut gpui::TestAppContext) {
        let child = format!(
            r#"{{{BOX}, "groupHover": {{"position": "absolute", "left": 100, "top": 0, "width": 300}}}}"#
        );
        let page = card_with(cx, CARD_GROUP, &child);
        assert_eq!(hit_outside_the_card(&page, cx), [1]);
        page.move_mouse(cx, 190.0, 90.0);
        assert_eq!(hit_outside_the_card(&page, cx), [3, 1]);
        page.move_mouse(cx, 390.0, 390.0);
        assert_eq!(hit_outside_the_card(&page, cx), [1]);
    }

    #[gpui::test]
    fn the_retained_hit_test_clips_a_box_a_state_makes_static(cx: &mut gpui::TestAppContext) {
        let child = r##"{"width": 300, "height": 50, "backgroundColor": "#ff0000", "position": "absolute", "left": 100, "top": 0,
            "groupHover": {"position": "static"}}"##;
        let page = card_with(cx, CARD_GROUP, child);
        assert_eq!(hit_outside_the_card(&page, cx), [3, 1]);
        page.move_mouse(cx, 190.0, 90.0);
        assert_eq!(hit_outside_the_card(&page, cx), [1]);
    }
}

/// Border radii in the units of lane 3, painted.
#[cfg(test)]
mod paint_integration_tests {
    use super::*;

    /// A container with `style`, holding `a ` and then a `<span>` of `span_style` around `b`.
    pub(super) fn painted(
        cx: &mut gpui::TestAppContext,
        container_style: &str,
        span_style: &str,
    ) -> gpui::WindowHandle<GpuixView> {
        let tree = Arc::new(Mutex::new(RetainedTree::new()));
        {
            let mut tree = tree.lock().unwrap();
            let container: StyleDesc = serde_json::from_str(container_style).unwrap();
            tree.create_element(1, "div".to_owned());
            tree.set_style_desc(1, container);
            tree.set_root(1);
            tree.create_element(2, "#text".to_owned());
            tree.set_text(2, "a ".to_owned());
            tree.append_child(1, 2);
            tree.create_element(3, "span".to_owned());
            let span: StyleDesc = serde_json::from_str(span_style).unwrap();
            tree.set_style_desc(3, span);
            tree.append_child(1, 3);
            tree.create_element(4, "#text".to_owned());
            tree.set_text(4, "bbbbbbbb".to_owned());
            tree.append_child(3, 4);
        }
        shown(cx, tree)
    }

    pub(super) fn shown(
        cx: &mut gpui::TestAppContext,
        tree: Arc<Mutex<RetainedTree>>,
    ) -> gpui::WindowHandle<GpuixView> {
        let window = cx.add_window(|window, _| {
            crate::events::enable_dom_hit_testing(window);
            crate::layout::container::allow_redraw_passes(window);
            GpuixView::new(
                tree,
                None,
                "test".to_owned(),
                SharedSelection::default(),
                crate::events::state::PointerRequests::default(),
            )
        });
        cx.update_window(window.into(), |_, window, app| {
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
        window
    }

    fn quads(window: gpui::WindowHandle<GpuixView>, cx: &mut gpui::TestAppContext) -> Vec<gpui::Quad> {
        cx.update_window(window.into(), |_, window, _| window.painted_quads()).unwrap()
    }

    /// The radii of the first quad of the container, in px.
    fn container_radii(cx: &mut gpui::TestAppContext, style: &str) -> ([f32; 4], [f32; 4]) {
        let window = painted(cx, style, "{}");
        let scale = cx.update_window(window.into(), |_, window, _| window.scale_factor()).unwrap();
        let quad = quads(window, cx)
            .into_iter()
            .find(|quad| quad.background.as_solid().is_some())
            .expect("the container paints a background");
        let corners = |radii: gpui::Corners<gpui::ScaledPixels>| {
            [radii.top_left, radii.top_right, radii.bottom_right, radii.bottom_left].map(|radius| radius.0 / scale)
        };
        (corners(quad.corner_radii), corners(quad.corner_radii_y))
    }

    const BOX: &str = r#""width": 400, "height": 400, "fontSize": 20, "backgroundColor": "red""#;

    #[gpui::test]
    fn a_border_radius_in_em_rem_and_viewport_units_resolves_against_the_element(cx: &mut gpui::TestAppContext) {
        let (x, y) = container_radii(cx, &format!(r#"{{{BOX}, "borderRadius": "1em 0.5rem 1vh 1vmax"}}"#));
        let viewport = cx
            .update_window(cx.windows()[0], |_, window, _| window.viewport_size())
            .unwrap();
        let (width, height) = (f32::from(viewport.width), f32::from(viewport.height));
        assert_eq!(x[0], 20.0);
        // The container is the root, so its rem is its own font size.
        assert_eq!(x[1], 10.0);
        assert!((x[2] - height * 0.01).abs() < 0.01, "{x:?}");
        assert!((x[3] - width.max(height) * 0.01).abs() < 0.01, "{x:?}");
        // A corner without a vertical radius is circular: the same on both axes, or zero for "same".
        assert!(y.iter().zip(x).all(|(y, x)| *y == 0.0 || *y == x), "{y:?} {x:?}");
    }

    #[gpui::test]
    fn a_calc_radius_mixing_a_length_and_a_percentage_keeps_the_percentage_per_axis(cx: &mut gpui::TestAppContext) {
        // 1em is 20px; the box is 400 wide and 200 high.
        let (x, y) = container_radii(
            cx,
            r#"{"width": 400, "height": 200, "fontSize": 20, "backgroundColor": "red", "borderRadius": "calc(1em + 10%)"}"#,
        );
        assert_eq!(x, [60.0; 4]);
        assert_eq!(y, [40.0; 4]);
    }

    #[gpui::test]
    fn an_elliptical_radius_with_font_relative_units_paints_the_ellipse(cx: &mut gpui::TestAppContext) {
        let (x, y) = container_radii(cx, &format!(r#"{{{BOX}, "borderRadius": "2em / 0.5em"}}"#));
        assert_eq!(x, [40.0; 4]);
        assert_eq!(y, [10.0; 4]);
    }

    #[gpui::test]
    fn a_larger_font_makes_the_same_em_radius_larger(cx: &mut gpui::TestAppContext) {
        let (small, _) = container_radii(cx, &format!(r#"{{{BOX}, "borderTopLeftRadius": "1em"}}"#));
        let (large, _) = container_radii(
            cx,
            r#"{"width": 400, "height": 400, "fontSize": 30, "backgroundColor": "red", "borderTopLeftRadius": "1em"}"#,
        );
        assert_eq!((small[0], large[0]), (20.0, 30.0));
    }
}

/// Lane 1's text decorations, painted by the elements that lane 2 and lane 8 changed: text in a
/// block, in an inline box and with a font size of its own.
#[cfg(test)]
mod decoration_paint_tests {
    use super::paint_integration_tests::{painted, shown};
    use super::*;

    const SOLID: u32 = 0;

    fn decorations(window: gpui::WindowHandle<GpuixView>, cx: &mut gpui::TestAppContext) -> Vec<gpui::Underline> {
        cx.update_window(window.into(), |_, window, _| window.painted_underlines()).unwrap()
    }

    /// The lines of `span` in `container`, moved down from the top of the window: an overline
    /// is drawn above the top of its text.
    fn lines(container: &str, span: &str, cx: &mut gpui::TestAppContext) -> Vec<gpui::Underline> {
        let container = below_the_top(container);
        let window = painted(cx, &container, span);
        decorations(window, cx)
    }

    fn below_the_top(container: &str) -> String {
        let mut style: serde_json::Value = serde_json::from_str(container).unwrap();
        style
            .as_object_mut()
            .unwrap()
            .entry("paddingTop")
            .or_insert(serde_json::json!(20));
        style.to_string()
    }

    #[gpui::test]
    fn an_overline_on_a_block_paints_above_the_text_where_an_underline_paints_below(cx: &mut gpui::TestAppContext) {
        let over = lines(r#"{"textDecoration": "overline"}"#, "{}", cx);
        let under = lines(r#"{"textDecoration": "underline"}"#, "{}", cx);
        assert_eq!((over.len(), under.len()), (1, 1));
        assert_eq!(over[0].style, SOLID);
        assert!(over[0].bounds.origin.y < under[0].bounds.origin.y);
        assert_eq!(over[0].bounds.size.width, under[0].bounds.size.width);
        assert!(over[0].bounds.size.width.0 > 0.0);
    }

    #[gpui::test]
    fn an_overline_on_an_inline_box_covers_the_text_of_that_box_only(cx: &mut gpui::TestAppContext) {
        let whole = lines(r#"{"textDecoration": "overline"}"#, "{}", cx);
        let span = lines("{}", r#"{"textDecoration": "overline"}"#, cx);
        assert_eq!((whole.len(), span.len()), (1, 1));
        assert!(span[0].bounds.size.width.0 > 0.0);
        assert!(span[0].bounds.size.width < whole[0].bounds.size.width);
        assert!(span[0].bounds.origin.x > whole[0].bounds.origin.x);
        assert_eq!(span[0].bounds.origin.y, whole[0].bounds.origin.y);
    }

    #[gpui::test]
    fn an_overline_follows_the_font_size_of_its_inline_box(cx: &mut gpui::TestAppContext) {
        let plain = lines("{}", r#"{"textDecoration": "overline"}"#, cx);
        let large = lines("{}", r#"{"textDecoration": "overline", "fontSize": 40}"#, cx);
        let underlined = lines("{}", r#"{"textDecoration": "underline", "fontSize": 40}"#, cx);
        assert_eq!((plain.len(), large.len(), underlined.len()), (1, 1, 1));
        // A larger font is wider, and its overline is above its underline.
        assert!(large[0].bounds.size.width > plain[0].bounds.size.width);
        assert!(large[0].bounds.origin.y < underlined[0].bounds.origin.y);
    }

    fn width(lines: &[gpui::Underline]) -> f32 {
        lines.iter().map(|line| line.bounds.size.width.0).sum()
    }

    #[gpui::test]
    fn an_inline_box_underline_inside_an_underlined_block_paints_both(cx: &mut gpui::TestAppContext) {
        let alone = lines(r#"{"textDecoration": "underline #ff0000"}"#, "{}", cx);
        let both = lines(
            r#"{"textDecoration": "underline #ff0000"}"#,
            r##"{"textDecoration": "underline dotted 3px #0000ff"}"##,
            cx,
        );
        let red: Vec<_> = both.iter().filter(|line| line.color == alone[0].color).collect();
        let blue: Vec<_> = both.iter().filter(|line| line.color != alone[0].color).collect();
        assert_eq!(blue.len(), 1, "the span's own underline");
        assert_ne!(blue[0].style, SOLID);
        let three_px = lines(r#"{"textDecoration": "underline 3px"}"#, "{}", cx);
        assert_eq!(blue[0].thickness, three_px[0].thickness);
        assert!(blue[0].bounds.size.width < alone[0].bounds.size.width);
        assert!(!red.is_empty(), "the block's, before the box and under it");
        assert!(red.iter().all(|line| line.style == SOLID));
        let red_width: f32 = red.iter().map(|line| line.bounds.size.width.0).sum();
        assert!((red_width - width(&alone)).abs() < 0.01, "{red_width} {}", width(&alone));
    }

    #[gpui::test]
    fn a_none_inside_an_underline_does_not_take_it_off(cx: &mut gpui::TestAppContext) {
        let alone = lines(r#"{"textDecoration": "underline"}"#, "{}", cx);
        let with_none = lines(r#"{"textDecoration": "underline"}"#, r#"{"textDecoration": "none"}"#, cx);
        assert_eq!(width(&with_none), width(&alone));
    }

    #[gpui::test]
    fn a_nested_block_adds_its_underline_to_the_block_around_it(cx: &mut gpui::TestAppContext) {
        let tree = Arc::new(Mutex::new(RetainedTree::new()));
        {
            let mut tree = tree.lock().unwrap();
            tree.create_element(1, "div".to_owned());
            tree.set_style_desc(1, serde_json::from_str(r##"{"textDecoration": "underline #ff0000"}"##).unwrap());
            tree.set_root(1);
            tree.create_element(2, "div".to_owned());
            tree.set_style_desc(2, serde_json::from_str(r##"{"textDecoration": "underline wavy 2px #0000ff"}"##).unwrap());
            tree.append_child(1, 2);
            tree.create_element(3, "#text".to_owned());
            tree.set_text(3, "nested".to_owned());
            tree.append_child(2, 3);
        }
        let window = shown(cx, tree);
        let lines = decorations(window, cx);
        assert_eq!(lines.len(), 2);
        assert_ne!(lines[0].color, lines[1].color);
        assert_ne!(lines[0].style, lines[1].style);
        assert_ne!(lines[0].thickness, lines[1].thickness);
        assert_eq!(lines[0].bounds.size.width, lines[1].bounds.size.width);
    }

    /// A line of `auto` thickness is a tenth of the font size of its box, floored to a
    /// device pixel, whichever line it is.
    #[gpui::test]
    fn an_auto_thickness_follows_the_font_size_for_every_line(cx: &mut gpui::TestAppContext) {
        for font_size in [16.0_f32, 32.0, 40.0] {
            let container = format!(
                r#"{{"fontSize": {font_size}, "textDecoration": "underline overline line-through"}}"#
            );
            let window = painted(cx, &below_the_top(&container), "{}");
            let scale = cx.update_window(window.into(), |_, window, _| window.scale_factor()).unwrap();
            let lines = decorations(window, cx);
            assert_eq!(lines.len(), 3, "{font_size}");
            let expected = (font_size / 10.0 * scale).floor().max(1.0);
            for line in lines {
                assert_eq!(line.thickness.0, expected, "{font_size}");
            }
        }
    }

    #[gpui::test]
    fn the_style_and_thickness_of_an_overline_reach_the_scene(cx: &mut gpui::TestAppContext) {
        let solid = lines("{}", r#"{"textDecoration": "overline"}"#, cx);
        let dotted = lines("{}", r#"{"textDecoration": "overline dotted 3px"}"#, cx);
        // The outer band of a double overline is above the top of the line, which in a line as
        // tall as its font is the top of the window unless the text is moved down.
        let double = lines(r#"{"paddingTop": 10}"#, r#"{"textDecoration": "overline double"}"#, cx);
        assert_eq!(dotted.len(), 1);
        assert_ne!(dotted[0].style, solid[0].style);
        let three_px = lines("{}", r#"{"textDecoration": "overline 3px"}"#, cx);
        assert_eq!(dotted[0].thickness, three_px[0].thickness);
        assert_eq!(double.len(), 2, "a double line is two");
    }
}

#[cfg(test)]
mod web_animation_event_tests {
    use super::*;
    use crate::motion::web_animation::{ApiEvent, ApiEventKind, Info, Kind, Retired, Status};

    fn event(run: u64, kind: ApiEventKind, status: Status) -> ApiEvent {
        ApiEvent::new(
            5,
            kind,
            Info {
                id: run,
                kind: Kind::Transition,
                name: "width".to_string(),
                current_time: 1000.0,
                end_time: 1000.0,
                playback_rate: 1.0,
                status,
                pending: false,
                start_offset: None,
                at: web_time::Instant::now(),
            },
        )
    }

    fn heard() -> (Option<EventCallback>, Arc<Mutex<Vec<EventPayload>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let callback: EventCallback = Arc::new(move |payload| sink.lock().unwrap().push(payload));
        (Some(callback), seen)
    }

    fn emit(callback: &Option<EventCallback>, retired: &mut Retired, events: Vec<ApiEvent>) {
        let clock = crate::automation::AutomationClock::new();
        for event in events {
            emit_web_animation_event(callback, retired, &clock, event);
        }
    }

    #[test]
    fn an_event_retires_its_run_until_it_is_released() {
        let (callback, seen) = heard();
        let mut retired = Retired::default();
        emit(
            &callback,
            &mut retired,
            vec![event(7, ApiEventKind::Finish, Status::Finished), event(8, ApiEventKind::Cancel, Status::Idle)],
        );
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen.iter().map(|payload| (payload.event_type.as_str(), payload.animation_id)).collect::<Vec<_>>(),
            [("webanimationfinish", Some(7.0)), ("webanimationcancel", Some(8.0))]
        );
        assert_eq!(seen[0].current_time, Some(1000.0), "a finish says the time it finished at");
        assert_eq!(seen[1].current_time, None, "a cancel has none");
        assert!(seen.iter().all(|payload| payload.timeline_time.is_some()));
        assert_eq!(retired.get(7).unwrap().status, Status::Finished);
        assert_eq!(retired.get(8).unwrap().status, Status::Idle);
        retired.release(7);
        assert!(retired.get(7).is_none());
        assert!(retired.get(8).is_some());
    }

    #[test]
    fn a_ready_is_told_and_retires_nothing() {
        let (callback, seen) = heard();
        let mut retired = Retired::default();
        emit(&callback, &mut retired, vec![event(7, ApiEventKind::Ready, Status::Running)]);
        assert_eq!(seen.lock().unwrap()[0].event_type, "webanimationready");
        assert_eq!(retired.len(), 0, "no release would ever come for it");
    }

    #[test]
    fn nothing_is_retired_when_no_one_hears_the_events() {
        let mut retired = Retired::default();
        emit(&None, &mut retired, vec![event(7, ApiEventKind::Finish, Status::Finished)]);
        assert_eq!(retired.len(), 0, "no release would ever come for it");
    }
}

#[cfg(test)]
mod paint_statics_tests {
    use super::*;

    fn excluded(statics: &PaintStatics, tree: &RetainedTree, id: u64) -> bool {
        statics.of(tree, &tree.elements[&id], |fixed| fixed.excluded)
    }

    #[test]
    fn what_the_tree_says_of_an_element_is_kept_until_the_element_or_what_is_below_it_changes() {
        let mut tree = RetainedTree::new();
        for (id, kind) in [(1, "div"), (2, "div"), (3, "span"), (4, "svg"), (5, "circle"), (6, "text")] {
            tree.create_element(id, kind.to_string());
        }
        for (parent, child) in [(1, 2), (1, 3), (1, 4), (4, 5), (4, 6)] {
            tree.append_child(parent, child);
        }
        let statics = PaintStatics::default();
        assert!(!excluded(&statics, &tree, 2));
        assert!(excluded(&statics, &tree, 3), "a span is painted by its paragraph");
        assert!(excluded(&statics, &tree, 5) && excluded(&statics, &tree, 6), "shapes are painted by their <svg>");
        statics.of(&tree, &tree.elements[&4], |fixed| assert_eq!(fixed.shapes.len(), 2));

        tree.set_custom_prop(2, "layout".to_string(), serde_json::Value::Bool(true));
        assert!(excluded(&statics, &tree, 2), "a change of the element is read again");
        tree.destroy_element(5);
        statics.of(&tree, &tree.elements[&4], |fixed| assert_eq!(fixed.shapes.len(), 1));

        statics.prune(|id| id != 3);
        assert_eq!(statics.by_element.borrow().len(), 4, "the elements that left the tree are dropped");
        statics.prune(|_| false);
        assert_eq!(statics.by_element.borrow().len(), 4, "and not again until there are twice as many");
    }
}

#[cfg(test)]
mod running_motion_tests {
    use super::*;
    use std::sync::Arc;

    fn tree_with_a_host() -> crate::retained_tree::RetainedTree {
        let mut tree = crate::retained_tree::RetainedTree::new();
        for id in 1..=4 {
            tree.create_element(id, "div".to_owned());
        }
        tree.append_child(1, 2);
        tree.append_child(2, 3);
        tree.append_child(1, 4);
        let hidden = serde_json::json!({"contentVisibility": "hidden"});
        tree.set_style_desc(2, serde_json::from_value(hidden).expect("a style"));
        tree
    }

    fn looping(now: web_time::Instant) -> crate::motion::MotionState {
        let description = serde_json::json!({
            "initial": { "opacity": 1.0 },
            "animate": { "opacity": [1.0, 0.25, 1.0] },
            "transition": { "duration": 1.0, "ease": "linear", "repeat": "Infinity" },
        });
        let colors = crate::motion::Colors::inheriting(
            &crate::color::ColorContext::root(color_scheme_of(gpui::WindowAppearance::Light)),
            &crate::motion::ParentValues::initial(),
            None,
        );
        crate::motion::MotionState::new(&description, None, colors, None, 0, now).expect("a motion")
    }

    #[test]
    fn a_motion_in_skipped_content_is_no_running_motion() {
        let now = web_time::Instant::now();
        let tree = tree_with_a_host();
        let states: HashMap<u64, crate::motion::MotionState> = [(3, looping(now)), (4, looping(now))].into();
        assert!(states[&3].is_animating(now) && states[&4].is_animating(now), "both run");
        let running = running_motion(&tree, &states, None, (&Default::default(), &Default::default()), &Default::default(), now);
        assert_eq!(running, vec![4], "3 is under the host that skips its content, 4 is drawn");
    }
}

/// A read of one window settles that window's layout and no other's.
#[cfg(test)]
mod layout_scope_tests {
    use super::*;

    fn page(cx: &mut gpui::TestAppContext) -> gpui::WindowHandle<GpuixView> {
        let tree = Arc::new(Mutex::new(RetainedTree::new()));
        {
            let mut tree = tree.lock().unwrap();
            tree.create_element(1, "div".to_owned());
            tree.set_root(1);
        }
        let window = cx.add_window(|window, _| {
            crate::events::enable_dom_hit_testing(window);
            crate::layout::container::allow_redraw_passes(window);
            GpuixView::new(
                tree,
                None,
                "test".to_owned(),
                SharedSelection::default(),
                crate::events::state::PointerRequests::default(),
            )
        });
        cx.update_window(window.into(), |_, window, app| {
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
        window
    }

    fn view_of(cx: &mut gpui::TestAppContext, window: gpui::WindowHandle<GpuixView>) -> gpui::EntityId {
        cx.update_window(window.into(), |_, window, _| window.root::<GpuixView>().flatten().unwrap().entity_id()).unwrap()
    }

    fn state_of(window: gpui::WindowId) -> Option<PendingLayout> {
        LAYOUT_PENDING.with(|pending| pending.borrow().get(&window).map(|owed| owed.state))
    }

    fn settle(cx: &mut gpui::TestAppContext, window: gpui::WindowHandle<GpuixView>) {
        cx.update_window(window.into(), |_, window, app| settle_pending_layout(window, app)).unwrap();
    }

    #[gpui::test]
    fn a_read_in_one_window_leaves_the_layout_another_window_owes_for_its_own_read(cx: &mut gpui::TestAppContext) {
        let (first, second) = (page(cx), page(cx));
        let (first_id, second_id) = (first.window_id(), second.window_id());
        let (first_view, second_view) = (view_of(cx, first), view_of(cx, second));
        LAYOUT_PENDING.with(|pending| pending.borrow_mut().insert(first_id, OwedLayout { view: first_view, state: PendingLayout::Prepared }));
        LAYOUT_PENDING.with(|pending| pending.borrow_mut().insert(second_id, OwedLayout { view: second_view, state: PendingLayout::Waiting }));
        LIST_WRITTEN.with(|written| written.borrow_mut().insert(second_id, second_view));
        assert!(layout_awaits_a_read(second_id));
        assert!(!layout_awaits_a_read(first_id), "the scroll metrics of a window do not wait on another window's commit");

        settle(cx, first);

        // The second window still owes its patch to a read of its own, and its quiet list write is not drawn yet.
        assert_eq!(state_of(second_id), Some(PendingLayout::Waiting));
        assert!(LIST_WRITTEN.with(|written| written.borrow().contains_key(&second_id)));
        assert!(layout_awaits_a_read(second_id));

        settle(cx, second);
        assert_ne!(state_of(second_id), Some(PendingLayout::Waiting));
        assert!(!LIST_WRITTEN.with(|written| written.borrow().contains_key(&second_id)));

        forget_pending_layout(first_id);
        forget_pending_layout(second_id);
        assert!(!holds_pending_layout(first_id) && !holds_pending_layout(second_id));
    }
}
