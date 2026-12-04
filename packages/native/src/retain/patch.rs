//! The frame patcher: a tick whose only change is how some units paint (see `Retain::preview`) is
//! drawn by building those units alone and having gpui paint them again in the frame it rendered
//! last (`Window::repaint_in_place`), instead of building the page.
//!
//! A tick is asked for by the frame before it (`GpuixView::request_next_frame`), and gpui calls the
//! patcher at the top of its draw. A tick the patcher does not take is drawn whole in the same
//! draw, which is why it changes nothing a frame would not change itself: the clocks it moves are
//! sampled at an instant and not stepped, so the frame that follows at a later instant finds the
//! state it would have found, and the events the patcher emitted are not emitted again.

use std::collections::BTreeMap;
use std::rc::Rc;

use super::{Dynamic, Unpatchable};
use crate::renderer::GpuixView;

/// Whether ticks are patched, and why they were not.
pub(crate) struct Patching {
    /// `GPUIX_PATCH_OFF` and `setPatchEnabled` turn patching off, to time a run without it.
    enabled: bool,
    installed: bool,
    declines: BTreeMap<String, u64>,
    /// What a read built ahead of the draw, which gpui holds the elements of (`Window::prepare_patch`).
    prepared: Option<Prepared>,
}

/// A patch a read prepared: what the draw needs of it to finish it, as it would of the units it built.
struct Prepared {
    ids: Vec<u64>,
    built: Built,
}

/// Where a decline is counted: a tick that was not patched, or a read that could not be answered by a patch of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Declining {
    Tick,
    Read,
}

const TRANSITION: u8 = Dynamic::Transition as u8;

impl Declining {
    fn key(self, kind: String) -> String {
        if self == Declining::Read { format!("Read:{kind}") } else { kind }
    }
}

