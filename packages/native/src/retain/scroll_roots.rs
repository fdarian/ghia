//! The roots of a `div` scroller that the last frame built whole recorded to be put elsewhere when the scroller moves them, kept to be
//! built again by a translate of the scroller (`Window::set_scroll_patch_builder`): a root that culling left out and a scroll puts into
//! reach is built where it is, and not the frame whole. Every root in the scroller is kept, whichever box holds it (the messages of a
//! chat are in a column): gpui captures the surroundings of each root itself, to build one a scroll brings out of culling or whose recording runs out; see
//! [patch-frames.md](../../../../docs/fork/patch-frames.md).
//!
//! What the window asks for is the element the last frame built for the root's id. It is the element `retained_root` hands gpui for
//! a root the frame skipped: the token of the recording the root has, and the build of the subtree from what the frame around it
//! handed down (`FrameEnv`), which gpui runs because the recording of a culled root is empty.

use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::{EnterKey, Retain};
use crate::renderer::{FrameEnv, GpuixView};

/// What marks a root for a patch, as the frame that made the root marked it.
#[derive(Clone, Copy)]
pub(crate) enum RootPatch {
    None,
    Repaint,
    Relayout,
}

impl RootPatch {
    pub(crate) fn apply(self, retained: gpui::Retained) -> gpui::Retained {
        match self {
            Self::None => retained,
            Self::Repaint => retained.patchable(),
            Self::Relayout => retained.patchable_relayout(),
        }
    }
}

/// What the frame told gpui of the root besides its build. Every `retained` element of a root is made from it (`Self::retained`), as the
/// frame builds it (`retained_root`, `recorded_root`) and as a translate builds it again (`GpuixView::scroll_root_element`), so that
/// what gpui learns of a root does not depend on which of the three made it.
#[derive(Clone)]
pub(crate) struct RootShape {
    pub token: u64,
    /// `Some` for a root a scroller may move (`Retained::relocatable`).
    pub overscan: Option<gpui::Pixels>,
    pub ignores_text_color: bool,
    pub subtree: crate::layout::cull::Subtree,
    pub lift_z: Option<i32>,
    pub patch: RootPatch,
}