impl Patching {
    pub(crate) fn new() -> Self {
        Self {
            enabled: std::env::var_os("GPUIX_PATCH_OFF").is_none(),
            installed: false,
            declines: BTreeMap::new(),
            prepared: None,
        }
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// How many ticks were not patched by gpuix, by kind (gpui counts its own declines).
    pub(crate) fn declines(&self) -> &BTreeMap<String, u64> {
        &self.declines
    }

    fn decline(&mut self, kind: String) {
        *self.declines.entry(kind).or_default() += 1;
    }
}

impl Unpatchable {
    fn kind(self) -> String {
        match self {
            Unpatchable::NoFrame => "NoFrame".to_owned(),
            Unpatchable::LayoutPass => "LayoutPass".to_owned(),
            Unpatchable::Unsteady => "Unsteady".to_owned(),
            Unpatchable::Gliding => "Gliding".to_owned(),
            Unpatchable::ScrollAnimation => "ScrollAnimation".to_owned(),
            Unpatchable::Edited => "Edited".to_owned(),
            Unpatchable::Everything => "Everything".to_owned(),
            Unpatchable::Sourced => "Sourced".to_owned(),
            Unpatchable::Outside(_) => "Outside".to_owned(),
            Unpatchable::Ended(_) => "Ended".to_owned(),
            Unpatchable::Dormancy => "Dormancy".to_owned(),
            Unpatchable::Refused(refusal) => refusal.key(),
            Unpatchable::Hover(_) => "Hover".to_owned(),
            Unpatchable::Commit(_) => "Commit".to_owned(),
            Unpatchable::Structure(_) => "Structure".to_owned(),
            Unpatchable::AnchorStale(_) => "Anchor:StaleRecording".to_owned(),
        }
    }
}

/// What a patch needs of the units built for it, once the view is no longer borrowed: gpui paints
/// them, and paints may update the view.
pub(crate) struct Built {
    pub(crate) units: Vec<(gpui::ElementId, gpui::AnyElement)>,
    tapes: Vec<(u64, crate::tape::SharedTape)>,
    /// The scrollers among the units, which lay out again: what they write into the registries is
    /// taken as the patch made it, not compared with what the frame wrote.
    anchors: Vec<u64>,
    /// What the patch roots among the units found running on the elements they built, and what the other units found
    /// (`Retain::land_patch`).
    dynamic: Vec<(u64, u8)>,
    started: Vec<(u64, u8)>,
    stepped: Stepped,
}

/// What the clocks that a tick moved say about the frames to come.
struct Stepped {
    motion: bool,
    dormant_motion: crate::dormant_wake::Wake,
    motion_values: crate::motion::Demand,
}

impl GpuixView {
    /// Makes gpui ask this view to patch the ticks it requests. Once per window.
    pub(crate) fn install_patcher(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        if std::mem::replace(&mut self.patch.installed, true) {
            return;
        }
        let view = cx.weak_entity();
        window.set_contained_patches(true);
        self.install_scroll_gate(window, view.clone());
        let patcher = move |window: &mut gpui::Window, app: &mut gpui::App| -> bool {
            let Some(view) = view.upgrade() else {
                return false;
            };
            let prepared = view.update(app, |view, _| view.take_prepared_patch(window));
            let finishing = prepared.is_some();
            let Some(mut built) = (match prepared {
                Some(built) => Some(built),
                None => view.update(app, |view, cx| view.build_patch(window, cx)),
            }) else {
                return false;
            };
            let units = std::mem::take(&mut built.units);
            let tapes = view.read(app).tapes.clone();
            let scratch = built.tapes.clone();
            let captured = scratch.clone();
            let anchors = built.anchors.clone();
            // The text layouts of a row are moved by the frames that scroll it, where a patch builds the row at its layout.
            let moved: Vec<gpui::Point<gpui::Pixels>> = scratch.iter().map(|(id, _)| view.read(app).moved_row(*id)).collect();
            let accepted = {
                let (tapes, anchors) = (tapes.clone(), anchors.clone());
                move |_: &mut gpui::Window, _: &mut gpui::App| {
                    scratch.iter().zip(&moved).all(|((id, tape), moved)| anchors.contains(id) || tapes.same_as_recorded(*id, tape, *moved))
                }
            };
            // The thumbs of the list bars that fade are written in the same draw, which is a tick the
            // rows have no part in: a bar that cannot be repainted alone draws the tick whole.
            let _sampling = crate::scrollbar::sample_at(view.read(app).frame_instant);
            let thumbs = match window.plan_scroll_thumb_repaints() {
                Ok(thumbs) => thumbs,
                Err(miss) => {
                    view.update(app, |view, _| view.patch.decline(format!("Thumb:{miss:?}")));
                    return false;
                }
            };
            let done = if finishing { window.finish_prepared_patch(app, accepted) } else { window.repaint_in_place(units, app, accepted) };
            let Ok(outcome) = done else {
                return false;
            };
            window.repaint_scroll_thumbs(thumbs, app);
            let rewritten: Vec<u64> = anchors.iter().copied().filter(|id| outcome.rewritten.contains(&crate::renderer::retained_id(*id))).collect();
            // An anchor laid out again wrote other boxes, texts and paragraphs than the frame did: they
            // take the place of the ones it wrote. A row repainted wrote the same, but its text layouts are the
            // new ones, which gpui moves with the recording it rewrote and the frames that move the row move.
            let window_id = window.window_handle().window_id();
            let rows: Vec<u64> = captured.iter().map(|(id, _)| *id).filter(|id| view.read(app).is_scrolled_root(*id)).collect();
            for (id, tape) in &captured {
                let moved = view.read(app).moved_since_built(*id);
                if anchors.contains(id) {
                    tapes.replace_recorded(window_id, *id, tape, moved);
                } else if rows.contains(id) {
                    tapes.replace_recorded_paint(window_id, *id, tape, moved);
                }
            }
            // A scroller around the units is not painted again, and its range follows the
            // transforms that moved below it.
            let scale = window.scale_factor();
            for change in &outcome.scroll_extents {
                let scrolled = view.read(app).scroll_handles.iter().find(|(_, handle)| **handle == change.handle).map(|(id, _)| *id);
                if let Some(id) = scrolled {
                    crate::automation::republish_scroll_content(window_id, id, change.content, scale);
                }
            }
            // The boxes, and the matrices of the texts and start regions that a press is mapped through,
            // are what a transform that moves changes without a build. A unit is built where layout puts it,
            // which is not where the frame shows a row that a scroll moved.
            for (id, tape) in captured.iter().filter(|(id, _)| !anchors.contains(id) && !rows.contains(id)) {
                let moved = view.read(app).moved_since_built(*id);
                let old = tapes.roots_of(*id);
                let tape = tape.borrow();
                tape.each(crate::tape::Kind::Bounds, &mut |data, offset| crate::automation::publish_captured_bounds(data, offset + moved));
                tape.each(crate::tape::Kind::Text, &mut |data, offset| crate::text::publish_captured_text(old.as_ref(), data, offset + moved));
                tape.each(crate::tape::Kind::StartRegion, &mut |data, offset| {
                    crate::text::publish_captured_start_region(old.as_ref(), data, offset + moved)
                });
            }
            let (tree, callback) = {
                let view = view.read(app);
                (view.tree.clone(), view.event_callback.clone())
            };
            let relevance = tree.lock().unwrap().relevance.clone();
            relevance.note_transforms_captured();
            // The canvas that sweeps after a draw is not among the units: a transform written without a build
            // moved the boxes just published, and the elements that skip depending on where they are are asked again.
            if !relevance.is_empty() {
                let handle = window.window_handle();
                let viewport = window.viewport_size();
                let (tree, callback) = (tree.clone(), callback.clone());
                app.defer(move |cx| crate::observers::sweep_relevance(handle, viewport, &tree, &callback, cx));
            }
            if !anchors.is_empty() {
                // What an anchor laid out again moved is reported as a scroll that moves the rows is.
                let (reports, callback) = {
                    let view = view.read(app);
                    (view.paint_reports.clone(), view.event_callback.clone())
                };
                let (handle, viewport, tree) = (window.window_handle(), window.viewport_size(), tree.clone());
                app.defer(move |cx| crate::observers::sweep_after_translate(handle, viewport, &reports, &tree, &callback, cx));
            }
            view.update(app, |view, cx| view.continue_after_patch(window, &built.stepped, &built.dynamic, &built.started, &anchors, &rewritten, cx));
            true
        };
        window.set_frame_patcher(Some(Rc::new(patcher)));
    }

    /// Whether the frames of what runs are asked for as ticks, which are patched when they can be
    /// and counted under the reason when they cannot. A page with no unit asks for them too: a tick
    /// that is drawn whole there would otherwise leave nothing to say why.
    pub(crate) fn patches_ticks(&self) -> bool {
        self.patch.enabled
    }

    /// Tells the tree whether a commit that only paints is drawn as a patch frame, which it classifies
    /// the restyles for (`Dirty::PaintPatchable`). The tree is what `applyBatch` has, and the view may
    /// be leased by the input that made the batch. Called when a frame is built and when patching or
    /// the retention is switched.
    pub(crate) fn sync_commit_patching(&self) {
        self.tree.lock().unwrap().set_commit_patching(self.patches_ticks() && self.retain.plans());
    }

    /// Asks for the next frame of an animation that runs. A tick is drawn by patching the frame
    /// before when it can be, and whole when it cannot (a scroll animation never is patched).
    pub(crate) fn request_next_frame(&self, window: &mut gpui::Window, scroll_animating: bool) {
        if self.ticks_next_frame(scroll_animating) {
            Self::ask_tick(window);
        } else {
            window.request_animation_frame();
        }
    }

    /// [`Self::request_next_frame`] after the draw that is under way, for a row built while the list lays out: a frame callback or a
    /// redraw request made while a row is built is an effect that a recording of the row, and the build of a row by a frame that
    /// moves the rows (`gpui::NonReusable::FrameCallback`), cannot repeat.
    pub(crate) fn request_next_frame_after_draw(&self, window: &mut gpui::Window, cx: &mut gpui::App, scroll_animating: bool) {
        if self.ticks_next_frame(scroll_animating) {
            window.defer(cx, |window, _| Self::ask_tick(window));
        } else {
            // The view `Window::request_animation_frame` would ask for in the draw, which the deferred call has no rendered view to find.
            let view = window.current_view();
            window.defer(cx, move |window, _| window.request_animation_frame_of(view));
        }
    }