impl RootShape {
    /// The element for the root `id`: `build` builds the subtree when gpui cannot use what it recorded of it, and `on_replay` is
    /// told of every phase of it that gpui replays.
    pub(crate) fn retained(
        &self,
        id: u64,
        build: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> gpui::AnyElement + 'static,
        on_replay: impl Fn(gpui::RetainedPhase, gpui::Point<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> gpui::Retained {
        let mut retained = gpui::retained(crate::renderer::retained_id(id), self.token, build)
            .on_replay_translated(on_replay)
            .cull_outset(self.subtree.outset())
            .reach_outset(self.subtree.painted_outset());
        if let Some(overscan) = self.overscan {
            retained = retained.relocatable(overscan);
        }
        if self.ignores_text_color {
            retained = retained.ignoring_text_color();
        }
        if let Some(z) = self.lift_z {
            retained = retained.lift_z(z);
        }
        self.patch.apply(retained)
    }
}

#[derive(Clone)]
pub(crate) struct ScrollRoot {
    pub shape: RootShape,
    pub env: FrameEnv,
}

/// The roots by element id.
#[derive(Default)]
pub(crate) struct ScrollRoots(FxHashMap<u64, ScrollRoot>);

impl Retain {
    /// The key the element on top of the stack was entered with, if it is in a `div` scroller and small enough to be a root the
    /// scroller moves: the element a frame is building, which may be recorded to be put elsewhere. A box too big for a root (the
    /// column that holds a chat's messages) is built, and what is in it is judged by itself.
    pub(crate) fn scroll_root_entry(&self) -> Option<EnterKey> {
        let node = &self.nodes[*self.stack.last()? as usize];
        node.scroller.is_some_and(|scroller| scroller.div && scroller.holds(node.id)).then_some(EnterKey(node.enter))
    }

    /// Keeps the root `id` that the frame recorded to be put elsewhere.
    pub(crate) fn add_scroll_root(&mut self, id: u64, root: ScrollRoot) {
        // A pass that rebuilds a frame to compare it, or only lays out, leaves the plan as the frame made it; a build that gpui asked
        // for after the frame is of a root the frame entered, and kept it.
        if self.reference || self.layout_only || self.deferred {
            return;
        }
        self.plan.scroll_roots.0.insert(id, root);
    }

    pub(crate) fn scroll_root(&self, id: u64) -> Option<&ScrollRoot> {
        self.plan.scroll_roots.0.get(&id)
    }
}

impl GpuixView {
    /// The element for the root `id` that a translate of its scroller builds where it is, as the frame shown has it, or `None` for an
    /// id that is no root a frame recorded or one the tree no longer has.
    pub(crate) fn scroll_root_element(&mut self, id: u64, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> Option<gpui::AnyElement> {
        use gpui::IntoElement;

        let root = self.retain.scroll_root(id)?.clone();
        let now = self.pass_instant(window);
        let tree_arc = self.tree.clone();
        let tree = tree_arc.lock().unwrap();
        let parent = tree.elements.get(&id)?.parent?;
        // What stands before the root among its siblings may have come or gone since the frame, which a text selection counts.
        let index = tree.children_of(parent)?.iter().position(|sibling| *sibling == id)? as u32;
        let env = root.env.for_scroll(index, now, self.focus.styles(&tree, tree.keyboard_focus_dim()), window.viewport_size());
        crate::layout::box_generation::hold_display(&tree, self.css_transitions.held_displays());
        crate::accessibility::links::sync(&tree);
        drop(tree);
        let view = cx.weak_entity();
        let hook = crate::renderer::replayed_hook(id, self.tapes.clone(), self.measurements.clone());
        let shape = root.shape;
        let build = move |window: &mut gpui::Window, cx: &mut gpui::App| {
            view.update(cx, |view, cx| view.build_scroll_root(id, env, window, cx))
                .expect("the view of a window lives as long as the window draws")
        };
        Some(shape.retained(id, build, hook).into_any_element())
    }
}

impl GpuixView {
    /// The subtree of the root `id` as [`Self::scroll_root_element`]'s element builds it. What it writes into the registries is
    /// only captured: a translate that builds it where it is may still be declined, and the registries take the writes in the place
    /// of the root's last ones when the frame it drew is settled (`TapeStore::note_rebuilt`).
    fn build_scroll_root(&mut self, id: u64, env: FrameEnv, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> gpui::AnyElement {
        use gpui::IntoElement;

        let tape = crate::tape::Tape::capturing(env.doc_path());
        let element = self.build_subtree_untaped(id, env, window, cx);
        self.tapes.note_rebuilt(id, tape.clone());
        crate::tape::Taped::new(element, tape).into_any_element()
    }
}

/// The builder of the roots a window asks for (`Window::set_scroll_patch_builder`).
struct Roots {
    view: gpui::WeakEntity<GpuixView>,
}

impl gpui::ScrollPatchBuilder for Roots {
    fn knows(&self, id: &gpui::GlobalElementId, cx: &gpui::App) -> bool {
        let Some(root) = crate::renderer::retained_root_of(id) else {
            return false;
        };
        // A view that is being updated cannot be read; the frame is held whole, as the gate holds it.
        let Some(view) = self.view.upgrade().filter(|view| !view.is_updating(cx)) else {
            return false;
        };
        view.read(cx).retain.scroll_root(root).is_some()
    }

    fn build(&self, id: &gpui::GlobalElementId, window: &mut gpui::Window, cx: &mut gpui::App) -> Option<gpui::AnyElement> {
        let root = crate::renderer::retained_root_of(id)?;
        self.view.update(cx, |view, cx| view.scroll_root_element(root, window, cx)).ok().flatten()
    }
}

pub(super) fn install(window: &mut gpui::Window, view: gpui::WeakEntity<GpuixView>) {
    window.set_scroll_patch_builder(Some(Rc::new(Roots { view })));
}