    fn ticks_next_frame(&self, scroll_animating: bool) -> bool {
        self.patches_ticks() && !scroll_animating
    }

    fn ask_tick(window: &mut gpui::Window) {
        window.on_next_frame(|window, _| window.request_tick());
    }

    /// Steps what a frame steps before it builds, at `now`, and builds the units the tick changes.
    /// None if the tick cannot be patched: what was stepped stays, for the frame built whole in
    /// its place to find at its own instant. A tick that changes nothing that is drawn (every change
    /// is in content that is skipped, or asleep) has no unit, and gpui counts it as an empty tick.
    pub(crate) fn build_patch(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> Option<Built> {
        let now = self.clock.now();
        let ids = self.plan_patch(window, now, Declining::Tick)?;
        self.build_units(ids, now, window, cx, Declining::Tick)
    }

    /// The units a patch at `now` builds, or none and why (counted as `declining` says). A unit gpui
    /// would decline after it is built is declined here, which spares the build.
    fn plan_patch(&mut self, window: &gpui::Window, now: web_time::Instant, declining: Declining) -> Option<Vec<u64>> {
        if !self.patch.enabled {
            return None;
        }
        let key = |kind: String| declining.key(kind);
        let ids = match self.preview_tick(window, now) {
            Ok(ids) => ids,
            Err(reason) => {
                if let Unpatchable::Outside(id) = reason {
                    self.retain.debug_outside(id);
                }
                self.patch.decline(key(reason.kind()));
                return None;
            }
        };
        let by_commit = !self.tree.lock().unwrap().pending_restyles().is_empty();
        for &id in ids.iter().filter(|id| self.retain.is_patch_root(**id) || self.retain.is_unit(**id) || self.retain.is_anchor(**id) || self.retain.is_box_root(**id)) {
            let retained = crate::renderer::retained_id(id);
            // A root that lies outside its clip is declined only where a run in it is what is painted again: a root that runs,
            // or one a hover may start a run in. An idle root there (a row of the overdraw that data updates, the row a hover
            // leaves after a scroll took it out of view) is a patch.
            let blocker = window.patch_blocker(&retained).or_else(|| {
                let outside = window.patch_blocker_while_running(&retained)?;
                let tree = self.tree.lock().unwrap();
                self.retain.asks_outside_clip(&tree, id, by_commit).then_some(outside)
            });
            if let Some(blocker) = blocker {
                let by = if self.retain.is_anchor(id) {
                    "Anchor"
                } else if self.retain.is_box_root(id) && self.relays_out(id) {
                    "Box"
                } else if by_commit {
                    "Commit"
                } else {
                    "Hover"
                };
                self.patch.decline(key(format!("{by}:{blocker:?}")));
                return None;
            }
        }
        Some(ids)
    }

    /// Builds `ids`, which [`Self::plan_patch`] chose, at `now`.
    fn build_units(
        &mut self,
        ids: Vec<u64>,
        now: web_time::Instant,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
        declining: Declining,
    ) -> Option<Built> {
        let anchors: Vec<u64> = ids.iter().copied().filter(|id| self.relays_out(*id)).collect();
        if !anchors.is_empty() && !self.focus_follows_tree() {
            // What a frame built whole does before it builds: an anchor is built without the pass that gives
            // the elements that came their focus handles, and takes the ones that went.
            let tree_arc = self.tree.clone();
            let tree = tree_arc.lock().unwrap();
            self.sync_focus_handles(&tree, window, cx);
        }
        {
            let tree = self.tree.lock().unwrap();
            self.sync_editing_caret(&tree, window, cx);
        }
        let stepped = self.step_clocks(window, now);
        let mut units = Vec::with_capacity(ids.len());
        let mut tapes = Vec::with_capacity(ids.len());
        let mut dynamic = Vec::new();
        let mut started = Vec::new();
        for id in ids {
            let Some(unit) = self.build_unit(id, now, window, cx) else {
                self.patch.decline(declining.key("NotAUnit".to_owned()));
                return None;
            };
            // gpui paints a unit again under the text colour its recording was made under: a fixed one when nothing in the root read
            // the colour around it (`Retain::ignores_text_color`). A tick that makes text in it take that colour (the end of a
            // transition of a row's `color`, or of an animation of it: the text then has the colour around it) would paint it in the
            // fixed one. The frame built whole records the root again. A value that is only resolved from the colour around the root
            // (the start of a transition of `all` from the colour it has) is no such text.
            if unit.reads_text_colour && self.retain.records_under_fixed_text_colour(id) {
                self.patch.decline(declining.key("TextColourEnded".to_owned()));
                return None;
            }
            let patch_root = self.retain.is_patch_root(id);
            // An anchor or a box root is not among the roots the ticks of a run select (`Retain::root_holding`), and the frame
            // built whole after the patch does not record one while a run is in it, so a run that a patch started in one
            // would have no root to tick. The frame is built whole, which records it as the unit it is then.
            if !patch_root && !self.retain.is_unit(id) {
                let starts_a_run = unit.dynamic.iter().any(|&(element, bits)| bits & TRANSITION != 0 && !self.retain.runs_a_transition(element));
                if starts_a_run {
                    self.patch.decline(declining.key("RunInRelaidRoot".to_owned()));
                    return None;
                }
            }
            // A root that is one only because nothing runs in the window (`Retain::can_be_patch_root`) is no root once a run starts in
            // it: the frame built whole after the patch is not quiet, records nothing there, and has nothing for the verifier to
            // compare the patch with. A hover root keeps its recording whatever runs in it, so a hover that starts a run is a patch.
            if patch_root && self.retain.starts_a_run_in_a_quiet_root(id, &unit.dynamic) {
                self.patch.decline(declining.key("RunInQuietRoot".to_owned()));
                return None;
            }
            // A tick that ends the run of an `<svg>`, or of a unit in a box root that its scroller moves, is a frame built whole. A box root that something runs in is
            // recorded by no frame, and the frame after the end records it (a root recorded around a unit leaves it no recording of its own:
            // gpui keeps none for a root inside a recording that its scroller moves, nor inside a region), so the patch of the last tick has
            // none for the verifier to compare. The row that holds an `<svg>` is no patch root either (a shape's run is not one a patch root
            // may hold). A unit that is the row itself, with no box root above it, is patched to the end.
            if self.retain.is_unit(id) && (self.ends_an_svg_run(id, &unit.dynamic) || self.ends_a_run_in_a_moved_box_root(id, &unit.dynamic)) {
                self.patch.decline(declining.key("RunEnded".to_owned()));
                return None;
            }
            tapes.push((id, unit.tape));
            units.push((unit.id, unit.element));
            // A patch root holds the runs that a hover or a commit started in it and that no frame found, so what it finds is
            // what runs. A unit was found by the frame that made it and is cleared by the frame that follows the end of a run: a
            // patch only adds to it, and takes up the transitions it started itself (`Retain::land_patch`).
            if patch_root {
                dynamic.extend(unit.dynamic);
            } else {
                started.extend(unit.dynamic);
            }
        }
        Some(Built { units, tapes, anchors, dynamic, started, stepped })
    }

    /// Whether the unit `id`, which a box root that its scroller moves holds, found no transition running that it was found running when the frame was built whole.
    fn ends_a_run_in_a_moved_box_root(&self, id: u64, found: &[(u64, u8)]) -> bool {
        found.iter().any(|&(element, bits)| bits & TRANSITION == 0 && self.retain.runs_a_transition(element))
            && self.retain.is_in_moved_box_root(&self.tree.lock().unwrap(), id)
    }

    /// Whether the unit `id`, an `<svg>`, found no transition running that it was found running when the frame was built whole.
    fn ends_an_svg_run(&self, id: u64, found: &[(u64, u8)]) -> bool {
        let tree = self.tree.lock().unwrap();
        tree.elements.get(&id).is_some_and(|element| element.element_type == "svg")
            && found.iter().any(|&(element, bits)| element == id && bits & TRANSITION == 0 && self.retain.runs_a_transition(element))
    }

    /// Lays out and prepaints the patch the tree is waiting for, ahead of the draw, so that a read of
    /// boxes or scroll metrics is answered by it and not by a pass from the root of the window
    /// (`Window::prepare_patch`). The draw finishes it without building or laying out again
    /// ([`Self::take_prepared_patch`]). False, with the window as a pass would find it, when the
    /// patch cannot be made: the caller lays out as it did before.
    pub(crate) fn prepare_for_read(view: &gpui::Entity<Self>, window: &mut gpui::Window, app: &mut gpui::App) -> bool {
        let planned = view.update(app, |view, _| {
            let now = view.clock.now();
            view.plan_patch(window, now, Declining::Read).map(|ids| (ids, now))
        });
        let Some((ids, now)) = planned else {
            return false;
        };
        let built: Rc<std::cell::RefCell<Option<Built>>> = Rc::default();
        let prepared = window.prepare_patch(app, {
            let (view, built, ids) = (view.clone(), built.clone(), ids.clone());
            move |window, app| {
                let Some(mut made) = view.update(app, |view, cx| view.build_units(ids, now, window, cx, Declining::Read)) else {
                    return Vec::new();
                };
                let units = std::mem::take(&mut made.units);
                *built.borrow_mut() = Some(made);
                units
            }
        });
        if prepared.is_err() {
            return false;
        }
        let built = built.borrow_mut().take().expect("a patch that was prepared was built");
        view.update(app, |view, _| view.patch.prepared = Some(Prepared { ids, built }));
        true
    }

    /// What a read prepared, if the patch the draw would build is that one: the same units, and gpui still
    /// holds it (nothing invalidated the window since). Any other patch prepared is left to gpui, which
    /// drops it when it paints other roots.
    fn take_prepared_patch(&mut self, window: &gpui::Window) -> Option<Built> {
        let prepared = self.patch.prepared.take()?;
        let held = window.prepared_patch_units()?;
        let named: Vec<gpui::ElementId> = prepared.ids.iter().map(|id| crate::renderer::retained_id(*id)).collect();
        if held != named {
            return None;
        }
        let now = self.clock.now();
        let ids = self.preview_tick(window, now).ok()?;
        (ids == prepared.ids).then_some(prepared.built)
    }

    /// How far a frame that moved the content of a scroller in place moved the root `id` from where it was built: the row of a
    /// list, or a root in a `div` scroller. A root nothing moved has not moved.
    fn moved_row(&self, id: u64) -> gpui::Point<gpui::Pixels> {
        self.tapes.moved(id)
    }

    /// Whether a frame that scrolls moves the root `id` without building it: a row of a list or a root of a `div` scroller.
    fn is_scrolled_root(&self, id: u64) -> bool {
        let tree = self.tree.lock().unwrap();
        tree.elements.get(&id).is_some_and(|element| crate::layout::stacking::is_virtual_row(&tree, element)) || self.retain.scroll_root(id).is_some()
    }

    /// How far from where the root `id` was last built the frame shown has it: the distance of the row that holds it, if a scroll
    /// moved the row and not the root's own recording.
    fn moved_since_built(&self, id: u64) -> gpui::Point<gpui::Pixels> {
        let tree = self.tree.lock().unwrap();
        let mut at = Some(id);
        while let Some(up) = at {
            let moved = self.tapes.moved(up);
            if moved != gpui::Point::default() {
                return moved;
            }
            at = tree.elements.get(&up).and_then(|element| element.parent);
        }
        gpui::Point::default()
    }

    /// Whether the patch of the commit's changes lays the root `id` out again: an anchor or a box root that holds one.
    fn relays_out(&self, id: u64) -> bool {
        let tree = self.tree.lock().unwrap();
        self.retain.is_relaid(&tree, id)
    }

    /// Whether the focus handles are the ones a build of the tree would use. An anchor is built without the
    /// pass that makes them (`sync_focus_handles`), so when a focusable element came, went or changed it is run first.
    fn focus_follows_tree(&self) -> bool {
        let tree = self.tree.lock().unwrap();
        tree.focusable_ids.len() == self.focus_handles.len()
            && tree.focusable_ids.iter().all(|id| self.focus_handles.contains_key(id))
            && !tree.pending_structure().iter().any(|id| tree.focusable_ids.contains(id))
    }

    /// What a frame does to the clocks before it builds: motion and motion values are stepped, the
    /// clocks of the dormant animations move, and the events of all of them are emitted.
    fn step_clocks(&mut self, window: &mut gpui::Window, now: web_time::Instant) -> Stepped {
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let callback = self.event_callback.clone();
        self.note_pass(window);
        self.frame_instant = Some(now);
        self.css_animations.advance_dormant(now);
        self.css_transitions.advance_dormant(now);
        let step = if tree.motion_ids.is_empty() {
            crate::renderer::MotionStep {
                awake: Vec::new(),
                asleep: crate::dormant_wake::Wake::Never,
                settled: Vec::new(),
            }
        } else {
            let focus_styles = self.focus.styles(&tree, tree.keyboard_focus_dim());
            let pointer_state = self.pointer.clone();
            let pointer = pointer_state.borrow();
            self.step_motions(&tree, window, now, &focus_styles, &pointer)
        };
        self.motion_values
            .set_appearance(crate::renderer::color_scheme_of(window.appearance()));
        let motion_values = self.step_values(&tree, window, now);
        crate::renderer::emit_motion_settled(&callback, &tree, &step.settled);
        crate::renderer::emit_motion_value_events(&callback, &motion_values.events);
        // The units built after this emit these too, but a tick with none must not leave the end of
        // a transition or an iteration that was due for the frame that follows.
        self.emit_css_events(&callback, &tree);
        Stepped {
            motion: !step.awake.is_empty(),
            dormant_motion: step.asleep,
            motion_values: self.value_demand(&tree, window),
        }
    }

    /// Asks for the frames that what still runs after a patch needs, as the end of a frame does.
    fn continue_after_patch(
        &mut self,
        window: &mut gpui::Window,
        stepped: &Stepped,
        dynamic: &[(u64, u8)],
        started: &[(u64, u8)],
        anchors: &[u64],
        rewritten: &[u64],
        cx: &mut gpui::Context<Self>,
    ) {
        // A transition the patch started runs on in the ticks that follow, and one it ended does not.
        self.retain.land_patch(dynamic, started);
        // The elements a hover restyled by paint are drawn: the roots that hold them are older than
        // what is shown, and the frame built whole after the patches builds them again.
        let hovered = self.pointer.borrow().take_paint_pending();
        self.retain.hover_repainted(hovered);
        // A commit's restyles need no note: their revision is newer than what the roots recorded, so the
        // frame built whole after the patches builds them again.
        {
            let tree = self.tree.lock().unwrap();
            tree.take_restyles();
            tree.take_structure();
            self.retain.note_patched(tree.root_revision());
            for &anchor in anchors {
                self.retain.anchor_repainted(&tree, anchor, rewritten.contains(&anchor));
            }
        }
        crate::renderer::layout_is_drawn(window.window_handle().window_id());
        let transitions = self.css_transitions.take_active();
        let animations = self.css_animations.take_active();
        let other = animations || stepped.motion || stepped.motion_values == crate::motion::Demand::Frame;
        let asks_next_frame = transitions || other;
        self.retain.note_clock_asked(crate::retain::Asked { transitions, other });
        if asks_next_frame {
            self.request_next_frame(window, false);
        } else {
            let tree_arc = self.tree.clone();
            let tree = tree_arc.lock().unwrap();
            let wake = self.dormant_clock_wake(&tree).merge(stepped.dormant_motion);
            self.wake_dormant(wake, window, cx);
        }
    }
}
