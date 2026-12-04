//! Which subtrees of the element tree a frame leaves unbuilt, because gpui replays what they left in
//! the frame before (#37 step 5b).
//!
//! gpui consumes its elements every frame, so skipping a subtree means handing gpui a
//! `gpui::retained` element in its place and replaying what it prepainted and painted. A frame
//! decides before it builds an element: it skips it when the last build recorded it as eligible, its
//! entry key is the same, and no source of the frame names it or anything below it (see
//! `Sources`). Everything below is also how the last build of an element is judged after the fact,
//! which is how eligibility and the entry key are recorded.
//!
//! A built element has a *key*, what its build is a function of that the retained tree can see: its
//! `subtree_revision`, a fingerprint of what it inherits (hashed by content: group, container and
//! highlight scopes are fresh `Arc`s every frame), and its shape (where it is, what its parent made
//! of it). What the tree cannot see is *volatile*: pointer and focus state, running motion,
//! transitions and animations, scrolling, measurements, the selection. An element is *changed* when
//! its key or its volatile inputs differ from the last build, or it has never been built. The
//! ancestors of changed elements are the *spine*, which builds anyway.
//!
//! A subtree is *retained* when nothing in it changed and nothing in it is on the exclusion list
//! (`Exclusion`), and no absolute box in it has its containing block above it. What it lifts into the
//! stacking context around it does not matter: gpui keeps a lifted element that is a root of its own
//! as a hole in the recording of the subtree around it, and any other as a fragment of it. The
//! maximal such subtrees are the would-be placeholders. They are counted, and every other
//! element is counted under the first reason it is not in one.
//!
//! What an element reads of other elements is in its key, or the element is excluded: a link
//! (`<label>`, `aria-*` references, see `accessibility::links_key`) and whether a click on it is
//! taken (the click path) are in its shape, and a custom element says what it keeps for itself
//! (`CustomElement::retain_state`) or is rebuilt every frame. An `overflow: hidden` element is
//! no obstacle: its scroll offset is a volatile input like a scroller's, and what a clip does to
//! what is inside it is gpui's replay key (content mask, absolute bounds), not the build's.
//!
//! Known gap, found by the verify mode only where a test reaches it: a parent whose children are
//! chosen by `hold_display` (a `display` transition with `allow-discrete`) builds a different set
//! of children with an unchanged key.
//!
//! Not known at build time: that layout gives a retained subtree the same box it had. Step 5's
//! replay key checks that, so the numbers here are an upper bound for frames that move layout.

use std::collections::HashMap;
use std::hash::Hasher;
use std::rc::Rc;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet, FxHasher};

mod debug;
mod declared;
pub(crate) mod entering;
pub(crate) mod gate;
mod patch;
pub(crate) mod scroll_gate;
pub(crate) mod scroll_roots;

pub(crate) use patch::Patching;
pub(crate) use scroll_gate::Asked;

use crate::events::hover_paint::PATCH_ROOT_MAX_ELEMENTS;
use crate::renderer::{GroupScope, Inherited};
use crate::tape::BuildEffect;

/// A hash of the contents of what the build reads, cheap enough to run once per element.
pub(crate) struct Fingerprint(FxHasher);

impl Fingerprint {
    pub(crate) fn new() -> Self {
        Self(FxHasher::default())
    }

    pub(crate) fn word(&mut self, word: u64) {
        self.0.write_u64(word);
    }

    pub(crate) fn bits(&mut self, flags: &[bool]) {
        self.0.write_u64(flags.iter().fold(0, |bits, flag| bits << 1 | u64::from(*flag)));
    }

    pub(crate) fn f32(&mut self, value: f32) {
        self.0.write_u32(value.to_bits());
    }

    pub(crate) fn f64(&mut self, value: f64) {
        self.0.write_u64(value.to_bits());
    }

    pub(crate) fn option_f64(&mut self, value: Option<f64>) {
        self.0.write_u64(value.map_or(u64::MAX, f64::to_bits));
    }

    pub(crate) fn str(&mut self, value: &str) {
        self.0.write(value.as_bytes());
        self.0.write_u8(0xff);
    }

    pub(crate) fn hash<T: std::hash::Hash>(&mut self, value: &T) {
        value.hash(&mut self.0);
    }

    pub(crate) fn finish(&self) -> u64 {
        self.0.finish()
    }
}

/// Everything in `Inherited` the build of an element below reads. A field added to `Inherited` has
/// to be added here: the size test below is there to say so.
fn inherited_fingerprint(inherited: &Inherited) -> u64 {
    let mut fp = Fingerprint::new();
    fp.bits(&[
        inherited.selectable,
        inherited.inert,
        inherited.pointer_events_none,
        inherited.visibility_hidden,
        inherited.visibility_set,
        inherited.frameless,
        inherited.above_root,
        inherited.table.collapse,
        inherited.table.caption_bottom,
        inherited.table.hide_empty_cells,
    ]);
    fp.f32(inherited.selection_wash.h);
    fp.f32(inherited.selection_wash.s);
    fp.f32(inherited.selection_wash.l);
    fp.f32(inherited.selection_wash.a);
    // A highlight excludes everything it covers, so which one is all the key needs.
    fp.word(inherited.highlight.as_ref().map_or(0, |highlight| highlight.declaration + 1));
    fp.hash(&inherited.app_region);
    inherited.colors.fingerprint(&mut fp);
    inherited.lengths.fingerprint(&mut fp);
    fp.f64(inherited.font_weight);
    inherited.underline_offset.fingerprint(&mut fp);
    fp.option_f64(inherited.line_height);
    fp.f32(inherited.underline_reach);
    fp.hash(&inherited.computed_variations);
    inherited.font_state.fingerprint(&mut fp);
    inherited.direction.fingerprint(&mut fp);
    fp.hash(&inherited.list_style);
    fp.hash(&inherited.interpolate_size);
    fp.f64(inherited.table.spacing.horizontal);
    fp.f64(inherited.table.spacing.vertical);
    fp.hash(&inherited.table_row);
    fp.hash(&inherited.table_cell);
    fp.hash(&inherited.container);
    let mut group = inherited.groups.as_deref();
    while let Some(scope) = group {
        group_fingerprint(scope, &mut fp);
        group = scope.parent.as_deref();
    }
    fp.word(0);
    if let Some(scope) = inherited.containers.as_deref() {
        scope.fingerprint(&mut fp);
    }
    fp.word(0);
    if let Some(scope) = inherited.self_container.as_deref() {
        scope.fingerprint(&mut fp);
    }
    fp.finish()
}

/// The custom properties `inherited` hands down, which the key holds apart from the rest for the
/// same reason as the colours: only a subtree that read one (`Record::reads_custom`) is another
/// build for a change in them. The containers above hold theirs in `inherited`.
fn custom_fingerprint(inherited: &Inherited) -> u64 {
    let mut fp = Fingerprint::new();
    inherited.custom.fingerprint(&mut fp);
    fp.finish()
}

/// The colours `inherited` hands down, which the key holds apart from the rest: only a subtree
/// that read the colour it inherits (`Record::reads_colors`) is another build for a change in them.
fn colors_fingerprint(inherited: &Inherited) -> u64 {
    let mut fp = Fingerprint::new();
    inherited.colors.fingerprint_colors(&mut fp);
    fp.finish()
}

fn group_fingerprint(scope: &GroupScope, fp: &mut Fingerprint) {
    fp.str(&scope.name);
    fp.bits(&[scope.state.hovered, scope.state.active, scope.state.focused_within]);
}

/// Why an element cannot be inside a retained subtree, whatever happens around it. Step 5 lifts
/// them one at a time; the order here is only the order of the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Exclusion {
    /// `onScroll` on an element that scrolls: its paint calls the listener. `onLayout` and the
    /// observers are read from the published boxes after the draw (`observers::frame_sweep`).
    PaintReporter,
    /// It declares a `highlight`, or is inside one.
    Highlight,
    /// A custom element that has no `retain_state`: `<code-block>`, `<markdown>` and `<diff>`, which hold
    /// scrollers whose offset only gpui knows.
    CustomElement,
    /// An `<svg>` that has not been painted yet, whose raster is still being made, or whose document
    /// changed and is too big to be rasterised in paint.
    Svg,
    /// The list and the boxes around it are built by every frame, so no recording holds a list. Its
    /// rows are roots of their own, built in sessions of theirs (`Retain::begin_row`).
    VirtualList,
    DisplayContents,
    Anchored,
    Sticky,
    Fixed,
    /// `overflow: scroll` or `auto`.
    Scroller,
    /// `layout` prop: moves by an offset of its own. The box is built by every frame, so that its
    /// glide starts where a commit moved it; whether a glide runs is asked of a tick by
    /// [`Retain::preview`], not recorded.
    LayoutAnimation,
    /// `position: absolute`, an intrinsic width keyword or a natural width: gpui's layout
    /// rewrites the box after it is requested, so the layout nodes it left are not the next
    /// frame's to use.
    UnstableLayout,
}

impl Exclusion {
    const ALL: [Exclusion; 12] = [
        Self::PaintReporter,
        Self::Highlight,
        Self::CustomElement,
        Self::Svg,
        Self::VirtualList,
        Self::DisplayContents,
        Self::Anchored,
        Self::Sticky,
        Self::Fixed,
        Self::Scroller,
        Self::LayoutAnimation,
        Self::UnstableLayout,
    ];

    /// Whether what the element paints or lays out follows the clock or the arrival of something
    /// (a raster, an image), so that a tick which builds only what runs on a clock would leave it
    /// as it was. A custom element that has no `retain_state` (`<code-block>`, `<markdown>`, `<diff>`)
    /// does not: it is rebuilt by every frame that builds its page and paints the same in a tick.
    /// Nor does a virtual list: its rows are measured in the frame that builds them, and what
    /// changes them afterwards (a scroll, a new window of rows, an animation in a row) is a source
    /// of its own, so a tick leaves the list as that frame painted it.
    pub(crate) fn varies_with_time(self) -> bool {
        matches!(self, Self::Highlight | Self::Svg)
    }

    fn name(self) -> &'static str {
        match self {
            Self::PaintReporter => "paint-reporter",
            Self::Highlight => "highlight",
            Self::CustomElement => "custom-element",
            Self::Svg => "svg",
            Self::VirtualList => "virtual-list",
            Self::DisplayContents => "display-contents",
            Self::Anchored => "anchored",
            Self::Sticky => "sticky",
            Self::Fixed => "fixed",
            Self::Scroller => "scroller",
            Self::LayoutAnimation => "layout-animation",
            Self::UnstableLayout => "unstable-layout",
        }
    }
}

/// What made an element build differently from the last time, first of these that differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Cause {
    New,
    /// JS changed it or something below it.
    Edited,
    Inherited,
    Shape,
    Pointer,
    Focus,
    Scroll,
    Measurement,
    Selection,
    Motion,
    Transition,
    Animation,
    MotionValues,
    InlineMotion,
    Blink,
}

impl Cause {
    const ALL: [Cause; 15] = [
        Self::New,
        Self::Edited,
        Self::Inherited,
        Self::Shape,
        Self::Pointer,
        Self::Focus,
        Self::Scroll,
        Self::Measurement,
        Self::Selection,
        Self::Motion,
        Self::Transition,
        Self::Animation,
        Self::MotionValues,
        Self::InlineMotion,
        Self::Blink,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Edited => "edited",
            Self::Inherited => "inherited",
            Self::Shape => "shape",
            Self::Pointer => "pointer",
            Self::Focus => "focus",
            Self::Scroll => "scroll",
            Self::Measurement => "measurement",
            Self::Selection => "selection",
            Self::Motion => "motion",
            Self::Transition => "transition",
            Self::Animation => "animation",
            Self::MotionValues => "motion-values",
            Self::InlineMotion => "inline-motion",
            Self::Blink => "blink",
        }
    }
}

/// Motion that changes what an element builds without the tree changing. Bits of `Vol::dynamic`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Dynamic {
    Motion = 1,
    Transition = 2,
    Animation = 4,
    MotionValues = 8,
    InlineMotion = 16,
    /// What runs on a `display: contents` element the build was spliced out of, which only its
    /// children are built for: nothing on the child says what it is.
    Spliced = 32,
    /// What the element paints follows the clock and nothing else of it does, see
    /// `CustomElement::follows_clock`.
    Blink = 64,
}

impl Dynamic {
    /// The kinds that only ever run on the element they are noted on, so that what the element
    /// is running can be asked of its own state (`Sources::dormant`).
    pub(crate) const OWN: u8 =
        Self::Motion as u8 | Self::Transition as u8 | Self::Animation as u8 | Self::MotionValues as u8 | Self::Blink as u8;

    /// The kinds that run for as long as the element lives and only paint, so that the element is dormant when it is culled
    /// (`Dormancy`): a transition ends by itself and a caret is one clock, and neither is a reason to keep a recording from
    /// being culled at the clip.
    pub(crate) const RUNS_ON: u8 = Self::Motion as u8 | Self::Animation as u8 | Self::MotionValues as u8 | Self::InlineMotion as u8;
}

/// What the build of an element is a function of that the retained tree can see.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Key {
    revision: u64,
    inherited: u64,
    /// The colours in `Inherited`, see [`colors_fingerprint`].
    colors: u64,
    /// The custom properties in `Inherited`, see [`custom_fingerprint`].
    custom: u64,
    shape: u64,
}

impl Key {
    /// Whether an element built under `self` is built differently under `now`, given whether it
    /// read the colour and the custom properties it inherits.
    fn inherits_differently(&self, now: &Key, reads_colors: bool, reads_custom: bool) -> bool {
        self.inherited != now.inherited
            || (reads_colors && self.colors != now.colors)
            || (reads_custom && self.custom != now.custom)
    }
}

/// The key an element had when it was entered, before its own build added to its shape: all a
/// frame knows of it before it builds it. A deferred build is entered with the key the frame
/// that deferred it computed, since the parent whose shape it is part of is not there.
#[derive(Clone, Copy)]
pub(crate) struct EnterKey(Key);

/// What the build of an element reads that the retained tree cannot see.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Vol {
    pointer: u16,
    inline_pointer: u64,
    focus: u16,
    scroll: u64,
    measurement: u64,
    selection: u64,
    dynamic: u8,
}

impl Vol {
    /// The first thing that differs, if any. Motion that is running differs from itself.
    fn cause_against(&self, before: &Vol) -> Option<Cause> {
        if self.pointer != before.pointer || self.inline_pointer != before.inline_pointer {
            return Some(Cause::Pointer);
        }
        if self.focus != before.focus {
            return Some(Cause::Focus);
        }
        if self.scroll != before.scroll {
            return Some(Cause::Scroll);
        }
        if self.measurement != before.measurement {
            return Some(Cause::Measurement);
        }
        if self.selection != before.selection {
            return Some(Cause::Selection);
        }
        let dynamic = self.dynamic | before.dynamic;
        [
            (Dynamic::Motion, Cause::Motion),
            (Dynamic::Transition, Cause::Transition),
            (Dynamic::Animation, Cause::Animation),
            (Dynamic::MotionValues, Cause::MotionValues),
            (Dynamic::InlineMotion, Cause::InlineMotion),
            (Dynamic::Blink, Cause::Blink),
        ]
        .into_iter()
        .find(|(kind, _)| dynamic & *kind as u8 != 0)
        .map(|(_, cause)| cause)
    }
}

/// What the last build recorded about an element.
#[derive(Clone)]
struct Record {
    key: Key,
    enter: Key,
    vol: Vol,
    digest: u64,
    eligible: bool,
    /// Counts the frames that built the element on their own: a frame that finds the element
    /// changed builds it, and what gpui recorded of it before is of another build. See `token`.
    epoch: u64,
    /// What gpui's retained element is keyed by: equal for two frames only when the element was
    /// entered with the same key and has not been built on its own in between.
    token: u64,
    lift_z: Option<i32>,
    forms_context: bool,
    /// `Node::lift_run`.
    lift_run: bool,
    /// The element or something in it is handed to the stacking context around it.
    lifts: bool,
    /// gpui is not asked to move a recording of it (`Node::blocks_move`).
    blocks_move: bool,
    /// The element or something in it runs a loop (`Dynamic::RUNS_ON`): `Below::animated`.
    animated: bool,
    /// Something it hands to the context around it is a retained root of its own, `Below::lifted_roots`.
    lifted_roots: bool,
    /// The element or something in it carries the relevance watch, `Below::watched` for the parent.
    watches: bool,
    /// What `Below::holes` added up to when it was built: what the lifted elements in it, however
    /// deep, were keyed by.
    holes: u64,
    /// Elements in the subtree.
    size: u32,
    /// The element is a root that a hover or a virtual row makes and a patch repaints, registered as one (`Node::hover_root`).
    hover_root: bool,
    /// The element held such a root below it and is the spine of it when a scroller records it to move (`Retain::spine_of_hover_roots`).
    spine_over_hover: bool,
    /// The element is a patch root: something in it declares a hover that only
    /// paints (`Node::patch_root`), it is small enough to be a unit, lifts nothing out of it, and nothing
    /// runs on it. A scroller in it is no reason: its offset is a source, and a tick that finds it
    /// moved is built whole.
    patch_root: bool,
    /// The element is a box root: a plain box whose border box what is in it cannot change (`layout::box_root`),
    /// small enough, nothing in it excluded or lifted. gpui may lay it out again in a patch (`Plan::box_ids`).
    box_root: bool,
    /// The build read the colour the element inherits (`color::reads`): a text that sets no colour of
    /// its own, a `currentColor`, an element that paints as it likes. A colour is part of the key of
    /// the record only then.
    reads_colors: bool,
    /// Something built in the subtree read a custom property (`custom_properties::reads`): a
    /// transform with a `var()`, a `style()` query on the parent. A subtree that read none is the
    /// same build under other custom properties.
    reads_custom: bool,
    /// The element is costly to build, see [`costly`]: all that makes a root of a few elements worth it.
    costly: bool,
    subtree: crate::layout::cull::Subtree,
    effects: Option<Rc<[BuildEffect]>>,
    /// Whether gpui has a recording of the subtree to replay: it asked for the build, or the frame
    /// before skipped the subtree.
    seasoned: bool,
    /// The selection the element was built under. The frame that finds a new selection builds
    /// only the elements it visits, so one it did not (under `display: none`) is still of the old.
    selection: u64,
    /// Nothing in the subtree is excluded: `eligible`.
    unit_eligible: bool,
    /// What runs where a unit of the element would be rebuilt, see [`Motion`].
    motion: Motion,
    /// Why the element is no unit though something runs on it, if the build says.
    refusal: Option<Refusal>,
    /// `Node::wrapped` of the last build.
    wrapped: Option<Option<gpui::Pixels>>,
    /// Built in the content a read of geometry forced (`Node::under_forced`): the layout of it is
    /// carried across the draws that skip the host, see [`Retain::skip_content`].
    forced: bool,
}

/// Why an element something runs on is no unit: the first of these that holds of its last build.
/// What a tick that is drawn whole for it is counted under (`getPatchCounters().unpatchable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The element is of a kind a patch cannot repeat, see [`Exclusion`].
    Excluded(Exclusion),
    /// Something in it is.
    ExcludedBelow(Exclusion),
    /// It holds something absolutely positioned against a containing block outside it: gpui keeps no
    /// root whose layout is rewritten against a box it does not hold. (An absolute element is a unit
    /// itself, its own containing block being outside.)
    Escapes,
    /// Something in it is lifted out of it into a stacking context it does not form.
    Lifts,
    /// Something in it scrolls, which a scroll bypasses the tape a patch compares with.
    Scrolls,
    /// What runs on it moves what it lays out.
    LayoutAnimation,
    /// It holds more elements than a unit may.
    TooLarge,
    /// It paints something that an element outside it paints (the canvas, see `viewport`): a patch of it alone leaves that
    /// as it was.
    PaintsForParent,
}

impl Refusal {
    pub(crate) fn key(self) -> String {
        match self {
            Self::Excluded(kind) => format!("Excluded:{}", kind.name()),
            Self::ExcludedBelow(kind) => format!("ExcludedBelow:{}", kind.name()),
            Self::Escapes => "Escapes".to_owned(),
            Self::Lifts => "Lifts".to_owned(),
            Self::Scrolls => "Scrolls".to_owned(),
            Self::LayoutAnimation => "LayoutAnimation".to_owned(),
            Self::TooLarge => "TooLarge".to_owned(),
            Self::PaintsForParent => "PaintsForParent".to_owned(),
        }
    }
}

/// The motion a unit would repaint: what runs on the element.
#[derive(Clone, Copy, Default)]
struct Motion {
    /// `Vol::dynamic` of the elements, or-ed.
    dynamic: u8,
    /// What runs on each of them only changes what it paints, see [`Retain::paints_only`].
    paints_only: bool,
}

impl Record {
    /// Whether the last build of the element found it a unit to be: only paint-only motion runs on
    /// it, and it lifts nothing out of it (`end_unit` judges the build for what is inside).
    fn is_unit_candidate(&self) -> bool {
        let only_motion = self.motion.dynamic & Dynamic::OWN != 0 && self.motion.dynamic & !Dynamic::OWN == 0;
        // `Record::lifts` is true of every lifted element: whether it holds a descendant that lifts
        // out of it is for `end_unit` to find in the build.
        let lifts_out = self.lifts && self.lift_z.is_none();
        self.unit_eligible && !lifts_out && only_motion && self.motion.paints_only
    }
}

const NO_PARENT: u32 = u32::MAX;

/// Where each reason is counted: `perf_counters` keeps one number per slot.
const EXCLUDED: usize = 0;
const UNDER: usize = EXCLUDED + Exclusion::ALL.len();
const CHANGED: usize = UNDER + Exclusion::ALL.len();
const SPINE: usize = CHANGED + Cause::ALL.len();
const ESCAPES: usize = SPINE + 1;
const MOVED: usize = ESCAPES + 1;
const OVERSIZED: usize = MOVED + 1;
pub(crate) const RETAINED: usize = OVERSIZED + 1;
pub(crate) const SLOTS: usize = RETAINED + 1;

/// What a counted slot is called in a report.
pub(crate) fn slot_name(slot: usize) -> String {
    match slot {
        EXCLUDED..UNDER => format!("excluded:{}", Exclusion::ALL[slot - EXCLUDED].name()),
        UNDER..CHANGED => format!("under:{}", Exclusion::ALL[slot - UNDER].name()),
        CHANGED..SPINE => format!("changed:{}", Cause::ALL[slot - CHANGED].name()),
        SPINE => "spine".to_owned(),
        ESCAPES => "escapes".to_owned(),
        MOVED => "moved:scroll".to_owned(),
        OVERSIZED => "oversized:scroll".to_owned(),
        RETAINED => "retained".to_owned(),
        _ => unreachable!("no slot {slot}"),
    }
}

/// A scroller, or other clip scrolled by script, that an element is inside of. A subtree inside it
/// that is skipped is recorded to be put elsewhere when the scroller moves it, see
/// [`gpui::Retained::relocatable`].
#[derive(Clone, Copy)]
pub(crate) struct Scroller {
    pub window: gpui::WindowId,
    /// The size of its box, which bounds what a root is worth recording.
    pub viewport: gpui::Size<gpui::Pixels>,
    /// How far past its clip a root is recorded, see [`gpui::Retained::relocatable`].
    pub overscan: gpui::Pixels,
    /// The scroller is a `div` whose content is its children, and not a virtual list that asks for its rows.
    pub div: bool,
    /// What gpui calls the scroller where it says which one a translate moved (`ScrollHandle::scroll_key`, `ListState::scroll_key`).
    pub key: gpui::ScrollKey,
}

/// Roots of at most this many viewports (per axis) are recorded to be moved by their scroller. A
/// bigger one is not a root: it is built, and what is below it is judged by itself.
const ROOT_VIEWPORTS: f32 = 2.0;

/// The overscan of a scroller that has no box yet, in viewports of its window-sized stand-in.
const UNLAID_OVERSCAN_VIEWPORTS: f32 = 0.5;

impl Scroller {
    /// The scroller `handle` is, if its content can move: it scrolls for the user or by script
    /// along an axis, and it has been laid out. Before its first layout a scroller for the user has
    /// the window for a viewport, which it cannot be bigger than, and the axes its style scrolls
    /// (`declared`, which the handle learns when it paints): the first frame records its content to
    /// be moved, as the frames after do, where it would else record it where it stands and build it
    /// again when the scroller first moves it.
    ///
    /// A root is recorded when it is built, up to the clip of the scroller, and replayed while it is
    /// shown, at most a viewport of the scroller (its height, its width, or the larger, as it
    /// scrolls) and its own height further (a root is at most `ROOT_VIEWPORTS` viewports tall). The
    /// overscan is how far past the clip a root is kept (the cull lead); gpui sizes the region that
    /// the recording is valid in from it and from the clip and the root
    /// (`Relocation::new`), so that a root is not built again for `RelocationMiss::Region` over
    /// that trip.
    ///
    /// The first frame, before the scroller has a box, keeps half of the reach of its window-sized
    /// viewport (`UNLAID_OVERSCAN_VIEWPORTS`): the window is several times the real viewport of a
    /// scroller in a dialog, so a band of three of them would be prepainted for nothing, and the
    /// roots in it that the first scroll culls (the band is now three real viewports) miss on
    /// `RelocationMiss::Place` and are built again.
    pub(crate) fn of(
        handle: &gpui::ScrollHandle,
        window: gpui::WindowId,
        window_size: gpui::Size<gpui::Pixels>,
        declared: gpui::Point<bool>,
    ) -> Option<Self> {
        let (offset, max, user) = (handle.offset(), handle.max_offset(), handle.user_scrollable());
        let laid_out = handle.padding_box().size;
        let unlaid = laid_out.width <= gpui::px(0.0) || laid_out.height <= gpui::px(0.0);
        let (viewport, moves_x, moves_y) = if unlaid {
            (window_size, declared.x, declared.y)
        } else {
            (
                laid_out,
                (user.x && max.x > gpui::px(0.0)) || offset.x != gpui::px(0.0),
                (user.y && max.y > gpui::px(0.0)) || offset.y != gpui::px(0.0),
            )
        };
        let reach = match (moves_x, moves_y) {
            (false, false) => return None,
            (true, false) => viewport.width,
            (false, true) => viewport.height,
            (true, true) => viewport.width.max(viewport.height),
        };
        let overscan = if unlaid { reach * UNLAID_OVERSCAN_VIEWPORTS } else { reach * (1.0 + ROOT_VIEWPORTS) };
        Some(Self { window, viewport, overscan, div: true, key: handle.scroll_key() })
    }

    /// The scroller a virtual list is for its rows: it always scrolls, by its height. Before its
    /// first layout it has the window for a viewport, as `of` does.
    ///
    /// A row is recorded when the list builds it, up to `overdraw` outside the clip, and replayed
    /// while it is shown, at most a viewport and its own height further (a root is at most
    /// `ROOT_VIEWPORTS` viewports tall, and the box of a row that has never painted is not known).
    /// The overscan is how far past the clip a row is kept; the region it is valid in is sized by
    /// gpui from it, the clip and the row (`Relocation::new`), see `Scroller::of`.
    pub(crate) fn of_list(
        window: gpui::WindowId,
        key: gpui::ScrollKey,
        viewport: gpui::Size<gpui::Pixels>,
        overdraw: gpui::Pixels,
        window_size: gpui::Size<gpui::Pixels>,
    ) -> Self {
        let viewport = if viewport.width <= gpui::px(0.0) || viewport.height <= gpui::px(0.0) { window_size } else { viewport };
        Self { window, viewport, overscan: viewport.height * (1.0 + ROOT_VIEWPORTS) + overdraw, div: false, key }
    }

    /// Whether the element's last box is small enough to be recorded to move, and so for a scroller to move; `None` if it has
    /// none (it never painted, and is no root yet). Read once for an element, when it is entered (`Node::fit`). What a box of a `div` scroller holds past it counts (`ElementBounds::overflow_width`): a box that is as small as
    /// the window and holds a page that is much taller (the body of a document that scrolls) is the spine of what it holds,
    /// and the boxes below it are what moves.
    fn fits(&self, id: u64) -> Option<bool> {
        crate::automation::get_bounds(self.window, id).map(|bounds| {
            let (past_x, past_y) = if self.div { (bounds.overflow_width, bounds.overflow_height) } else { (0.0, 0.0) };
            bounds.width + past_x <= f64::from(f32::from(self.viewport.width) * ROOT_VIEWPORTS)
                && bounds.height + past_y <= f64::from(f32::from(self.viewport.height) * ROOT_VIEWPORTS)
        })
    }
}

/// What the children of an element were built from, see [`Retain::note_entry_start`].
struct EntryStart {
    start: crate::renderer::BuildStart,
    shape: u64,
}

/// An element a frame did not build, standing in for the record of its last build.
struct Skipped {
    size: u32,
    digest: u64,
}

struct Node {
    id: u64,
    parent: u32,
    /// One past the last node below this one.
    end: u32,
    key: Key,
    enter: Key,
    vol: Vol,
    exclusion: Option<Exclusion>,
    /// Every reason a build site gave the element (`Retain::exclude`), lifted or not.
    #[cfg(feature = "test-support")]
    own_exclusions: declared::Reasons,
    lift_z: Option<i32>,
    forms_context: bool,
    /// An animation of the element's opacity or transform was current when it was built: the element is an
    /// effect group or has a transform at every value it samples, so `lift_z` holds for as long as the run does.
    lift_run: bool,
    /// The element is a containing block for the absolutely positioned boxes below it.
    positioned: bool,
    /// The element is absolutely positioned: gpui rewrites its box against its containing block.
    absolute: bool,
    /// Something above scrolled, so the box this one was recorded at is not where it is.
    moved: bool,
    /// The scroller around it, if it is one gpui can move recordings for.
    scroller: Option<Scroller>,
    /// What `Scroller::fits` says of the element, read once when it is entered: the boxes it reads are those of the last painted
    /// frame, which the build does not change, and the checks of a frame ask it several times for each element.
    fit: Option<bool>,
    costly: bool,
    /// See [`Entry::patch_root`].
    patch_root: bool,
    /// A hover or a virtual row makes the element a patch root (not a quiet window), and it was entered as the root that a patch repaints
    /// (`Retain::begin_patch_root`): what [`Self::hover_root`] is judged from once it is built.
    hover_candidate: bool,
    /// The element is registered as a patch root that a hover or a virtual row made (`Recording::patch_root`), built or skipped.
    hover_root: bool,
    /// The element paints a clip of its own (`overflow` other than `visible` on an axis), which a scroll patch cannot move what is
    /// under it through (`NotRelocatable.nested`).
    clips: bool,
    /// The element was entered as a candidate patch anchor (`Retain::begin_anchor`).
    anchor: bool,
    /// The element is a candidate box root, see [`Entry::box_root`], and nothing above it is one.
    box_root: bool,
    /// Its style and its parent's make it a box root candidate (`Entry::box_root`) and it is built where one is made
    /// (`Retain::fits_box_root`): all that `box_root` asks but a record of its last build and that this frame records.
    box_candidate: bool,
    /// Only with `verify`: a hash of what the build made of the element itself.
    digest: u64,
    /// The element was built as a `display: none` host, which paints and lays out nothing.
    absent: bool,
    /// Where among the children it built the ones that came back absent were.
    absent_children: Vec<usize>,
    subtree: crate::layout::cull::Subtree,
    /// The build effects noted since the element was entered, and until it was left.
    effects_start: usize,
    effects_end: usize,
    skipped: Option<Skipped>,
    paints_only: bool,
    /// What runs on the element changes the colour of a border that its table paints (`Retain::borders_run`): it only paints,
    /// but not in a root of its own.
    borders_run: bool,
    /// The text colour runs on the element, a part of a table with collapsed borders, and no border below it followed it as
    /// of the records of the parts (`Retain::watch_borders_follow_colour_run`).
    watches_borders: bool,
    /// The element is a table with collapsed borders, which paints the borders of its parts.
    collapsed_table: bool,
    /// What the element is built with paints in another element, see [`Refusal::PaintsForParent`].
    paints_for_parent: bool,
    /// Whether gpui was handed the element to record when it was left, and the overscan it was
    /// recorded with (`Recording::overscan`).
    wrapped: Option<Option<gpui::Pixels>>,
    /// Whatever the build of the element turns out to be, the frame can hand it to gpui to record,
    /// for the frame after to replay: it is built in a plain context, in a frame that plans, outside
    /// a unit and a deferred build (see `Retain::to_record`).
    records: bool,
    /// The element is the host of content that a read of geometry forces to be built, see
    /// [`Retain::forced_host`].
    forced_host: bool,
    /// The element carries the relevance watch (`layout::content_visibility::watch`), see
    /// [`Retain::watches_relevance`] and [`Node::lifts_watched`].
    watches_relevance: bool,
    /// An element above it is a forced host: it is built as the content of one.
    under_forced: bool,
    /// `background_images::still_loading` when the element was entered.
    loading: u64,
    /// Open while the element is built, see [`Record::reads_colors`].
    colors_frame: Option<crate::color::reads::Frame>,
    reads_colors: bool,
    /// `custom_properties::reads::count` when the element was entered, while it is built.
    custom_reads_at: u64,
    reads_custom: bool,
}

impl Node {
    /// Whether something in the element lifts out of it, to the stacking context around it. An element
    /// that forms a context keeps what is lifted in it, so its recording holds it. The element's own
    /// `lift_z` is not this: it only matters to the parent, which `Below::lifts` takes it for, and a
    /// root that lifts itself and forms a context is recorded and moved whole, as gpui records
    /// it (`Retained::lift_z` with `Retained::relocatable`).
    ///
    /// What is handed to the context around the element is moved with a recording of it (gpui paints each box in
    /// the region of the recording and hands it over, moved), so a replay is no reason to refuse it; see
    /// [`Self::lifts_watched`] for what is, and [`Self::hands_lifts_out`] for what a patch declines.
    fn lifts_out(&self, below: &Below) -> bool {
        self.lifts_watched(below) || self.hands_lifts_out(below)
    }

    /// Whether a loop that only ends with the element runs on it (`Dynamic::RUNS_ON`).
    fn runs_on(&self) -> bool {
        self.vol.dynamic & Dynamic::RUNS_ON != 0
    }

    /// Whether the element's last box is small enough to be recorded to move: one that has no box yet (it never painted) is not.
    fn holds(&self) -> bool {
        self.fit == Some(true)
    }

    /// Whether the element's last box is too big for a scroller to move, if it has one: it is no root that moves. It stays where it is,
    /// as a root only if it is a patch root or a box root; any other is the spine of what it holds, built, and the boxes below it are the roots.
    fn too_big(&self) -> bool {
        self.fit == Some(false)
    }

    /// Whether a scroller may move the element: it is in one, and its box is not too big (one that never painted may be).
    fn movable(&self) -> bool {
        self.scroller.is_some() && !self.too_big()
    }

    /// Whether the element paints a layer of its own that a scroll patch cannot move what is in it through: a clip (`NotRelocatable.nested`), a lift
    /// into a stacking context (an effect, a transform, a position) or a context it forms (`NotRelocatable.layered`, `unrooted`). A box that
    /// paints none is part of the flow of its scroller, which the translate moves as it moves a plain box.
    fn layered(&self) -> bool {
        self.clips || self.lift_z.is_some() || self.forms_context
    }

    /// Whether the element lifts itself or something below it out of its place: [`Self::lift_z`] or [`Self::lifts_out`].
    fn lifts(&self, below: &Below) -> bool {
        self.lift_z.is_some() || self.lifts_out(below)
    }

    /// Whether the build of the element left it a patch root: a root a hover or a commit repaints in place (`Node::patch_root` says
    /// a hover paints it), small enough to be a unit, that hands no lift out of it, and that holds no run but one a patch follows.
    /// One judgement for what `recording_as` has gpui record, what `finish_session` keeps as a `Record` and what it counts as a root
    /// a scroller may leave to stay (`too_big`); each adds only what is its own (the element is eligible, the frame records it).
    fn is_patch_root(&self, below: &Below) -> bool {
        self.patch_root && !self.hands_lifts_out(below) && below.size <= PATCH_ROOT_MAX_ELEMENTS && self.holds_only_a_run_a_patch_follows(below)
    }

    /// [`Self::is_patch_root`] for a box root: `box_root` is whether the element is one (`Node::box_root`, or what `recording_as` is
    /// asked to judge it as, `Retain::box_candidates`), and what is in it must not run at all, for an edit lays the box out again from a
    /// build that no run is underway in.
    fn is_box_root(&self, box_root: bool, below: &Below) -> bool {
        box_root && !self.lifts(below) && below.size <= UNIT_MAX_ELEMENTS && self.vol.dynamic == 0 && !below.dynamic
    }

    /// Whether the element lifts itself and carries the relevance watch, or has one below it. A replay that
    /// moves it skips the prepaint listener of the watch, which remembers its size and answers whether it is
    /// near the viewport, and moving it is when that answer changes. What is below a root that lifts itself was
    /// never moved with it until its own lift stopped keeping it in place, and it is not moved now; a root that
    /// does not lift was always moved with what is below it.
    fn lifts_watched(&self, below: &Below) -> bool {
        self.lift_z.is_some() && (self.watches_relevance || below.watched)
    }

    /// Whether a recording of the element is not asked to be moved by a scroller: it carries the relevance watch, or hands
    /// the context around it a retained root of its own (`Below::lifted_roots`). A recording that hands over only plain
    /// boxes is moved with them (gpui records each in the region of the recording, a regional cell).
    ///
    /// The second is a matter of cost and not of correctness: inside a region of its own gpui builds a nested lifted root
    /// again instead of recording a hole for it, so a moved recording is right without the gate, but the nested root is then
    /// built late every time the root is. On Showcase, without the gate the scroll frame built 206 elements and took a
    /// test-renderer p50 of 8.2 ms against 6.5 for the base of that run; with it, 174 and 4.5 ms against 5.0.
    fn blocks_move(&self, below: &Below) -> bool {
        self.lifts_watched(below) || (self.hands_lifts_out(below) && below.lifted_roots)
    }

    /// Whether what runs on the element is a transition and nothing else, and the element only paints (`paints_only`, which
    /// the colour transitions a patch starts always are): a root that a patch repaints may hold it. The root is built again by
    /// each tick of the run, which is how a patch frame draws it.
    fn runs_a_paint_transition(&self) -> bool {
        // A run of an opacity or a transform is a frame that re-layers at its start and end (`lift_run`): a unit of its own.
        self.vol.dynamic & !(Dynamic::Transition as u8) == 0 && self.paints_only && !self.lift_run
    }

    /// Whether what runs in the element and below it, if anything does, is what a patch of the element as a root follows: transitions
    /// that only paint ([`Self::runs_a_paint_transition`]). That holds in a scroller too: a scroll is not what moves a recording of a
    /// root that runs, since the clock gate holds every translate while a transition runs outside the rows of a list (`ScrollGate`,
    /// `Retain::running_rows`), and a row of a list is built again by the translate.
    fn holds_only_a_run_a_patch_follows(&self, below: &Below) -> bool {
        if self.vol.dynamic == 0 && !below.dynamic {
            return true;
        }
        !below.busy && (self.vol.dynamic == 0 || self.runs_a_paint_transition())
    }

    /// Whether something below is handed to a stacking context around the element, which a patch of the element
    /// as one piece does not repeat (gpui declines it, `PatchDecline::Lifts`). The element's own lift is not this:
    /// gpui patches a lifted root in the place its context orders it, and what is lifted below a root that forms a
    /// context goes into that context, inside the patch. A recording that is moved takes these along, so it is
    /// not part of [`Self::lifts_watched`]: a patch prepaints the watch itself.
    fn hands_lifts_out(&self, below: &Below) -> bool {
        !self.forms_context && below.lifts
    }
}

/// What orders two roots as a frame built whole emits their events: the roots outside the rows of a list first (the page's own build
/// emits those), then the roots inside a row (each row's build emits its own, as the list lays out), each in the order of the
/// document (the index of the element among the children of each element above it, from the root).
fn emission_order(tree: &crate::retained_tree::RetainedTree, id: u64) -> (bool, Vec<usize>) {
    let mut path = Vec::new();
    let mut in_row = false;
    let mut at = id;
    while let Some(element) = tree.elements.get(&at) {
        let Some(parent) = element.parent else { break };
        in_row |= crate::layout::stacking::is_virtual_row(tree, element);
        let siblings = &tree.elements.get(&parent).expect("the parent of an element is in the tree").children;
        path.push(siblings.iter().position(|sibling| *sibling == at).expect("an element is among the children of its parent"));
        at = parent;
    }
    path.reverse();
    (in_row, path)
}

/// Whether building the element alone costs more than replaying it: it carries text (its own, or a
/// `#text` child it lays out as a paragraph, or an inline `span` that holds some) or is not a plain host
/// box (an image, an `<svg>`). Only a root of fewer elements than `min_root` is judged by it, see
/// [`Retain::costly`].
pub(crate) fn costly(tree: &crate::retained_tree::RetainedTree, element: &crate::retained_tree::RetainedElement) -> bool {
    element.content.is_some()
        || !crate::text::inline::is_host_type(&element.element_type)
        || crate::layout::generated::layout_children(tree, element).iter().filter_map(|id| tree.elements.get(id)).any(|child| {
            // Solid keeps an empty `#text` where an expression has no value yet: it lays out nothing.
            crate::text::inline::is_inline_wrapper(child)
                || (crate::text::inline::is_raw_text(child) && child.content.as_deref().is_some_and(|text| !text.trim().is_empty()))
        })
}

/// What `Retain::can_be_patch_root` makes of an element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PatchRootJudgement {
    No,
    Yes,
    /// A root only while nothing runs or sleeps in the window.
    WhileQuiet,
}

/// What `Retain::scan_patch_root` finds in a subtree.
#[derive(Clone, Copy, Default)]
struct PatchRootScan {
    hovers: bool,
    size: u32,
    /// The element lifts itself, or something below it is handed to a context around it: what a parent sees as
    /// lifting.
    lifts: bool,
    /// Something below is handed to a stacking context around the element, which the element does not form
    /// (`Node::hands_lifts_out`) and is not made one for (`pseudo_context`): it is no patch root.
    lifts_out: bool,
    /// The element holds what is lifted below it as a stacking context at `z-index: 0` would, though it is a
    /// `position` with `z-index: auto` that forms none: nothing in it can have another `z-index`
    /// (`layout::stacking::is_context_candidate`). The build makes it the sink of what it lifts for as long as
    /// nothing above it hides it (`Inherited::visibility_set`), which is the only thing that is not in the
    /// subtree.
    pseudo_context: bool,
    /// Something below the element, in the context the element is in, may have a `z-index` other than 0, or the
    /// element itself may (`layout::stacking::may_leave_z_zero`), as the subtree says it: whether an element is an item of the
    /// flex or grid container it is in is the container's to say, so a run of a transition that only an item takes
    /// (`ZEscape::as_item`) is in `z_escapes_as_item` for it to count.
    z_escapes: bool,
    /// The element, or an element in it that is not in a context of its own and has a `display: contents` parent chain to it, may
    /// have a `z-index` other than 0 if it is an item.
    z_escapes_as_item: bool,
    /// Something below the element (not the element) is worth a root of its own (`Retain::worth`): a patch
    /// root records nothing inside it, so it would take that root from the frames.
    root_below: bool,
    /// The element or something below it is worth a root of its own.
    rooted: bool,
    /// The element or something below it is one the build excludes from every record (`Exclusion::declared`): a root that
    /// holds it is left unrecorded and refused when it is left, with the roots inside it that it kept the frames from
    /// making. Nothing in a `display: none` element is: the build returns at it, before every exclusion.
    excludes: bool,
    /// Something in it has a size an intrinsic keyword gives, or declares or follows a group.
    unfit: bool,
    /// A transition of the element or of something below it can run on more than a colour (`hover_paint::can_run_a_lift`):
    /// the root is refused while a run that lifts is current in it (`Retain::runs_a_lift_in`).
    can_run_a_lift: bool,
}

/// What a node adds up to with what is below it, filled in bottom-up when the build is done.
#[derive(Clone, Copy, Default)]
struct Below {
    changed: Option<Cause>,
    /// The scroll offset of a scroller moved, which moves its children.
    scrolled: bool,
    changed_below: bool,
    /// The first excluded element below, in document order.
    excluded: Option<Exclusion>,
    /// Something below is lifted out of the elements between it and here.
    lifts: bool,
    /// Something below is handed to the context around the elements between it and here as a retained root of its own
    /// with a `lift_z`; what that costs a root that is moved is in [`Node::blocks_move`].
    lifted_roots: bool,
    /// Something below carries the relevance watch, however far down: a replay that moves the element moves it too, and
    /// skips its listener (see [`Node::lifts_watched`]).
    watched: bool,
    /// The tokens of the lifted elements below that this one's recording holds a hole or a
    /// fragment for.
    holes: u64,
    epoch: u64,
    token: u64,
    /// Something below is absolutely positioned against a containing block that is not below this
    /// element, or is this element.
    escapes: bool,
    /// Something below was built with a motion running on it.
    dynamic: bool,
    /// Something below runs a loop that only ends with the element (`Dynamic::RUNS_ON`), built now or skipped asleep: the element
    /// is recorded to be culled at the clip of its scroller and not past it, since an element in the band
    /// that overscan adds is not culled, and so is not dormant, and is built by every frame.
    animated: bool,
    /// Something below has more than a transition that only paints running on it ([`runs_a_paint_transition`]): a root that a
    /// patch repaints holds the transitions a hover or a commit starts in it, and nothing else that runs.
    busy: bool,
    /// Something below is a patch root that a hover or a virtual row made, in boxes that are no clip, context or lift of their own: the
    /// boxes between it and here are the spine of it if a scroller records them to move ([`Retain::spine_of_hover_roots`]).
    hover_roots: bool,
    digest: u64,
    size: u32,
}

/// The decision for the last build, for tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub roots: Vec<u64>,
    pub elements_in_roots: usize,
    pub elements: usize,
}

/// What the build reads that the retained tree cannot show, as the frame found it. The elements
/// that differ from the frame before, and their ancestors, are the spine a frame builds; what is
/// off it can be skipped.
pub(crate) struct Sources<'a> {
    pub tree: &'a crate::retained_tree::RetainedTree,
    pub hovered: &'a [u64],
    /// The elements a hover restyled by paint only since the last frame that took them
    /// (`PointerState::paint_pending`): the tick that patches them takes them from the hover chain's
    /// difference, which it does not look at.
    pub hover_paint: Vec<u64>,
    pub active: &'a [u64],
    pub focus: &'a crate::focus::FocusStyles,
    pub focusable: &'a HashMap<u64, gpui::FocusHandle>,
    pub scrolls: &'a HashMap<u64, gpui::ScrollHandle>,
    /// The elements whose measurement changed since the frame before.
    pub measured: Vec<u64>,
    /// The elements whose accessibility links changed since the frame before.
    pub links: Vec<u64>,
    /// The elements a Web Animations command touched since the frame before. A transition that had
    /// finished runs again after `play()`, and nothing in its last build said it could.
    pub commanded: Vec<u64>,
    /// The elements with a run in effect on `z-index` or `visibility`, by what they run on (`motion::Z_INDEX_RUN`,
    /// `motion::VISIBILITY_RUN`): CSS animations and transitions, and the ones a script started, asleep or not.
    pub stacking_runs: Vec<(u64, u8)>,
    /// The elements with `content-visibility: auto` that are to show or skip their content
    /// otherwise than their last build did (`layout::content_visibility::Relevance::pending`).
    pub relevance: Vec<u64>,
    /// The state each custom element says it keeps for itself, see `CustomElement::retain_state`.
    pub customs: Vec<(u64, Option<u64>)>,
    /// The elements with a motion that is running.
    pub motion: Vec<u64>,
    /// Whether the element can be left alone while it is not seen: everything that runs on it
    /// only changes what it paints, and the last frame that reached it culled it (gpui walked it
    /// under an empty content mask). Chrome paints no frame for such a change, and a frame that
    /// builds it again when it shows reads the clock, so nothing it would have built is lost.
    pub dormant: &'a dyn Fn(u64) -> bool,
    /// Whether the element whose only dynamic is the clock of a caret (`Dynamic::Blink`) or a
    /// motion value (`Dynamic::MotionValues`) is to paint otherwise than it was painted, see
    /// `CustomElement::clock_due` and `MotionValueStore::binding_due`. One that is not is left as it
    /// is by a tick.
    pub clock_due: &'a dyn Fn(u64) -> bool,
    /// Everything `dormant` reads that no build of an element tells the frame about: it changes
    /// when the answer may have changed for an element nothing built, so the elements that were
    /// found dormant are asked again.
    pub verdicts: u64,
    pub selection: u64,
    /// The pass of the draw the frame is built in, counted from 1, or 0 for a frame built outside
    /// a draw. Only the first pass of a draw is a frame to the back-off.
    pub pass: usize,
    /// How many subtrees gpui has built late (it could not use the recording it had of them) and
    /// how many it has put elsewhere than they were recorded, since the window was made.
    pub tally: gate::Tally,
    pub relocations: u64,
    /// The frame is built again to be compared with the one that was shown: it is the same frame,
    /// and its roots are planned as that one's were.
    pub reference: bool,
    /// The pass only lays out (a bounds read): it is not a frame, and its output is thrown away.
    pub layout_only: bool,
}

/// What the sources were at the frame before, to tell what changed.
#[derive(Default)]
struct Seen {
    known: bool,
    hovered: Vec<u64>,
    active: Vec<u64>,
    within: Arc<[u64]>,
    visible: Option<u64>,
    dim: Option<Arc<[u64]>>,
    scrolls: FxHashMap<u64, (u32, u32)>,
    customs: FxHashMap<u64, Option<u64>>,
    motion: FxHashSet<u64>,
    selection: u64,
}

/// The elements that became dormant and the ones that stopped being, for whoever keeps their
/// clocks (`CssAnimations::enter_dormant`).
#[derive(Default)]
pub(crate) struct DormantMoves {
    pub entered: Vec<u64>,
    pub left: Vec<u64>,
}

/// What the frame found different from the frame before.
#[derive(Default)]
struct Deltas {
    /// Nothing about the frame before holds (the first frame, a new selection).
    all: bool,
    /// The elements that changed, and their ancestors.
    spine: FxHashSet<u64>,
    /// The elements whose scroll offset moved, which moves what is below them.
    scrolled: FxHashSet<u64>,
    /// Whether a scroller that the frame before had is somewhere else, as opposed to new.
    scrolling: bool,
}

/// What the pointer, focus, scrolls and custom elements differ in from the frame before, see `Retain::compare_sources`.
struct Compared {
    all: bool,
    changed: Vec<u64>,
    /// Which of `changed` are the scrolls of scrollers that are no list.
    scroll_ids: std::ops::Range<usize>,
    scrolled: FxHashSet<u64>,
    scrolling: bool,
    scrolls: FxHashMap<u64, (u32, u32)>,
    customs: FxHashMap<u64, Option<u64>>,
}

/// What the sources differ in from the frame before, see `Retain::compute_deltas`.
struct Found {
    all: bool,
    /// Changed by the pointer, focus, a scroll or a custom element: not by time.
    sourced: Vec<u64>,
    scrolled: FxHashSet<u64>,
    scrolling: bool,
    scrolls: FxHashMap<u64, (u32, u32)>,
    customs: FxHashMap<u64, Option<u64>>,
    motion: FxHashSet<u64>,
    /// Motions that run or just ended and are not dormant.
    running: Vec<u64>,
    /// Elements whose last build found something running on them, that are not dormant.
    dynamic: Vec<u64>,
    /// The elements that were asked whether they are dormant and are.
    entered: FxHashSet<u64>,
    /// The verdicts of the elements that were dormant are not the ones they were found with.
    stale: bool,
}

/// The most elements a unit holds. A unit is built whole in every frame that is built whole (nothing
/// inside it is replayed, so that a tick can build it again exactly) and again by every tick that
/// patches it, so what a patch saves over a frame is the page minus its units: a unit past this
/// has more to build in each of them than a card does, and the page is left to full frames.
const UNIT_MAX_ELEMENTS: u32 = 256;

/// The most elements an anchor holds: a patch builds all of it and lays it out again, so one this big
/// is left to the frame built whole.
const ANCHOR_MAX_ELEMENTS: u32 = 1024;

/// A subtree of the last frame built whole that only its running animations change, kept with what
/// builds it again, see `GpuixView::build_unit`.
pub(crate) struct Unit {
    pub id: u64,
    pub env: crate::renderer::FrameEnv,
}

/// The units of a list in the order they were built, found by element id without a walk of the list: a page of ten thousand
/// rows has that many roots, and a patch asks for the few it touches.
#[derive(Default)]
struct UnitList {
    items: Vec<Unit>,
    at: FxHashMap<u64, usize>,
}

impl UnitList {
    fn push(&mut self, unit: Unit) {
        self.at.insert(unit.id, self.items.len());
        self.items.push(unit);
    }

    fn position(&self, id: u64) -> Option<usize> {
        self.at.get(&id).copied()
    }

    fn get(&self, id: u64) -> Option<&Unit> {
        self.position(id).map(|at| &self.items[at])
    }

    fn retain(&mut self, keep: impl Fn(&Unit) -> bool) {
        self.items.retain(keep);
        self.at = self.items.iter().enumerate().map(|(at, unit)| (unit.id, at)).collect();
    }
}

impl std::ops::Deref for UnitList {
    type Target = [Unit];

    fn deref(&self) -> &[Unit] {
        &self.items
    }
}

impl<'a> IntoIterator for &'a UnitList {
    type Item = &'a Unit;
    type IntoIter = std::slice::Iter<'a, Unit>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

/// What the last frame built whole left for a tick to be patched against.
#[derive(Default)]
struct Plan {
    /// Counts the frames and passes that began, for the key of a unit to differ from the one of the
    /// frame before: a unit is recorded every frame, never replayed.
    serial: u64,
    /// A frame was recorded since the sources were last reset.
    recorded: bool,
    /// A pass that only lays out ran after it, and took the changes it saw out of the sources.
    layout_since: bool,
    /// It built an element whose paint follows the clock or something arriving
    /// ([`Exclusion::varies_with_time`]), which a patch would leave as it was.
    unsteady: bool,
    /// The revision of the root of the tree it was built from.
    revision: u64,
    units: UnitList,
    ids: FxHashSet<u64>,
    /// The roots of a `div` scroller that the frame recorded to be put elsewhere, kept to build them again.
    scroll_roots: scroll_roots::ScrollRoots,
    /// The roots of the frame that a hover or a commit patch repaints (`Record::patch_root`), recorded or skipped:
    /// built or replayed by the frame as roots of the recording gpui keeps, and not units in the
    /// sense of `units`, since nothing runs on them.
    patch_roots: UnitList,
    patch_root_ids: FxHashSet<u64>,
    /// The scrollers of the frame that a patch lays out again (`Retain::end_anchor`): each is wrapped
    /// as a retained root that gpui records as a source for a patch and never replays.
    anchors: UnitList,
    anchor_ids: FxHashSet<u64>,
    /// The box roots of the frame that are neither a patch root nor a unit (those are kept in their lists): plain boxes
    /// of a size that what is in them cannot change, which a patch lays out again and repaints where the edit is
    /// (`Retain::begin_box_root`). Wrapped as `retained(..).patchable_relayout()` and recorded or skipped like any root.
    box_roots: UnitList,
    /// Every box root of the frame, those kept in the other lists too. Those in an anchor stay: the innermost root that
    /// holds an edit is the one that is laid out again (`Retain::relayout_holding`), the anchor only holds what no box
    /// root does.
    box_ids: FxHashSet<u64>,
    /// The box roots of the frame that a `div` scroller moves where it holds them (`Node::holds`), whether the frame recorded them to be
    /// moved or left them unrecorded for a run in them: the frame after the run records them as a root the scroller moves.
    moved_box_ids: FxHashSet<u64>,
    /// The anchors patches laid out again since the frame: what gpui recorded of the roots in them is
    /// of the layout before, so none of those is patched until a frame is built whole.
    repainted: FxHashSet<u64>,
    /// The anchors around a root that a patch laid out again since the frame: gpui forgets the recordings made around a root it
    /// splices, and the layout of the anchor is not the one it recorded, so none is patched until a frame is built whole. The roots
    /// beside the patched one are not touched.
    enclosing_forgotten: FxHashSet<u64>,
    /// Of those, the anchors whose own recording gpui dropped (it rewrites one only when it can, see
    /// `RecordingRewrite`): none is patched again until a frame is built whole.
    unrecorded: FxHashSet<u64>,
}

/// Why a tick cannot be patched, see `Retain::preview`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unpatchable {
    /// No frame built whole is recorded: the retention is off, resting, or was started over.
    NoFrame,
    /// A pass that only lays out ran since, and took the changes it saw.
    LayoutPass,
    /// The frame built an element whose paint follows the clock, see [`Plan::unsteady`].
    Unsteady,
    /// A `layout` glide is in flight, or its events are still to be sent: a frame steps it, and a
    /// tick would leave it where it was. A `layout` box with no glide running is not this.
    Gliding,
    ScrollAnimation,
    /// The tree is not the one the frame was built from.
    Edited,
    /// The selection changed, or the sources never had a frame to compare with.
    Everything,
    /// Something other than time changed: the pointer, focus, a scroll, a custom element, a
    /// measurement, a link, a command.
    Sourced,
    /// A time-driven change outside every unit that is not dormant, on an element the last build
    /// gives no reason for.
    Outside(u64),
    /// A time-driven change outside every unit that is not dormant, on an element that is no unit
    /// for this reason.
    Refused(Refusal),
    /// A hover restyled an element that no root a patch can repaint holds in the frame that was
    /// built whole: it is not in a recorded or skipped root of a size a unit may be, or the frame
    /// built the root every time.
    Hover(u64),
    /// A commit restyled by paint an element that no root a patch can repaint holds in the frame that
    /// was built whole, as for [`Self::Hover`]: the frame is built whole, and visits the roots.
    Commit(u64),
    /// A commit changed an element that no anchor of the last frame built whole holds
    /// ([contained-layout patches](docs/fork/patch-frames.md)): the frame is built whole, and wraps the anchors again.
    Structure(u64),
    /// A patch laid out the anchor `.0`, or the one that holds the unit `.0`, since the frame built whole: gpui
    /// forgot the recordings of what is nested in it, and of the anchor itself when it could not rewrite it.
    AnchorStale(u64),
    /// A unit that the last frame found nothing left running on (the animation ended in it, while
    /// a source goes on listing it): the frame built whole in the tick's place does not make it a
    /// unit, so a patch would repaint a root that frame does not have.
    Ended(u64),
    /// Nothing is left to repaint, but elements are to enter the dormant set (culled, with only
    /// paint running) or its verdicts moved: a tick draws nothing and settles neither, which the
    /// frame built whole in its place does.
    Dormancy,
}

/// The most frames that follow a recorded frame which found nothing a later frame could skip,
/// before one is recorded again to look.
const BACKOFF_CAP: u32 = 8;

/// Recording a frame costs about 5% of building it. A page with nothing a later frame could skip
/// (a scroller whose rows move with every frame, boxes too small to be a subtree) gains nothing
/// from it, so after a recorded frame that found no such element the frames that follow are not
/// recorded, in stretches that double up to [`BACKOFF_CAP`], and one frame in nine looks again.
/// Recording starts again at once when the scrollers stop moving, since the page is then still.
#[derive(Default)]
struct Backoff {
    /// Frames still to go unrecorded.
    rest: u32,
    /// The length of the next stretch: 0 while recorded frames find something to skip.
    gap: u32,
    /// Whether the frame being built is one of the unrecorded.
    resting: bool,
    /// Whether a scroller moved in the last frame, recorded or not.
    scrolling: bool,
    /// How many elements the tree had when the stretch began: a page that gains or loses
    /// elements is not the page that had nothing to skip.
    elements: usize,
}

/// Whether the roots a scroller moved were put elsewhere or built again, which tells a frame
/// whether to plan on it: a scroller whose rows gpui cannot move (a page whose rows keep a
/// position, or sit under a rounded clip) is no better off with its rows skipped than built, and
/// is worse for the recording that follows.
#[derive(Default)]
struct Relocation {
    /// Roots the last first pass planned to have moved.
    planned: u32,
    /// `Sources::lazy_builds` and `Sources::relocations` at the first pass before.
    lazy_builds: u64,
    relocations: u64,
    /// The scrollers whose roots gpui built late since the last first pass (`Retain::note_late_build`).
    late: Vec<gpui::ScrollKey>,
    /// The scrollers a frame moved in place since the last first pass (`Retain::note_translated`).
    translated: Vec<gpui::ScrollKey>,
    /// The scrollers whose roots made the late builds that the rest in force was judged by.
    judged: Vec<gpui::ScrollKey>,
    /// Frames still to go without planning to move roots.
    rest: u32,
    /// The length of the next stretch: 0 while the roots that were planned to move did.
    gap: u32,
    /// Whether the frame being built plans to move roots.
    resting: bool,
}

pub(crate) struct Retain {
    /// `GPUIX_RETAIN_OFF` stops recording, to time a build without it.
    enabled: bool,
    /// Whether skipping was asked for, which `enabled` can still turn off.
    planning_wanted: bool,
    backoff: Backoff,
    relocation: Relocation,
    gate: gate::Gate,
    /// A subtree gpui asked for is being built inside one that is recorded to move: what is in it
    /// is built, since the recording of a subtree in another cannot be put elsewhere on its own.
    inside_relocatable: bool,
    /// Whether the document was a scroller when `<html>` was last built (`None` before the first build), and whether it changed in the
    /// frame being built: what is recorded under it was recorded to be moved or to stay, and a replay that differs in that is refused
    /// by gpui and built late without the handles of a root that moves, so every root is built once in the frame it changes.
    document_scrolls: Option<bool>,
    document_flipped: bool,
    /// The pass of the draw the frame being built is in, see [`Sources::pass`].
    pass: usize,
    /// How many elements the tree has in the frame being built.
    elements: usize,
    /// Nothing runs or sleeps in the window, as the frame before left it. Taken when a draw's first pass begins and
    /// kept for its later passes and the pass that builds the frame again to compare it: what a root is judged by must
    /// not move between them, and a build that finishes moves it.
    quiet: bool,
    /// The elements that a run of an opacity, a transform or a filter lifts, as the frame before left them: they run (`dynamic`),
    /// are lifted by the last build and declare nothing that lifts them. Taken with `quiet`, for the same reason. A transition
    /// list names such a property without any run being current, so it does not refuse a patch root; a run that is does
    /// (`Retain::runs_a_lift_in`), for the element in it to be the unit of its own run that a patch root would suppress.
    lift_runs: FxHashSet<u64>,
    /// The elements with a run in effect on `z-index` or `visibility` (`Sources::stacking_runs`), as the frame began: no card is the
    /// context of what it lifts while one is in it (or, for a `visibility`, above it), whatever its style says
    /// (`Retain::forms_pseudo_context`). Taken with `quiet`, for the same reason.
    stacking_runs: FxHashMap<u64, u8>,
    #[cfg(test)]
    frame_log: Vec<bool>,
    /// Whether a frame skips the building of what the sources say did not change, and hands it
    /// to gpui as a retained subtree. Off, the elements are only recorded and judged, which is
    /// what the tests of the judgement read.
    planning: bool,
    /// The exclusions to ignore, by `Exclusion as u32`: what the numbers would be if they were
    /// lifted. For measuring which to lift first; nothing reuses anything.
    lifted: u32,
    verify: bool,
    /// Whether `check_declared` runs, see `declared.rs`.
    #[cfg(feature = "test-support")]
    declared_guard: bool,
    /// The smallest subtree that is skipped.
    min_root: u32,
    open: bool,
    /// A subtree gpui asked for after the frame was built is being built.
    deferred: bool,
    /// The subtree being built late is inside the content of a forced host: nothing in `nodes`
    /// says so, since it begins at the subtree.
    deferred_forced: bool,
    /// The pass being built only lays out, or is built again to be compared with the frame shown.
    layout_only: bool,
    reference: bool,
    /// The node a unit began at, while it is being built: nothing inside it is skipped.
    unit: Option<u32>,
    /// The node a root that a patch repaints began at, while it is being built: nothing
    /// inside it is skipped or recorded either, since a patch builds the root as one piece and what
    /// it lays out, registers and paints has to be what the recording of the root holds.
    patch_root_unit: Option<u32>,
    /// The node a box root began at, while it is being built: nothing in it is made another (the outermost box
    /// that qualifies holds the edit).
    box_open: Option<u32>,
    /// The elements whose last build found them a box a frame can make a box root once it builds them again, those that are
    /// none yet included. Not dropped with the records an anchor patch drops, so that an edit in one, that the anchor would hold, is
    /// drawn by a frame built whole (5M, and the roots are made) and not by the anchor's patch, which builds all of it and leaves none.
    box_candidates: FxHashSet<u64>,
    plan: Plan,
    /// The elements that patches repainted for a hover since the last frame built whole, whose
    /// roots hold the paint of before in their recordings: that frame builds them again.
    hover_patched: Vec<u64>,
    /// Whether roots are made ready for a patch: off with patching, which would only cost the
    /// roots in them their records.
    makes_patch_roots: bool,
    /// Whether scrollers are wrapped as anchors, which patches lay out again (`set_patch_roots`).
    makes_anchors: bool,
    /// Whether plain boxes of a fixed size are made box roots (`set_patch_roots`).
    makes_box_roots: bool,
    /// Whether an element or something below it declares a hover that only paints, and how many
    /// elements the subtree holds (up to one more than a patch root may), by the revision of the subtree
    /// (`can_be_patch_root`).
    patch_root_scans: FxHashMap<u64, (u64, PatchRootScan)>,
    /// The elements the last judgement made a patch root only because nothing runs in the window (`Self::can_be_patch_root`): no hover
    /// that paints and no row of a list holds them, so a run in one ends it as a root.
    quiet_only_roots: FxHashSet<u64>,
    /// What the style of an element says of whether its hover only paints, which every scan of a subtree asks again
    /// of every element in it.
    hover_scans: crate::style_memo::StyleMemo<bool>,
    /// A virtual list's row is being built, in a session of its own (`begin_row`): the list builds
    /// its rows in layout, after the render that entered the list closed the page's session.
    row: bool,
    /// The shape of the list the row is a child of, which the row's key takes where an element
    /// takes the shape of its parent.
    row_parent_shape: u64,
    /// What the build of the children of an element that has absolute children inside a scroller started from, and the shape the
    /// element had: a frame that moves the content of the scroller builds the children that came in from it.
    entry_starts: FxHashMap<u64, EntryStart>,
    /// The rows built since the last frame that looked, whose records are still wanted.
    rows_seen: FxHashSet<u64>,
    /// The rows the frame before asked for: the ones of them that this frame does not ask for are
    /// the rows the list stopped asking for, whose subtrees keep records (`forget_unseen_rows`).
    rows_before: FxHashSet<u64>,
    /// Some row built since the last frame ended could be skipped by the next, which the page's
    /// session cannot see (`finish_frame`).
    row_candidates: bool,
    /// How many rows and roots that came into a scroller were built since the window was made. A row built again by a frame that moves
    /// the rows has no record (the page's records of it are dropped) and no frame passed between two such builds, so the serial that
    /// keys the first build alone would key the second too, and gpui would replay the recording the first made.
    row_builds: u64,
    /// What the page's session decided, while a row's replaces it in `summary`.
    page_summary: Summary,
    selection: u64,
    nodes: Vec<Node>,
    stack: Vec<u32>,
    /// What each node adds up to with what is below it, settled when the build of the node ends.
    below: Vec<Below>,
    retained: Vec<bool>,
    moved: Vec<bool>,
    records: FxHashMap<u64, Record>,
    /// The elements whose last build found a motion, transition or animation running.
    dynamic: FxHashMap<u64, u8>,
    /// What a build that records nothing (`suspend`: the units of a patch) found running on each element it
    /// built, for [`Self::land_patch`] when the patch is drawn. None outside such a build.
    unrecorded_dynamic: Option<FxHashMap<u64, u8>>,
    /// The elements whose `Transition` bit in `dynamic` a patch added, on an element that had none before the patch
    /// ([`Self::land_patch`]): a later patch that builds them says when it ends, a patch root or not. A frame that builds the
    /// element writes `dynamic` again, and the element leaves.
    patch_started: FxHashSet<u64>,
    /// The elements the frames left out of `changed` because they are dormant (`Sources::dormant`),
    /// with the kinds that were running on them when they fell asleep. Their records stay as they
    /// are: the roots above them are replayed. An element is asked once, and sleeps until
    /// something can have changed its answer: a build of it (`woken`), or what `dormant` reads
    /// that no build tells (`verdicts`). Not in `dynamic`, so a frame looks at none of them.
    dormant: FxHashMap<u64, u8>,
    /// The dormant elements a build reached since the frame that last asked about them. They are
    /// still in `dormant` until that frame, which is what the frame that built them saw.
    woken: FxHashSet<u64>,
    /// `Sources::verdicts` when the dormant elements were last asked about.
    verdicts: u64,
    /// The elements that fell asleep or woke up since `take_dormant_moves`.
    moves: DormantMoves,
    /// The elements that skip their content (`content-visibility`) as of their last build.
    skipping: FxHashSet<u64>,
    /// `RetainedTree::removals` when `records` and `dynamic` last dropped the destroyed elements.
    pruned_at: u64,
    seen: Seen,
    deltas: Deltas,
    /// The elements on the spine of a frame since the last build of them. A pass that does not
    /// build one (`display: none` above it, for the layout of a read) does not see what it
    /// changed, and `seen` has moved on, so the frame that does must still find it changed.
    ///
    /// Only elements a build can enter: one it never enters (see
    /// [`RetainedElement::is_built_by_ancestor`]) would stay here for good, and its ancestors
    /// with it, since the spine is the upward closure of this set and what changed.
    unbuilt: FxHashSet<u64>,
    /// The tables with collapsed borders that built a part with other borders than the ones they resolved with: the pass
    /// that follows resolves them again, so it builds them (`Retain::borders_unsettled`).
    unsettled: FxHashSet<u64>,
    /// With the digests checked (`Retain::verifying`): the parts the table being built gave other border widths than the ones
    /// they were built with, and the elements above them, whose digests hold theirs. They are not judged unchanged for this
    /// pass (`Retain::borders_moved`).
    widened: FxHashSet<u64>,
    summary: Summary,
    /// The element `exit` left was built absent, until `take_exited_absent`.
    exited_absent: bool,
    mismatches: Vec<String>,
    /// What `getRetainDebug` reports, filled only with `GPUIX_RETAIN_DEBUG`.
    debug: debug::Debug,
    /// What a list scroll is classified against, see `scroll_gate`.
    shown: scroll_gate::ShownFrame,
    clock_asked: scroll_gate::ClockAsked,
}

/// What `Retain::enter` is told about the element about to be built.
pub(crate) struct Entry<'a> {
    pub id: u64,
    pub revision: u64,
    pub inherited: &'a Inherited,
    pub stacking_root: bool,
    pub stacking_item: bool,
    /// Whether the box of its parent lays the element out and is its containing block, so that an
    /// absolute element is placed by the parent and does not escape to it: the gpui position it
    /// is built with depends on the parent's, which the key of the parent does not say of a child.
    pub placed_by_parent: bool,
    pub atomic_root: bool,
    /// `Some` for a child spliced out of `display: contents` elements: the key of the styles they
    /// hand down (`layout::contents::Overlay::key`).
    pub contents_overlay: Option<u64>,
    pub anchor_scope: bool,
    /// What an ancestor's `text-box-trim` asks of the ends of the element's lines.
    pub text_box_trim: gpui::TextBoxTrim,
    /// Whether nothing around the element is waiting for something from its build that a skipped
    /// build could not give (the baseline of a box, the text of a line).
    pub plain: bool,
    /// For an element that is a query container or has `@container` blocks: the size layout last
    /// gave the container (`ContainerStore::key`). The scope the element builds for the elements
    /// below it is made from it, and nothing above the element has it.
    pub container: Option<u64>,
    /// Whether the element has a layout result of its own for a retained element to be laid out as: a table row or row
    /// group has one (the table pass writes it, and each paints its own background), a table column or column group
    /// paints nothing and has none that anything replays.
    pub boxed: bool,
    /// The key of a subtree that was deferred, which the frame that deferred it computed.
    pub prekeyed: Option<EnterKey>,
    /// The scroller the element is inside of.
    pub scroller: Option<Scroller>,
    /// Whether an animation of the element's opacity or transform is current now. It is the one input of the lift
    /// that moves with the clock and not with a revision: a record made on the other side of the
    /// start or the end of a run says the element is lifted, or is not, wrongly.
    pub lift_run: &'a dyn Fn() -> bool,
    /// Whether the element, or something in its subtree, declares a hover that only changes how it
    /// paints (`Retain::can_be_patch_root`): a root built for it is a patch root.
    pub patch_root: bool,
    /// Whether the style of the element and of its parent make it a box whose border box what is in it cannot change
    /// (`layout::box_root::is_candidate`): a root built for it is a box root if the build agrees.
    pub box_root: bool,
}

/// An element built whole that gpui records in the frame, under the key the frame after enters it
/// with. See `Retain::exit`.
pub(crate) struct Recording {
    pub token: u64,
    pub lift_z: Option<i32>,
    /// Nothing in the root reads the colour of the text style around it, see [`Skip::ignores_text_color`].
    pub ignores_text_color: bool,
    pub subtree: crate::layout::cull::Subtree,
    pub overscan: Option<gpui::Pixels>,
    /// A patch can repaint the root, see [`Record::patch_root`]: gpui keeps what a patch needs of
    /// its surroundings, and the frame keeps what builds it again.
    pub patch_root: bool,
    /// A patch can lay the root out again, see [`Record::box_root`].
    pub box_root: bool,
}

/// An element that was skipped, and what its parent and the frame need of it.
pub(crate) struct Skip {
    pub token: u64,
    pub enter: EnterKey,
    pub lift_z: Option<i32>,
    /// Nothing in the root reads the colour it inherits (`Record::reads_colors`), so gpui replays its
    /// recording under another colour of the text style around it. Not for a root a stacking context
    /// paints, or one that hands something to one: that is painted under the colour it has.
    pub ignores_text_color: bool,
    pub subtree: crate::layout::cull::Subtree,
    pub effects: Option<Rc<[BuildEffect]>>,
    /// How far past the clip of its scroller the subtree is recorded, if it is to be put
    /// elsewhere when the scroller moves it.
    pub overscan: Option<gpui::Pixels>,
    /// See [`Recording::patch_root`].
    pub patch_root: bool,
    /// See [`Recording::box_root`].
    pub box_root: bool,
    /// The root is in a `div` scroller and is put elsewhere when the scroller moves it, which the scroller can build where it is when a
    /// scroll brings it into reach again ([`scroll_roots`]).
    pub scroll_root: bool,
}

/// Why an element that is entered is built and not skipped; `getRetainDebug` reports the ones
/// that a record said could have been.
#[derive(Clone, Copy)]
enum Kept {
    PlanningOff,
    Everything,
    NotPlain,
    NotBoxed,
    Prekeyed,
    InUnit,
    Excluded,
    Moved,
    Spine,
    NoRecord,
    Ineligible,
    TooSmall,
    Revision,
    Inherited,
    Shape,
    LiftRun,
    Unmoved,
    Gated,
}

impl Kept {
    fn name(self) -> &'static str {
        match self {
            Self::PlanningOff => "planning-off",
            Self::Everything => "deltas-all",
            Self::NotPlain => "not-plain",
            Self::NotBoxed => "not-boxed",
            Self::Prekeyed => "prekeyed",
            Self::InUnit => "in-unit",
            Self::Excluded => "excluded-now",
            Self::Moved => "moved",
            Self::Spine => "spine",
            Self::NoRecord => "no-record",
            Self::Ineligible => "ineligible",
            Self::TooSmall => "too-small",
            Self::Revision => "enter-revision",
            Self::Inherited => "enter-inherited",
            Self::Shape => "enter-shape",
            Self::LiftRun => "lift-run",
            Self::Unmoved => "no-longer-moved",
            Self::Gated => "gated",
        }
    }
}

/// A root of fewer elements than this is worth a retained element of its own only if the element
/// is costly to build (`Entry::costly`). Replaying a root has a cost of its own, about what
/// building a plain box costs: 2000 childless boxes in a scroller that nothing changes took 1.3
/// times as long replayed as built (a rounded box 1.0, a text 0.4, since a text is the build that
/// is worth skipping). Measured on the pages of the FF demo (showcase, changelog, command menu,
/// hover, introduction), the texts and icons that are roots of one element are 0.5 to 0.8 ms of
/// 3 to 6 ms per idle frame. `GPUIX_RETAIN_MIN_ROOT=1` takes every box, to measure.
const MIN_ROOT: u32 = 2;

impl Retain {
    pub(crate) fn new() -> Self {
        let enabled = std::env::var_os("GPUIX_RETAIN_OFF").is_none();
        Self {
            enabled,
            planning_wanted: !cfg!(test),
            backoff: Backoff::default(),
            relocation: Relocation::default(),
            gate: gate::Gate::default(),
            inside_relocatable: false,
            document_scrolls: None,
            document_flipped: false,
            pass: 1,
            elements: 0,
            quiet: true,
            lift_runs: FxHashSet::default(),
            stacking_runs: FxHashMap::default(),
            #[cfg(test)]
            frame_log: Vec::new(),
            planning: enabled && !cfg!(test),
            lifted: 0,
            verify: cfg!(test) || std::env::var_os("GPUIX_RETAIN_VERIFY").is_some(),
            #[cfg(feature = "test-support")]
            declared_guard: cfg!(test),
            min_root: std::env::var("GPUIX_RETAIN_MIN_ROOT")
                .ok()
                .and_then(|min| min.parse().ok())
                .unwrap_or(MIN_ROOT),
            open: false,
            deferred: false,
            deferred_forced: false,
            layout_only: false,
            reference: false,
            unit: None,
            patch_root_unit: None,
            box_open: None,
            box_candidates: FxHashSet::default(),
            plan: Plan::default(),
            hover_patched: Vec::new(),
            makes_patch_roots: true,
            makes_anchors: true,
            makes_box_roots: true,
            patch_root_scans: FxHashMap::default(),
            quiet_only_roots: FxHashSet::default(),
            hover_scans: Default::default(),
            row: false,
            row_parent_shape: 0,
            entry_starts: FxHashMap::default(),
            rows_seen: FxHashSet::default(),
            rows_before: FxHashSet::default(),
            row_candidates: false,
            row_builds: 0,
            page_summary: Summary::default(),
            selection: 0,
            nodes: Vec::new(),
            stack: Vec::new(),
            below: Vec::new(),
            retained: Vec::new(),
            moved: Vec::new(),
            records: FxHashMap::default(),
            dynamic: FxHashMap::default(),
            unrecorded_dynamic: None,
            patch_started: FxHashSet::default(),
            dormant: FxHashMap::default(),
            skipping: FxHashSet::default(),
            woken: FxHashSet::default(),
            verdicts: 0,
            moves: DormantMoves::default(),
            pruned_at: 0,
            seen: Seen::default(),
            deltas: Deltas::default(),
            unbuilt: FxHashSet::default(),
            unsettled: FxHashSet::default(),
            widened: FxHashSet::default(),
            summary: Summary::default(),
            exited_absent: false,
            mismatches: Vec::new(),
            debug: debug::Debug::from_env(),
            shown: scroll_gate::ShownFrame::default(),
            clock_asked: scroll_gate::ClockAsked::default(),
        }
    }

    /// With `verify` every element hashes what it built, and an element that is judged unchanged
    /// has to hash as it did. A mismatch is a hole in the key. Costs a style formatted per element.
    /// A frame that skips what it judged unchanged has no build to hash, so it is gpui that
    /// compares the frame with one built whole, see [`Self::verifies_frames`].
    pub(crate) fn set_verify(&mut self, verify: bool) {
        self.verify = verify;
        self.patch_root_scans.clear();
    }

    /// Whether a build is being hashed (`digest`): the one that builds a frame whole to compare it.
    pub(crate) fn verifying(&self) -> bool {
        self.verify && !self.planning
    }

    /// Whether gpui builds each frame that replayed something once more, whole, and compares the
    /// two.
    pub(crate) fn verifies_frames(&self) -> bool {
        self.verify && self.planning
    }

    #[cfg(test)]
    pub(crate) fn set_min_root(&mut self, min_root: u32) {
        self.min_root = min_root;
        self.patch_root_scans.clear();
    }

    /// As if the roots that frames planned to have a scroller move were found built again, for
    /// as long as a test draws.
    #[cfg(test)]
    pub(crate) fn stop_relocating(&mut self) {
        self.relocation.rest = u32::MAX;
    }

    /// Turns the skipping of unchanged subtrees on or off, which the next frame starts from
    /// nothing for.
    pub(crate) fn set_planning(&mut self, planning: bool) {
        self.planning_wanted = planning;
        self.planning = planning && self.enabled;
        self.forget();
    }

    /// Turns recording on or off, as `GPUIX_RETAIN_OFF` does for a whole run. The next frame
    /// starts from nothing.
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.planning = enabled && self.planning_wanted;
        self.forget();
    }

    /// Drops what the frames before recorded: the next recorded frame builds everything.
    fn forget(&mut self) {
        // The offsets stay, for the next frame to tell whether a scroller moved since.
        let scrolls = std::mem::take(&mut self.seen.scrolls);
        self.seen = Seen { scrolls, ..Seen::default() };
        self.records.clear();
        self.dynamic.clear();
        self.patch_started.clear();
        self.rows_before.clear();
        self.release_dormant(false);
        self.plan.recorded = false;
        self.publish_shown();
        self.backoff = Backoff::default();
        self.gate.forget();
    }

    /// Counts as if the exclusions named here, by `Exclusion::name`, were lifted.
    pub(crate) fn lift(&mut self, names: &[String]) -> Result<(), String> {
        let mut lifted = 0;
        for name in names {
            let reason = Exclusion::ALL
                .into_iter()
                .find(|reason| reason.name() == name)
                .ok_or_else(|| format!("no exclusion called {name}"))?;
            lifted |= 1 << reason as u32;
        }
        self.lifted = lifted;
        // What was recorded under other exclusions says nothing about these.
        self.records.clear();
        Ok(())
    }

    fn unless_lifted(&self, reason: Exclusion) -> Option<Exclusion> {
        (self.lifted & (1 << reason as u32) == 0).then_some(reason)
    }

    /// Whether each frame since the last call was recorded, a draw's later passes not counted.
    #[cfg(test)]
    pub(crate) fn take_frame_log(&mut self) -> Vec<bool> {
        std::mem::take(&mut self.frame_log)
    }

    pub(crate) fn record_counts(&self) -> [usize; 2] {
        [self.records.len(), self.dynamic.len() + self.dormant.len()]
    }

    /// Whether the frame being built (or the last one) leaves `id` dormant, see `Sources::dormant`.
    pub(crate) fn is_dormant(&self, id: u64) -> bool {
        self.dormant.contains_key(&id)
    }

    /// The elements that fell asleep or woke up in the frames since the last call.
    pub(crate) fn take_dormant_moves(&mut self) -> DormantMoves {
        std::mem::take(&mut self.moves)
    }

    /// Every dormant element wakes. `restore` puts what ran on them back among the dynamic
    /// elements, for the frame after to ask about them as one that was never dormant.
    fn release_dormant(&mut self, restore: bool) {
        for (id, bits) in std::mem::take(&mut self.dormant) {
            self.moves.left.push(id);
            if restore && bits != 0 {
                self.dynamic.entry(id).or_insert(bits);
            }
        }
        self.woken.clear();
    }

    pub(crate) fn mismatches(&self) -> &[String] {
        &self.mismatches
    }

    #[cfg(test)]
    pub(crate) fn summary(&self) -> &Summary {
        &self.summary
    }

    /// Starts the build of a frame. `selection` in `sources` is the identity of the selected
    /// text, 0 for none: text that is in a selection that moved paints differently.
    pub(crate) fn begin_frame(&mut self, sources: Sources) {
        // A frame draws what the tree has, and what was restyled by paint is in it.
        sources.tree.take_restyles();
        sources.tree.take_structure();
        self.prune(sources.tree);
        self.pass = sources.pass;
        self.layout_only = sources.layout_only;
        self.reference = sources.reference;
        self.unit = None;
        self.patch_root_unit = None;
        self.box_open = None;
        self.document_flipped = false;
        self.plan.serial += 1;
        if sources.layout_only {
            self.plan.layout_since = true;
            self.publish_shown();
        } else if !sources.reference {
            self.plan = Plan {
                serial: self.plan.serial,
                revision: sources.tree.root_revision(),
                ..Plan::default()
            };
            self.publish_shown();
        }
        if sources.pass == 1 && !sources.layout_only && !sources.reference {
            self.forget_unseen_rows(sources.tree);
        }
        if sources.pass == 1 && !sources.reference {
            self.learn_relocation(sources.tally.lazy_builds, sources.relocations);
            if !sources.layout_only && self.gate.learn(sources.tally, self.backs_off()) == gate::Change::Opened {
                self.records.retain(|id, _| self.gate.sampled(*id));
            }
        }
        self.elements = sources.tree.elements.len();
        if sources.pass == 1 && !sources.reference {
            self.quiet = self.dynamic.is_empty() && self.dormant.is_empty();
            self.lift_runs = self.lifting_runs(sources.tree);
            self.stacking_runs = sources.stacking_runs.iter().copied().collect();
        }
        self.backoff.resting = self.enabled && self.rests(&sources);
        #[cfg(test)]
        if sources.pass == 1 && self.enabled {
            self.frame_log.push(!self.backoff.resting);
        }
        self.open = self.enabled && !self.backoff.resting;
        self.deferred = false;
        self.selection = sources.selection;
        self.nodes.clear();
        self.below.clear();
        self.stack.clear();
        self.widened.clear();
        // The pass that rebuilds a frame to compare it plans nothing, and builds the elements the
        // frame left dormant, which must stay dormant for what they ask of the window.
        if !sources.reference && !(self.open && self.planning) {
            self.release_dormant(true);
        }
        self.debug.begin_frame(sources.pass);
        crate::tape::clear_build_effects();
        if self.open && self.planning {
            self.find_deltas(&sources);
        }
    }

    /// Judges the roots the frame before planned to have moved, by how many gpui had to build
    /// anyway, and decides whether this frame plans on moving any.
    fn learn_relocation(&mut self, lazy_builds: u64, relocations: u64) {
        let relocation = &mut self.relocation;
        let built = lazy_builds.wrapping_sub(relocation.lazy_builds);
        let moved = relocations.wrapping_sub(relocation.relocations);
        relocation.lazy_builds = lazy_builds;
        relocation.relocations = relocations;
        let late = std::mem::take(&mut relocation.late);
        let translated = std::mem::take(&mut relocation.translated);
        if relocation.planned > 0 {
            // A root put elsewhere is a build that was not made, and one built late costs about a
            // fifth of a build more than building it in the frame: a few that are put are worth
            // many that are not.
            if moved * 4 < built {
                relocation.gap = (relocation.gap * 2).clamp(1, BACKOFF_CAP);
                relocation.rest = relocation.gap;
                relocation.judged = late;
            } else {
                relocation.gap = 0;
                relocation.judged.clear();
            }
        }
        relocation.planned = 0;
        // A frame drawn by moving the roots a scroll carried is the proof that they move: a page that
        // scrolls by translates never has a frame that plans and finds the moves worth the builds (it
        // draws none whole), and the ticks do not run this, so what a burst of late builds set would
        // otherwise count down only in the whole frames after it, each built unrecorded. Only the
        // translate of a scroller whose roots were built late proves it: another scroller of the window
        // moving says nothing of roots that cannot move.
        if translated.iter().any(|key| relocation.judged.contains(key)) {
            relocation.gap = 0;
            relocation.rest = 0;
            relocation.judged.clear();
        }
        relocation.resting = relocation.rest > 0;
        relocation.rest = relocation.rest.saturating_sub(1);
    }

    /// gpui built a root of `scroller` late, see [`Self::learn_relocation`]. A root of no scroller is not
    /// one a translate moves.
    pub(crate) fn note_late_build(&mut self, scroller: Option<Scroller>) {
        let Some(scroller) = scroller else { return };
        if !self.relocation.late.contains(&scroller.key) {
            self.relocation.late.push(scroller.key);
        }
    }

    /// A frame moved the content of the scroller `key` in place.
    fn note_translated(&mut self, key: gpui::ScrollKey) {
        if !self.relocation.translated.contains(&key) {
            self.relocation.translated.push(key);
        }
    }

    /// Forgets the elements the tree destroyed. A record of one is never read again (ids are not
    /// reused), but it would stay for as long as the window lives, so a page that mounts and
    /// unmounts rows grows it for good. Looks only when the tree destroyed something.
    fn prune(&mut self, tree: &crate::retained_tree::RetainedTree) {
        if tree.removals() == self.pruned_at {
            return;
        }
        self.pruned_at = tree.removals();
        self.records.retain(|id, _| tree.elements.contains_key(id));
        self.box_candidates.retain(|id| tree.elements.contains_key(id));
        self.dynamic.retain(|id, _| tree.elements.contains_key(id));
        self.patch_started.retain(|id| tree.elements.contains_key(id));
        self.unbuilt.retain(|id| tree.elements.contains_key(id));
        self.unsettled.retain(|id| tree.elements.contains_key(id));
        let moves = &mut self.moves;
        self.dormant.retain(|id, _| {
            let exists = tree.elements.contains_key(id);
            if !exists {
                moves.left.push(*id);
            }
            exists
        });
        self.woken.retain(|id| tree.elements.contains_key(id));
        self.skipping.retain(|id| tree.elements.contains_key(id));
        self.patch_root_scans.retain(|id, _| tree.elements.contains_key(id));
        self.quiet_only_roots.retain(|id| tree.elements.contains_key(id));
        self.entry_starts.retain(|id, _| tree.elements.contains_key(id));
    }

    /// Whether the frame about to be built is one that is not recorded, see [`Backoff`].
    fn rests(&mut self, sources: &Sources) -> bool {
        if !self.backs_off() {
            self.backoff = Backoff::default();
            return false;
        }
        // The passes after the first of a draw see the scrollers where the first left them, and
        // are not frames of their own: they follow the first, or the stretch it began.
        if sources.pass != 1 {
            return self.backoff.resting || self.backoff.rest > 0;
        }
        if self.backoff.rest == 0 {
            return false;
        }
        if self.backoff.elements != self.elements {
            self.backoff = Backoff::default();
            return false;
        }
        let scrolls = scroll_bits(sources.scrolls);
        let moving = scrolls != self.seen.scrolls;
        self.seen.scrolls = scrolls;
        let backoff = &mut self.backoff;
        let stopped = backoff.scrolling && !moving;
        backoff.scrolling = moving;
        if stopped {
            backoff.rest = 0;
            return false;
        }
        backoff.rest -= 1;
        true
    }

    /// Whether a root of `size` elements saves more than replaying it costs. A verified run takes
    /// every root, since it is replay that it checks.
    fn worth(&self, size: u32, costly: bool) -> bool {
        self.verify || size >= self.min_root || costly
    }

    /// A verified run records every frame, since it is the recording that it checks.
    fn backs_off(&self) -> bool {
        self.planning && !self.verify
    }

    /// What changed in `sources` since the frame before, as the elements that differ and their
    /// ancestors.
    fn find_deltas(&mut self, sources: &Sources) {
        let found = self.compute_deltas(sources, false);
        self.commit_deltas(sources, found);
    }

    /// What the pointer, the focus, the scrolls and the custom elements say differs from the frame before,
    /// the part of [`Self::compute_deltas`] that no clock moves (`preview` is as it is there).
    fn compare_sources(&self, sources: &Sources, preview: bool) -> Compared {
        let mut changed: Vec<u64> = Vec::new();
        let seen = &self.seen;
        let all = !seen.known || seen.selection != sources.selection;

        if !preview {
            differ(&seen.hovered, sources.hovered, &mut changed);
            changed.extend(&sources.hover_paint);
            changed.extend(&self.hover_patched);
        }
        differ(&seen.active, sources.active, &mut changed);
        differ(&seen.within, &sources.focus.within, &mut changed);
        // The target's ancestors stay in the chain, and `:has(:hover)` changes for the one the
        // target moves to or from.
        if !preview && seen.hovered.first() != sources.hovered.first() {
            changed.extend(seen.hovered.first().into_iter().chain(sources.hovered.first()));
        }
        if seen.active.first() != sources.active.first() {
            changed.extend(seen.active.first().into_iter().chain(sources.active.first()));
        }
        if seen.within.first() != sources.focus.within.first() {
            changed.extend(seen.within.first().into_iter().chain(sources.focus.within.first()));
        }
        if seen.visible != sources.focus.visible {
            changed.extend(seen.visible.into_iter().chain(sources.focus.visible));
        }
        match (&seen.dim, &sources.focus.dim_path) {
            (None, None) => {}
            (Some(before), Some(now)) => differ(before, now, &mut changed),
            // Every focusable element that is not on the path dims, or stops dimming.
            _ => changed.extend(sources.focusable.keys()),
        }

        // A motion element answers to the gestures of the ancestor that controls its variants,
        // which are not on its own chain.
        if !changed.is_empty() {
            let moved: FxHashSet<u64> = changed.iter().copied().collect();
            for &id in &sources.tree.motion_ids {
                if crate::motion::gesture_controller(sources.tree, id).is_some_and(|controller| moved.contains(&controller)) {
                    changed.push(id);
                }
            }
        }

        let scroll_from = changed.len();
        let mut scrolled = FxHashSet::default();
        let scrolls = scroll_bits(sources.scrolls);
        let mut scrolling = false;
        for (id, bits) in &scrolls {
            match seen.scrolls.get(id) {
                Some(before) if before == bits => continue,
                Some(_) => scrolling = true,
                // What a frame built in a scroller it found at its origin was built where it is, and
                // `Scroller::of` records it to be moved: the first scroll relocates it.
                None if f32::from_bits(bits.0) == 0.0 && f32::from_bits(bits.1) == 0.0 => continue,
                None => {}
            }
            changed.push(*id);
            scrolled.insert(*id);
        }
        changed.extend(seen.scrolls.keys().filter(|id| !scrolls.contains_key(id)));
        let scroll_ids = scroll_from..changed.len();

        let mut customs = FxHashMap::default();
        for (id, state) in &sources.customs {
            if seen.customs.get(id) != Some(state) {
                changed.push(*id);
            }
            customs.insert(*id, *state);
        }
        changed.extend(seen.customs.keys().filter(|id| !customs.contains_key(id)));

        Compared { all, changed, scroll_ids, scrolled, scrolling, scrolls, customs }
    }

    /// A frame moved the content of the scroller `translated` in place, which builds nothing: the offset it left is what the
    /// frame shown has, so a tick or a build after it does not find the scroller moved again (`Unpatchable::Sourced`). The
    /// other scrollers are as the frame shown has them: one that script moved meanwhile is moved for the next frame that builds.
    pub(crate) fn note_scrolls_translated(&mut self, scrolls: &HashMap<u64, gpui::ScrollHandle>, translated: gpui::ScrollKey) {
        self.note_translated(translated);
        for (id, handle) in scrolls {
            if handle.scroll_key() == translated {
                self.seen.scrolls.insert(*id, offset_bits(handle));
            }
        }
    }

    /// Whether something differs from the frame shown that a frame that only moves the content of a scroller would
    /// leave as it was: a source `compute_deltas` finds for a tick (a press, the focus, a selection, a custom
    /// element), a measurement, a link, a command or a hover restyled by paint that no frame has drawn. The scroll of
    /// the scroller `translating` is not one: it is the one gpui moves the content of, if the frame can be that
    /// (`Window::note_scroll_moved`). Any other scroller that moved is, because gpui knows no scroller inside a recorded
    /// root: a translate would leave it where the frame shown has it. A peek, as `preview` is.
    pub(crate) fn sources_changed(&self, sources: &Sources, translating: Option<gpui::ScrollKey>) -> bool {
        if !self.seen.known {
            return true;
        }
        let compared = self.compare_sources(sources, true);
        let other_sources = compared.changed.len() - compared.scroll_ids.len();
        let scrolled_elsewhere = compared.changed[compared.scroll_ids.clone()]
            .iter()
            .any(|id| sources.scrolls.get(id).is_none_or(|handle| Some(handle.scroll_key()) != translating));
        compared.all
            || other_sources > 0
            || scrolled_elsewhere
            || !sources.measured.is_empty()
            || !sources.links.is_empty()
            || !sources.commanded.is_empty()
            || !sources.relevance.is_empty()
            || !sources.hover_paint.is_empty()
    }

    /// What `sources` differ in from what the frame before saw. Changes nothing, so that a tick can
    /// ask whether a frame would find something without being that frame.
    ///
    /// A `preview` is for a tick that a patch can draw, which takes the hover from
    /// `Sources::hover_paint` and does not look at the chain: a hover that restyles by paint is
    /// there, and one that restyles otherwise is a frame built whole before any tick is asked about.
    /// A frame built whole takes the chain's difference, the elements restyled since it by paint,
    /// and those that patches repainted.
    fn compute_deltas(&self, sources: &Sources, preview: bool) -> Found {
        let compared = self.compare_sources(sources, preview);
        let all = compared.all;
        let scrolled = compared.scrolled;
        let scrolling = compared.scrolling;
        let scrolls = compared.scrolls;
        let customs = compared.customs;
        let mut changed = compared.changed;

        let motion: FxHashSet<u64> = sources.motion.iter().copied().collect();
        // A dormant element is not a change: the roots above it keep their recording, and a frame
        // that shows it builds the root late, with the clock of that frame. One that was found
        // dormant is not asked about again until a build reaches it or `verdicts` moves.
        let stale = sources.verdicts != self.verdicts;
        let sleeps = |id: u64| !stale && self.dormant.contains_key(&id) && !self.woken.contains(&id);
        let mut entered = FxHashSet::default();
        let mut running = Vec::new();
        for &id in &motion {
            if sleeps(id) {
                continue;
            }
            if (sources.dormant)(id) {
                entered.insert(id);
            } else {
                running.push(id);
            }
        }
        running.extend(self.seen.motion.iter().filter(|id| !motion.contains(id)));
        let mut dynamic = Vec::new();
        // Everything that is asleep is asked again when the answers may have moved.
        let sleepers = self.dormant.iter().filter(|(id, bits)| stale && **bits != 0 && !self.dynamic.contains_key(id));
        for (&id, &bits) in self.dynamic.iter().chain(sleepers) {
            if entered.contains(&id) || (bits & !Dynamic::OWN == 0 && (sources.dormant)(id)) {
                entered.insert(id);
            } else {
                dynamic.push(id);
            }
        }
        Found { all, sourced: changed, scrolled, scrolling, scrolls, customs, motion, running, dynamic, entered, stale }
    }

    /// Whether the only thing that runs on `id` is the clock of a caret or the values it is bound
    /// to, and neither has changed since it was painted: a tick of any other loop leaves it as it
    /// is, as Chrome paints the caret again only when it blinks and an element only when what it
    /// shows differs.
    fn between_changes(&self, sources: &Sources, id: u64) -> bool {
        let kinds = [Dynamic::Blink as u8, Dynamic::MotionValues as u8];
        self.dynamic.get(&id).is_some_and(|bits| kinds.contains(bits)) && !(sources.clock_due)(id)
    }

    /// Whether `id` is dormant in the frame `found` is the delta of.
    fn asleep_in(&self, found: &Found, id: u64) -> bool {
        found.entered.contains(&id) || (!found.stale && self.dormant.contains_key(&id) && !self.woken.contains(&id))
    }

    /// Makes what `compute_deltas` found the delta of the frame being built, and what the next
    /// frame is compared with.
    fn commit_deltas(&mut self, sources: &Sources, found: Found) {
        let Found { all, sourced, scrolled, scrolling, scrolls, customs, motion, running, dynamic, entered, stale } = found;
        let mut changed = sourced;
        self.hover_patched.clear();
        let seen = &mut self.seen;
        self.debug.sources("pointer-focus-scroll-custom", changed.iter().copied());
        self.debug.sources("motion-just-ended", seen.motion.iter().copied().filter(|id| !sources.motion.contains(id)));
        self.debug.sources("motion-running", running.iter().copied());
        self.debug.sources("dynamic-last-build", dynamic.iter().copied());
        self.debug.sources("dormant", entered.iter().copied());
        self.debug.sources("measurement", sources.measured.iter().copied());
        self.debug.sources("link", sources.links.iter().copied());
        self.debug.sources("web-animation-command", sources.commanded.iter().copied());
        self.debug.sources("content-visibility", sources.relevance.iter().copied());
        changed.extend(running);
        changed.extend(&sources.measured);
        changed.extend(&sources.links);
        changed.extend(&sources.commanded);
        changed.extend(&sources.relevance);
        changed.extend(dynamic);
        changed.extend(std::mem::take(&mut self.unsettled));

        seen.known = true;
        seen.hovered = sources.hovered.to_vec();
        seen.active = sources.active.to_vec();
        seen.within = sources.focus.within.clone();
        seen.visible = sources.focus.visible;
        seen.dim = sources.focus.dim_path.clone();
        seen.scrolls = scrolls;
        seen.customs = customs;
        seen.motion = motion;
        seen.selection = sources.selection;
        self.settle_dormant(sources.verdicts, stale, entered);

        // Closed under parent, which is what makes stopping at the first id already in it right:
        // every id it holds had its whole chain walked. Seeding it with `unbuilt` as it is would
        // not be, as the built ancestors of an unbuilt id have left that set.
        let mut spine = FxHashSet::default();
        // What an element's state restyles includes the boxes it generates, built under ids of their own.
        let boxes: Vec<u64> = changed
            .iter()
            .filter_map(|id| sources.tree.elements.get(id))
            .flat_map(|element| crate::layout::generated::boxes_of(sources.tree, element))
            .collect();
        for id in self.unbuilt.iter().copied().chain(changed).chain(boxes) {
            let mut at = Some(id);
            while let Some(id) = at {
                if !spine.insert(id) {
                    break;
                }
                at = sources.tree.elements.get(&id).and_then(|element| element.parent);
            }
        }
        if self.verify {
            check_spine(&spine, sources.tree, &mut self.mismatches);
        }
        self.unbuilt = spine
            .iter()
            .copied()
            .filter(|id| sources.tree.elements.get(id).is_some_and(|element| !element.is_built_by_ancestor(sources.tree)))
            .collect();
        self.forget_changed_under_skipped(&spine, sources.tree);
        self.deltas = Deltas { all, spine, scrolled, scrolling };
    }

    /// A record kept of content a frame skips (`skip_content`) says what the element was when it was
    /// built, and a frame that skips the host builds none of what changed in it: a hover, a focus, a
    /// motion or a measurement that moved. The spine is closed under parent, so the elements in it
    /// are the changed ones and the path up to the host, and the records of those go.
    fn forget_changed_under_skipped(&mut self, spine: &FxHashSet<u64>, tree: &crate::retained_tree::RetainedTree) {
        if self.skipping.is_empty() {
            return;
        }
        for &id in spine {
            let mut up = tree.elements.get(&id).and_then(|element| element.parent);
            while let Some(above) = up {
                if self.skipping.contains(&above) {
                    self.records.remove(&id);
                    break;
                }
                up = tree.elements.get(&above).and_then(|element| element.parent);
            }
        }
    }

    /// Whether the element is asleep and no build has reached it since: the test of `asleep_in` outside a frame's findings.
    fn sleeps(&self, id: u64) -> bool {
        self.dormant.contains_key(&id) && !self.woken.contains(&id)
    }

    /// Makes the elements `compute_deltas` found dormant the dormant ones, and wakes those it asked
    /// about again and found otherwise.
    fn settle_dormant(&mut self, verdicts: u64, stale: bool, entered: FxHashSet<u64>) {
        let asked: Vec<u64> = if stale {
            self.dormant.keys().copied().collect()
        } else {
            self.woken.iter().copied().filter(|id| self.dormant.contains_key(id)).collect()
        };
        for id in asked {
            if entered.contains(&id) {
                continue;
            }
            let bits = self.dormant.remove(&id).expect("asked about the dormant");
            self.moves.left.push(id);
            // One that a build reached has what ran on it from that build.
            if bits != 0 && !self.woken.contains(&id) {
                self.dynamic.entry(id).or_insert(bits);
            }
        }
        for id in entered {
            let running = self.dynamic.remove(&id);
            match self.dormant.entry(id) {
                std::collections::hash_map::Entry::Occupied(mut asleep) => {
                    if let Some(bits) = running {
                        *asleep.get_mut() = bits;
                    }
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(running.unwrap_or(0));
                    self.moves.entered.push(id);
                }
            }
        }
        self.woken.clear();
        self.verdicts = verdicts;
    }

    /// Starts the build of a subtree that gpui asked for after the frame was built, because the
    /// frame before did not leave it recorded as the same, or does not lay out where it was.
    pub(crate) fn begin_deferred(&mut self, inside_relocatable: bool, forced: bool) {
        self.open = self.enabled && !self.backoff.resting;
        self.deferred = true;
        self.deferred_forced = forced;
        self.unit = None;
        self.patch_root_unit = None;
        self.box_open = None;
        self.inside_relocatable = inside_relocatable;
        self.nodes.clear();
        self.below.clear();
        self.stack.clear();
    }

    pub(crate) fn finish_deferred(&mut self) {
        self.debug.deferred(self.nodes.first(), self.nodes.len());
        let _ = self.finish_session();
        self.deferred = false;
        self.deferred_forced = false;
        self.inside_relocatable = false;
    }

    /// Starts the build of a row of a virtual list, which the list asks for while it lays out,
    /// after the session of the page closed. The row is a root like any other: it is entered with
    /// the shape of the list for a parent (`parent_shape`, `current_shape` while the list was
    /// built), skipped when the frame found it unchanged, recorded when it is built. Unlike a
    /// subtree built late it is a build of the frame, so it takes the next epoch, and it is no
    /// part of the page's decision: `plan`, `summary` and the dynamic elements of other rows are
    /// as the page left them.
    pub(crate) fn begin_row(&mut self, parent_shape: u64, row_id: u64) {
        self.rows_seen.insert(row_id);
        self.begin_entering(parent_shape);
    }

    /// Starts the build of a child that comes into the content of a scroller while a frame moves it, the way [`Self::begin_row`]
    /// starts a row: a root entered with the shape of its parent, recorded when it is built, and no part of the page's decision.
    /// It is no row of a list, so the sweep of the rows a list stopped asking for does not know it.
    pub(crate) fn begin_entering(&mut self, parent_shape: u64) {
        debug_assert!(self.stack.is_empty(), "a row is not built inside an element");
        self.row_builds += 1;
        self.open = self.enabled && !self.backoff.resting;
        self.row = true;
        self.row_parent_shape = parent_shape;
        self.unit = None;
        self.patch_root_unit = None;
        self.box_open = None;
        self.inside_relocatable = false;
        self.nodes.clear();
        self.below.clear();
        self.stack.clear();
        self.page_summary = std::mem::take(&mut self.summary);
        crate::tape::clear_build_effects();
    }

    pub(crate) fn finish_row(&mut self) {
        self.finish_entering();
    }

    pub(crate) fn finish_entering(&mut self) {
        self.row_candidates |= self.finish_session();
        self.row = false;
        self.row_parent_shape = 0;
        self.summary = std::mem::take(&mut self.page_summary);
    }

    /// The rows the list stopped asking for since the last frame take their records and dynamic
    /// elements with them, whole subtree and all, as `forget_unbuilt_dynamic` does for the ones
    /// under an absent box. A row that is not built is not visited, so nothing of the page's walk
    /// forgets what is in it. Its records go for two reasons: a list that scrolls through thousands
    /// of rows would keep one per element it ever built, and the box of a row the list does not lay
    /// out is gone (`Scroller::holds`) while its record stays. A frame that asks for it again would
    /// skip it as relocatable, handing gpui a root that cannot be put elsewhere (no box, so no
    /// overscan), which gpui builds late and records without the handles that move what it holds
    /// outside the frame, to replay it under a root that is relocatable once the box is back. A row
    /// without a record is built, and recorded as a root that has no box yet is.
    ///
    /// The subtree is walked from the tree, not listed from what the row's last build made: a root
    /// the build skipped, and what gpui built late inside the row (`begin_deferred`), have records
    /// too, and the build that made them is not the last one. The walk stops at a nested
    /// `<virtual-list>`: its rows are rows of their own, swept when they are among `rows_before`,
    /// and the ones the list never asked for have no record, so descending would visit every row of
    /// an inner list each time the outer row leaves the viewport.
    fn forget_unseen_rows(&mut self, tree: &crate::retained_tree::RetainedTree) {
        let seen = std::mem::take(&mut self.rows_seen);
        if !(self.records.is_empty() && self.dynamic.is_empty()) {
            for_each_unseen_element(&self.rows_before, &seen, tree, |id| {
                self.dynamic.remove(&id);
                self.patch_started.remove(&id);
                self.records.remove(&id);
            });
        }
        self.rows_before = seen;
    }

    /// The rows that a frame that moved the rows of a list in place took out of the frame take their
    /// records, dynamic elements and patch roots with them, as the rows a list stops asking for do in
    /// `forget_unseen_rows`: the frame that moved them is no frame that visits the rest, and a row
    /// that came in again would be skipped with a record of a build whose recording gpui dropped with
    /// the row.
    pub(crate) fn forget_left_rows(&mut self, left: &[u64], tree: &crate::retained_tree::RetainedTree) {
        if left.is_empty() {
            return;
        }
        let left: FxHashSet<u64> = left.iter().copied().collect();
        let mut gone = FxHashSet::default();
        for_each_unseen_element(&left, &FxHashSet::default(), tree, |id| {
            self.dynamic.remove(&id);
            self.patch_started.remove(&id);
            self.records.remove(&id);
            gone.insert(id);
        });
        self.rows_seen.retain(|row| !left.contains(row));
        self.rows_before.retain(|row| !left.contains(row));
        self.plan.patch_roots.retain(|unit| !gone.contains(&unit.id));
        self.plan.patch_root_ids.retain(|id| !gone.contains(id));
        self.plan.anchors.retain(|unit| !gone.contains(&unit.id));
        self.plan.anchor_ids.retain(|id| !gone.contains(id));
        self.plan.box_roots.retain(|unit| !gone.contains(&unit.id));
        self.plan.box_ids.retain(|id| !gone.contains(id));
        self.plan.moved_box_ids.retain(|id| !gone.contains(id));
        self.plan.repainted.retain(|id| !gone.contains(id));
        self.plan.enclosing_forgotten.retain(|id| !gone.contains(id));
        self.box_candidates.retain(|id| !gone.contains(id));
        self.plan.unrecorded.retain(|id| !gone.contains(id));
    }

    /// Whether the build of `parent` under way has not noted what its children are built from ([`Self::note_entry_start`]): every
    /// build of an element begins with [`Self::forget_entry_start`], so a start that is noted was noted by this build.
    pub(crate) fn wants_entry_start(&self, parent: u64) -> bool {
        !self.entry_starts.contains_key(&parent)
    }

    /// Notes what the children of `parent`, that are absolute and placed by it inside a `div` scroller, are built from.
    pub(crate) fn note_entry_start(&mut self, parent: u64, start: crate::renderer::BuildStart, shape: u64) {
        self.entry_starts.insert(parent, EntryStart { start, shape });
    }

    /// Forgets what the children of `parent` were built from, at the start of each build of `parent`: the children it builds note it again, so a
    /// parent that has none (any more) is left with none.
    pub(crate) fn forget_entry_start(&mut self, parent: u64) {
        if !self.entry_starts.is_empty() {
            self.entry_starts.remove(&parent);
        }
    }

    /// What a child that comes in under `parent` is built from: the start a sibling was built from, and the shape of `parent`.
    pub(crate) fn entry_start(&self, parent: u64) -> Option<(&crate::renderer::BuildStart, u64)> {
        self.entry_starts.get(&parent).map(|known| (&known.start, known.shape))
    }

    /// The shape of the element being built, for a child that is not built inside it to take as its
    /// parent's (`begin_row`).
    pub(crate) fn current_shape(&self) -> u64 {
        self.stack.last().map_or(0, |at| self.nodes[*at as usize].key.shape)
    }

    /// Stops recording, for a build that is not part of a frame (`GpuixView::build_unit`): nothing
    /// is entered, skipped or noted until `resume` gives back what it returns.
    pub(crate) fn suspend(&mut self) -> bool {
        debug_assert!(self.stack.is_empty(), "a build is not suspended inside another");
        self.unrecorded_dynamic = Some(FxHashMap::default());
        std::mem::replace(&mut self.open, false)
    }

    /// What the build since `suspend` found running on the elements it built, `(element, Dynamic bits)`, bits 0 for an
    /// element it built and found nothing on.
    pub(crate) fn take_unrecorded_dynamic(&mut self) -> Vec<(u64, u8)> {
        self.unrecorded_dynamic.take().expect("a build was suspended").into_iter().collect()
    }

    /// A patch was drawn: what its builds found running (`take_unrecorded_dynamic`) is what the ticks that follow
    /// build again, as the frame built whole that wrote `dynamic` would have said. Only transitions (and the
    /// `Spliced` that a rebuild re-emits with the bits of the contents) are taken up: a hover or a restyle that paints
    /// starts a transition of a colour (`events/hover_paint.rs`), which no frame built whole saw start. The other kinds
    /// were found by the frame and are not changed by a repaint.
    ///
    /// `found` is what the patch roots among the units built, which have no frame behind them that found a run: it
    /// replaces the bits, so a run that ended is cleared. `started` is what every other unit built (an anchor or a box
    /// root that finds a run is declined before this, `RunInRelaidRoot`): the frame found what runs in it and clears what
    /// ended after the run, so a patch only adds a transition, and keeps the element (`patch_started`) to say when that
    /// run ends in the patches that follow, as a patch root does. A tick looks for the root that holds the element
    /// ([`Self::preview`]).
    ///
    /// An element asleep is skipped in both: its bits stay with the dormancy, and waking it is a frame built whole that builds
    /// it. Written to `dynamic` as well, it would be counted twice and entered again by the next `preview`. One a build woke
    /// (`woken`) is still in `dormant` until that frame settles it (patches never do), and may be on screen: a run a patch starts
    /// on it is noted, since a transition reaches the ticks only through `dynamic`.
    pub(crate) fn land_patch(&mut self, found: &[(u64, u8)], started: &[(u64, u8)]) {
        const LANDED: u8 = Dynamic::Transition as u8 | Dynamic::Spliced as u8;
        for &(id, bits) in found {
            if self.sleeps(id) {
                continue;
            }
            let before = self.dynamic.get(&id).copied().unwrap_or(0);
            let now = (before & !LANDED) | (bits & LANDED);
            self.track_patch_started(id, before, now);
            // A frame built whole while the run went on recorded the element with what the run gave it (a colour it declared, so
            // that the record reads none of the colour around it). With the run gone nothing tells the frame after that the
            // element changed, and it skips it by that record: a late build then reads the colour around it under the
            // fixed colour the record asked for (`Skip::ignores_text_color`).
            if before & LANDED & !now != 0 {
                self.hover_patched.push(id);
            }
            self.land(id, now);
        }
        for &(id, bits) in started {
            if self.sleeps(id) {
                continue;
            }
            let before = self.dynamic.get(&id).copied().unwrap_or(0);
            let now = if self.patch_started.contains(&id) { (before & !LANDED) | (bits & LANDED) } else { before | (bits & LANDED) };
            self.track_patch_started(id, before, now);
            self.land(id, now);
        }
    }

    /// Keeps `patch_started` as the elements whose run a patch started: one that had no transition and has one now. A later patch
    /// that builds the element, a patch root or not, is the one that says when it ends.
    fn track_patch_started(&mut self, id: u64, before: u8, now: u8) {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        if now & TRANSITION == 0 {
            self.patch_started.remove(&id);
        } else if before & TRANSITION == 0 {
            self.patch_started.insert(id);
        }
    }

    fn land(&mut self, id: u64, now: u8) {
        if now == 0 {
            self.dynamic.remove(&id);
        } else {
            self.dynamic.insert(id, now);
        }
    }

    pub(crate) fn resume(&mut self, open: bool) {
        self.open = open;
    }

    /// Whether the element being built is recorded, so the caller can skip work only the record needs.
    pub(crate) fn recording(&self) -> bool {
        self.open
    }

    /// The element being built (not skipped, just entered) is the root of a unit if the last build
    /// of it found only paint-only motion running on it, nothing is dormant, and the build
    /// around it hands it nothing it could not be built again without (`plain`). Nothing inside
    /// a unit is skipped, and `end_unit` says whether what was built is one. Returns the key the
    /// element was entered with, for the unit to be built again with.
    pub(crate) fn begin_unit(&mut self, plain: bool) -> Option<EnterKey> {
        if !plain
            || !self.planning
            || !self.recording()
            || self.deferred
            || self.row
            || self.layout_only
            || self.unit.is_some()
            || self.patch_root_unit.is_some()
        {
            return None;
        }
        let at = *self.stack.last()?;
        let node = &self.nodes[at as usize];
        if node.exclusion.is_some() || node.skipped.is_some() || self.dormant.contains_key(&node.id) {
            return None;
        }
        let record = self.records.get(&node.id)?;
        if !record.is_unit_candidate() {
            return None;
        }
        if record.size > UNIT_MAX_ELEMENTS {
            crate::perf_counters::unit_oversized();
            return None;
        }
        self.unit = Some(at);
        Some(EnterKey(node.enter))
    }

    /// The build of the element that `begin_unit` made a unit is over: whether what it built is
    /// one, which is judged by the build and not by the record of the build before. The element
    /// and what it holds are exactly the nodes since, and a unit holds none that is excluded, that
    /// scrolls (a scroll bypasses the tape that a patch compares), lifts something out of it, or
    /// is positioned against something outside it. The element itself may be lifted, into the
    /// stacking context around it, as an element with an opacity is, and may be `position: absolute`
    /// (the block that places it is outside, and gpui builds it whole in every frame): the `z` it is lifted at is
    /// returned with the subtree, for the unit to be handed over as gpui wants it, and what it holds
    /// must be consumed by the context it forms, or there is none (a positioned element
    /// without a `z-index`), and nothing in it is lifted.
    pub(crate) fn end_unit(&mut self) -> Option<(crate::layout::cull::Subtree, Option<i32>)> {
        let at = *self.stack.last()?;
        if self.unit != Some(at) {
            return None;
        }
        self.unit = None;
        let first = at as usize;
        let size = self.nodes.len() - first;
        if size > UNIT_MAX_ELEMENTS as usize {
            crate::perf_counters::unit_oversized();
            return None;
        }
        if self.nodes[first].absent {
            return None;
        }
        // Children come after their parent, as in `finish_session`.
        let mut lifts = vec![false; size];
        let mut escapes = vec![false; size];
        for index in (0..size).rev() {
            let node = &self.nodes[first + index];
            if node.exclusion.is_some() || node.skipped.is_some() || node.vol.scroll != 0 || node.paints_for_parent {
                return None;
            }
            let lifts_below = !node.forms_context && lifts[index];
            let lifts_out = node.lift_z.is_some() || lifts_below;
            let escaped = node.absolute || (!node.positioned && escapes[index]);
            if index == 0 {
                // An absolute root is placed by a box outside it, which gpui keeps no recording of: the
                // frame builds it whole every time, and a patch paints it where that frame left its node.
                let escaped_below = !node.positioned && escapes[index];
                if lifts_below || escaped_below {
                    return None;
                }
                break;
            }
            let parent = node.parent as usize - first;
            lifts[parent] |= lifts_out;
            escapes[parent] |= escaped;
        }
        crate::perf_counters::unit_built();
        Some((self.nodes[first].subtree, self.nodes[first].lift_z))
    }

    /// Keeps the unit built since `begin_unit` for the ticks that follow the frame.
    pub(crate) fn add_unit(&mut self, unit: Unit) {
        // The pass that rebuilds a frame for comparison (after a patch it is the frame shown) wraps
        // the units of the frame it stands for, and leaves the plan as that frame made it.
        if self.reference {
            return;
        }
        self.plan.ids.insert(unit.id);
        self.plan.units.push(unit);
    }

    /// What differs between the keys of two units of the same element in two frames.
    pub(crate) fn unit_key(&self) -> u64 {
        self.plan.serial
    }

    /// The unit of the last frame built whole that is the element `id`: one that a running paint-only
    /// animation changes, or a root that a patch repaints.
    pub(crate) fn unit(&self, id: u64) -> Option<&Unit> {
        self.plan
            .units
            .get(id)
            .or_else(|| self.plan.patch_roots.get(id))
            .or_else(|| self.plan.anchors.get(id))
            .or_else(|| self.plan.box_roots.get(id))
    }

    /// Whether the element `id` is made a patch root if the build leaves it recorded: a patch can repaint it
    /// as one piece. The subtree is small enough (`PATCH_ROOT_MAX_ELEMENTS`), nothing in it has a size an intrinsic
    /// keyword gives or declares or follows a group, and one of:
    /// - it declares a hover that only paints, or holds an element that does, and lifts nothing out of it (`may_lift`)
    ///   unless it is a row of a list, which consumes what is lifted in it: a root that lifts is recorded as one that
    ///   hands elements to the stacking context around, and the roots in it are recorded for it as they were. A `position`
    ///   with `z-index: auto` whose subtree cannot have another `z-index` than 0 is made the context of what it lifts
    ///   (`forms_pseudo_context`), and lifts nothing out of it, unless `hides_above` (`Inherited::visibility_set`);
    /// - it is a row of a virtual list, whatever its style: what a row holds is built whole already, as a patch root's is;
    /// - it holds no element that is worth a root of its own, lifts nothing, and nothing runs or sleeps in the window:
    ///   a patch root records nothing inside it, which for such an element changes nothing that was recorded (a unit
    ///   is one that something runs on).
    /// Worked out once per revision of the subtree. False while nothing is recorded.
    pub(crate) fn can_be_patch_root(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        id: u64,
        colors: &crate::color::ColorContext,
        lengths: &crate::css::length::LengthContext,
        hides_above: bool,
        controls: &crate::retained_tree::ControlStyles,
    ) -> bool {
        if !self.open || !self.planning || !self.makes_patch_roots {
            return false;
        }
        let judged = self.judge_patch_root(tree, id, colors, lengths, hides_above, controls);
        if judged == PatchRootJudgement::WhileQuiet {
            self.quiet_only_roots.insert(id);
        } else {
            self.quiet_only_roots.remove(&id);
        }
        judged != PatchRootJudgement::No
    }

    /// Whether the patch root `id` is one only while nothing runs in the window, and `found` (what a patch of it built) holds a
    /// run that was not running: the frame built whole after the patch is not quiet, so it records no root there. A root that a
    /// hover or a row makes is recorded whatever runs in it.
    pub(crate) fn starts_a_run_in_a_quiet_root(&self, id: u64, found: &[(u64, u8)]) -> bool {
        self.quiet_only_roots.contains(&id) && found.iter().any(|&(element, bits)| bits != 0 && !self.dynamic.contains_key(&element))
    }

    fn judge_patch_root(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        id: u64,
        colors: &crate::color::ColorContext,
        lengths: &crate::css::length::LengthContext,
        hides_above: bool,
        controls: &crate::retained_tree::ControlStyles,
    ) -> PatchRootJudgement {
        let scan = self.scan_patch_root(tree, id, colors, lengths, controls);
        if scan.unfit || scan.size > PATCH_ROOT_MAX_ELEMENTS {
            return PatchRootJudgement::No;
        }
        let Some(element) = tree.elements.get(&id) else {
            return PatchRootJudgement::No;
        };
        if crate::layout::stacking::is_virtual_row(tree, element) {
            return PatchRootJudgement::Yes;
        }
        // The recording refuses a root that holds an excluded element when it is left, after the roots in it were kept from
        // being made: the rows of a scroller would be roots of their own if it did not take the element above them.
        if scan.excludes {
            return PatchRootJudgement::No;
        }
        let lifts_out = scan.lifts_out || (scan.pseudo_context && (hides_above || self.stacking_run_near(tree, id)));
        if lifts_out || (scan.can_run_a_lift && self.runs_a_lift_in(tree, id)) {
            return PatchRootJudgement::No;
        }
        if scan.hovers {
            PatchRootJudgement::Yes
        } else if self.quiet && !scan.root_below && (self.worth(scan.size, false) || costly(tree, element)) {
            PatchRootJudgement::WhileQuiet
        } else {
            PatchRootJudgement::No
        }
    }

    /// Whether the element `id` is made the context of what is lifted in it, though its style forms none: a `position` with
    /// `z-index: auto` that declares a hover that paints, nothing below which can have a `z-index` other than 0
    /// (`layout::stacking::is_context_candidate`; paint and hit order are those of a context at 0 by CSS 2.1 Appendix E). The build
    /// flags the element for gpui and for its record with this, and the scan of a patch root takes it as a context in
    /// the same way, so they cannot differ. Not decided by the state of the window: the same tree gives the same answer in
    /// every pass.
    ///
    /// What the scan of the subtree cannot say is asked of the build and of the frame. The build says whether `id` is a
    /// context already, or one the list around it absorbs the lift of (`context_already`), its style as it is built (`style`: a
    /// `visibility` that a run gave it) and whether an element above it sets a `visibility` (`Inherited::visibility_set`), since
    /// a hidden element is a lift barrier. The frame says whether a run on a `z-index` is in the subtree, or one on a `visibility`
    /// in it or above it (`stacking_runs`): a script made it (`Element.animate`) and no style of the subtree says so.
    ///
    /// A `visibility` set below the card does not change the order: a hidden element holds what is in it in a barrier whichever
    /// context is around it, and is lifted itself as any element is.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn forms_pseudo_context(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        id: u64,
        resolved: &crate::resolved_style::Resolved,
        item: bool,
        style: Option<&crate::style::StyleDesc>,
        context_already: bool,
        inherited: &crate::renderer::Inherited,
        controls: &crate::retained_tree::ControlStyles,
    ) -> bool {
        !context_already
            && !inherited.visibility_set
            && style.is_some_and(|style| style.visibility.is_none())
            && crate::layout::stacking::is_context_candidate(resolved, item)
            && self.scan_patch_root(tree, id, &inherited.colors, &inherited.lengths, controls).pseudo_context
            && !self.stacking_run_near(tree, id)
    }

    /// Whether a run in effect on `z-index` or `visibility` is on an element in the subtree of `id` (`id` included), or a run
    /// on `visibility` on an element above it: the frame began with it (`Sources::stacking_runs`).
    fn stacking_run_near(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        if self.stacking_runs.is_empty() {
            return false;
        }
        let mut above = Some(id);
        while let Some(up) = above {
            if self.stacking_runs.get(&up).is_some_and(|runs| runs & crate::motion::VISIBILITY_RUN != 0) {
                return true;
            }
            above = tree.elements.get(&up).and_then(|element| element.parent);
        }
        self.stacking_runs.keys().any(|run| {
            let mut at = Some(*run);
            while let Some(up) = at {
                if up == id {
                    return true;
                }
                at = tree.elements.get(&up).and_then(|element| element.parent);
            }
            false
        })
    }

    /// The elements that a run of an opacity, a transform or a filter lifts now, and no declared style does: what runs (`dynamic`)
    /// was lifted by its last build (a `lift_z`, or `lift_run`, which a transform that a run keeps at every value sets) and
    /// declares nothing that lifts it (`hover_paint::may_lift`; one that does is the scan's to refuse).
    fn lifting_runs(&self, tree: &crate::retained_tree::RetainedTree) -> FxHashSet<u64> {
        self.dynamic
            .keys()
            .copied()
            .filter(|id| {
                self.records.get(id).is_some_and(|record| record.lift_run || record.lift_z.is_some())
                    && tree
                        .elements
                        .get(id)
                        .is_some_and(|element| !element.style.as_deref().is_some_and(crate::events::hover_paint::may_lift))
            })
            .collect()
    }

    /// Whether a run that lifts (`lift_runs`) is on the element `id` or below it. A root that holds one is no patch root: what
    /// is built inside a patch root has no unit of its own (`begin_unit`), so the run would be built whole by every tick,
    /// where an element outside one is a unit that the ticks patch. The run's own start is a frame built whole (it is no
    /// paint), which leaves this set for the frame after.
    fn runs_a_lift_in(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        self.lift_runs.iter().any(|run| {
            let mut at = Some(*run);
            while let Some(up) = at {
                if up == id {
                    return true;
                }
                at = tree.elements.get(&up).and_then(|element| element.parent);
            }
            false
        })
    }

    /// What a subtree holds that a patch root is judged by: whether `id` or something below it declares a hover that
    /// paints only, how many elements it holds, whether something in it might lift, and whether something in it is
    /// worth a root. A subtree bigger than a patch root says it holds one more than one may, and nothing of the
    /// elements below it: they are asked for when they are entered.
    ///
    /// `colors` and `lengths` are those the element is built in, for the style of the elements below to be read
    /// as the build reads it; a child that sets its own font size is judged by its parent's, which only matters
    /// for a transform that is valid in one and not the other, and the build decides `Recording::patch_root` by
    /// the style it reads.
    fn scan_patch_root(
        &mut self,
        tree: &crate::retained_tree::RetainedTree,
        id: u64,
        colors: &crate::color::ColorContext,
        lengths: &crate::css::length::LengthContext,
        controls: &crate::retained_tree::ControlStyles,
    ) -> PatchRootScan {
        let Some(element) = tree.elements.get(&id) else {
            return PatchRootScan::default();
        };
        if let Some((revision, scan)) = self.patch_root_scans.get(&id) {
            if *revision == element.subtree_revision {
                return *scan;
            }
        }
        let hover_paints = element
            .style
            .as_ref()
            .map(|style| self.hover_scans.of_one(style, crate::events::hover_paint::paint_hover_of));
        let hovers_itself = hover_paints == Some(true);
        let mut hovers = hovers_itself;
        let lifts_itself = crate::events::hover_paint::may_lift_in_any_state(tree, element, hover_paints, colors, lengths, controls);
        let mut lifted_below = false;
        let mut unfit = element
            .style
            .as_deref()
            .is_some_and(|style| crate::events::hover_paint::has_intrinsic_size(style) || crate::events::hover_paint::uses_groups(style));
        let mut root_below = false;
        // The build returns at `display: none` before it excludes anything, so nothing in it counts. Read as the element
        // declares it, which a `display` transition that keeps it built (`display_held`) does not change: the scan is
        // cached by the revision of the subtree, which that does not move, and the build is the backstop. A subtree that
        // `content-visibility` skips is not left out for the same reason: whether it is skipped is the relevance of the
        // moment, not a revision.
        let hidden = crate::layout::box_generation::declares_display_none(element);
        let mut excludes = !hidden && Exclusion::declared(tree, element).is_some();
        let mut z_escapes_below = false;
        let mut z_escapes_as_item_below = false;
        let holds_items = crate::layout::stacking::is_flex_or_grid_container(tree, element);
        let is_contents = tree.display_of(element).0;
        let mut can_run_a_lift = element.style.as_deref().is_some_and(crate::events::hover_paint::can_run_a_lift);
        let mut size = 1;
        for child in crate::layout::generated::layout_children(tree, element).iter() {
            let below = self.scan_patch_root(tree, *child, colors, lengths, controls);
            hovers |= below.hovers;
            can_run_a_lift |= below.can_run_a_lift;
            lifted_below |= below.lifts;
            z_escapes_below |= below.z_escapes;
            // The children of a `display: contents` element are items of the container around it, which that one says.
            if is_contents {
                z_escapes_as_item_below |= below.z_escapes_as_item;
            } else {
                z_escapes_below |= holds_items
                    && below.z_escapes_as_item
                    && tree.elements.get(child).is_some_and(|child| !crate::layout::stacking::is_virtual_row(tree, child));
            }
            unfit |= below.unfit;
            excludes |= !hidden && below.excludes;
            root_below |= below.rooted;
            size += below.size;
            if size > PATCH_ROOT_MAX_ELEMENTS {
                break;
            }
        }
        // Something that lifts is in the context of the element if it forms one: certain only if it does in every
        // state it is built in, so an element that might form one is judged as one that does not.
        let context_in_every_state = crate::events::hover_paint::forms_context_in_every_state(tree, element, hover_paints, colors, lengths, controls);
        let forms_context = lifted_below && context_in_every_state;
        // A `position` with `z-index: auto` is painted as a context at 0 when nothing it holds can have another `z-index`: what
        // is below it is in its context and not in the one around it, and is no more lifted out of it. Only for the element that
        // declares the hover, where it makes a patch root: every `relative` box that holds an `absolute` one would otherwise change
        // how it is recorded, and so would a container of hover rows, which would take the roots of its rows (a virtual list's
        // `position: relative` container of absolute rows is a patch root of its own rows, and no scroll patch moves them from a
        // root that holds them). Unfit subtrees hold a group, which a lifted element does not see past its context.
        let pseudo_context = hovers_itself
            && lifted_below
            && !context_in_every_state
            && !z_escapes_below
            && !unfit
            && size <= PATCH_ROOT_MAX_ELEMENTS
            && crate::layout::stacking::may_form_context_alone(tree, element, colors, lengths);
        let lifts_out = lifted_below && !forms_context && !pseudo_context;
        let lifts = lifts_itself || lifts_out;
        // An element that is a context in every state keeps the `z-index` of what is below it; its own is the context's around it.
        let escape = crate::layout::stacking::may_leave_z_zero(element);
        let z_escapes = escape.always || (z_escapes_below && !context_in_every_state);
        let z_escapes_as_item = escape.as_item || (is_contents && z_escapes_as_item_below);
        let scanned = if size > PATCH_ROOT_MAX_ELEMENTS {
            PatchRootScan {
                hovers: false,
                size: PATCH_ROOT_MAX_ELEMENTS + 1,
                lifts,
                lifts_out,
                pseudo_context: false,
                z_escapes: true,
                z_escapes_as_item: false,
                root_below: true,
                rooted: true,
                excludes,
                unfit,
                can_run_a_lift,
            }
        } else {
            let rooted = root_below || self.worth(size, false) || costly(tree, element);
            PatchRootScan {
                hovers,
                size,
                lifts,
                lifts_out,
                pseudo_context,
                z_escapes,
                z_escapes_as_item,
                root_below,
                rooted,
                excludes,
                unfit,
                can_run_a_lift,
            }
        };
        self.patch_root_scans.insert(id, (element.subtree_revision, scanned));
        scanned
    }

    /// The element just entered is the root a patch repaints if the build leaves it recorded
    /// (`Recording::patch_root`): the key it was entered with, for the unit to be built again from.
    ///
    /// What is built below it is built whole and recorded by no root of its own, as in a unit,
    /// until the element is left; a pass that only lays out does the same, but returns none: its
    /// roots are no frame to patch.
    pub(crate) fn begin_patch_root(&mut self) -> Option<EnterKey> {
        // The pass that rebuilds a frame to compare it makes the roots the frame it stands for made: after
        // a patch it is the frame shown.
        if !self.open || !self.planning || self.deferred || self.patch_root_unit.is_some() {
            return None;
        }
        let at = *self.stack.last()?;
        let node = &self.nodes[at as usize];
        // Not asked of the record of the last build: the pass that rebuilds a frame to compare it has
        // the record the first pass made, and has to build the roots in it as that pass did.
        if !(node.patch_root && node.records) {
            return None;
        }
        let enter = EnterKey(node.enter);
        self.patch_root_unit = Some(at);
        self.nodes[at as usize].hover_candidate = !self.quiet_only_roots.contains(&self.nodes[at as usize].id);
        // A pass that only lays out builds the root as the frames do, but is no frame to patch.
        (!self.layout_only).then_some(enter)
    }

    /// The element just entered is a scroller that may be a patch anchor: a patch lays the scroller out
    /// again and repaints it, where a unit or a patch root repaints what it is. Unlike them nothing is
    /// suppressed inside it: the frame builds and records the scroller's children as it does (rows and
    /// content that move with a scroll stay roots), and `end_anchor` says whether what was built is one.
    /// Returns the key the element was entered with, for it to be built again with.
    pub(crate) fn begin_anchor(&mut self, plain: bool) -> Option<EnterKey> {
        if !plain
            || !self.makes_anchors
            || !self.planning
            || !self.recording()
            || self.deferred
            || self.row
            || self.layout_only
            || self.unit.is_some()
            || self.patch_root_unit.is_some()
            || self.inside_relocatable
        {
            return None;
        }
        let at = *self.stack.last()?;
        let node = &mut self.nodes[at as usize];
        if node.skipped.is_some() || !node.records || node.moved || self.dormant.contains_key(&node.id) {
            return None;
        }
        node.anchor = true;
        Some(EnterKey(node.enter))
    }

    /// The build of the element `begin_anchor` entered is over, and it is not yet left: whether what it
    /// built is an anchor. It is a scroller and nothing else excluded is in it, nothing runs in it, nothing
    /// in it is lifted out or placed against a block outside it, and it holds at most `ANCHOR_MAX_ELEMENTS`.
    pub(crate) fn end_anchor(&mut self) -> Option<crate::layout::cull::Subtree> {
        let at = *self.stack.last()? as usize;
        let node = &self.nodes[at];
        if !node.anchor {
            return None;
        }
        let own = &self.below[at];
        let refused = node.exclusion != Some(Exclusion::Scroller)
            || own.excluded.is_some()
            || node.absent
            || node.absolute
            || node.lift_z.is_some()
            || own.lifts
            || (!node.positioned && own.escapes)
            || own.dynamic
            || node.vol.dynamic != 0
            || node.forced_host
            || node.under_forced
            || node.skipped.is_some()
            || crate::background_images::still_loading() != node.loading
            || own.size + 1 > ANCHOR_MAX_ELEMENTS;
        if refused {
            return None;
        }
        Some(node.subtree)
    }

    /// Keeps the anchor built since `begin_anchor` for the patches that follow the frame.
    pub(crate) fn add_anchor(&mut self, unit: Unit) {
        if self.reference {
            return;
        }
        self.plan.anchor_ids.insert(unit.id);
        self.plan.anchors.push(unit);
    }

    /// Whether the last frame built whole has the element `id` as a unit (not a patch root, an anchor or a box root).
    pub(crate) fn is_unit(&self, id: u64) -> bool {
        self.plan.ids.contains(&id)
    }

    /// Whether the last build that wrote `dynamic` for the element `id`, or a patch since, found a transition running on it. An
    /// element asleep (`dormant`) keeps the bits it fell asleep with, and its run goes on.
    pub(crate) fn runs_a_transition(&self, id: u64) -> bool {
        let running = |bits: Option<&u8>| bits.is_some_and(|bits| bits & Dynamic::Transition as u8 != 0);
        running(self.dynamic.get(&id)) || running(self.dormant.get(&id))
    }

    /// The rows of virtual lists that hold what runs, if all of it is a transition and every element it runs on is in a row that
    /// is a patch root: those rows have a recording of the paint they were built with, and ticks of the run that patch them. A
    /// frame that moves the rows (`ScrollPatchRunning`) builds each again where it puts it, at the instant of the frame, so the
    /// run is no reason to build the frame whole. `None` when anything else runs, or a transition runs in another root: the root
    /// would be moved from a recording of the paint before. An element asleep is not running; one a build woke is
    /// (`Self::sleeps`).
    pub(crate) fn running_rows(&self, tree: &crate::retained_tree::RetainedTree) -> Option<Vec<u64>> {
        const ONLY_TRANSITION: u8 = Dynamic::Transition as u8 | Dynamic::Spliced as u8;
        let mut rows = FxHashSet::default();
        for (&id, &bits) in &self.dynamic {
            if self.sleeps(id) {
                continue;
            }
            if bits & !ONLY_TRANSITION != 0 {
                return None;
            }
            let root = self.root_holding(tree, id).filter(|root| self.plan.patch_root_ids.contains(root))?;
            if !tree.elements.get(&root).is_some_and(|element| crate::layout::stacking::is_virtual_row(tree, element)) {
                return None;
            }
            rows.insert(root);
        }
        Some(rows.into_iter().collect())
    }

    /// Whether a transition that `drives` says runs is in a root that a translate would move from its recording and not build again:
    /// one that is no row of a list (`Self::running_rows` is the rows). `ClockAsked` does not say it for a root a scroll took wholly
    /// out of its clip: the run is culled with the root and asks for no frames, but it goes on, so the recording of the root is of an
    /// instant before the translate that brings it back into view. The elements asked are the ones that were found to run
    /// (`Self::dynamic`, or `Self::dormant` for one asleep), since `drives` alone says nothing of where they are. `drives` is asked
    /// of the shapes of an `<svg>` too: a shape's run is a bit on its host, and its state is under the shape's id. It is true only for
    /// a time that moves, since a paused transition holds its value and the recording of it is right at any later instant.
    pub(crate) fn runs_outside_rows(&self, tree: &crate::retained_tree::RetainedTree, drives: impl Fn(u64) -> bool) -> bool {
        let in_a_row = |id: u64| {
            self.root_holding(tree, id).is_some_and(|root| {
                self.plan.patch_root_ids.contains(&root)
                    && tree.elements.get(&root).is_some_and(|element| crate::layout::stacking::is_virtual_row(tree, element))
            })
        };
        let moves = |id: u64| {
            drives(id)
                || tree
                    .elements
                    .get(&id)
                    .is_some_and(|element| crate::custom_elements::svg_tree::shapes(tree, element).any(|shape| drives(shape.id)))
        };
        let asleep = self.dormant.iter().filter(|(id, _)| !self.woken.contains(id));
        self.dynamic
            .iter()
            .chain(asleep)
            .any(|(&id, &bits)| bits & Dynamic::Transition as u8 != 0 && moves(id) && !in_a_row(id))
    }

    /// Whether an element that runs (a transition, a keyframe, a clock) is in the patch root or unit `root` of the last frame built whole.
    pub(crate) fn root_runs(&self, tree: &crate::retained_tree::RetainedTree, root: u64) -> bool {
        self.dynamic.keys().any(|&id| !self.sleeps(id) && self.root_holding(tree, id) == Some(root))
    }

    /// Whether a patch of the root `root` asks gpui for `OutsideClip` (`Window::patch_blocker_while_running`): it is declined when
    /// the root lies wholly outside the clip it was recorded under and a run in it is what the patch paints again. That is a root that
    /// runs, or a root that a hover may start a run in. A commit starts none: a commit to an idle root there (a row of the overdraw
    /// that data updates) is a patch.
    pub(crate) fn asks_outside_clip(&self, tree: &crate::retained_tree::RetainedTree, root: u64, by_commit: bool) -> bool {
        self.root_runs(tree, root) || (!by_commit && self.root_may_start_run(tree, root))
    }

    /// Whether a hover could start a transition in the patch root or unit `root`: an element in it declares one that is more than
    /// `none`, a state style included. Which property the hover changes is not asked: a hover patch is of a change that only paints, and
    /// the transition lists that a colour change starts nothing on are rare (`motion::transitions_start_only_colours` answers it for
    /// a list and a change that are known at the build, which a root outside its clip is not asked).
    pub(crate) fn root_may_start_run(&self, tree: &crate::retained_tree::RetainedTree, root: u64) -> bool {
        let mut open = vec![root];
        while let Some(id) = open.pop() {
            let Some(element) = tree.elements.get(&id) else { continue };
            if element.style.as_deref().is_some_and(crate::motion::declares_transitions) {
                return true;
            }
            open.extend(element.children.iter().copied());
        }
        false
    }

    /// Whether the last frame built whole has the element `id` as an anchor.
    pub(crate) fn is_anchor(&self, id: u64) -> bool {
        self.plan.anchor_ids.contains(&id)
    }

    /// Whether the element just entered may be a box root (`layout::box_root` says its style does): it is built in
    /// a plain context of a frame that plans, outside a unit, a patch root and a row of a virtual list, outside the
    /// box root that holds it (the outermost box holds an edit), and the build of it before found what is in it
    /// recordable, not lifted and small enough. Nothing else is known before the build: `to_record` judges that one.
    fn may_be_box_root(&self, node: &Node) -> bool {
        self.fits_box_root(node)
            && node.records
            && self.records.get(&node.id).is_some_and(|record| record.eligible && !record.lifts && record.size <= UNIT_MAX_ELEMENTS)
    }

    /// What `may_be_box_root` asks of where the element is built, but for whether this frame records it (a build that is
    /// deferred or in a relocatable scroller does not, and a frame that does makes the root): all that is known of a
    /// box that has no record yet, which is a candidate (`Retain::box_candidates`) for the root a frame after this one makes.
    fn fits_box_root(&self, node: &Node) -> bool {
        self.makes_box_roots && !self.layout_only && !self.row && self.box_open.is_none()
    }

    /// The element just entered is a box root if the build leaves it recorded (`Recording::box_root`): the key it was
    /// entered with, for it to be built again from. What is in it is built and recorded as it is, as in an anchor.
    pub(crate) fn begin_box_root(&mut self) -> Option<EnterKey> {
        if !self.open || !self.planning || self.layout_only {
            return None;
        }
        let node = &self.nodes[*self.stack.last()? as usize];
        node.box_root.then_some(EnterKey(node.enter))
    }

    /// The unit `end_unit` accepted is a box root too: the root that holds it is the one a layout edit is patched at.
    /// Asked before the element is left.
    pub(crate) fn unit_is_box_root(&self) -> bool {
        self.stack.last().is_some_and(|at| {
            let node = &self.nodes[*at as usize];
            node.box_root && node.lift_z.is_none()
        })
    }

    /// The element being built, which `begin_box_root` entered, is a box root that no recording stands for: something
    /// that only paints runs in it (a caret blinks), so every frame builds it and `to_record` leaves it unrecorded. Its
    /// wrapper is keyed by the frame, as a unit's is, and replayed by none. The subtree is for the wrapper to cull by.
    /// Asked before the element is left. Judged by the build as `end_anchor` is: nothing excluded, lifted or placed
    /// against a block outside it, and what runs in it moves no box.
    pub(crate) fn unrecorded_box_root(&self) -> Option<crate::layout::cull::Subtree> {
        let at = *self.stack.last()? as usize;
        let node = &self.nodes[at];
        let own = &self.below[at];
        let runs = node.vol.dynamic != 0 || own.dynamic;
        let escaped = node.absolute || (!node.positioned && own.escapes);
        let lifts = node.lift_z.is_some() || (!node.forms_context && own.lifts);
        let only_paints = self.nodes[at..].iter().all(|inner| inner.vol.dynamic == 0 || inner.paints_only);
        let refused = !node.box_root
            || !runs
            || !only_paints
            || node.absent
            || node.moved
            || node.skipped.is_some()
            || node.exclusion.is_some()
            || own.excluded.is_some()
            || escaped
            || lifts
            || node.forced_host
            || node.under_forced
            || self.nodes[at..].iter().any(|inner| inner.vol.scroll != 0)
            || crate::background_images::still_loading() != node.loading
            || own.size + 1 > UNIT_MAX_ELEMENTS;
        (!refused).then_some(node.subtree)
    }

    /// Keeps the box root that is no unit or patch root, for the ticks that follow the frame.
    pub(crate) fn add_box_root(&mut self, unit: Unit) {
        if self.reference {
            return;
        }
        self.plan.box_ids.insert(unit.id);
        self.plan.box_roots.push(unit);
    }

    /// The unit or patch root `id`, which the frame keeps in its own list, is a box root too.
    pub(crate) fn note_box_root(&mut self, id: u64) {
        if self.reference {
            return;
        }
        self.plan.box_ids.insert(id);
    }

    /// Whether plain boxes are made box roots, for a build to ask whether an element is a candidate.
    pub(crate) fn makes_box_roots(&self) -> bool {
        self.makes_box_roots && self.open && self.planning && !self.layout_only
    }

    /// Whether the last frame built whole has the element `id` as a box root.
    pub(crate) fn is_box_root(&self, id: u64) -> bool {
        self.plan.box_ids.contains(&id)
    }

    /// Tells the tree which roots a patch lays out again (the anchors and the box roots), once the frame built whole is
    /// over: a batch whose changes lie in them asks for a patch (`RetainedTree::structure_attributed`).
    pub(crate) fn publish_anchors(&self, tree: &crate::retained_tree::RetainedTree) {
        if self.reference || self.layout_only || !self.plan.recorded {
            return;
        }
        tree.set_anchors(self.plan.anchor_ids.union(&self.plan.box_ids).copied().collect(), self.plan.revision);
    }

    /// An anchor was patched: what the recordings of its content hold is of the layout before, so
    /// no element of it is skipped by the next frame built whole, which builds and records it all.
    /// `rewritten` says gpui rewrote the recording of the anchor itself, which is then patched again. A box root keeps its
    /// own record then: it is what makes the box a root again in the frame built whole after the patch (the record
    /// qualifies a box, `Retain::may_be_box_root`), and gpui holds the recording that record describes.
    pub(crate) fn anchor_repainted(&mut self, tree: &crate::retained_tree::RetainedTree, id: u64, rewritten: bool) {
        self.plan.repainted.insert(id);
        if !rewritten {
            self.plan.unrecorded.insert(id);
        }
        let mut above = tree.elements.get(&id).and_then(|element| element.parent);
        while let Some(up) = above {
            if self.plan.anchor_ids.contains(&up) {
                self.plan.enclosing_forgotten.insert(up);
            }
            above = tree.elements.get(&up).and_then(|element| element.parent);
        }
        let keeps_own_record = rewritten && self.plan.box_ids.contains(&id);
        let mut pending = vec![id];
        while let Some(next) = pending.pop() {
            if !(keeps_own_record && next == id) {
                self.records.remove(&next);
            }
            self.patch_root_scans.remove(&next);
            if let Some(element) = tree.elements.get(&next) {
                pending.extend(crate::layout::generated::layout_children(tree, element).iter().copied());
            }
        }
    }

    /// The innermost root of the last frame built whole that a patch lays out again (an anchor or a box root) that
    /// holds `id`, walking up.
    fn relayout_holding(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> Option<u64> {
        let mut at = Some(id);
        while let Some(up) = at {
            if self.plan.anchor_ids.contains(&up) || self.plan.box_ids.contains(&up) {
                return Some(up);
            }
            at = tree.elements.get(&up).and_then(|element| element.parent);
        }
        None
    }

    /// Whether the anchor `holder` holds the edit of `id` for want of a box root that a frame built whole would make: a box between
    /// them that is a candidate and no root yet. The anchor's patch builds all of it and leaves no record of what is in it, so
    /// the edits after it would be its patches again; the frame built whole builds the box (and only it) and makes the root.
    fn is_anchor_beside_candidate(&self, tree: &crate::retained_tree::RetainedTree, id: u64, holder: u64) -> bool {
        if !self.plan.anchor_ids.contains(&holder) || self.plan.box_ids.contains(&holder) {
            return false;
        }
        let mut at = Some(id);
        while let Some(up) = at.filter(|up| *up != holder) {
            if self.box_candidates.contains(&up) {
                return true;
            }
            at = tree.elements.get(&up).and_then(|element| element.parent);
        }
        false
    }

    /// Keeps the node `at`, a box root candidate, as one its `div` scroller moves where it holds it, for `Self::is_in_moved_box_root`.
    fn note_box_moved(&mut self, at: usize) {
        let node = &self.nodes[at];
        // As `add_scroll_root`: a pass that rebuilds a frame to compare it, or only lays out, leaves the plan as the frame made it.
        if node.box_root && node.holds() && !(self.reference || self.layout_only || self.deferred) {
            self.plan.moved_box_ids.insert(node.id);
        }
    }

    /// Whether a box root of the last frame built whole that its scroller moves (`Plan::moved_box_ids`) is above `id` in the tree: gpui
    /// keeps no recording for a root inside a recording that is moved.
    pub(crate) fn is_in_moved_box_root(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        let mut at = tree.elements.get(&id).and_then(|element| element.parent);
        while let Some(up) = at {
            if self.plan.box_ids.contains(&up) && self.plan.moved_box_ids.contains(&up) {
                return true;
            }
            at = tree.elements.get(&up).and_then(|element| element.parent);
        }
        false
    }

    /// Whether an element of `roots` is above `id` in the tree.
    fn nested_in(&self, tree: &crate::retained_tree::RetainedTree, id: u64, roots: &FxHashSet<u64>) -> bool {
        let mut at = tree.elements.get(&id).and_then(|element| element.parent);
        while let Some(up) = at {
            if roots.contains(&up) {
                return true;
            }
            at = tree.elements.get(&up).and_then(|element| element.parent);
        }
        false
    }

    /// Whether `id`, which the root `holder` holds (`holder` is `id` for a root that is patched itself), is in what a patch
    /// of a root laid out again since the frame built whole: gpui forgot the recordings nested in such a root, so one
    /// of them is patched again only after a frame built whole. The repainted root itself is patched again when gpui
    /// rewrote its recording. Walks above `holder` too: a box root in an anchor that was patched is nested in it.
    fn nested_in_repainted(&self, tree: &crate::retained_tree::RetainedTree, holder: u64, id: u64) -> bool {
        let mut at = Some(holder);
        while let Some(up) = at {
            if self.plan.repainted.contains(&up) && (up != id || self.plan.unrecorded.contains(&up)) {
                return true;
            }
            at = tree.elements.get(&up).and_then(|element| element.parent);
        }
        false
    }

    /// Whether the patch that `preview` plans lays the root `id` out again: it holds an element a commit changed
    /// beyond a restyle by paint, which is the innermost relayout root of it. A unit or a patch root that is a box
    /// root too is also one a hover or a running animation repaints, which is no layout.
    pub(crate) fn is_relaid(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        tree.pending_structure_in_frame().into_iter().any(|changed| self.relayout_holding(tree, changed) == Some(id))
    }

    /// Whether frames are recorded to be patched: the retention is planning.
    pub(crate) fn plans(&self) -> bool {
        self.planning
    }

    /// Makes the patch roots ready for a patch to repaint, or not (patching is off).
    pub(crate) fn set_patch_roots(&mut self, on: bool) {
        self.makes_patch_roots = on;
        self.makes_anchors = on && std::env::var_os("GPUIX_ANCHORS_OFF").is_none();
        self.makes_box_roots = on && std::env::var_os("GPUIX_BOX_ROOTS_OFF").is_none();
    }

    /// Whether the recording of the root `id` is made under a fixed text colour (`ignoring_text_color`): nothing in it read the
    /// colour around it when it was built.
    pub(crate) fn records_under_fixed_text_colour(&self, id: u64) -> bool {
        self.records.get(&id).is_some_and(|record| !record.reads_colors && !record.lifts)
    }

    /// Whether the last frame built whole has the element `id` as a root that a patch repaints.
    pub(crate) fn is_patch_root(&self, id: u64) -> bool {
        self.plan.patch_root_ids.contains(&id)
    }

    /// Whether the patch root `id`, which the frame skipped, is registered as one. gpui builds a root late when it cannot
    /// replay it, and the roots in it that nothing changed are skipped by that build; a frame built whole builds them inside
    /// the patch root and records none, so a patch of one would name a retained root that the frame built whole after it (the
    /// verifier's reference, or the next frame) does not make. Such a root, with a registered patch root above it, is none.
    /// Only a late build skips inside a patch root, so the walk up is for those.
    pub(crate) fn registers_skipped_patch_root(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        if !self.deferred {
            return true;
        }
        let mut up = tree.elements.get(&id).and_then(|element| element.parent);
        while let Some(above) = up {
            if self.plan.patch_root_ids.contains(&above) {
                return false;
            }
            up = tree.elements.get(&above).and_then(|element| element.parent);
        }
        true
    }

    /// Keeps the root that a patch repaints, for the ticks that follow the frame.
    pub(crate) fn add_patch_root(&mut self, unit: Unit) {
        if self.reference {
            return;
        }
        self.plan.patch_root_ids.insert(unit.id);
        self.plan.patch_roots.push(unit);
    }

    /// The patches that were drawn for the elements `ids` restyled by paint: the roots that hold
    /// them are built again by the next frame built whole.
    pub(crate) fn hover_repainted(&mut self, ids: Vec<u64>) {
        self.hover_patched.extend(ids);
    }

    /// The units of the last frame built whole, in the order it built them.
    #[cfg(test)]
    pub(crate) fn units(&self) -> &[Unit] {
        &self.plan.units
    }

    /// Notes that what runs on the element being built only changes what it paints (or does not):
    /// the element is the root of a unit in a later frame only if it does.
    pub(crate) fn paints_only(&mut self, paints_only: bool) {
        if let Some(node) = self.top() {
            node.paints_only = paints_only;
        }
    }

    /// What runs on the element being built, a part of a table with collapsed borders, changes the colour of a border: it
    /// only paints, but the table paints the border, and a patch of the part does not repaint it. The part is no unit and no
    /// patch root for it, and the table is the unit of what runs in it while this does (`unit_facts`).
    pub(crate) fn borders_run(&mut self) {
        if let Some(node) = self.top() {
            node.borders_run = true;
        }
    }

    /// The element being built is a part of a table with collapsed borders whose text colour runs, and whose borders and those of
    /// the parts below it do not follow it as the records say: a part built after it may, see `borders_follow_colour_run`.
    pub(crate) fn watch_borders_follow_colour_run(&mut self) {
        if let Some(node) = self.top() {
            node.watches_borders = true;
        }
    }

    /// The part being built has borders that follow the text colour and had none: every part open above it whose text colour runs
    /// (`watch_borders_follow_colour_run`) is one that a table paints the borders of, as `borders_run` says.
    pub(crate) fn borders_follow_colour_run(&mut self) {
        for at in 0..self.stack.len() {
            let node = &mut self.nodes[self.stack[at] as usize];
            if node.watches_borders {
                node.borders_run = true;
                node.paints_only = false;
                node.watches_borders = false;
            }
        }
    }

    /// The element being built is a table with collapsed borders, or holds an anonymous table with them (no element is that
    /// table: the element around its parts is). A unit that is that element builds the parts again with it, since it is the
    /// table that paints their borders.
    pub(crate) fn collapsed_table(&mut self) {
        if let Some(node) = self.top() {
            node.collapsed_table = true;
        }
    }

    /// Whether a tick that finds `sources` can be drawn by building again the units that hold what
    /// changed, and which they are (by element id, in the order the last frame built them). It
    /// can when, since the last frame that was built whole, nothing but time changed (the animations
    /// that run, a motion that ended, an element not yet built), every element it changed is in a
    /// unit or is dormant, the tree is the one that frame was built from, and that frame built
    /// nothing that follows the clock outside the units. Changes nothing: a tick that is not drawn
    /// this way is drawn whole, and finds the same changes.
    ///
    /// `scroll_animating` says whether a scroll animation has frames to run, or a scrollbar has
    /// (it fades or thickens) or is not as the clock has it (its hold ended),
    /// and `gliding` whether a `layout` box has a glide or events that a frame has to carry on.
    /// `sources` is what the tick would be built from, with the peeks of the sources that are taken
    /// when read (`Measurements::peek_changed`, `links::peek_changed`, `take_commanded`'s peek).
    pub(crate) fn preview(&self, sources: &Sources, scroll_animating: bool, gliding: bool) -> Result<Vec<u64>, Unpatchable> {
        if !self.planning || !self.plan.recorded || !self.seen.known {
            return Err(Unpatchable::NoFrame);
        }
        if self.plan.layout_since {
            return Err(Unpatchable::LayoutPass);
        }
        if self.plan.unsteady {
            return Err(Unpatchable::Unsteady);
        }
        if scroll_animating {
            return Err(Unpatchable::ScrollAnimation);
        }
        if gliding {
            return Err(Unpatchable::Gliding);
        }
        // What was restyled by paint since the frame built whole is not an edit: the roots that hold it
        // are built again. Anything else the tree changed since is.
        if sources.tree.patch_barrier() > self.plan.revision {
            return Err(Unpatchable::Edited);
        }
        let found = self.compute_deltas(sources, true);
        if found.all {
            return Err(Unpatchable::Everything);
        }
        if !found.sourced.is_empty() || !sources.measured.is_empty() || !sources.links.is_empty() || !sources.commanded.is_empty() || !sources.relevance.is_empty() {
            // The boxes a layout animation moves are measured, which is a source of its own in the
            // ticks they land in: the tick is whole because of the animation.
            let lays_out = found
                .running
                .iter()
                .chain(&found.dynamic)
                .filter(|id| !self.asleep_in(&found, **id))
                .any(|id| self.records.get(id).is_some_and(|record| record.refusal == Some(Refusal::LayoutAnimation)));
            return Err(if lays_out { Unpatchable::Refused(Refusal::LayoutAnimation) } else { Unpatchable::Sourced });
        }
        let mut touched = FxHashSet::default();
        for &id in found.running.iter().chain(&found.dynamic).chain(&self.unbuilt) {
            if self.asleep_in(&found, id) || self.between_changes(sources, id) {
                continue;
            }
            // Motion runs on an element that has no box (`display: none`), which no build reaches and no
            // frame paints: a tick has nothing of it to draw.
            if sources.tree.elements.get(&id).is_some_and(|element| crate::layout::box_generation::is_hidden(sources.tree, element)) {
                continue;
            }
            // A patch root holds the transitions that a hover or a commit started inside it (`land_patch`).
            let unit = self.root_holding(sources.tree, id);
            match unit {
                Some(unit) => {
                    touched.insert(unit);
                }
                None => {
                    return Err(match self.records.get(&id).and_then(|record| record.refusal) {
                        Some(refusal) => Unpatchable::Refused(refusal),
                        None => Unpatchable::Outside(id),
                    });
                }
            }
        }
        // The root that holds an element a hover or a commit restyled by paint, or the unit it is in.
        // The innermost anchor or box root that holds what a commit changed beyond a restyle by paint: it is laid out
        // again, and builds everything in it, so what else changed in it needs no root of its own.
        let mut relaid = FxHashSet::default();
        for id in sources.tree.pending_structure_in_frame() {
            let holder = self.relayout_holding(sources.tree, id).ok_or(Unpatchable::Structure(id))?;
            if self.is_anchor_beside_candidate(sources.tree, id, holder) {
                return Err(Unpatchable::Structure(id));
            }
            relaid.insert(holder);
        }
        let covered = |id: u64| !relaid.is_empty() && self.relayout_holding(sources.tree, id).is_some_and(|holder| relaid.contains(&holder));
        for &id in &sources.hover_paint {
            if !covered(id) {
                match self.root_holding(sources.tree, id) {
                    Some(root) => {
                        touched.insert(root);
                    }
                    // The hover follows a scroll late, so the element it leaves is often a row the scroll took out of the frame.
                    None if self.in_row_out_of_frame(sources.tree, id) => {}
                    None => return Err(Unpatchable::Hover(id)),
                }
            }
        }
        for id in sources.tree.pending_restyles_in_frame() {
            if covered(id) {
                continue;
            }
            match self.root_holding(sources.tree, id) {
                Some(root) => {
                    touched.insert(root);
                }
                None if self.in_row_out_of_frame(sources.tree, id) => {}
                None => return Err(Unpatchable::Commit(id)),
            }
        }
        // Each list is in the order the frame built it, and a patch asks for few of its roots: look each one up and put them in
        // that order, rather than walk a list that has a root for every row.
        let in_plan_order = |ids: &FxHashSet<u64>, lists: &[&UnitList]| -> Vec<u64> {
            let mut found: Vec<(usize, usize, u64)> = Vec::new();
            for &id in ids {
                for (list, units) in lists.iter().enumerate() {
                    if let Some(at) = units.position(id) {
                        found.push((list, at, id));
                    }
                }
            }
            found.sort_unstable();
            found.into_iter().map(|(.., id)| id).collect()
        };
        let mut units: Vec<u64> = in_plan_order(&touched, &[&self.plan.units, &self.plan.patch_roots])
            .into_iter()
            .filter(|id| !covered(*id))
            .collect();
        // The roots are built, and the events of what runs in them emitted, in the order a frame built whole emits them (see
        // `emission_order`): the plan has a row that a translate built again after the rows that were not, and the rows of a list that
        // comes before an element outside it before that element.
        if units.len() > 1 {
            units.sort_by_cached_key(|id| emission_order(sources.tree, *id));
        }
        // A root laid out again builds everything in it: one nested in another that is relaid has nothing to patch of its own, and
        // gpui declines a patch of both (the outer splices what the inner was).
        let outermost: FxHashSet<u64> = relaid.iter().copied().filter(|id| !self.nested_in(sources.tree, *id, &relaid)).collect();
        let anchors = in_plan_order(&outermost, &[&self.plan.anchors, &self.plan.box_roots, &self.plan.units, &self.plan.patch_roots]);
        if let Some(&id) = anchors.iter().find(|id| self.plan.enclosing_forgotten.contains(id)) {
            return Err(Unpatchable::AnchorStale(id));
        }
        if !self.plan.repainted.is_empty() {
            // What is nested in a root that a patch spliced was forgotten by gpui, and is neither replayed nor
            // patched until a frame built whole records it. The root itself is patched again when gpui rewrote its
            // recording.
            let stale = |id: u64| self.relayout_holding(sources.tree, id).is_some_and(|holder| self.nested_in_repainted(sources.tree, holder, id));
            if let Some(&id) = units.iter().chain(&anchors).find(|id| stale(**id)) {
                return Err(Unpatchable::AnchorStale(id));
            }
        }
        if units.is_empty() && anchors.is_empty() && (found.stale || !found.entered.is_empty()) {
            return Err(Unpatchable::Dormancy);
        }
        if let Some(&ended) = units
            .iter()
            .find(|id| self.plan.ids.contains(id) && !self.records.get(id).is_some_and(Record::is_unit_candidate))
        {
            return Err(Unpatchable::Ended(ended));
        }
        Ok(units.into_iter().chain(anchors).collect())
    }

    /// Whether `id` is in a row of a virtual list that the frame shown does not hold: a row that is not built has nothing to
    /// repaint, and when a scroll brings it in the list builds it from the tree as it is, restyle included. Not a row that the
    /// frame holds with no root a patch can repaint (one the list measured and did not paint).
    fn in_row_out_of_frame(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> bool {
        let mut at = id;
        while let Some(parent) = tree.elements.get(&at).and_then(|element| element.parent) {
            if tree.elements.get(&parent).is_some_and(|parent| parent.element_type == "virtual-list") {
                return !self.rows_seen.contains(&at);
            }
            at = parent;
        }
        false
    }

    /// The innermost unit or patch root of the last frame built whole that holds `id`, walking up.
    fn root_holding(&self, tree: &crate::retained_tree::RetainedTree, id: u64) -> Option<u64> {
        let mut at = Some(id);
        while let Some(up) = at {
            if self.plan.patch_root_ids.contains(&up) || self.plan.ids.contains(&up) {
                return Some(up);
            }
            at = tree.elements.get(&up).and_then(|element| element.parent);
        }
        None
    }

    /// Records the state the build of the custom element `id` saw, for an element the registry did
    /// not hold when the frame began: the frame after compares its state with this and not with
    /// nothing, which would read as a change.
    pub(crate) fn custom_built(&mut self, id: u64, state: Option<u64>) {
        self.seen.customs.entry(id).or_insert(state);
    }

    /// Enters the element about to be built, or decides to skip it: when the frame found nothing
    /// that its last build read different, and gpui can be handed the subtree to keep. A skipped
    /// element is left entered and exited, and the caller builds a retained element instead.
    pub(crate) fn enter(&mut self, entry: Entry) -> Option<Skip> {
        if !self.enabled {
            return None;
        }
        if !self.open {
            return None;
        }
        let parent = self.stack.last().copied().unwrap_or(NO_PARENT);
        let enter = match entry.prekeyed {
            Some(prekeyed) => prekeyed.0,
            None => {
                let mut shape = Fingerprint::new();
                shape.word(entry.id);
                shape.word(self.nodes.get(parent as usize).map_or(self.row_parent_shape, |parent| parent.key.shape));
                shape.word(entry.container.map_or(0, |size| size | 1));
                shape.word(entry.contents_overlay.map_or(0, |key| key | 1));
                shape.bits(&[
                    entry.stacking_root,
                    entry.stacking_item,
                    entry.placed_by_parent,
                    entry.atomic_root,
                    entry.anchor_scope,
                    entry.text_box_trim.start,
                    entry.text_box_trim.end,
                ]);
                Key {
                    revision: entry.revision,
                    inherited: inherited_fingerprint(entry.inherited),
                    colors: colors_fingerprint(entry.inherited),
                    custom: custom_fingerprint(entry.inherited),
                    shape: shape.finish(),
                }
            }
        };
        let moved = self.nodes.get(parent as usize).is_some_and(|parent| {
            parent.moved || self.deltas.scrolled.contains(&parent.id)
        });
        let exclusion = if entry.anchor_scope {
            self.unless_lifted(Exclusion::Anchored)
        } else if entry.inherited.highlight.is_some() {
            self.unless_lifted(Exclusion::Highlight)
        } else {
            None
        };
        let mut node = Node {
            id: entry.id,
            parent,
            end: 0,
            key: enter,
            enter,
            vol: Vol::default(),
            exclusion,
            #[cfg(feature = "test-support")]
            own_exclusions: declared::Reasons::default(),
            lift_z: None,
            forms_context: false,
            lift_run: false,
            positioned: false,
            absolute: false,
            moved,
            scroller: entry.scroller,
            fit: entry.scroller.and_then(|scroller| scroller.fits(entry.id)),
            costly: false,
            patch_root: entry.patch_root,
            hover_candidate: false,
            hover_root: false,
            clips: false,
            anchor: false,
            box_root: false,
            box_candidate: false,
            digest: 0,
            absent: false,
            absent_children: Vec::new(),
            subtree: crate::layout::cull::Subtree::empty(),
            effects_start: crate::tape::build_effects_len(),
            effects_end: 0,
            skipped: None,
            paints_only: false,
            borders_run: false,
            watches_borders: false,
            collapsed_table: false,
            paints_for_parent: false,
            wrapped: None,
            forced_host: false,
            watches_relevance: false,
            under_forced: self.nodes.get(parent as usize).map_or(self.deferred_forced, |parent| parent.forced_host || parent.under_forced),
            loading: crate::background_images::still_loading(),
            colors_frame: None,
            reads_colors: false,
            custom_reads_at: 0,
            reads_custom: false,
            records: self.planning
                && self.gate.samples(entry.id)
                && self.lifted == 0
                && self.unit.is_none()
                && self.patch_root_unit.is_none()
                && !self.deferred
                && !self.inside_relocatable
                && entry.plain
                && entry.boxed
                && entry.prekeyed.is_none(),
        };
        let at = self.nodes.len() as u32;
        node.box_candidate = entry.box_root && self.fits_box_root(&node);
        node.box_root = entry.box_root && self.may_be_box_root(&node);
        match self.skippable(&node, &entry) {
            Ok(record) => {
                node.key = record.key;
                node.vol = record.vol;
                node.lift_z = record.lift_z;
                node.forms_context = record.forms_context;
                node.lift_run = record.lift_run;
                node.costly = record.costly;
                node.reads_colors = record.reads_colors;
                node.reads_custom = record.reads_custom;
                node.subtree = record.subtree;
                node.end = at + 1;
                node.skipped = Some(Skipped { size: record.size, digest: record.digest });
                crate::perf_counters::elements_skipped(u64::from(record.size));
                if record.reads_colors {
                    entry.inherited.colors.note_read();
                }
                if record.reads_custom {
                    crate::css::custom_properties::reads::note();
                }
                let overscan = match record.wrapped {
                    // A scroller laid out empty is no scroller (`Scroller::of`), so the pass that
                    // wrapped the element may have recorded it to stay where it is; skipped as
                    // relocatable, gpui refuses its layout record (`ReplayKey`).
                    Some(wrapped) if self.layout_only => wrapped,
                    _ => node
                        .scroller
                        .filter(|_| node.holds() && !record.blocks_move && !record.animated)
                        .map(|scroller| scroller.overscan),
                };
                let planned = overscan.is_some() && moved && record.seasoned;
                let skip = Skip {
                    token: record.token,
                    enter: EnterKey(enter),
                    lift_z: record.lift_z,
                    ignores_text_color: !record.reads_colors && !record.lifts,
                    subtree: record.subtree,
                    effects: record.effects.clone(),
                    overscan,
                    patch_root: record.patch_root,
                    box_root: record.box_root && node.box_root,
                    scroll_root: overscan.is_some() && node.scroller.is_some_and(|scroller| scroller.div),
                };
                self.nodes.push(node);
                self.below.push(Below::default());
                self.settle(at as usize);
                self.note_box_moved(at as usize);
                self.relocation.planned += u32::from(planned);
                if let Some(record) = self.records.get_mut(&entry.id) {
                    record.seasoned = true;
                }
                return Some(skip);
            }
            Err(kept) => self.debug_kept(kept, node.id),
        }
        node.colors_frame = Some(crate::color::reads::open());
        node.custom_reads_at = crate::css::custom_properties::reads::count();
        if node.box_root {
            self.box_open = Some(at);
        }
        self.stack.push(at);
        self.nodes.push(node);
        self.below.push(Below::default());
        None
    }

    /// Whether the element, which holds a patch root that a hover or a virtual row made (`own.hover_roots`), is the spine of it and not a root
    /// itself. A scroller records a box that fits to be moved (with overscan), and gpui records no root inside a recording that is moved
    /// ("a relocation does not nest"): the patch root would register no unit, and its hover would build the whole frame
    /// (`Hover.UnknownUnit`). The box is built and the roots in it are the roots the scroller moves, as for a box too big to move. Only for
    /// a box that paints no layer of its own ([`Node::layered`]): spine is a box the translate moves with its siblings, and a clip or a context
    /// would hold the translate (`NotRelocatable.nested`, `layered`), so such a box stays the root it is and the hover declines as before.
    fn spine_of_hover_roots(&self, node: &Node, own: &Below, blocks_move: bool) -> bool {
        own.hover_roots
            && !blocks_move
            && !own.animated
            && !node.runs_on()
            && !node.layered()
            && node.movable()
    }

    /// Whether a move of the element by its scroller is not a reason to build it: it is recorded
    /// to be moved, and frames are not resting from planning on it.
    fn relocates(&self, node: &Node, record: Option<&Record>) -> bool {
        !self.relocation.resting
            && record.is_some_and(|record| !record.blocks_move)
            && node.holds()
    }

    /// The record of the last build of the element if the frame can leave it unbuilt, or the
    /// first reason it cannot.
    fn skippable(&self, node: &Node, entry: &Entry) -> Result<&Record, Kept> {
        if !self.planning || self.lifted != 0 {
            return Err(Kept::PlanningOff);
        }
        // A unit is built whole, so that a tick can build it again to what it is, not to what is
        // left of it.
        if self.unit.is_some() || self.patch_root_unit.is_some() {
            return Err(Kept::InUnit);
        }
        if self.deltas.all || self.document_flipped {
            return Err(Kept::Everything);
        }
        if self.records.get(&node.id).is_some_and(|record| record.selection != self.selection) {
            return Err(Kept::Everything);
        }
        if !entry.plain {
            return Err(Kept::NotPlain);
        }
        if !entry.boxed {
            return Err(Kept::NotBoxed);
        }
        if entry.prekeyed.is_some() {
            return Err(Kept::Prekeyed);
        }
        if node.exclusion.is_some() {
            return Err(Kept::Excluded);
        }
        // A root under a scroller is one gpui can move or one that is built: what is moved by a scroller is built unless it
        // can be (a patch root or a box root too big to be recorded to move is a root that stays, and is built in a frame
        // that moves it; any other box that big is the spine). What a subtree built late holds is built with it, since the
        // recording of a subtree in another cannot be put elsewhere on its own.
        if self.inside_relocatable
            || (node.too_big()
                && !self.records.get(&node.id).is_some_and(|record| record.patch_root || record.box_root))
            || (node.moved && !self.relocates(node, self.records.get(&node.id)))
            || self.records.get(&node.id).is_some_and(|record| record.spine_over_hover && node.movable())
        {
            return Err(Kept::Moved);
        }
        if self.deltas.spine.contains(&node.id) {
            return Err(Kept::Spine);
        }
        let record = self.records.get(&node.id).ok_or(Kept::NoRecord)?;
        if !record.eligible {
            return Err(Kept::Ineligible);
        }
        if !self.worth(record.size, record.costly) {
            return Err(Kept::TooSmall);
        }
        if record.enter.revision != node.enter.revision {
            return Err(Kept::Revision);
        }
        if record.enter.inherits_differently(&node.enter, record.reads_colors, record.reads_custom) {
            return Err(Kept::Inherited);
        }
        if record.enter.shape != node.enter.shape {
            return Err(Kept::Shape);
        }
        // The wrapper of a skipped root carries the lift of the record, and the build that replaces
        // a replay that cannot be used makes the element as it is lifted now.
        if record.lift_run != (entry.lift_run)() {
            return Err(Kept::LiftRun);
        }
        // A record made to be moved by a scroller is replayed as one that is not only after a build:
        // gpui keeps the overscan around what it recorded (and the handles that put it elsewhere), which
        // a build that is not asked to move it does not. A pass that only lays out follows the wrap.
        if !self.layout_only
            && record.wrapped.is_some_and(|overscan| overscan.is_some())
            && !(node.holds() && !record.blocks_move)
        {
            return Err(Kept::Unmoved);
        }
        if !self.layout_only && !self.gate.samples(node.id) {
            return Err(Kept::Gated);
        }
        Ok(record)
    }

    /// Leaves the element built last, and says whether gpui is to record what was built of it.
    pub(crate) fn exit(&mut self) -> Option<Recording> {
        self.exited_absent = false;
        if !self.open {
            return None;
        }
        // A skipped element was never pushed.
        let at = self.stack.pop().expect("exit without enter") as usize;
        if self.patch_root_unit == Some(at as u32) {
            self.patch_root_unit = None;
        }
        if self.box_open == Some(at as u32) {
            self.box_open = None;
        }
        let end = self.nodes.len() as u32;
        let node = &mut self.nodes[at];
        node.end = end;
        node.effects_end = crate::tape::build_effects_len();
        node.reads_colors = node.colors_frame.take().is_some_and(crate::color::reads::Frame::close);
        node.reads_custom = crate::css::custom_properties::reads::count() != node.custom_reads_at;
        self.exited_absent = node.absent;
        self.settle(at);
        let recording = self.to_record(at);
        self.nodes[at].wrapped = recording.as_ref().map(|recording| recording.overscan);
        self.note_box_moved(at);
        let id = self.nodes[at].id;
        if self.recording_as(at, self.nodes[at].box_candidate, true).is_some_and(|recording| recording.box_root) {
            self.box_candidates.insert(id);
        } else {
            self.box_candidates.remove(&id);
        }
        recording
    }

    /// Whether a frame that built the element `at` whole leaves it a root the frame after skips,
    /// if nothing changes, and so is to have gpui record it now: the frame after then finds the
    /// recording it asks for under the key it asks with, and does not build the element again to
    /// make one. It is when `skippable` would take the record this build leaves, given the same
    /// frame, and the element is not one that a frame builds again anyway (a motion runs in it:
    /// recording it every frame costs, and no frame replays it).
    fn to_record(&self, at: usize) -> Option<Recording> {
        self.recording_as(at, self.nodes[at].box_root, false)
    }

    /// [`Self::to_record`] for the box root that `box_root` says it is. With `candidate` it is what the frame would record if
    /// it could judge the box by a record of it (`Retain::box_candidates`), whether or not this frame records, and a scroller that moved it is no reason.
    fn recording_as(&self, at: usize, box_root: bool, candidate: bool) -> Option<Recording> {
        let node = &self.nodes[at];
        let own = &self.below[at];
        // A box root that a scroller moved is recorded where it is built, as `skippable` takes the record of one: the
        // frame after a patch of a row builds it (the record the patch kept is of the build before the edit), and it has
        // to be a recorded root again for the next edit of the row to be a patch.
        let blocks_move = node.blocks_move(own);
        // Any root that a scroller moved is recorded where it is built when `skippable` would move that recording, as
        // it moves the one a frame that moved nothing leaves: the frame after is a replay, not a build late in prepaint
        // to make the recording this one did not ask for. What is not asked to be moved (a box too big for a root, a root
        // that blocks a move, a stretch that does not plan on moves) is built and left unrecorded, since nothing would use it.
        let moves_with_scroller = !self.relocation.resting
            && !blocks_move
            && node.movable();
        let moved = node.moved
            && !moves_with_scroller
            && !(box_root && (candidate || self.relocates(node, self.records.get(&node.id))));
        // What runs in the element is a reason to build it again, and so to record nothing, but for the transitions that only
        // paint in a root that a patch repaints: the ticks of the run are patches of it (`Record::patch_root`).
        let running = own.dynamic || node.vol.dynamic != 0;
        let patch_root = node.is_patch_root(own);
        if !(node.records || candidate) || node.absent || moved || (running && !patch_root) {
            return None;
        }
        if crate::background_images::still_loading() != node.loading {
            return None;
        }
        let escaped = node.absolute || (!node.positioned && own.escapes);
        // A sticky box that is a child of a `div` scroller is recorded as a root of its own, though no frame skips it: where it is stuck is
        // decided by the prepaint of a build, so a scroll builds it where it is (`Window::set_scroll_patch_builder`) or moves it where the
        // box is clear of the clip. What holds it is no root, and neither is what is above it, which `own.excluded` keeps.
        let sticky_root = node.exclusion == Some(Exclusion::Sticky) && node.scroller.is_some_and(|scroller| scroller.div) && node.holds();
        if (node.exclusion.is_some() && !sticky_root) || own.excluded.is_some() || escaped {
            return None;
        }
        // A sticky box is recorded whatever its size: it is what makes the scroller's content a set of roots.
        if !sticky_root && !self.worth(own.size, node.costly) {
            return None;
        }
        let lifts = node.lifts(own);
        let box_root = node.is_box_root(box_root, own);
        // A box too big for its scroller to move is a root that stays only as a patch root or a box root, which a hover or an edit repaints or
        // lays out in place; any other is the spine of the roots it holds, and recording it would nest them (gpui cannot move a root in another).
        if !(patch_root || box_root) && node.too_big() {
            return None;
        }
        if self.spine_of_hover_roots(node, own, blocks_move) {
            return None;
        }
        let animated = own.animated || node.runs_on();
        let overscan = node
            .scroller
            .filter(|_| !blocks_move && !animated && node.movable())
            .map(|scroller| scroller.overscan);
        Some(Recording {
            // No frame replays a sticky root from a recording: the box stays where the containing block and the scrollport put it, which the
            // key of the root does not say.
            token: if sticky_root { self.unit_key() } else { own.token },
            lift_z: node.lift_z,
            ignores_text_color: !node.reads_colors && !lifts,
            subtree: node.subtree,
            overscan,
            patch_root,
            box_root,
        })
    }

    /// Adds the node `at` to what it is below, now that it and everything below it is built. A
    /// skipped node is settled when it is entered, since it is never left.
    fn settle(&mut self, at: usize) {
        let node = &self.nodes[at];
        let mut own = self.below[at];
        if node.skipped.is_none() {
            let before = self.records.get(&node.id);
            own.changed = match before {
                None => Some(Cause::New),
                Some(before) if before.key.revision != node.key.revision => Some(Cause::Edited),
                Some(before) if before.key.inherits_differently(&node.key, before.reads_colors, before.reads_custom) => Some(Cause::Inherited),
                Some(before) if before.key.shape != node.key.shape => Some(Cause::Shape),
                Some(before) => node.vol.cause_against(&before.vol),
            };
            own.scrolled = before.is_some_and(|before| before.vol.scroll != node.vol.scroll);
        }
        let escaped = node.absolute || (!node.positioned && own.escapes);
        let (escapes, epoch, token, holes, watches) = match (&node.skipped, self.records.get(&node.id)) {
            // Its children were never entered, so `own.lifts` is empty: what they lift is what its
            // last build folded, which is `Record::lifts`, and the same goes for the watch.
            (Some(_), Some(record)) => {
                own.lifted_roots = record.lifted_roots;
                own.animated = record.animated;
                (record.lifts, record.epoch, record.token, record.holes, record.watches)
            }
            (Some(_), None) => unreachable!("an element is skipped by the record of its last build"),
            (None, before) => {
                let escapes = node.lift_z.is_some() || node.lifts_out(&own);
                let epoch = match (before, self.deferred) {
                    (Some(before), true) => before.epoch,
                    (Some(before), false) => before.epoch + 1,
                    // Not 1: gpui keeps the recording of an element whose record was dropped (retention
                    // turned off and on, `forget_unbuilt_dynamic`) until a frame passes it by, and a
                    // build that took the old key would be replayed from it. The serial is more than
                    // any epoch the element reached, since a build takes a frame.
                    (None, _) => self.plan.serial + self.row_builds,
                };
                let mut token = Fingerprint::new();
                token.word(node.enter.revision);
                token.word(node.enter.inherited);
                // A subtree that reads no colour it inherits is the same build under another one.
                if node.reads_colors {
                    token.word(node.enter.colors);
                }
                if node.reads_custom {
                    token.word(node.enter.custom);
                }
                token.word(node.enter.shape);
                token.word(epoch);
                // A hole is not asked for alone: the recording around it is of the build that
                // made it, so it is not the one for another build of the hole.
                token.word(own.holes);
                (escapes, epoch, token.finish(), own.holes, node.watches_relevance || own.watched)
            }
        };
        own.epoch = epoch;
        own.token = token;
        own.holes = holes;
        let digest = match &node.skipped {
            Some(skipped) => skipped.digest,
            None => {
                let mut fp = Fingerprint::new();
                fp.word(node.digest);
                fp.word(own.digest);
                fp.finish()
            }
        };
        let size = match &node.skipped {
            Some(skipped) => skipped.size,
            None => own.size + 1,
        };
        own.digest = digest;
        own.size = size;
        self.below[at] = own;
        let hover_root = match (&node.skipped, self.records.get(&node.id)) {
            (Some(_), Some(record)) => record.hover_root,
            _ => node.hover_candidate && self.recording_as(at, node.box_root, false).is_some_and(|recording| recording.patch_root),
        };
        self.nodes[at].hover_root = hover_root;
        let node = &self.nodes[at];
        if node.parent == NO_PARENT {
            return;
        }
        // A lifted element that is a root of its own is handed over as a hole, and one that is not as a plain box.
        let lifted_root = node.lift_z.is_some() && (node.skipped.is_some() || self.recording_as(at, node.box_root, false).is_some());
        let parent = &mut self.below[node.parent as usize];
        parent.lifted_roots |= lifted_root || (!node.forms_context && own.lifted_roots);
        parent.changed_below |= own.changed.is_some() || own.changed_below;
        parent.lifts |= escapes;
        parent.hover_roots |= hover_root || (own.hover_roots && !node.layered());
        parent.watched |= watches;
        if node.lift_z.is_some() {
            parent.holes = parent.holes.rotate_left(7) ^ token;
        } else if !node.forms_context {
            parent.holes = parent.holes.rotate_left(7) ^ holes;
        }
        parent.escapes |= escaped;
        parent.size += size;
        parent.animated |= own.animated || node.runs_on();
        parent.dynamic |= own.dynamic || (node.skipped.is_none() && node.vol.dynamic != 0);
        parent.busy |= own.busy || (node.skipped.is_none() && node.vol.dynamic != 0 && !node.runs_a_paint_transition());
        if parent.excluded.is_none() {
            parent.excluded = node.exclusion.or(own.excluded);
        }
        if !node.absent {
            parent.digest = parent.digest.rotate_left(5).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ digest;
        }
    }

    /// The element being built is a `display: none` host. A parent that built it anyway, because
    /// it still counted a box for it, has the same digest as one that left it out: the frame a
    /// `display` transition ends in is built with it, the next frame without.
    pub(crate) fn absent(&mut self) {
        if let Some(node) = self.top() {
            node.absent = true;
        }
    }

    /// Whether the element left last came back absent, once: the parent says where it put it.
    pub(crate) fn take_exited_absent(&mut self) -> bool {
        std::mem::take(&mut self.exited_absent)
    }

    /// The element being built put a child that came back absent at `index` among its content.
    pub(crate) fn absent_child(&mut self, index: usize) {
        if let Some(node) = self.top() {
            node.absent_children.push(index);
        }
    }

    /// Where the children of the element being built that came back absent are.
    pub(crate) fn absent_children(&mut self) -> Vec<usize> {
        self.top().map(|node| std::mem::take(&mut node.absent_children)).unwrap_or_default()
    }

    fn top(&mut self) -> Option<&mut Node> {
        let at = *self.stack.last()?;
        Some(&mut self.nodes[at as usize])
    }

    /// The first reason wins: it is the one the element is counted under.
    pub(crate) fn exclude(&mut self, reason: Exclusion) {
        #[cfg(feature = "test-support")]
        if let Some(node) = self.top() {
            node.own_exclusions.insert(reason);
        }
        let Some(reason) = self.unless_lifted(reason) else { return };
        if let Some(node) = self.top() {
            node.exclusion.get_or_insert(reason);
        }
    }

    /// The table `table` built a part with other borders than the ones it resolved with (`collapsed_build::settle`), and a
    /// pass is asked for: that pass resolves its edges again, so the table is built in it.
    pub(crate) fn borders_unsettled(&mut self, table: u64) {
        self.unsettled.insert(table);
    }

    /// The table being built gave the parts `ids` other border widths than the ones they were laid out with. A part the
    /// frame replays keeps those of the build that made it, so these are changed like any element the frame found different:
    /// they and the roots above them (up to the document root, as for any change) are built.
    pub(crate) fn borders_moved(&mut self, tree: &crate::retained_tree::RetainedTree, ids: &[u64]) {
        if !self.open {
            return;
        }
        if self.verifying() {
            // Nothing is replayed here, but an element whose key did not change has to hash as it did, and a cell that has
            // other widths does not: the table gave them, no edit of the cell did.
            for &id in ids {
                let mut at = Some(id);
                while let Some(id) = at {
                    if !self.widened.insert(id) {
                        break;
                    }
                    at = tree.elements.get(&id).and_then(|element| element.parent);
                }
            }
        }
        if !self.planning || self.unit.is_some() || self.patch_root_unit.is_some() {
            return;
        }
        for &id in ids {
            let mut at = Some(id);
            while let Some(id) = at {
                if !self.deltas.spine.insert(id) {
                    break;
                }
                let element = tree.elements.get(&id);
                if element.is_some_and(|element| !element.is_built_by_ancestor(tree)) {
                    self.unbuilt.insert(id);
                }
                at = element.and_then(|element| element.parent);
            }
        }
    }

    /// The element being built skips its content (`content-visibility`): nothing below it is built,
    /// and what the frames before recorded of what is below is of builds no frame replays. A
    /// subtree that shows again is built whole, and nothing of it keeps a frame busy while it is
    /// skipped: no running motion, no sleep, and no record but the layout of what a read forced
    /// (`Record::forced`): the pass that forces the content again skips it with that, as a browser
    /// keeps the layout of a locked subtree. A forced record of an element that changed meanwhile
    /// goes too, and so does one that changes while the element skips (`commit_deltas`). Returns
    /// the elements that were dormant, for whoever keeps their clocks. Does its work when the
    /// element begins to skip, and is cheap while it goes on.
    pub(crate) fn skip_content(&mut self, tree: &crate::retained_tree::RetainedTree, id: u64) -> Vec<u64> {
        if !self.skipping.insert(id) {
            return Vec::new();
        }
        let mut asleep = Vec::new();
        let mut pending: Vec<u64> =
            tree.elements.get(&id).map(|element| crate::layout::generated::layout_children(tree, element).into_owned()).unwrap_or_default();
        while let Some(below) = pending.pop() {
            if self.records.get(&below).is_some_and(|record| !record.forced || self.deltas.spine.contains(&below)) {
                self.records.remove(&below);
            }
            self.dynamic.remove(&below);
            self.patch_started.remove(&below);
            self.unbuilt.remove(&below);
            self.woken.remove(&below);
            if self.dormant.remove(&below).is_some() {
                self.moves.left.push(below);
                asleep.push(below);
            }
            if let Some(element) = tree.elements.get(&below) {
                pending.extend(crate::layout::generated::layout_children(tree, element).iter());
            }
        }
        asleep
    }

    /// The element being built is the host of content that a read of geometry forces: it is laid out
    /// for the read and skipped by the frames, which keep the layout of what was built in it.
    pub(crate) fn forced_host(&mut self) {
        if let Some(node) = self.top() {
            node.forced_host = true;
        }
    }

    /// The element being built carries the relevance watch, which asks whether it is near the viewport
    /// when it is prepainted: a replay that moves it does not run that, see [`Node::lifts_watched`].
    pub(crate) fn watches_relevance(&mut self) {
        if let Some(node) = self.top() {
            node.watches_relevance = true;
        }
    }

    /// Whether what the element about to be entered holds is built as the content of a forced host.
    pub(crate) fn in_forced_content(&self) -> bool {
        match self.stack.last() {
            Some(&at) => {
                let node = &self.nodes[at as usize];
                node.forced_host || node.under_forced
            }
            None => self.deferred_forced,
        }
    }

    /// The element being built shows its content.
    pub(crate) fn show_content(&mut self, id: u64) {
        if !self.skipping.is_empty() {
            self.skipping.remove(&id);
        }
    }

    /// The element being built is painted in part by an element outside it, so it is no unit: a patch repaints the unit alone.
    pub(crate) fn paints_for_parent(&mut self) {
        if let Some(node) = self.top() {
            node.paints_for_parent = true;
        }
    }

    /// Whether the element is a containing block (anything but `position: static`) and whether it
    /// is absolutely positioned. The nodes of an absolute box are rewritten by gpui's layout
    /// against its containing block after they are requested, so a subtree can be kept only if
    /// the containing block of every absolute box in it is in it too (gpui checks the same).
    pub(crate) fn containing_block(&mut self, positioned: bool, absolute: bool) {
        if let Some(node) = self.top() {
            node.positioned = positioned;
            node.absolute = absolute;
        }
    }

    /// What of the shape of the element's build the retained tree does not say.
    pub(crate) fn shape(&mut self, word: u64) {
        if let Some(node) = self.top() {
            let mut fp = Fingerprint::new();
            fp.word(node.key.shape);
            fp.word(word);
            node.key.shape = fp.finish();
        }
    }

    pub(crate) fn pointer(&mut self, states: crate::events::state_styles::PointerStates) {
        if let Some(node) = self.top() {
            node.vol.pointer |= pointer_bits(states);
        }
    }

    /// The states of the inline boxes of a paragraph the element holds, see [`mix_pointer`].
    pub(crate) fn inline_pointer(&mut self, mixed: u64) {
        if let Some(node) = self.top() {
            node.vol.inline_pointer = node.vol.inline_pointer.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ mixed;
        }
    }

    pub(crate) fn focus(&mut self, focus: &crate::focus::FocusStyles, id: u64, has_handle: bool) {
        if let Some(node) = self.top() {
            node.vol.focus |= focus_bits(focus, id, has_handle);
        }
    }

    /// `<html>` was built, and the document scrolls or does not. A frame that finds it changed (not the first) builds every root.
    pub(crate) fn note_document_scroller(&mut self, scrolls: bool) {
        self.document_flipped = self.document_scrolls.is_some_and(|before| before != scrolls);
        self.document_scrolls = Some(scrolls);
    }

    pub(crate) fn scroll(&mut self, offset: gpui::Point<gpui::Pixels>) {
        if let Some(node) = self.top() {
            let mut fp = Fingerprint::new();
            fp.f32(f32::from(offset.x));
            fp.f32(f32::from(offset.y));
            node.vol.scroll = fp.finish() | 1;
        }
    }

    pub(crate) fn measurement(&mut self, measurement: Option<&crate::motion::measure::Measurement>) {
        let Some(measurement) = measurement else { return };
        if let Some(node) = self.top() {
            let mut fp = Fingerprint::new();
            measurement.fingerprint(&mut fp);
            node.vol.measurement = fp.finish() | 1;
        }
    }

    pub(crate) fn dynamic(&mut self, kind: Dynamic) {
        if let Some(node) = self.top() {
            node.vol.dynamic |= kind as u8;
        }
    }

    /// The element paints what follows the clock and nothing else of it does (`Dynamic::Blink`). It
    /// is a unit then, unless something else runs on it that changes more than its paint.
    pub(crate) fn blinks(&mut self) {
        if let Some(node) = self.top() {
            if node.vol.dynamic & Dynamic::OWN == 0 {
                node.paints_only = true;
            }
            node.vol.dynamic |= Dynamic::Blink as u8;
        }
    }

    /// `Dynamic` kinds as bits. A spliced child notes what runs on the `display: contents` element
    /// it came out of: that element is never built, so it cannot say so itself, and its child's
    /// record is what puts the way up to it on the spine while it runs.
    ///
    /// `id` is the element the bits are noted on, for a build that records nothing, which has no node to note
    /// them on (`take_unrecorded_dynamic`). Only an element that has something to say is noted: bits, or an entry
    /// to clear.
    pub(crate) fn dynamic_bits(&mut self, id: u64, bits: u8) {
        if let Some(unrecorded) = self.unrecorded_dynamic.as_mut() {
            if bits != 0 || self.dynamic.contains_key(&id) {
                *unrecorded.entry(id).or_default() |= bits;
            }
            return;
        }
        if bits == 0 {
            return;
        }
        if let Some(node) = self.top() {
            node.vol.dynamic |= bits;
        }
    }

    /// Whether the element just built is costly (see [`costly`]), asked only of a root too small to be
    /// worth one for its size: the answer reads the element's children, which every element of a
    /// large page would pay for.
    pub(crate) fn costly(&mut self, costly: impl FnOnce() -> bool) {
        let Some(at) = self.stack.last().map(|at| *at as usize) else {
            return;
        };
        if !self.worth(self.below[at].size + 1, false) {
            self.nodes[at].costly = costly();
        }
    }

    /// The element holds text of its own, which a selection paints over.
    pub(crate) fn text(&mut self) {
        let selection = self.selection;
        if let Some(node) = self.top() {
            node.vol.selection = selection;
        }
    }

    /// The `z-index` the element is lifted into the stacking context around it with, if it is,
    /// and whether it is one.
    pub(crate) fn stacking(&mut self, decide: impl FnOnce() -> (Option<i32>, bool)) {
        if self.recording() {
            let (lift_z, forms_context) = decide();
            if let Some(node) = self.top() {
                node.lift_z = lift_z;
                node.forms_context = forms_context;
            }
        }
    }

    /// Whether the element clips what is in it: `overflow` other than `visible` on an axis, which gpui paints under a content mask of its own.
    pub(crate) fn clips(&mut self, clips: bool) {
        if let Some(node) = self.top() {
            node.clips = clips;
        }
    }

    /// Whether an animation of the element's opacity or transform is current in this build.
    pub(crate) fn lift_run(&mut self, runs: bool) {
        if let Some(node) = self.top() {
            node.lift_run = runs;
        }
    }

    /// What the element's parent needs to know of how far it draws.
    pub(crate) fn subtree(&mut self, subtree: crate::layout::cull::Subtree) {
        if let Some(node) = self.top() {
            node.subtree = subtree;
        }
    }

    /// Adds what the build made of the element to its digest. Only formatted when verifying.
    pub(crate) fn digest(&mut self, built: impl FnOnce() -> String) {
        if !self.verify || self.planning {
            return;
        }
        let built = built();
        if let Some(node) = self.top() {
            let mut fp = Fingerprint::new();
            fp.word(node.digest);
            fp.str(&built);
            node.digest = fp.finish();
        }
    }

    /// Ends the build of a frame.
    pub(crate) fn finish_frame(&mut self) {
        let recorded = self.open;
        let candidates = self.finish_session();
        if recorded && self.backs_off() && self.pass == 1 {
            // The rows were built after the frame they belong to; a frame that rests records none.
            let rows = std::mem::take(&mut self.row_candidates);
            self.back_off(candidates | rows);
            self.gate.note_roots(self.summary.roots.len(), self.summary.elements_in_roots);
        }
    }

    /// Whether the build of the node `at` can be a unit if nothing else is against it, and the motion that would be
    /// repainted. A table with collapsed borders paints the borders of its parts: while a border colour runs on one of
    /// them, the table is the unit of everything that runs in it, and the part is none.
    fn unit_facts(&self, at: usize, eligible: bool) -> (bool, Motion) {
        let node = &self.nodes[at];
        let own = Motion { dynamic: node.vol.dynamic, paints_only: node.paints_only };
        if !node.collapsed_table || node.skipped.is_some() {
            return (eligible, own);
        }
        let inside = &self.nodes[at + 1..node.end as usize];
        if !inside.iter().any(|inner| inner.borders_run) {
            return (eligible, own);
        }
        // An element with nothing running on it says nothing about whether it paints only.
        let start = Motion { paints_only: own.paints_only || own.dynamic == 0, ..own };
        let motion = inside.iter().fold(start, |motion, inner| Motion {
            dynamic: motion.dynamic | inner.vol.dynamic,
            paints_only: motion.paints_only && (inner.vol.dynamic == 0 || inner.paints_only || inner.borders_run),
        });
        (eligible, motion)
    }

    /// Why the part of a collapsed table at `at`, which a border colour runs on, is no unit: the table is the unit of
    /// what runs on its parts, so it is the table's reason.
    fn table_refusal(&self, at: usize) -> Option<Refusal> {
        let mut up = self.nodes[at].parent;
        while up != NO_PARENT {
            let table = &self.nodes[up as usize];
            if table.collapsed_table {
                return self.records.get(&table.id).and_then(|record| record.refusal);
            }
            up = table.parent;
        }
        None
    }

    /// Why the node `at`, which something runs on, is no unit, in the order `begin_unit` and `end_unit`
    /// refuse: what they judge of the build is judged here of the same facts.
    fn refusal(&self, at: usize, own: Below, escaped: bool, unit_eligible: bool, motion: Motion) -> Option<Refusal> {
        let node = &self.nodes[at];
        // First: what moves a box is a layout animation, whatever else the element is.
        if !motion.paints_only {
            return Some(Refusal::LayoutAnimation);
        }
        if node.paints_for_parent {
            return Some(Refusal::PaintsForParent);
        }
        if !unit_eligible {
            return Some(match (node.exclusion, own.excluded) {
                (Some(kind), _) => Refusal::Excluded(kind),
                (None, Some(kind)) => Refusal::ExcludedBelow(kind),
                (None, None) => {
                    debug_assert!(escaped, "an element that is not eligible is excluded or escaped");
                    Refusal::Escapes
                }
            });
        }
        // A unit is never replayed, so a relevance watch below a lifted element does not refuse it: what lifts out does.
        if !node.forms_context && own.lifts {
            return Some(Refusal::Lifts);
        }
        if own.size > UNIT_MAX_ELEMENTS {
            return Some(Refusal::TooLarge);
        }
        if self.nodes[at..node.end as usize].iter().any(|inner| inner.vol.scroll != 0) {
            return Some(Refusal::Scrolls);
        }
        None
    }

    /// Plans the frames that follow a recorded one that found `candidates`, or none, to skip.
    fn back_off(&mut self, candidates: bool) {
        if candidates || self.nodes.is_empty() {
            self.backoff.gap = 0;
            return;
        }
        self.backoff.gap = (self.backoff.gap * 2).clamp(1, BACKOFF_CAP);
        let scrolling = self.deltas.scrolling;
        let gap = self.backoff.gap;
        self.forget();
        self.backoff = Backoff { rest: gap, gap, resting: false, scrolling, elements: self.elements };
    }

    /// Decides what this build would have reused, counts it, and keeps what the next build compares
    /// itself with. Returns whether some element in it could be skipped by a frame that finds it
    /// unchanged and unmoved.
    fn finish_session(&mut self) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        debug_assert!(self.stack.is_empty(), "an element was entered and never exited");
        self.stack.clear();
        let count = self.nodes.len();

        self.retained.clear();
        self.retained.resize(count, false);
        self.moved.clear();
        self.moved.resize(count, false);
        self.summary = Summary { roots: Vec::new(), elements_in_roots: 0, elements: count };
        let mut counts = [0u64; SLOTS];
        let mut large = 0;
        let mut candidates = false;
        let all_effects = crate::tape::build_effects_since(0);
        let mut built_dynamic = FxHashSet::default();
        let mut unsteady = false;
        let keep_slots = self.debug_wants_slots();
        let mut slots = Vec::new();
        for at in 0..count {
            let node = &self.nodes[at];
            let own = self.below[at];
            let escaped = node.absolute || (!node.positioned && own.escapes);
            let eligible = node.exclusion.is_none() && own.excluded.is_none() && !escaped;
            // An absolute element is no root to skip, and it is the root of a unit.
            let escaped_below = !node.positioned && own.escapes;
            let unit_clear = node.exclusion.is_none() && own.excluded.is_none() && !escaped_below;
            let lifts = node.lifts(&own);
            let blocks_move = node.blocks_move(&own);
            let clean = own.changed.is_none() && !own.changed_below;
            let parent = (node.parent != NO_PARENT).then_some(node.parent as usize);
            self.moved[at] = parent.is_some_and(|parent| self.moved[parent] || self.below[parent].scrolled);
            // A root under a scroller that gpui can record to move is skipped by a frame that finds
            // the scroller moved. One that it cannot is built when it does.
            let holds = eligible
                && !blocks_move
                && node.skipped.is_none()
                && node.holds();
            let relocates = holds && !self.relocation.resting;
            let rootable = node.is_patch_root(&own) || node.is_box_root(node.box_root, &own);
            let too_big = eligible
                && !rootable
                && node.skipped.is_none()
                && node.too_big();
            // A box that is the spine of the patch roots it holds is not a root either, though it is small enough to move.
            let spine_of_roots = eligible && node.skipped.is_none() && self.spine_of_hover_roots(node, &own, blocks_move);
            let oversized = clean && (too_big || spine_of_roots);
            // What a scroller that only appeared moves is not a loss: the frame after it finds the rows still.
            let carried = (node.moved || self.moved[at]) && self.deltas.scrolling && !relocates;
            candidates |= node.skipped.is_some() || (eligible && self.worth(own.size, node.costly) && !carried && !too_big && !spine_of_roots);

            let slot = if parent.is_some_and(|parent| self.retained[parent]) {
                self.retained[at] = true;
                RETAINED
            } else if oversized {
                counts[OVERSIZED] += 1;
                OVERSIZED
            } else if node.skipped.is_none() && clean && eligible && self.moved[at] && !relocates {
                counts[MOVED] += 1;
                MOVED
            } else if node.skipped.is_some() || (clean && eligible) {
                self.retained[at] = true;
                let size = own.size as usize;
                self.summary.roots.push(node.id);
                self.summary.elements_in_roots += size;
                if size >= LARGE_ROOT {
                    large += size;
                }
                RETAINED
            } else {
                let slot = if let Some(excluded) = node.exclusion {
                    EXCLUDED + excluded as usize
                } else if let Some(cause) = own.changed {
                    CHANGED + cause as usize
                } else if own.changed_below {
                    SPINE
                } else if let Some(excluded) = own.excluded {
                    UNDER + excluded as usize
                } else {
                    debug_assert!(escaped, "an element that is not retained is changed, excluded or escaped");
                    ESCAPES
                };
                counts[slot] += 1;
                slot
            };
            if keep_slots {
                slots.push(slot);
            }

            if node.skipped.is_some() {
                continue;
            }
            unsteady |= node.exclusion.is_some_and(Exclusion::varies_with_time);
            self.unbuilt.remove(&node.id);
            if self.retained[at] && self.verify && !self.planning && !self.widened.contains(&node.id) {
                check(&self.records, &mut self.mismatches, node.id, own.digest, eligible);
            }
            if !self.dormant.is_empty() && self.dormant.contains_key(&node.id) {
                self.woken.insert(node.id);
            }
            self.patch_started.remove(&node.id);
            if node.vol.dynamic != 0 {
                self.dynamic.insert(node.id, node.vol.dynamic);
                built_dynamic.insert(node.id);
            } else {
                self.dynamic.remove(&node.id);
            }
            let (epoch, token, holes) = (own.epoch, own.token, own.holes);
            let (unit_eligible, motion) = self.unit_facts(at, unit_clear);
            let unit_eligible = unit_eligible && !node.paints_for_parent;
            let refusal = if node.borders_run {
                self.table_refusal(at)
            } else if motion.dynamic & Dynamic::OWN != 0 {
                self.refusal(at, own, escaped_below, unit_eligible, motion)
            } else {
                None
            };
            // What a tick can patch is worth recording for where nothing can be skipped: the units of the
            // frame after come from these records, so a page that forgets them never has one.
            candidates |= motion.dynamic & Dynamic::OWN != 0 && refusal.is_none();
            let effects = (node.effects_end > node.effects_start)
                .then(|| Rc::<[BuildEffect]>::from(&all_effects[node.effects_start..node.effects_end]));
            self.records.insert(
                node.id,
                Record {
                    key: node.key,
                    enter: node.enter,
                    vol: node.vol,
                    digest: own.digest,
                    eligible,
                    epoch,
                    token,
                    lift_z: node.lift_z,
                    forms_context: node.forms_context,
                    lift_run: node.lift_run,
                    lifts,
                    blocks_move,
                    animated: own.animated || node.runs_on(),
                    lifted_roots: own.lifted_roots,
                    watches: node.watches_relevance || own.watched,
                    holes,
                    size: own.size,
                    hover_root: node.hover_root,
                    spine_over_hover: own.hover_roots && !node.layered() && !blocks_move && !own.animated && !node.runs_on(),
                    patch_root: eligible && node.is_patch_root(&own),
                    box_root: eligible && node.is_box_root(node.box_root, &own),
                    reads_colors: node.reads_colors,
                    reads_custom: node.reads_custom,
                    costly: node.costly,
                    subtree: node.subtree,
                    effects,
                    seasoned: self.deferred,
                    selection: self.selection,
                    unit_eligible,
                    motion,
                    refusal,
                    wrapped: node.wrapped,
                    forced: node.under_forced,
                },
            );
        }

        // A row is built after the frame it belongs to, and says nothing of whether that frame
        // was steady.
        if !self.reference && !self.layout_only && !self.row {
            self.plan.recorded = true;
            self.plan.unsteady |= unsteady;
            self.publish_shown();
        }
        if !self.deferred && !self.row {
            self.forget_unbuilt_dynamic(&built_dynamic);
        }
        if keep_slots && !self.deferred && !self.row {
            self.debug_capture(&slots);
        }

        counts[RETAINED] = self.summary.elements_in_roots as u64;
        crate::perf_counters::retain_slots(&counts);
        crate::perf_counters::retained(self.summary.roots.len() as u64, large as u64);
        candidates
    }

    /// A whole frame visits every element it does not skip, and it skips none that has a dynamic
    /// one below it, unless the dynamic one is dormant. So a dynamic element that this frame did not visit sits under one that has no
    /// box (`display: none`), and its record is of a build that is gone: it would keep every
    /// ancestor on the spine for as long as the window lives. Its record goes too, since a frame
    /// that shows it again must build it, not take what was recorded while its motion ran.
    fn forget_unbuilt_dynamic(&mut self, built: &FxHashSet<u64>) {
        let stale: Vec<u64> = self
            .dynamic
            .keys()
            .copied()
            .filter(|id| !built.contains(id) && !self.dormant.contains_key(id))
            .collect();
        for id in stale {
            self.dynamic.remove(&id);
            self.patch_started.remove(&id);
            self.records.remove(&id);
        }
    }
}

/// Calls `visit` for each element of the rows `before` asked for and `seen` did not, and of the
/// subtrees under them, but not the children of a nested `<virtual-list>` (`forget_unseen_rows`).
fn for_each_unseen_element(
    before: &FxHashSet<u64>,
    seen: &FxHashSet<u64>,
    tree: &crate::retained_tree::RetainedTree,
    mut visit: impl FnMut(u64),
) {
    let mut pending: Vec<u64> = before.iter().copied().filter(|row| !seen.contains(row)).collect();
    while let Some(id) = pending.pop() {
        visit(id);
        if let Some(element) = tree.elements.get(&id) {
            if element.element_type != "virtual-list" {
                pending.extend(crate::layout::generated::layout_children(tree, element).iter().copied());
            }
        }
    }
}

/// The scroll offsets of the scrollers, as the bits that tell one frame's from another's.
fn scroll_bits(scrolls: &HashMap<u64, gpui::ScrollHandle>) -> FxHashMap<u64, (u32, u32)> {
    scrolls.iter().map(|(id, handle)| (*id, offset_bits(handle))).collect()
}

fn offset_bits(handle: &gpui::ScrollHandle) -> (u32, u32) {
    let offset = handle.offset();
    (f32::from(offset.x).to_bits(), f32::from(offset.y).to_bits())
}

/// The ids that are in one of `before` and `now`, not in both, added to `changed`.
fn differ(before: &[u64], now: &[u64], changed: &mut Vec<u64>) {
    changed.extend(before.iter().filter(|id| !now.contains(id)));
    changed.extend(now.iter().filter(|id| !before.contains(id)));
}

/// An element judged unchanged has to have been built as it was last time: the hash of what the
/// build made of it and of everything below it is the one the last build recorded.
fn check(records: &FxHashMap<u64, Record>, mismatches: &mut Vec<String>, id: u64, digest: u64, eligible: bool) {
    let Some(before) = records.get(&id) else { return };
    let problem = if before.digest != digest {
        "built differently"
    } else if before.eligible != eligible {
        "was judged differently"
    } else {
        return;
    };
    report(mismatches, format!("element {id} was judged unchanged and {problem}"));
}

fn report(mismatches: &mut Vec<String>, message: String) {
    crate::perf_counters::retain_mismatch();
    // Loud, for a suite run under `GPUIX_RETAIN_VERIFY`: nothing reads the counter there.
    eprintln!("[retain] {message}");
    if mismatches.len() < 32 {
        mismatches.push(message);
    }
}

/// The spine has to hold the parent of every element on it: a root is skipped when it is off the
/// spine, so one missing above a changed element replays its subtree with that element frozen.
fn check_spine(spine: &FxHashSet<u64>, tree: &crate::retained_tree::RetainedTree, mismatches: &mut Vec<String>) {
    for id in spine {
        let Some(parent) = tree.elements.get(id).and_then(|element| element.parent) else { continue };
        if !spine.contains(&parent) {
            report(mismatches, format!("element {id} is on the spine and its parent {parent} is not"));
        }
    }
}

/// Roots of at least this many elements are counted again on their own: a one-element placeholder
/// costs about what it saves.
const LARGE_ROOT: usize = 8;

/// `mixed` with the states of the `index`th inline box, which only count when one applies.
pub(crate) fn mix_pointer(mixed: u64, index: usize, states: crate::events::state_styles::PointerStates) -> u64 {
    match pointer_bits(states) {
        0 => mixed,
        bits => mixed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (index as u64) << 16 ^ u64::from(bits),
    }
}

fn pointer_bits(states: crate::events::state_styles::PointerStates) -> u16 {
    [
        states.hovered,
        states.active,
        states.group_hovered,
        states.group_active,
        states.group_focused_within,
        states.has_hovered,
        states.has_active,
        states.has_focused,
        states.disabled,
        states.enabled,
        states.has_disabled,
        states.has_enabled,
        states.focused,
        states.focus_within,
        states.has_focus_visible,
        states.focus_visible,
    ]
    .into_iter()
    .fold(0, |bits, flag| bits << 1 | u16::from(flag))
}

/// How the focus state touches `id`: nothing is focused for most of the elements most of the time.
fn focus_bits(focus: &crate::focus::FocusStyles, id: u64, has_handle: bool) -> u16 {
    let mut bits = u16::from(has_handle);
    if focus.within.is_empty() {
        return bits;
    }
    bits |= u16::from(focus.within.contains(&id)) << 1;
    bits |= u16::from(focus.visible == Some(id)) << 2;
    bits |= u16::from(focus.has_focus(id)) << 3;
    bits |= u16::from(focus.has_focus_visible(id)) << 4;
    bits |= u16::from(focus.is_focused(id)) << 6;
    bits |= u16::from(has_handle && focus.dim_path.as_deref().is_some_and(|path| !path.contains(&id))) << 5;
    bits
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::AppContext as _;

    use super::*;
    use crate::renderer::GpuixView;
    use crate::retained_tree::{Dirty, RetainedTree};

    #[test]
    fn the_fingerprint_names_every_field_of_inherited() {
        // `inherited_fingerprint` lists the fields by hand. Adding one changes this size, and the
        // fingerprint has to learn it or the key will not see it change.
        // `custom` carries the document's registrations beside its map, which `custom_fingerprint` hashes.
        assert_eq!(std::mem::size_of::<Inherited>(), 392);
    }

    #[test]
    fn every_pointer_state_has_a_bit_of_its_own() {
        use crate::events::state_styles::PointerStates;
        // A state added to `PointerStates` changes this size, and `pointer_bits` has to learn it.
        assert_eq!(std::mem::size_of::<PointerStates>(), 16);
        let each = [
            PointerStates { hovered: true, ..Default::default() },
            PointerStates { active: true, ..Default::default() },
            PointerStates { group_hovered: true, ..Default::default() },
            PointerStates { group_active: true, ..Default::default() },
            PointerStates { group_focused_within: true, ..Default::default() },
            PointerStates { has_hovered: true, ..Default::default() },
            PointerStates { has_active: true, ..Default::default() },
            PointerStates { has_focused: true, ..Default::default() },
            PointerStates { disabled: true, ..Default::default() },
            PointerStates { enabled: true, ..Default::default() },
            PointerStates { has_disabled: true, ..Default::default() },
            PointerStates { has_enabled: true, ..Default::default() },
            PointerStates { focused: true, ..Default::default() },
            PointerStates { focus_within: true, ..Default::default() },
            PointerStates { has_focus_visible: true, ..Default::default() },
            PointerStates { focus_visible: true, ..Default::default() },
        ];
        let mut seen = 0;
        for states in each {
            assert!(states.any());
            let bits = pointer_bits(states);
            assert_eq!(bits.count_ones(), 1, "{states:?}");
            assert_eq!(seen & bits, 0, "{states:?} shares a bit");
            seen |= bits;
        }
    }

    fn root_inherited() -> Inherited {
        Inherited::root(
            &crate::theme::Theme::dark(),
            gpui::WindowAppearance::Light,
            false,
            gpui::size(gpui::px(800.0), gpui::px(600.0)),
        )
    }

    fn build(retain: &mut Retain, inherited: &Inherited, built: &str) {
        let (tree, focus) = (RetainedTree::new(), crate::focus::FocusStyles::default());
        let (handles, scrolls) = (HashMap::new(), HashMap::new());
        retain.begin_frame(Sources {
            tree: &tree,
            hovered: &[],
            hover_paint: Vec::new(),
            active: &[],
            focus: &focus,
            focusable: &handles,
            scrolls: &scrolls,
            measured: Vec::new(),
            links: Vec::new(),
            commanded: Vec::new(),
            stacking_runs: Vec::new(),
            relevance: Vec::new(),
            customs: Vec::new(),
            motion: Vec::new(),
            dormant: &|_| false,
            clock_due: &|_| false,
            verdicts: 0,
            selection: 0,
            pass: 1,
            tally: Default::default(),
            relocations: 0,
            reference: false,
            layout_only: false,
        });
        retain.enter(Entry {
            id: 1,
            revision: 7,
            inherited,
            stacking_root: true,
            stacking_item: false,
            placed_by_parent: false,
            atomic_root: false,
            contents_overlay: None,
            anchor_scope: false,
            text_box_trim: Default::default(),
            plain: true,
            boxed: true,
            container: None,
            prekeyed: None,
            scroller: None,
            lift_run: &|| false,
                patch_root: false,
                box_root: false,
        });
        retain.stacking(|| (None, true));
        retain.digest(|| built.to_owned());
        retain.exit();
        retain.finish_frame();
    }

    #[test]
    fn what_was_judged_unchanged_but_built_differently_is_reported() {
        let inherited = root_inherited();
        let mut retain = Retain::new();
        retain.set_verify(true);
        build(&mut retain, &inherited, "red");
        build(&mut retain, &inherited, "red");
        assert_eq!(retain.summary().roots, vec![1]);
        assert!(retain.mismatches().is_empty());
        // The key did not move, the build did: this is the hole the check exists to find.
        build(&mut retain, &inherited, "blue");
        assert_eq!(retain.mismatches().len(), 1, "{:?}", retain.mismatches());
    }

    #[test]
    fn a_new_element_is_a_change_and_a_second_look_is_not() {
        let inherited = root_inherited();
        let mut retain = Retain::new();
        build(&mut retain, &inherited, "");
        assert_eq!(retain.summary().roots, Vec::<u64>::new());
        build(&mut retain, &inherited, "");
        assert_eq!(retain.summary().roots, vec![1]);
    }

    /// A frame of element 1 with the child 2 in it, each built whole (or skipped), for the recordings
    /// `exit` asks gpui for: `(skipped, recordings of 2 and 1)`.
    fn nested_frame(retain: &mut Retain, motion_in_child: bool) -> (bool, Vec<Option<(u64, bool)>>) {
        let (tree, focus) = (RetainedTree::new(), crate::focus::FocusStyles::default());
        let (handles, scrolls) = (HashMap::new(), HashMap::new());
        retain.begin_frame(Sources {
            tree: &tree,
            hovered: &[],
            hover_paint: Vec::new(),
            active: &[],
            focus: &focus,
            focusable: &handles,
            scrolls: &scrolls,
            measured: Vec::new(),
            links: Vec::new(),
            commanded: Vec::new(),
            stacking_runs: Vec::new(),
            relevance: Vec::new(),
            customs: Vec::new(),
            motion: Vec::new(),
            dormant: &|_| false,
            clock_due: &|_| false,
            verdicts: 0,
            selection: 0,
            pass: 1,
            tally: Default::default(),
            relocations: 0,
            reference: false,
            layout_only: false,
        });
        let inherited = root_inherited();
        let entry = |id| Entry {
            id,
            revision: 7,
            inherited: &inherited,
            stacking_root: false,
            stacking_item: false,
            placed_by_parent: false,
            atomic_root: false,
            contents_overlay: None,
            anchor_scope: false,
            text_box_trim: Default::default(),
            plain: true,
            boxed: true,
            container: None,
            prekeyed: None,
            scroller: None,
            lift_run: &|| false,
                patch_root: false,
                box_root: false,
        };
        let mut recordings = Vec::new();
        let skipped = retain.enter(entry(1)).is_some();
        if !skipped {
            if retain.enter(entry(2)).is_none() {
                if motion_in_child {
                    retain.dynamic(Dynamic::Animation);
                }
                recordings.push(retain.exit().map(|recording| (recording.token, recording.lift_z.is_some())));
            }
            recordings.push(retain.exit().map(|recording| (recording.token, recording.lift_z.is_some())));
        }
        retain.finish_frame();
        (skipped, recordings)
    }

    #[test]
    fn an_element_built_whole_is_recorded_under_the_token_its_record_has_and_the_frame_after_skips_it() {
        let mut retain = Retain::new();
        retain.set_planning(true);
        // The first frame has nothing known from before: everything is built, and recorded.
        let (skipped, recordings) = nested_frame(&mut retain, false);
        assert!(!skipped);
        let [Some((child, _)), Some((parent, _))] = recordings[..] else { panic!("both are recorded: {recordings:?}") };
        assert_eq!(retain.records[&2].token, child);
        assert_eq!(retain.records[&1].token, parent);
        // The frame after skips the root under the key gpui has the recording of.
        let tree = RetainedTree::new();
        let focus = crate::focus::FocusStyles::default();
        let (handles, scrolls) = (HashMap::new(), HashMap::new());
        retain.begin_frame(Sources {
            tree: &tree,
            hovered: &[],
            hover_paint: Vec::new(),
            active: &[],
            focus: &focus,
            focusable: &handles,
            scrolls: &scrolls,
            measured: Vec::new(),
            links: Vec::new(),
            commanded: Vec::new(),
            stacking_runs: Vec::new(),
            relevance: Vec::new(),
            customs: Vec::new(),
            motion: Vec::new(),
            dormant: &|_| false,
            clock_due: &|_| false,
            verdicts: 0,
            selection: 0,
            pass: 1,
            tally: Default::default(),
            relocations: 0,
            reference: false,
            layout_only: false,
        });
        let inherited = root_inherited();
        let skip = retain
            .enter(Entry {
                id: 1,
                revision: 7,
                inherited: &inherited,
                stacking_root: false,
                stacking_item: false,
                placed_by_parent: false,
                atomic_root: false,
                contents_overlay: None,
                anchor_scope: false,
                text_box_trim: Default::default(),
                plain: true,
                boxed: true,
                container: None,
                prekeyed: None,
                scroller: None,
                lift_run: &|| false,
                patch_root: false,
                box_root: false,
            })
            .expect("the root is skipped by the frame after the one that built it");
        assert_eq!(skip.token, parent);
        retain.finish_frame();
    }

    #[test]
    fn an_element_with_a_motion_in_it_is_not_recorded_and_nor_is_the_one_above_it() {
        let mut retain = Retain::new();
        retain.set_planning(true);
        let (_, recordings) = nested_frame(&mut retain, true);
        assert_eq!(recordings.len(), 2);
        assert!(recordings[0].is_none(), "the element the motion runs on is built by every frame");
        assert!(recordings[1].is_none(), "and so is the one above it");
    }

    /// What a frame is told changed, by the sources the tests below vary.
    #[derive(Default)]
    struct Changes {
        hovered: Vec<u64>,
        active: Vec<u64>,
        within: Vec<u64>,
        measured: Vec<u64>,
        links: Vec<u64>,
        commanded: Vec<u64>,
        relevance: Vec<u64>,
        selection: u64,
        /// An animation of the opacity of element 1 is current.
        lift_run: bool,
    }

    /// A frame of the one element 1, which it builds or leaves unvisited (a layout-only pass with
    /// `display: none` above it). Returns whether the frame skipped it.
    fn frame(retain: &mut Retain, changes: Changes, visit: bool) -> bool {
        let lift_run = changes.lift_run;
        // Element 1 is in the tree: a change to one the tree destroyed is nobody's to find (`unbuilt` drops it).
        let (tree, focus) = (tree_of(&[(1, None, "div", None)]), crate::focus::FocusStyles {
            within: changes.within.into(),
            ..Default::default()
        });
        let (handles, scrolls) = (HashMap::new(), HashMap::new());
        retain.begin_frame(Sources {
            tree: &tree,
            hovered: &changes.hovered,
            hover_paint: Vec::new(),
            active: &changes.active,
            focus: &focus,
            focusable: &handles,
            scrolls: &scrolls,
            measured: changes.measured,
            links: changes.links,
            commanded: changes.commanded,
            stacking_runs: Vec::new(),
            relevance: changes.relevance,
            customs: Vec::new(),
            motion: Vec::new(),
            dormant: &|_| false,
            clock_due: &|_| false,
            verdicts: 0,
            selection: changes.selection,
            pass: 1,
            tally: Default::default(),
            relocations: 0,
            reference: false,
            layout_only: false,
        });
        let inherited = root_inherited();
        let mut skipped = false;
        if visit {
            skipped = retain
                .enter(Entry {
                    id: 1,
                    revision: 7,
                    inherited: &inherited,
                    stacking_root: true,
                    stacking_item: false,
                    placed_by_parent: false,
                    atomic_root: false,
                    contents_overlay: None,
                    anchor_scope: false,
                    text_box_trim: Default::default(),
                    plain: true,
                    boxed: true,
                    container: None,
                    prekeyed: None,
                    scroller: None,
                    lift_run: &|| lift_run,
                patch_root: false,
                box_root: false,
                })
                .is_some();
            if !skipped {
                retain.lift_run(lift_run);
                retain.stacking(|| (lift_run.then_some(0), true));
                retain.exit();
            }
        }
        retain.finish_frame();
        skipped
    }

    #[test]
    fn what_changed_in_a_pass_that_did_not_visit_an_element_is_found_by_the_pass_that_does() {
        let changes: [(&str, fn() -> Changes); 7] = [
            ("hovered", || Changes { hovered: vec![1], ..Default::default() }),
            ("active", || Changes { active: vec![1], ..Default::default() }),
            ("focus within", || Changes { within: vec![1], ..Default::default() }),
            ("measured", || Changes { measured: vec![1], ..Default::default() }),
            ("links", || Changes { links: vec![1], ..Default::default() }),
            ("commanded", || Changes { commanded: vec![1], ..Default::default() }),
            ("content-visibility", || Changes { relevance: vec![1], ..Default::default() }),
        ];
        for (name, change) in changes {
            let mut retain = Retain::new();
            retain.set_planning(true);
            for _ in 0..3 {
                frame(&mut retain, Changes::default(), true);
            }
            assert!(frame(&mut retain, Changes::default(), true), "{name}: an element that did not change is skipped");

            // The pass is told, and never gets to the element: the sources do not tell again.
            frame(&mut retain, change(), false);
            frame(&mut retain, Changes::default(), false);
            assert!(!frame(&mut retain, Changes::default(), true), "{name}: the element is built");
            assert!(frame(&mut retain, Changes::default(), true), "{name}: then it is skipped again");
        }
    }

    #[test]
    fn a_record_made_on_the_other_side_of_the_start_or_end_of_an_opacity_run_is_not_skipped() {
        let run = |lift_run| Changes { lift_run, ..Default::default() };
        let mut retain = Retain::new();
        retain.set_planning(true);
        for _ in 0..3 {
            frame(&mut retain, run(true), true);
        }
        assert!(frame(&mut retain, run(true), true), "a run that goes on leaves the lift as the record has it");
        // The wrapper of a skipped root carries the lift of the record, which the run made: with the
        // run over, the element is lifted as its static opacity says.
        assert!(!frame(&mut retain, run(false), true), "the run is over");
        assert!(frame(&mut retain, run(false), true), "a record made after it is skipped again");
        assert!(!frame(&mut retain, run(true), true), "a run has started");
        assert!(frame(&mut retain, run(true), true));
    }

    #[test]
    fn an_element_a_new_selection_did_not_reach_is_built_when_it_is_visited() {
        let mut retain = Retain::new();
        retain.set_planning(true);
        for _ in 0..3 {
            frame(&mut retain, Changes::default(), true);
        }
        frame(&mut retain, Changes { selection: 5, ..Default::default() }, false);
        assert!(!frame(&mut retain, Changes { selection: 5, ..Default::default() }, true));
    }

    /// `(id, parent, type, display)` as a tree, the first being the root.
    fn tree_of(nodes: &[(u64, Option<u64>, &str, Option<&str>)]) -> RetainedTree {
        let mut tree = RetainedTree::new();
        for (id, _, kind, display) in nodes {
            tree.create_element(*id, kind.to_string());
            tree.set_style_arc(*id, Arc::new(crate::style::StyleDesc {
                display: display.map(str::to_owned),
                ..Default::default()
            }));
        }
        for (id, parent, ..) in nodes {
            if let Some(parent) = parent {
                tree.append_child(*parent, *id);
            }
        }
        tree.set_root(nodes[0].0);
        tree
    }

    /// A frame over `tree` in which `motion` runs and a build enters `built`, nested in that order.
    fn frame_of(retain: &mut Retain, tree: &RetainedTree, motion: &[u64], built: &[u64]) {
        let focus = crate::focus::FocusStyles::default();
        let (handles, scrolls) = (HashMap::new(), HashMap::new());
        retain.begin_frame(Sources {
            tree,
            hovered: &[],
            hover_paint: Vec::new(),
            active: &[],
            focus: &focus,
            focusable: &handles,
            scrolls: &scrolls,
            measured: Vec::new(),
            links: Vec::new(),
            commanded: Vec::new(),
            stacking_runs: Vec::new(),
            relevance: Vec::new(),
            customs: Vec::new(),
            motion: motion.to_vec(),
            dormant: &|_| false,
            clock_due: &|_| false,
            verdicts: 0,
            selection: 0,
            pass: 1,
            tally: Default::default(),
            relocations: 0,
            reference: false,
            layout_only: false,
        });
        let inherited = root_inherited();
        for id in built {
            retain.enter(Entry {
                id: *id,
                revision: 7,
                inherited: &inherited,
                stacking_root: true,
                stacking_item: false,
                placed_by_parent: false,
                atomic_root: false,
                contents_overlay: None,
                anchor_scope: false,
                text_box_trim: Default::default(),
                plain: true,
                boxed: true,
                container: None,
                prekeyed: None,
                scroller: None,
                lift_run: &|| false,
                patch_root: false,
                box_root: false,
            });
            retain.stacking(|| (None, true));
        }
        for _ in built {
            retain.exit();
        }
        retain.finish_frame();
    }

    fn sorted(ids: &FxHashSet<u64>) -> Vec<u64> {
        let mut ids: Vec<u64> = ids.iter().copied().collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn a_changed_element_below_an_unbuilt_wrapper_still_has_its_ancestors_on_the_spine() {
        // 1 > 2 > 3 (display: contents) > 4, the one that moves.
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", Some("contents")),
            (4, Some(3), "div", None),
        ]);
        let mut retain = Retain::new();
        retain.set_planning(true);
        frame_of(&mut retain, &tree, &[4], &[1, 2]);
        assert_eq!(sorted(&retain.deltas.spine), vec![1, 2, 3, 4]);
        // 4 was not reached by the build, and 3 is spliced out of 2.
        assert_eq!(sorted(&retain.unbuilt), vec![4]);
        // The walk from 4 used to stop at 3, which the frame before had left in `unbuilt`.
        frame_of(&mut retain, &tree, &[4], &[1, 2]);
        assert_eq!(sorted(&retain.deltas.spine), vec![1, 2, 3, 4]);
    }

    #[test]
    fn a_patch_root_a_late_build_skipped_inside_a_patch_root_is_not_registered() {
        // 1 > 2 > 3, and 4 beside 2: 1 is a registered patch root whose late build skips 2, 3 and 4.
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", None),
            (4, Some(1), "div", None),
            (5, None, "div", None),
        ]);
        let mut retain = Retain::new();
        retain.set_planning(true);
        retain.plan.patch_root_ids.insert(1);
        // A frame that skips a root enters nothing in it, so what it skips is registered whatever is above it.
        assert!(retain.registers_skipped_patch_root(&tree, 3));
        retain.begin_deferred(false, false);
        assert!(!retain.registers_skipped_patch_root(&tree, 2), "2 is in the patch root 1");
        assert!(!retain.registers_skipped_patch_root(&tree, 3), "3 is below 2, which is below 1");
        assert!(!retain.registers_skipped_patch_root(&tree, 4));
        assert!(retain.registers_skipped_patch_root(&tree, 5), "5 has no patch root above it");
        assert!(retain.registers_skipped_patch_root(&tree, 1), "a root is not above itself");
        retain.finish_deferred();
    }

    #[test]
    fn a_changed_element_the_tree_destroyed_is_not_left_unbuilt() {
        // 1 > 2, and 9, which a list recycled while the pointer was over it: the pointer's chain still
        // named it in the frame before, so it is a change. Nothing builds it and nothing can, so it
        // stays in `unbuilt` for good and every tick that follows is declined `Outside`.
        let tree = tree_of(&[(1, None, "div", None), (2, Some(1), "div", None)]);
        let mut retain = Retain::new();
        retain.set_planning(true);
        frame_of(&mut retain, &tree, &[9], &[1, 2]);
        assert!(retain.unbuilt.is_empty(), "{:?}", sorted(&retain.unbuilt));
    }

    #[test]
    fn a_changed_row_of_a_virtual_list_is_not_left_unbuilt() {
        // 1 > 2 (virtual-list) > 3 (a row) > 4, the one the pointer is over. The list builds its rows
        // in its layout, each in a session of its own (`begin_row`), outside the frame's walk: the
        // spine has to reach the row, which is built because 4 changed, and the walk leaves nothing
        // of the rows in `unbuilt`.
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "virtual-list", None),
            (3, Some(2), "div", None),
            (4, Some(3), "div", None),
        ]);
        let mut retain = Retain::new();
        retain.set_planning(true);
        frame_of(&mut retain, &tree, &[4], &[1, 2]);
        assert_eq!(sorted(&retain.deltas.spine), vec![1, 2, 3, 4]);
        assert!(retain.unbuilt.is_empty(), "{:?}", sorted(&retain.unbuilt));
    }

    #[test]
    fn the_spine_missing_the_parent_of_an_element_on_it_is_a_mismatch() {
        // 1 > 2 > 3 (display: contents) > 4.
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", Some("contents")),
            (4, Some(3), "div", None),
        ]);
        let spine = |ids: &[u64]| ids.iter().copied().collect::<FxHashSet<u64>>();
        let mut mismatches = Vec::new();
        check_spine(&spine(&[1, 2, 3, 4]), &tree, &mut mismatches);
        assert!(mismatches.is_empty(), "{mismatches:?}");
        // What the walk that stopped at the first id it had left behind: 3 is not on it.
        check_spine(&spine(&[1, 2, 4]), &tree, &mut mismatches);
        assert_eq!(mismatches, vec!["element 4 is on the spine and its parent 3 is not".to_owned()]);
    }

    #[test]
    fn a_verified_frame_finds_the_spine_closed_under_parent() {
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", Some("contents")),
            (4, Some(3), "div", None),
        ]);
        let mut retain = Retain::new();
        retain.set_planning(true);
        retain.set_verify(true);
        frame_of(&mut retain, &tree, &[4], &[1, 2]);
        frame_of(&mut retain, &tree, &[4], &[1, 2]);
        assert!(retain.mismatches().is_empty(), "{:?}", retain.mismatches());
    }

    /// A frame of 1 > 2 > 3 in which 3 is lifted out of 2 and 1, and `revision` is the revision 1
    /// is entered with. Returns whether the frame skipped 2.
    fn lifted_frame(retain: &mut Retain, revision: u64) -> bool {
        let tree = RetainedTree::new();
        let (focus, handles, scrolls) = (crate::focus::FocusStyles::default(), HashMap::new(), HashMap::new());
        retain.begin_frame(Sources {
            tree: &tree,
            hovered: &[],
            hover_paint: Vec::new(),
            active: &[],
            focus: &focus,
            focusable: &handles,
            scrolls: &scrolls,
            measured: Vec::new(),
            links: Vec::new(),
            commanded: Vec::new(),
            stacking_runs: Vec::new(),
            relevance: Vec::new(),
            customs: Vec::new(),
            motion: Vec::new(),
            dormant: &|_| false,
            clock_due: &|_| false,
            verdicts: 0,
            selection: 0,
            pass: 1,
            tally: Default::default(),
            relocations: 0,
            reference: false,
            layout_only: false,
        });
        let inherited = root_inherited();
        let enter = |retain: &mut Retain, id: u64, revision: u64| {
            retain.enter(Entry {
                id,
                revision,
                inherited: &inherited,
                stacking_root: true,
                stacking_item: false,
                placed_by_parent: false,
                atomic_root: false,
                contents_overlay: None,
                anchor_scope: false,
                text_box_trim: Default::default(),
                plain: true,
                boxed: true,
                container: None,
                prekeyed: None,
                scroller: None,
                lift_run: &|| false,
                patch_root: false,
                box_root: false,
            })
        };
        enter(retain, 1, revision);
        retain.stacking(|| (None, false));
        let skipped = enter(retain, 2, 7).is_some();
        if !skipped {
            retain.stacking(|| (None, false));
            enter(retain, 3, 7);
            retain.stacking(|| (Some(1), false));
            retain.exit();
            retain.exit();
        }
        retain.exit();
        retain.finish_frame();
        skipped
    }

    #[test]
    fn a_skipped_element_lifts_what_its_last_build_lifted() {
        let mut retain = Retain::new();
        retain.set_planning(true);
        assert!(!lifted_frame(&mut retain, 1));
        assert!(retain.records[&1].lifts && retain.records[&2].lifts);
        // 1 is edited and built; 2 is not, and its children are not entered.
        for revision in 2..6 {
            assert!(lifted_frame(&mut retain, revision), "2 is skipped");
            assert!(retain.records[&2].lifts, "revision {revision}: 2 is still recorded to lift");
            assert!(retain.records[&1].lifts, "revision {revision}: 1 lifts what 2 lifted, though it did not enter it");
        }
    }

    #[test]
    fn what_no_build_enters_is_not_carried_but_what_it_may_enter_is() {
        let carried = |tree: &RetainedTree, id: u64, built: &[u64]| {
            let mut retain = Retain::new();
            retain.set_planning(true);
            frame_of(&mut retain, tree, &[id], built);
            sorted(&retain.unbuilt)
        };
        // Below an `<svg>`, which is entered and paints them as one image.
        let svg = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "svg", None),
            (3, Some(2), "g", None),
            (4, Some(3), "path", None),
        ]);
        assert_eq!(carried(&svg, 4, &[1]), vec![2]);
        // An inline `<span>` and the one in it are parts of the paragraph of the div around them.
        let inline = tree_of(&[(1, None, "div", None), (2, Some(1), "span", None), (3, Some(2), "span", None)]);
        assert_eq!(carried(&inline, 3, &[1]), Vec::<u64>::new());
        // The root of a tree is built as a host, not spliced out of a parent.
        let contents_root = tree_of(&[(1, None, "div", Some("contents")), (2, Some(1), "div", None)]);
        assert_eq!(carried(&contents_root, 2, &[]), vec![1, 2]);
        // A `display: none` element is not entered by a pass that skips it, and its children can be.
        let hidden = tree_of(&[(1, None, "div", None), (2, Some(1), "div", Some("none")), (3, Some(2), "div", None)]);
        assert_eq!(carried(&hidden, 3, &[1]), vec![2, 3]);
    }

    fn costly_of(children: &[(&str, &str)]) -> bool {
        let mut tree = RetainedTree::new();
        tree.create_element(1, "div".to_string());
        for (index, (kind, content)) in children.iter().enumerate() {
            let id = 2 + index as u64;
            tree.create_element(id, kind.to_string());
            tree.append_child(1, id);
            if *kind == "#text" {
                tree.set_text(id, content.to_string());
            }
        }
        costly(&tree, &tree.elements[&1])
    }

    #[test]
    fn a_container_is_costly_for_a_string_or_an_inline_span_it_holds() {
        assert!(costly_of(&[("#text", "Error")]));
        assert!(costly_of(&[("span", "")]));
        assert!(costly_of(&[("#text", ""), ("span", "")]));
    }

    #[test]
    fn a_container_with_a_blank_placeholder_string_or_only_boxes_is_not_costly() {
        assert!(!costly_of(&[("#text", "")]));
        assert!(!costly_of(&[("#text", "  ")]));
        assert!(!costly_of(&[("div", "")]));
        assert!(!costly_of(&[]));
    }

    /// An element of the page under test.
    struct El {
        id: u64,
        parent: Option<u64>,
        element_type: &'static str,
        style: &'static str,
        text: Option<&'static str>,
        props: Vec<(&'static str, serde_json::Value)>,
    }

    fn div(id: u64, parent: Option<u64>, style: &'static str) -> El {
        El { id, parent, element_type: "div", style, text: None, props: Vec::new() }
    }

    /// A `div` holding a string: a host element of its own, which the counts of built elements
    /// below include (its `#text` child, [`string_id`], is not one).
    fn text(id: u64, parent: u64, content: &'static str) -> El {
        El { id, parent: Some(parent), element_type: "div", style: "{}", text: Some(content), props: Vec::new() }
    }

    /// The id of the `#text` node of a [`text`] element.
    fn string_id(id: u64) -> u64 {
        id + 1_000_000
    }

    fn typed(id: u64, parent: u64, element_type: &'static str, style: &'static str) -> El {
        El { id, parent: Some(parent), element_type, style, text: None, props: Vec::new() }
    }

    fn with(mut element: El, key: &'static str, value: serde_json::Value) -> El {
        element.props.push((key, value));
        element
    }

    /// A column of three cards of three lines each: 1 is the page, 10, 20 and 30 the cards, and
    /// 11 to 13, 21 to 23, 31 to 33 their lines, each holding a text.
    fn page(card_styles: [&'static str; 3]) -> Vec<El> {
        let mut elements = vec![div(
            1,
            None,
            r##"{"display": "flex", "flexDirection": "column", "width": 400, "height": 300, "color": "#223344"}"##,
        )];
        for (card, style) in [10, 20, 30].into_iter().zip(card_styles) {
            elements.push(div(card, Some(1), style));
            for line in 1..=3 {
                elements.push(div(card + line, Some(card), r#"{"height": 10}"#));
                elements.push(text(card * 10 + line, card + line, "some words"));
            }
        }
        elements
    }

    struct Scene {
        tree: Arc<Mutex<RetainedTree>>,
        window: gpui::WindowHandle<GpuixView>,
    }

    impl Scene {
        fn new(cx: &mut gpui::TestAppContext, elements: Vec<El>) -> Self {
            let tree = Arc::new(Mutex::new(RetainedTree::new()));
            {
                let mut tree = tree.lock().unwrap();
                for element in &elements {
                    tree.create_element(element.id, element.element_type.to_owned());
                    let style = tree.styles.intern(element.style.as_bytes()).unwrap();
                    tree.set_style(element.id, style);
                    if let Some(content) = element.text {
                        tree.create_element(string_id(element.id), crate::text::inline::TEXT_NODE.to_owned());
                        tree.set_text(string_id(element.id), content.to_owned());
                    }
                    for (key, value) in &element.props {
                        tree.set_custom_prop(element.id, (*key).to_owned(), value.clone());
                    }
                }
                for element in &elements {
                    if let Some(parent) = element.parent {
                        tree.append_child(parent, element.id);
                    }
                    if element.text.is_some() {
                        tree.append_child(element.id, string_id(element.id));
                    }
                }
                tree.set_root(elements[0].id);
            }
            let view_tree = tree.clone();
            let window = cx.add_window(|window, _| {
                crate::events::enable_dom_hit_testing(window);
                crate::layout::container::allow_redraw_passes(window);
                let mut view = GpuixView::new(
                    view_tree,
                    None,
                    "test".to_owned(),
                    crate::text::SharedSelection::default(),
                    crate::events::state::PointerRequests::default(),
                );
                view.clock.pause();
                view
            });
            let scene = Self { tree, window };
            scene.draw(cx);
            scene
        }

        /// A frame, then a check that nothing judged unchanged was built differently.
        fn draw(&self, cx: &mut gpui::TestAppContext) {
            cx.update_window(self.window.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
            })
            .unwrap();
            self.assert_sound(cx);
        }

        fn assert_sound(&self, cx: &mut gpui::TestAppContext) {
            let mismatches = self.window.update(cx, |view, _, _| view.retain.mismatches().to_vec()).unwrap();
            assert!(mismatches.is_empty(), "{mismatches:?}");
            let replayed = cx
                .update_window(self.window.into(), |_, window, _| window.retention_mismatches().to_vec())
                .unwrap();
            assert!(replayed.is_empty(), "{replayed:?}");
        }

        /// The roots the last build would have reused, sorted.
        fn roots(&self, cx: &mut gpui::TestAppContext) -> Vec<u64> {
            let mut roots = self.window.update(cx, |view, _, _| view.retain.summary().roots.clone()).unwrap();
            roots.sort_unstable();
            roots
        }

        fn elements_in_roots(&self, cx: &mut gpui::TestAppContext) -> (usize, usize) {
            self.window
                .update(cx, |view, _, _| (view.retain.summary().elements_in_roots, view.retain.summary().elements))
                .unwrap()
        }

        /// Draws until a frame changes nothing, which a page that is not animating does by the second.
        fn settle(&self, cx: &mut gpui::TestAppContext) {
            for _ in 0..3 {
                self.draw(cx);
            }
        }

        /// A test app draws inline when an input changes what is shown, so the frame this makes is
        /// the one the pointer is already in.
        fn mouse_to(&self, cx: &mut gpui::TestAppContext, id: u64) {
            let bounds = crate::automation::get_bounds(self.window.window_id(), id).expect("painted");
            let inside = gpui::point(gpui::px((bounds.x + 2.0) as f32), gpui::px((bounds.y + 2.0) as f32));
            gpui::VisualTestContext::from_window(self.window.into(), cx).simulate_mouse_move(
                inside,
                None,
                Default::default(),
            );
            self.assert_sound(cx);
        }

        fn mouse_away(&self, cx: &mut gpui::TestAppContext) {
            gpui::VisualTestContext::from_window(self.window.into(), cx).simulate_mouse_move(
                gpui::point(gpui::px(790.0), gpui::px(590.0)),
                None,
                Default::default(),
            );
            self.assert_sound(cx);
        }

        fn set_prop(&self, id: u64, key: &str, value: serde_json::Value) {
            self.tree.lock().unwrap().set_custom_prop(id, key.to_owned(), value);
        }

        /// How many elements the last frames counted under `reason`.
        fn counted(reason: &str) -> u64 {
            crate::perf_counters::retain_reasons()
                .iter()
                .find(|(name, _)| name == reason)
                .map_or(0, |(_, count)| *count)
        }

        fn set_style(&self, id: u64, style: &str) {
            let mut tree = self.tree.lock().unwrap();
            let style = tree.styles.intern(style.as_bytes()).unwrap();
            tree.set_style(id, style);
        }
    }

    /// A page that skips what it judges unchanged, drawn until its roots are recorded. With
    /// `verify`, every frame that replays something is built again and compared.
    fn planned(cx: &mut gpui::TestAppContext, card_styles: [&'static str; 3], verify: bool) -> Scene {
        let scene = Scene::new(cx, page(card_styles));
        scene
            .window
            .update(cx, |view, _, _| {
                view.retain.set_planning(true);
                view.retain.set_verify(verify);
            })
            .unwrap();
        for _ in 0..4 {
            scene.notified_draw(cx);
        }
        scene
    }

    impl Scene {
        /// A frame of a view that notified, which does not refresh the window.
        fn notified_draw(&self, cx: &mut gpui::TestAppContext) {
            self.window.update(cx, |_, _, cx| cx.notify()).unwrap();
            cx.update_window(self.window.into(), |_, window, app| window.draw(app).clear(app)).unwrap();
            self.assert_sound(cx);
        }
    }

    fn retained_counters(scene: &Scene, cx: &mut gpui::TestAppContext) -> gpui::RetainedCounters {
        cx.update_window(scene.window.into(), |_, window, _| window.retained_counters()).unwrap()
    }

    #[gpui::test]
    fn a_replayed_page_is_the_page_a_build_makes(cx: &mut gpui::TestAppContext) {
        let scene = planned(cx, [CARD; 3], true);
        let before = retained_counters(&scene, cx);
        scene.notified_draw(cx);
        scene.notified_draw(cx);
        let after = retained_counters(&scene, cx);
        assert!(after.verified > before.verified, "frames that replayed were compared: {after:?}");
        assert_eq!(after.mismatches, 0);
    }

    impl Scene {
        /// A read of a bounds on a window that has a change to show: a pass that lays out and
        /// does not paint. Returns the boxes it published, how many elements it built and what the
        /// retained subtrees did, all as the pass left them (the test app draws the window once it
        /// is over).
        fn layout_only(&self, cx: &mut gpui::TestAppContext) -> (String, u64, gpui::RetainedCounters) {
            crate::perf_counters::reset();
            let result = cx
                .update_window(self.window.into(), |view, window, app| {
                    view.downcast::<GpuixView>().unwrap().update(app, |_, cx| cx.notify());
                    assert!(window.draw_if_dirty(app), "a pass ran");
                    (
                        crate::automation::describe_bounds(window.window_handle().window_id()),
                        crate::perf_counters::snapshot().elements_built,
                        window.retained_counters(),
                    )
                })
                .unwrap();
            self.assert_sound(cx);
            result
        }

        /// The boxes of the last frame, after a frame that builds every element.
        fn built_bounds(&self, cx: &mut gpui::TestAppContext) -> String {
            self.draw(cx);
            crate::automation::describe_bounds(self.window.window_id())
        }
    }

    #[gpui::test]
    fn a_layout_only_pass_publishes_the_boxes_a_build_publishes(cx: &mut gpui::TestAppContext) {
        let scene = planned(cx, [CARD; 3], true);
        let all = 1 + 3 * (1 + 3 * 2);

        // The last card grows, and nothing before it moves.
        scene.set_style(30, r#"{"height": 90}"#);
        let (published, _, during) = scene.layout_only(cx);
        assert!(during.layout_replays >= 5, "{during:?}");
        assert!(during.verified > 0, "the pass was compared with a build of it: {during:?}");
        assert_eq!(published, scene.built_bounds(cx));
        assert!(published.lines().count() >= all as usize - 3, "the boxes of what was skipped are there:\n{published}");

        // The first card grows and moves the others, which are built where they are.
        scene.settle(cx);
        scene.set_style(10, r#"{"height": 90}"#);
        let (published, _, _) = scene.layout_only(cx);
        assert_eq!(published, scene.built_bounds(cx));

        // And the frame after a pass is the frame a build makes, which replays what the pass
        // left alone.
        scene.settle(cx);
        let before = retained_counters(&scene, cx);
        scene.set_style(30, r#"{"height": 60}"#);
        scene.layout_only(cx);
        scene.notified_draw(cx);
        let after = retained_counters(&scene, cx);
        assert!(after.replays > before.replays, "{after:?}");
        assert_eq!(after.mismatches, 0, "{after:?}");
        assert!(after.verified > before.verified);
    }

    #[gpui::test]
    fn a_layout_only_pass_builds_the_spine_and_what_changed(cx: &mut gpui::TestAppContext) {
        let scene = planned(cx, [CARD; 3], false);
        let pass = |cx: &mut gpui::TestAppContext| {
            let before = retained_counters(&scene, cx);
            let (_, built, after) = scene.layout_only(cx);
            (built, after.layout_skips - before.layout_skips, after.layout_replays - before.layout_replays, after.layout_builds - before.layout_builds)
        };
        // Nothing changed: the page is the one root, and the pass skips it.
        assert_eq!(pass(cx), (0, 1, 1, 0));
        scene.settle(cx);

        // The page and the last card are built, each in a root of its own that leaves a layout record;
        // the other cards and the lines of the last are not, and are where they were.
        scene.set_style(30, r#"{"height": 90}"#);
        assert_eq!(pass(cx), (2, 5, 5, 2));
        scene.settle(cx);

        // The cards after the first move, and are built where they are.
        scene.set_style(10, r#"{"height": 90}"#);
        let (built, skips, replays, builds) = pass(cx);
        assert!(built > 2, "{built}");
        // The cards moved, and so did the lines in them, which are skipped inside the cards built. The
        // page and the first card, which a pass built whole before, are built in roots of their own now.
        assert_eq!((skips, replays, builds), (17, 3, 16));
    }

    #[gpui::test]
    fn a_box_that_goes_away_with_a_transition_running_and_comes_back(cx: &mut gpui::TestAppContext) {
        let shown = |width: u32, display: &str| {
            format!(
                r#"{{"width": {width}, "height": 20, "display": "{display}", "transition": "width 1s linear"}}"#
            )
        };
        let elements = vec![
            div(1, None, r#"{"width": 400, "height": 300}"#),
            div(2, Some(1), Box::leak(shown(100, "block").into_boxed_str())),
        ];
        let scene = Scene::new(cx, elements);
        scene
            .window
            .update(cx, |view, _, _| {
                view.retain.set_planning(true);
                view.retain.set_verify(true);
                view.retain.set_min_root(1);
            })
            .unwrap();
        let step = |cx: &mut gpui::TestAppContext, width: u32, display: &str, ms: f64| {
            scene.set_style(2, &shown(width, display));
            scene.window.update(cx, |view, _, _| { view.clock.fast_forward_ms(ms); }).unwrap();
            scene.notified_draw(cx);
        };
        for _ in 0..3 {
            scene.notified_draw(cx);
        }
        step(cx, 200, "block", 0.0);
        step(cx, 200, "block", 500.0);
        step(cx, 200, "none", 0.0);
        step(cx, 200, "none", 16.0);
        step(cx, 300, "none", 0.0);
        step(cx, 300, "none", 16.0);
        step(cx, 300, "block", 0.0);
        step(cx, 300, "block", 500.0);
    }

    #[gpui::test]
    fn a_page_that_does_not_move_is_not_built(cx: &mut gpui::TestAppContext) {
        let scene = planned(cx, [CARD; 3], false);
        let before = retained_counters(&scene, cx);
        crate::perf_counters::reset();
        scene.notified_draw(cx);
        scene.notified_draw(cx);
        let after = retained_counters(&scene, cx);
        assert_eq!(crate::perf_counters::snapshot().elements_built, 0);
        assert!(after.replays > before.replays, "{after:?}");
        assert_eq!(after.builds, before.builds);
        assert_eq!(after.lazy_builds, before.lazy_builds);
        assert_eq!(after.total_non_reusable(), 0, "{after:?}");
    }

    const CARD: &str = r#"{"height": 60}"#;
    const HOVER_CARD: &str = r##"{"height": 60, "hover": {"backgroundColor": "#aa0000"}}"##;

    /// A scroller of three cards, which are subtrees a frame could skip when the scroller is
    /// where it was, under a page that is not one since it holds a scroller.
    fn scroller_page() -> Vec<El> {
        let mut elements = vec![
            div(1, None, r#"{"display": "flex", "flexDirection": "column", "width": 400, "height": 300}"#),
            div(
                2,
                Some(1),
                r#"{"display": "flex", "flexDirection": "column", "width": 400, "height": 40, "overflowY": "auto"}"#,
            ),
        ];
        for card in [10, 20, 30] {
            elements.push(div(card, Some(2), r#"{"height": 30}"#));
            for line in 1..=2 {
                elements.push(div(card + line, Some(card), r#"{"height": 10}"#));
                elements.push(text(card * 10 + line, card + line, "some words"));
            }
        }
        elements
    }

    /// A scroller of boxes of one element each, which no frame skips on its own.
    fn boxes_page() -> Vec<El> {
        let mut elements = vec![
            div(1, None, r#"{"display": "flex", "flexDirection": "column", "width": 400, "height": 300}"#),
            div(
                2,
                Some(1),
                r#"{"display": "flex", "flexDirection": "column", "width": 400, "height": 40, "overflowY": "auto"}"#,
            ),
        ];
        for id in 10..16 {
            elements.push(div(id, Some(2), r#"{"height": 30}"#));
        }
        elements
    }

    /// A scene that skips what it can and backs off, as a window does outside a test.
    fn backing_off(cx: &mut gpui::TestAppContext, elements: Vec<El>) -> Scene {
        let scene = Scene::new(cx, elements);
        scene
            .window
            .update(cx, |view, _, _| {
                view.retain.set_planning(true);
                view.retain.set_verify(false);
                // A box of one element is a subtree to skip, unless this says it is not.
                view.retain.set_min_root(2);
            })
            .unwrap();
        scene
    }

    /// Draws `frames` frames and says for each whether it was recorded. A test app draws more
    /// than once when it flushes effects, so these are the frames the retention saw.
    fn frame_log(scene: &Scene, cx: &mut gpui::TestAppContext, draw: impl FnOnce(&Scene, &mut gpui::TestAppContext)) -> Vec<bool> {
        scene.window.update(cx, |view, _, _| view.retain.take_frame_log()).unwrap();
        draw(scene, cx);
        scene.window.update(cx, |view, _, _| view.retain.take_frame_log()).unwrap()
    }

    fn draws(frames: usize) -> impl FnOnce(&Scene, &mut gpui::TestAppContext) {
        move |scene, cx| (0..frames).for_each(|_| scene.notified_draw(cx))
    }

    #[gpui::test]
    fn a_page_with_nothing_to_skip_is_recorded_less_and_less_often(cx: &mut gpui::TestAppContext) {
        let scene = backing_off(cx, boxes_page());
        let log = frame_log(&scene, cx, draws(12));
        let recorded: Vec<usize> = (0..log.len()).filter(|at| log[*at]).collect();
        // Stretches of 1, 2, 4, 8 and 8 unrecorded frames between the recorded ones.
        let gaps: Vec<usize> = recorded.windows(2).map(|pair| pair[1] - pair[0] - 1).collect();
        assert_eq!(gaps, [1, 2, 4, 8, 8, 8][..gaps.len()], "{log:?}");
        assert!(gaps.len() >= 3, "{log:?}");
    }

    #[gpui::test]
    fn a_page_that_gains_an_element_is_recorded_at_once(cx: &mut gpui::TestAppContext) {
        let scene = backing_off(cx, boxes_page());
        let log = frame_log(&scene, cx, draws(8));
        assert!(!log[log.len() - 1], "in the middle of a stretch: {log:?}");
        {
            let mut tree = scene.tree.lock().unwrap();
            tree.create_element(99, "div".to_owned());
            let style = tree.styles.intern(br#"{"height": 30}"#).unwrap();
            tree.set_style(99, style);
            tree.append_child(2, 99);
        }
        let log = frame_log(&scene, cx, draws(1));
        assert!(log[0], "{log:?}");
    }

    #[gpui::test]
    fn a_page_with_a_subtree_to_skip_is_recorded_every_frame(cx: &mut gpui::TestAppContext) {
        let scene = backing_off(cx, page([CARD; 3]));
        let log = frame_log(&scene, cx, draws(12));
        assert!(log.iter().all(|recorded| *recorded), "{log:?}");
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn a_verified_page_is_recorded_every_frame(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, boxes_page());
        scene.window.update(cx, |view, _, _| view.retain.set_planning(true)).unwrap();
        let log = frame_log(&scene, cx, draws(12));
        assert!(log.iter().all(|recorded| *recorded), "{log:?}");
    }

    #[gpui::test]
    fn a_scroller_whose_cards_can_be_moved_is_recorded_every_frame_it_moves(cx: &mut gpui::TestAppContext) {
        let scene = backing_off(cx, scroller_page());
        scene.notified_draw(cx);
        scene.notified_draw(cx);
        let moving = frame_log(&scene, cx, |scene, cx| {
            (1..=12).for_each(|top| {
                scene
                    .window
                    .update(cx, |view, _, _| {
                        view.scroll_handles[&2].set_offset(gpui::point(gpui::px(0.), gpui::px(-(top as f32))));
                    })
                    .unwrap();
                scene.draw(cx);
            })
        });
        // The cards are not in the same place twice, and a frame can put them where they are.
        assert!(moving.iter().all(|recorded| *recorded), "{moving:?}");
    }

    #[gpui::test]
    fn frames_are_recorded_again_the_moment_the_scrollers_stop(cx: &mut gpui::TestAppContext) {
        // A scroller whose cards gpui was found not to be moving: they are built when it moves.
        let scene = backing_off(cx, scroller_page());
        scene.window.update(cx, |view, _, _| view.retain.stop_relocating()).unwrap();
        scene.notified_draw(cx);
        let scroll = |scene: &Scene, cx: &mut gpui::TestAppContext, top: f32| {
            scene
                .window
                .update(cx, |view, _, _| {
                    view.scroll_handles
                        .get(&2)
                        .expect("the scroller has a handle")
                        .set_offset(gpui::point(gpui::px(0.), gpui::px(-top)));
                })
                .unwrap();
            scene.draw(cx);
        };
        // Moving every frame, the cards are never in the same place twice: recorded to look,
        // 1, 2, 4 frames apart.
        let moving = frame_log(&scene, cx, |scene, cx| (1..=12).for_each(|top| scroll(scene, cx, top as f32)));
        assert!(moving.iter().filter(|recorded| !**recorded).count() >= 6, "{moving:?}");
        // Stopped, whatever the stretch it is in: the next frame is recorded, and the one after
        // replays the cards.
        let rest = moving.iter().rev().take_while(|recorded| !**recorded).count();
        let stopped = frame_log(&scene, cx, |scene, cx| scroll(scene, cx, 12.));
        assert!(stopped[0], "{moving:?} {stopped:?} {rest}");
        scene.notified_draw(cx);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        let before = retained_counters(&scene, cx);
        scene.notified_draw(cx);
        assert!(retained_counters(&scene, cx).replays > before.replays, "and the cards are replayed again");
    }

    #[test]
    fn roots_gpui_builds_again_after_a_scroll_are_not_planned_to_move_for_a_while() {
        let mut retain = Retain::new();
        retain.relocation.planned = 20;
        // Twenty planned, five put elsewhere and as many built again as were put: kept.
        retain.learn_relocation(5, 5);
        assert!(!retain.relocation.resting);
        retain.relocation.planned = 20;
        // Built again more often than put elsewhere: rests for 1, then 2, then 4 frames, up to 8,
        // counting the frame that follows the judged one, which rests too.
        let mut lazy = 5;
        for gap in [1, 2, 4, 8, 8] {
            lazy += 10;
            retain.relocation.planned = 20;
            retain.learn_relocation(lazy, 5);
            assert!(retain.relocation.resting, "{gap}: the frame after the one that was found built again");
            let rested = (0..gap + 3)
                .map(|_| {
                    retain.learn_relocation(lazy, 5);
                    retain.relocation.resting
                })
                .collect::<Vec<_>>();
            assert_eq!(rested.iter().filter(|resting| **resting).count(), gap - 1, "{gap}: {rested:?}");
            assert!(!rested[gap], "{gap}: looks again after the stretch: {rested:?}");
        }
        // And once the roots that were planned to move did, the next stretch starts from one again.
        retain.relocation.planned = 20;
        retain.learn_relocation(lazy, 100);
        assert_eq!(retain.relocation.gap, 0);
    }

    #[test]
    fn a_translate_after_a_burst_of_late_builds_ends_the_rest() {
        let cards = 7;
        let mut retain = Retain::new();
        retain.relocation.planned = 20;
        retain.relocation.late.push(cards);
        retain.learn_relocation(40, 5);
        assert!(retain.relocation.resting, "a burst of late builds rests");
        // Frames drawn by moving the roots of the scroller whose roots were built late happened since: the
        // next frames plan again, and the next burst starts from a stretch of one.
        retain.relocation.planned = 20;
        retain.relocation.late.push(cards);
        retain.relocation.translated.push(cards);
        retain.learn_relocation(80, 5);
        assert!(!retain.relocation.resting);
        assert_eq!((retain.relocation.gap, retain.relocation.rest), (0, 0));
        retain.relocation.planned = 20;
        retain.relocation.late.push(cards);
        retain.learn_relocation(120, 5);
        assert_eq!(retain.relocation.gap, 1, "no translate since: the back-off is kept for a page whose roots do not move");
        assert!(retain.relocation.resting);
    }

    #[test]
    fn a_translate_of_another_scroller_does_not_end_the_rest() {
        let (cards, elsewhere) = (7, 8);
        let mut retain = Retain::new();
        retain.relocation.planned = 20;
        retain.relocation.late.push(cards);
        retain.learn_relocation(40, 5);
        assert!(retain.relocation.resting);
        // A list or another scroller of the window moved in place, and the cards that cannot move were not part of it.
        retain.relocation.planned = 20;
        retain.relocation.late.push(cards);
        retain.relocation.translated.push(elsewhere);
        retain.learn_relocation(80, 5);
        assert_eq!(retain.relocation.gap, 2, "the stretch doubles as if nothing moved");
        assert!(retain.relocation.resting);
        // The roots that were built late belonged to no scroller: no translate proves they move.
        retain.relocation.planned = 20;
        retain.relocation.translated.push(cards);
        retain.learn_relocation(120, 5);
        assert_eq!(retain.relocation.gap, 4);
    }

    #[gpui::test]
    fn a_page_that_does_not_move_is_one_retainable_root(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, page([CARD; 3]));
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        let (inside, all) = scene.elements_in_roots(cx);
        assert_eq!(inside, all);
        assert_eq!(all, 1 + 3 * (1 + 3 * 2));
    }

    #[gpui::test]
    fn hovering_a_card_changes_it_and_leaves_the_rest(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, page([HOVER_CARD, CARD, CARD]));
        scene.settle(cx);
        scene.mouse_to(cx, 10);
        // The page is the spine and the hovered card builds; what is in the card does not inherit
        // its background, so its lines are reusable.
        assert_eq!(scene.roots(cx), vec![11, 12, 13, 20, 30]);
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![1], "it is still hovered, and builds as it did");
        scene.mouse_away(cx);
        assert_eq!(scene.roots(cx), vec![11, 12, 13, 20, 30], "its style went back");
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn a_hover_that_changes_what_children_inherit_changes_them_too(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(
            cx,
            page([r##"{"height": 60, "hover": {"color": "#ff0000"}}"##, CARD, CARD]),
        );
        scene.settle(cx);
        scene.mouse_to(cx, 10);
        assert_eq!(scene.roots(cx), vec![20, 30]);
        scene.mouse_away(cx);
        assert_eq!(scene.roots(cx), vec![20, 30]);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn a_color_the_page_hands_down_changes_everything_below_it(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, page([CARD; 3]));
        scene.settle(cx);
        scene.set_style(
            1,
            r##"{"display": "flex", "flexDirection": "column", "width": 400, "height": 300, "color": "#ffaa00"}"##,
        );
        scene.draw(cx);
        assert_eq!(scene.roots(cx), Vec::<u64>::new());
        scene.settle(cx);
        // A background is not inherited.
        scene.set_style(
            1,
            r##"{"display": "flex", "flexDirection": "column", "width": 400, "height": 300, "color": "#ffaa00", "backgroundColor": "#101010"}"##,
        );
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
    }

    #[gpui::test]
    fn a_card_that_sets_its_own_colour_is_not_changed_by_the_colour_of_the_page(cx: &mut gpui::TestAppContext) {
        const OWN: &str = r##"{"color": "#00aa44", "borderWidth": 3, "borderStyle": "solid", "borderColor": "currentColor"}"##;
        let scene = Scene::new(cx, page([OWN; 3]));
        scene.settle(cx);
        scene.set_style(
            1,
            r##"{"display": "flex", "flexDirection": "column", "width": 400, "height": 300, "color": "#ffaa00"}"##,
        );
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
    }

    #[gpui::test]
    fn a_card_whose_text_sets_its_own_colour_is_not_changed_by_the_colour_of_the_page(cx: &mut gpui::TestAppContext) {
        let mut elements = vec![div(
            1,
            None,
            r##"{"display": "flex", "flexWrap": "wrap", "width": 640, "color": "#223344"}"##,
        )];
        for card in [10, 20, 30] {
            elements.push(div(card, Some(1), r##"{"width": 140, "height": 60, "backgroundColor": "#335577"}"##));
            for line in 1..=2 {
                elements.push(div(card + line, Some(card), r##"{"height": 20}"##));
                let host = card * 10 + line;
                elements.push(typed(host, card + line, "span", r##"{"color": "#ffffff"}"##));
                elements.push(text(host * 10, host, "some words"));
            }
        }
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        scene.set_style(1, r##"{"display": "flex", "flexWrap": "wrap", "width": 640, "color": "#ffaa00"}"##);
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
    }

    #[gpui::test]
    fn what_text_inherits_from_the_page_changes_everything_below_it(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, page([CARD; 3]));
        scene.settle(cx);
        let page_style = |extra: &str| {
            format!(
                r##"{{"display": "flex", "flexDirection": "column", "width": 400, "height": 300, "color": "#223344", {extra}}}"##
            )
        };
        for (what, extra) in [
            ("an underline offset", r#""textUnderlineOffset": 3"#),
            ("variation settings", r#""fontVariationSettings": "\"wght\" 650""#),
            ("a text box trim", r#""textBox": "trim-both cap alphabetic""#),
            // An unset one of these in a transition or a motion below starts from it.
            ("a hidden visibility", r#""visibility": "hidden""#),
            ("a unitless line height", r#""lineHeight": 1.5"#),
            ("a pointer-events of none", r#""pointerEvents": "none""#),
            ("a border spacing", r#""borderSpacing": "3px 5px""#),
            // The start of a logical inline pair below it is the other side.
            ("a right to left direction", r#""direction": "rtl""#),
        ] {
            scene.set_style(1, &page_style(extra));
            scene.draw(cx);
            assert_eq!(scene.roots(cx), Vec::<u64>::new(), "{what}");
            scene.settle(cx);
            assert_eq!(scene.roots(cx), vec![1], "{what}");
        }
    }

    #[gpui::test]
    fn a_window_resize_changes_what_viewport_units_mean(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, page([r#"{"height": 60, "fontSize": "2vw"}"#, CARD, CARD]));
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        cx.simulate_window_resize(scene.window.into(), gpui::size(gpui::px(500.0), gpui::px(300.0)));
        scene.assert_sound(cx);
        assert_eq!(scene.roots(cx), Vec::<u64>::new(), "the viewport is in what everything inherits");
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn a_container_that_resizes_is_retained_with_what_reads_it_once_the_size_is_settled(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(div(40, Some(1), r#"{"width": 200, "height": 30, "containerType": "inline-size"}"#));
        elements.push(div(41, Some(40), r#"{"width": "50cqw", "height": 10}"#));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        // The size is part of the key of the container and of what is in it: a frame that finds
        // the container resized builds it, and the page above it.
        scene.set_style(40, r#"{"width": 100, "height": 30, "containerType": "inline-size"}"#);
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn a_parent_of_a_child_with_container_blocks_is_retained(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(div(40, Some(1), r#"{"width": 200, "height": 30, "containerType": "inline-size"}"#));
        elements.push(div(41, Some(40), r#"{"height": 10}"#));
        elements.push(div(42, Some(41), r#"{"height": 5, "@container": {"(min-width: 300px)": {"display": "none"}}}"#));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        scene.set_style(40, r#"{"width": 400, "height": 30, "containerType": "inline-size"}"#);
        scene.draw(cx);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn the_debug_report_names_what_a_frame_built_and_what_it_skipped(cx: &mut gpui::TestAppContext) {
        let scene = backing_off(cx, page([CARD; 3]));
        scene.window.update(cx, |view, _, _| view.retain.set_debug(true)).unwrap();
        let report = |cx: &mut gpui::TestAppContext| -> serde_json::Value {
            let report = scene
                .window
                .update(cx, |view, _, _| view.retain.debug_report(&scene.tree.lock().unwrap()))
                .unwrap();
            serde_json::from_str(&report).unwrap()
        };
        // The first frame builds all of the page, and calls its first element new.
        scene.draw(cx);
        let first = report(cx);
        assert_eq!(first["builtNodes"], 22, "{first}");
        assert_eq!(first["skippedRoots"], 0, "{first}");
        // Once it is settled the page is one skipped root.
        scene.settle(cx);
        let settled = report(cx);
        assert_eq!(settled["builtNodes"], 0, "{settled}");
        assert_eq!(settled["skippedRoots"], 1, "{settled}");
        assert_eq!(settled["skippedElements"], 22, "{settled}");
    }

    #[gpui::test]
    fn an_absolute_box_is_retained_with_the_positioned_box_that_places_it(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(div(40, Some(1), r#"{"position": "relative", "width": 100, "height": 30}"#));
        elements.push(div(41, Some(40), r#"{"height": 20}"#));
        elements.push(div(42, Some(41), r#"{"position": "absolute", "top": 0, "left": 0, "width": 10, "height": 10}"#));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        // The box is in the relative one, which is in the page: nothing is in the way.
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn an_absolute_box_with_no_positioned_ancestor_below_a_root_ends_the_roots_above_it(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(div(40, Some(1), r#"{"width": 100, "height": 30}"#));
        elements.push(div(41, Some(40), r#"{"height": 20}"#));
        elements.push(div(42, Some(41), r#"{"position": "absolute", "top": 0, "left": 0, "width": 10, "height": 10}"#));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        // Its containing block is above the page's children, so only the three cards are roots.
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
    }

    #[gpui::test]
    fn an_absolute_box_its_parent_places_is_a_root_and_follows_the_position_of_the_parent(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(div(40, Some(1), r#"{"position": "relative", "width": 100, "height": 30}"#));
        elements.push(div(42, Some(40), r#"{"position": "absolute", "top": 5, "left": 7, "width": 10, "height": 10}"#));
        for line in 1..=3 {
            elements.push(div(42 + line, Some(42), r#"{"height": 3}"#));
        }
        let scene = Scene::new(cx, elements);
        scene
            .window
            .update(cx, |view, _, _| {
                view.retain.set_planning(true);
                view.retain.set_verify(true);
                view.retain.set_min_root(2);
            })
            .unwrap();
        for _ in 0..4 {
            scene.notified_draw(cx);
        }
        let eligible = |cx: &mut gpui::TestAppContext| {
            scene.window.update(cx, |view, _, _| view.retain.records.get(&42).map(|record| record.eligible)).unwrap()
        };
        let top_left = |scene: &Scene| {
            let bounds = crate::automation::get_bounds(scene.window.window_id(), 42).expect("painted");
            (bounds.x, bounds.y)
        };
        // It is in the box that places it: a root, and not one that escapes.
        assert_eq!(eligible(cx), Some(true));
        assert_eq!(top_left(&scene), (7.0, 185.0));

        // The parent is no containing block any more: the box is placed against the page, and a frame
        // that replayed it where its parent put it would be one that the verifier finds.
        scene.set_style(40, r#"{"width": 100, "height": 30}"#);
        scene.draw(cx);
        assert_eq!(eligible(cx), Some(false));
        assert_eq!(top_left(&scene), (7.0, 5.0));

        scene.set_style(40, r#"{"position": "relative", "width": 100, "height": 30}"#);
        scene.draw(cx);
        scene.settle(cx);
        assert_eq!(eligible(cx), Some(true));
        assert_eq!(top_left(&scene), (7.0, 185.0));
    }

    #[gpui::test]
    fn an_animating_node_is_changed_every_frame_and_nothing_else_is(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(with(
            div(40, Some(1), r#"{"height": 30, "opacity": 0.2}"#),
            "motion",
            serde_json::json!({
                "generation": 1,
                "initial": { "opacity": 0.2 },
                "animate": { "opacity": 0.9 },
                "transition": { "duration": 600.0, "ease": "linear" }
            }),
        ));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        for _ in 0..5 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.draw(cx);
            assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        }
    }

    #[gpui::test]
    fn a_change_of_text_changes_the_line_that_holds_it_and_what_is_above(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, page([CARD; 3]));
        scene.settle(cx);
        scene.tree.lock().unwrap().set_text(string_id(101), "other words".to_owned());
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![12, 13, 20, 30]);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn focus_changes_the_focused_element_and_dims_the_other_focusable_ones(cx: &mut gpui::TestAppContext) {
        let focusable = |id, parent| {
            with(
                div(id, Some(parent), r##"{"height": 20, "focusVisible": {"outlineWidth": 2, "outlineColor": "#0000ff"}}"##),
                "tabIndex",
                serde_json::json!(0),
            )
        };
        let mut elements = page([CARD; 3]);
        elements.push(focusable(40, 1));
        elements.push(focusable(50, 1));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        scene.window.update(cx, |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
        crate::perf_counters::reset();
        // The inline draws of a test app are the frames that see the focus, so the counters
        // of those are what to look at, and that none of them built an unchanged element differently.
        scene.window.update(cx, |view, window, cx| view.request_focus(40, window, cx)).unwrap();
        scene.settle(cx);
        let reasons = crate::perf_counters::retain_reasons();
        let changed_by_focus = reasons.iter().find(|(reason, _)| reason == "changed:focus").map_or(0, |(_, count)| *count);
        // The focused one, and the other, which dims while a control is focus-visible.
        assert!(changed_by_focus >= 2, "{reasons:?}");
        assert_eq!(scene.roots(cx), vec![1]);
        scene.window.update(cx, |_, window, _| window.blur()).unwrap();
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    const HIDDEN_CARD: &str = r#"{"height": 60, "overflow": "hidden"}"#;

    /// `page` with lines taller than their card, so a hidden card has something to scroll.
    fn page_with_tall_lines(card_styles: [&'static str; 3]) -> Vec<El> {
        let mut elements = page(card_styles);
        for element in &mut elements {
            if element.style == r#"{"height": 10}"# {
                element.style = r#"{"height": 30}"#;
            }
        }
        elements
    }

    #[gpui::test]
    fn a_hidden_overflow_is_retained_until_script_moves_what_it_clips(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, page_with_tall_lines([HIDDEN_CARD, CARD, CARD]));
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1], "the clipping card is no obstacle");
        crate::perf_counters::reset();
        scene
            .window
            .update(cx, |view, _, _| {
                view.scroll_handles[&10].set_offset(gpui::point(gpui::px(0.0), gpui::px(-20.0)));
            })
            .unwrap();
        scene.draw(cx);
        // The card read a new offset, and its lines sit somewhere else because of it: they are
        // roots that a frame can put where they are, as the lines of a scroller are.
        assert_eq!(scene.roots(cx), vec![11, 12, 13, 20, 30]);
        assert_eq!(Scene::counted("changed:scroll"), 1);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    /// The page, and under it a label of the control `email`, then the control.
    fn labelled_input() -> Vec<El> {
        let mut elements = page([CARD; 3]);
        elements.push(with(div(40, Some(1), r#"{"height": 20}"#), "id", serde_json::json!("row")));
        elements.push(with(typed(41, 1, "label", r#"{"height": 10}"#), "htmlFor", serde_json::json!("email")));
        elements.push(text(42, 41, "Email"));
        elements.push(with(typed(43, 1, "input", r#"{"height": 20}"#), "id", serde_json::json!("email")));
        elements
    }

    #[gpui::test]
    fn a_label_is_retained_and_changes_when_the_control_it_names_stops_taking_its_click(
        cx: &mut gpui::TestAppContext,
    ) {
        let scene = Scene::new(cx, labelled_input());
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        crate::perf_counters::reset();
        scene.set_prop(43, "disabled", serde_json::json!(true));
        scene.draw(cx);
        // The label's own subtree is untouched. What it reads of the control is whether a click
        // on it goes anywhere, which is in its shape, and the shape of what it holds follows it.
        assert_eq!(scene.roots(cx), vec![10, 20, 30, 40]);
        assert_eq!(Scene::counted("changed:shape"), 2);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        scene.set_prop(43, "disabled", serde_json::json!(false));
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![10, 20, 30, 40]);
    }

    #[gpui::test]
    fn an_element_an_aria_reference_names_changes_when_the_reference_does(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(with(typed(40, 1, "div", r#"{"height": 20}"#), "id", serde_json::json!("hint")));
        elements.push(text(41, 40, "Be brief"));
        elements.push(typed(50, 1, "div", r#"{"height": 20}"#));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        crate::perf_counters::reset();
        scene.set_prop(50, "aria-describedby", serde_json::json!("hint"));
        scene.draw(cx);
        // 40 is named by 50 now and gets a node for it, with nothing of its own having changed.
        // Its text is keyed by the shape it sits in.
        assert_eq!(Scene::counted("changed:shape"), 2);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    fn icon(size: &'static str, motion: Option<serde_json::Value>) -> Vec<El> {
        let mut elements = page([CARD; 3]);
        elements.push(typed(40, 1, "svg", size));
        let mut circle = with(
            with(typed(41, 40, "circle", "{}"), "cx", serde_json::json!(12)),
            "r",
            serde_json::json!(6),
        );
        if let Some(motion) = motion {
            circle = with(circle, "motion", motion);
        }
        elements.push(circle);
        elements
    }

    const SMALL_ICON: &str = r##"{"width": 24, "height": 24, "color": "#336699"}"##;

    #[gpui::test]
    fn an_svg_is_retained_once_it_has_been_painted(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, icon(SMALL_ICON, None));
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        scene.set_prop(41, "r", serde_json::json!(8));
        scene.draw(cx);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn an_svg_whose_shapes_move_is_changed_every_frame_of_it(cx: &mut gpui::TestAppContext) {
        let elements = icon(
            SMALL_ICON,
            Some(serde_json::json!({
                "generation": 1,
                "initial": { "r": 2.0 },
                "animate": { "r": 10.0 },
                "transition": { "duration": 0.6, "ease": "linear" }
            })),
        );
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        crate::perf_counters::reset();
        for _ in 0..4 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.draw(cx);
            // The circle is never built as an element; its animated attributes reach the svg
            // as part of the XML, and the svg is the one that changes.
            assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        }
        assert!(Scene::counted("changed:shape") >= 4, "{:?}", crate::perf_counters::retain_reasons());
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(2000.0)).unwrap();
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1], "it came to rest");
    }

    #[gpui::test]
    fn an_svg_whose_shape_runs_a_css_animation_is_changed_every_frame_of_it(cx: &mut gpui::TestAppContext) {
        let mut elements = icon(SMALL_ICON, None);
        elements.iter_mut().find(|element| element.id == 41).unwrap().style =
            r#"{"animation": "grow 600ms linear"}"#;
        let scene = Scene::new(cx, elements);
        scene
            .window
            .update(cx, |view, _, _| {
                view.keyframes.define("grow", r#"{"from": {"r": 2}, "to": {"r": 10}}"#).unwrap();
            })
            .unwrap();
        scene.draw(cx);
        crate::perf_counters::reset();
        for _ in 0..4 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.draw(cx);
            // The circle is never built, so its animation is advanced by the svg writing it, and
            // the svg is the one that changes.
            assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        }
        assert!(Scene::counted("changed:shape") >= 4, "{:?}", crate::perf_counters::retain_reasons());
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(2000.0)).unwrap();
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1], "it came to rest");
    }

    #[gpui::test]
    fn an_svg_waiting_for_its_raster_is_built_again_when_the_raster_lands_and_not_every_frame(cx: &mut gpui::TestAppContext) {
        let scene = Scene::new(cx, icon(r#"{"width": 300, "height": 200}"#, None));
        crate::perf_counters::reset();
        scene.draw(cx);
        assert_eq!(Scene::counted("excluded:svg"), 0, "{:?}", crate::perf_counters::retain_reasons());
        assert_eq!(scene.roots(cx), vec![1], "the page is one root while the job runs");
        cx.run_until_parked();
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn an_img_is_retained_once_it_has_loaded_and_changes_when_script_hands_it_an_image(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut elements = page([CARD; 3]);
        elements.push(with(
            typed(40, 1, "img", r#"{"width": 16, "height": 16}"#),
            "src",
            serde_json::json!("data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20width%3D%2216%22%20height%3D%2216%22%2F%3E"),
        ));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
        crate::perf_counters::reset();
        scene
            .window
            .update(cx, |view, window, cx| {
                view.set_image_pixels(
                    40,
                    1,
                    1,
                    vec![255; 4],
                    crate::custom_elements::img::PixelFormat::Rgba,
                    window,
                    cx,
                )
                .unwrap();
            })
            .unwrap();
        // The app draws as soon as the image is set.
        scene.assert_sound(cx);
        // Nothing in the tree moved: the source is what the element keeps for itself.
        assert_eq!(Scene::counted("changed:shape"), 1, "{:?}", crate::perf_counters::retain_reasons());
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
        scene.settle(cx);
        assert_eq!(scene.roots(cx), vec![1]);
    }

    #[gpui::test]
    fn an_img_still_loading_and_a_code_block_are_never_retained(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD; 3]);
        elements.push(with(
            typed(40, 1, "img", r#"{"width": 16, "height": 16}"#),
            "src",
            serde_json::json!("blob:never-arrives"),
        ));
        elements.push(typed(41, 1, "code-block", r#"{"height": 20}"#));
        let scene = Scene::new(cx, elements);
        scene.settle(cx);
        crate::perf_counters::reset();
        scene.draw(cx);
        assert_eq!(Scene::counted("excluded:custom-element"), 2);
        assert_eq!(scene.roots(cx), vec![10, 20, 30]);
    }

    /// The sources of a frame over `tree` in which `motion` runs and `hovered` is under the pointer.
    fn sources_of<'a>(
        tree: &'a RetainedTree,
        focus: &'a crate::focus::FocusStyles,
        handles: &'a HashMap<u64, gpui::FocusHandle>,
        scrolls: &'a HashMap<u64, gpui::ScrollHandle>,
        hovered: &'a [u64],
        layout_only: bool,
    ) -> Sources<'a> {
        Sources {
            tree,
            hovered,
            hover_paint: Vec::new(),
            active: &[],
            focus,
            focusable: handles,
            scrolls,
            measured: Vec::new(),
            links: Vec::new(),
            commanded: Vec::new(),
            stacking_runs: Vec::new(),
            relevance: Vec::new(),
            customs: Vec::new(),
            motion: Vec::new(),
            dormant: &|_| false,
            clock_due: &|_| false,
            verdicts: 0,
            selection: 0,
            pass: 1,
            tally: Default::default(),
            relocations: 0,
            reference: false,
            layout_only,
        }
    }

    /// A page of `1 > 2 > (3, 4)` and `1 > 5`, with whatever `build` enters in a frame of it.
    struct Units {
        tree: RetainedTree,
        retain: Retain,
        inherited: Inherited,
        focus: crate::focus::FocusStyles,
        handles: HashMap<u64, gpui::FocusHandle>,
        scrolls: HashMap<u64, gpui::ScrollHandle>,
        /// The revision each element is entered with, 7 for those not edited.
        revisions: HashMap<u64, u64>,
        /// The custom elements the registry holds when a frame begins, with their `retain_state`.
        customs: Vec<(u64, Option<u64>)>,
        /// The elements with a run on a `z-index` or a `visibility` when a frame begins (`Sources::stacking_runs`).
        stacking_runs: Vec<(u64, u8)>,
        /// The elements that declare a hover that only paints, or hold one.
        patch_roots: FxHashSet<u64>,
        /// The elements whose style and parent's make them candidates for a box root.
        box_roots: FxHashSet<u64>,
        /// The elements their parent places, as `layout::containing_block::is_placed_by` says.
        placed: FxHashSet<u64>,
        /// The elements a hover restyled by paint, which the next preview and frame find.
        hover_paint: Vec<u64>,
    }

    impl Units {
        fn new() -> Self {
            let tree = tree_of(&[
                (1, None, "div", None),
                (2, Some(1), "div", None),
                (3, Some(2), "div", None),
                (4, Some(2), "div", None),
                (5, Some(1), "div", None),
            ]);
            let mut retain = Retain::new();
            retain.set_planning(true);
            Self {
                tree,
                retain,
                inherited: root_inherited(),
                focus: Default::default(),
                handles: HashMap::new(),
                scrolls: HashMap::new(),
                revisions: HashMap::new(),
                customs: Vec::new(),
                stacking_runs: Vec::new(),
                patch_roots: FxHashSet::default(),
                box_roots: FxHashSet::default(),
                placed: FxHashSet::default(),
                hover_paint: Vec::new(),
            }
        }

        /// The next frame finds `id` edited, as one that starts to run something is.
        fn edit(&mut self, id: u64) {
            *self.revisions.entry(id).or_insert(7) += 1;
        }

        /// A frame in which `hovered` is under the pointer, that `build` builds.
        fn frame(&mut self, hovered: &[u64], layout_only: bool, build: impl FnOnce(&mut Self)) {
            let mut sources = sources_of(&self.tree, &self.focus, &self.handles, &self.scrolls, hovered, layout_only);
            sources.customs = self.customs.clone();
            sources.hover_paint = std::mem::take(&mut self.hover_paint);
            sources.stacking_runs = self.stacking_runs.clone();
            self.retain.begin_frame(sources);
            build(self);
            self.retain.finish_frame();
        }

        fn enter(&mut self, id: u64) -> bool {
            let skipped = self.enter_in(id, None).is_some();
            if !skipped {
                self.retain.stacking(|| (None, true));
            }
            skipped
        }

        fn enter_in(&mut self, id: u64, scroller: Option<Scroller>) -> Option<Skip> {
            self.retain
                .enter(Entry {
                    id,
                    revision: self.revisions.get(&id).copied().unwrap_or(7),
                    inherited: &self.inherited,
                    stacking_root: true,
                    stacking_item: false,
                    placed_by_parent: self.placed.contains(&id),
                    atomic_root: false,
                    contents_overlay: None,
                    anchor_scope: false,
                    text_box_trim: Default::default(),
                    plain: true,
                    boxed: true,
                    container: None,
                    prekeyed: None,
                    scroller,
                    lift_run: &|| false,
                    patch_root: self.patch_roots.contains(&id),
                    box_root: self.box_roots.contains(&id),
                })
        }

        /// Builds the element `id` the way `build_element_in` does for a patch root, with `inside` building what is in it.
        /// Says whether it is one. Nothing if the frame
        /// skipped it, in which case the skip says whether it is and it is kept as one.
        fn patch_root(&mut self, id: u64, inside: impl FnOnce(&mut Self)) -> Option<bool> {
            if let Some(skip) = self.enter_in(id, None) {
                if skip.patch_root {
                    let env = crate::renderer::FrameEnv::for_test(self.inherited.clone(), skip.enter, web_time::Instant::now());
                    self.retain.add_patch_root(Unit { id, env });
                    if skip.box_root {
                        self.retain.note_box_root(id);
                    }
                }
                return None;
            }
            self.retain.stacking(|| (None, true));
            let enter = self.retain.begin_patch_root();
            inside(self);
            let recording = self.retain.exit();
            let hover = enter.zip(recording).filter(|(_, recording)| recording.patch_root);
            let is_patch_root = hover.is_some();
            if let Some((enter, recording)) = hover {
                let env = crate::renderer::FrameEnv::for_test(self.inherited.clone(), enter, web_time::Instant::now());
                self.retain.add_patch_root(Unit { id, env });
                if recording.box_root {
                    self.retain.note_box_root(id);
                }
            }
            Some(is_patch_root)
        }

        /// `patch_root`, with the `lift_z` and context the renderer decided for the element.
        fn patch_root_with(&mut self, id: u64, stacking: (Option<i32>, bool), inside: impl FnOnce(&mut Self)) -> Option<bool> {
            assert!(self.enter_in(id, None).is_none());
            self.retain.stacking(|| stacking);
            let enter = self.retain.begin_patch_root();
            inside(self);
            let recording = self.retain.exit();
            Some(enter.zip(recording).is_some_and(|(_, recording)| recording.patch_root))
        }

        /// Builds the element `id` the way `build_element_in` does for a box root that is no patch root, with `inside`
        /// building what is in it. Says whether it is one. Nothing if the frame skipped it, in which case the skip
        /// says whether it is and it is kept as one.
        fn box_root(&mut self, id: u64, inside: impl FnOnce(&mut Self)) -> Option<bool> {
            if let Some(skip) = self.enter_in(id, None) {
                if skip.box_root {
                    let env = crate::renderer::FrameEnv::for_test(self.inherited.clone(), skip.enter, web_time::Instant::now());
                    self.retain.add_box_root(Unit { id, env });
                }
                return None;
            }
            self.retain.stacking(|| (None, false));
            let enter = self.retain.begin_box_root();
            inside(self);
            let unrecorded = self.retain.unrecorded_box_root().is_some();
            let recording = self.retain.exit();
            let boxed = enter.filter(|_| unrecorded || recording.as_ref().is_some_and(|recording| recording.box_root));
            if let Some(enter) = boxed {
                let env = crate::renderer::FrameEnv::for_test(self.inherited.clone(), enter, web_time::Instant::now());
                self.retain.add_box_root(Unit { id, env });
            }
            Some(boxed.is_some())
        }

        /// Builds the element `id` the way `build_element_in` does, with `inside` building what is
        /// in it. Says whether the element was begun as a unit, and if so whether what was built
        /// is one. Nothing if the frame skipped it.
        fn element(&mut self, id: u64, motion: Option<bool>, inside: impl FnOnce(&mut Self)) -> Option<bool> {
            if self.enter(id) {
                return None;
            }
            let enter = self.retain.begin_unit(true);
            if let Some(paints_only) = motion {
                self.retain.dynamic(Dynamic::Animation);
                self.retain.paints_only(paints_only);
            }
            inside(self);
            let unit = enter.map(|enter| (enter, self.retain.end_unit().is_some()));
            if let Some((enter, true)) = unit {
                let env = crate::renderer::FrameEnv::for_test(self.inherited.clone(), enter, web_time::Instant::now());
                self.retain.add_unit(Unit { id, env });
            }
            self.retain.exit();
            unit.map(|(_, built)| built)
        }

        /// Builds the scroller `id` the way `build_element_in` does for an anchor, with `inside` building what is in it.
        /// Says whether it is one. Nothing if the frame skipped it.
        fn anchor(&mut self, id: u64, inside: impl FnOnce(&mut Self)) -> Option<bool> {
            if self.enter(id) {
                return None;
            }
            let enter = self.retain.begin_anchor(true);
            inside(self);
            self.retain.exclude(Exclusion::Scroller);
            let anchored = enter.filter(|_| self.retain.end_anchor().is_some());
            if let Some(enter) = anchored {
                let env = crate::renderer::FrameEnv::for_test(self.inherited.clone(), enter, web_time::Instant::now());
                self.retain.add_anchor(Unit { id, env });
            }
            self.retain.exit();
            Some(anchored.is_some())
        }

        fn leaf(&mut self, id: u64) {
            self.element(id, None, |_| {});
        }

        fn ids(&self) -> Vec<u64> {
            self.retain.units().iter().map(|unit| unit.id).collect()
        }

        /// The sources of a frame that nothing but time moved.
        fn sources(&self) -> Sources<'_> {
            sources_of(&self.tree, &self.focus, &self.handles, &self.scrolls, &[], false)
        }

        fn preview(&self, hovered: &[u64], scroll_animating: bool) -> Result<Vec<u64>, Unpatchable> {
            let mut sources = sources_of(&self.tree, &self.focus, &self.handles, &self.scrolls, hovered, false);
            sources.hover_paint = self.hover_paint.clone();
            self.retain.preview(&sources, scroll_animating, false)
        }

        /// The page, with 2 and 4 running something (whether it only paints, if so).
        fn page(&mut self, hovered: &[u64], two: Option<bool>, four: Option<bool>) {
            self.pass(hovered, false, two, four);
        }

        fn pass(&mut self, hovered: &[u64], layout_only: bool, two: Option<bool>, four: Option<bool>) {
            self.frame(hovered, layout_only, |page| {
                page.element(1, None, |page| {
                    page.element(2, two, |page| {
                        page.leaf(3);
                        page.element(4, four, |_| {});
                    });
                    page.leaf(5);
                });
            });
        }
    }

    /// A frame of the page in which 2 is entered inside `scroller`, with the skip it got.
    fn page_in(page: &mut Units, layout_only: bool, scroller: Option<Scroller>) -> Option<Skip> {
        let mut skip = None;
        page.frame(&[], layout_only, |page| {
            page.element(1, None, |page| {
                skip = page.enter_in(2, scroller);
                if skip.is_none() {
                    page.retain.stacking(|| (None, true));
                    page.leaf(3);
                    page.leaf(4);
                    page.retain.exit();
                }
            });
        });
        skip
    }

    #[test]
    fn a_scroller_that_is_no_list_records_three_viewports_once_it_is_laid_out_and_less_before() {
        let window = gpui::WindowId::from(4);
        let handle = gpui::ScrollHandle::new();
        let window_size = gpui::size(gpui::px(1000.0), gpui::px(600.0));
        // Not laid out: the window is the viewport, and the axes the style scrolls are the ones it moves along;
        // the band is half of it, not the three viewports of a scroller that is laid out.
        let unlaid = Scroller::of(&handle, window, window_size, gpui::point(false, true)).unwrap();
        assert_eq!(unlaid.overscan, gpui::px(600.0 * 0.5));
        let across = Scroller::of(&handle, window, window_size, gpui::point(true, true)).unwrap();
        assert_eq!(across.overscan, gpui::px(1000.0 * 0.5), "the larger side, as it scrolls both ways");
    }

    #[test]
    fn a_list_records_its_rows_to_cover_the_travel_of_a_row_that_is_shown() {
        let window = gpui::WindowId::from(4);
        let list = Scroller::of_list(window, 0, gpui::size(gpui::px(900.0), gpui::px(780.0)), gpui::px(512.0), gpui::size(gpui::px(1000.0), gpui::px(600.0)));
        // Built at the far side of the overdraw, a row of at most `ROOT_VIEWPORTS` viewports is shown until it
        // leaves across the viewport.
        assert_eq!(list.overscan, gpui::px(780.0 * 3.0 + 512.0));
        let unlaid = Scroller::of_list(window, 0, gpui::size(gpui::px(0.0), gpui::px(0.0)), gpui::px(512.0), gpui::size(gpui::px(1000.0), gpui::px(600.0)));
        assert_eq!(unlaid.overscan, gpui::px(600.0 * 3.0 + 512.0));
    }

    #[test]
    fn a_pass_that_only_lays_out_skips_a_root_with_the_overscan_it_was_wrapped_with() {
        let window = gpui::WindowId::from(1);
        let list = Scroller { window, viewport: gpui::size(gpui::px(900.0), gpui::px(780.0)), overscan: gpui::px(390.0), div: false, key: 0 };
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        let mut page = Units::new();
        // A list laid out empty is no scroller, and the entry is wrapped to stay where it is.
        assert!(page_in(&mut page, true, None).is_none());
        // The page is edited, so the frames that follow enter the entry.
        page.edit(1);
        let skip = page_in(&mut page, true, Some(list)).expect("the entry is skipped");
        assert_eq!(skip.overscan, None, "gpui would refuse a layout record that is relocatable when it was not recorded to be");
        // A pass that paints is not held to it.
        page.edit(1);
        let skip = page_in(&mut page, false, Some(list)).expect("the entry is skipped");
        assert_eq!(skip.overscan, Some(gpui::px(390.0)));
    }

    #[test]
    fn a_box_of_a_div_scroller_whose_content_reaches_past_it_by_more_than_the_roots_budget_is_not_moved() {
        let window = gpui::WindowId::from(3);
        let viewport = gpui::size(gpui::px(800.0), gpui::px(600.0));
        let scroller = |div| Scroller { window, viewport, overscan: gpui::px(1800.0), div, key: 0 };
        let past = |id: u64, height: f64| {
            let mut bounds = crate::automation::ElementBounds::plain(0.0, 0.0, 800.0, 600.0);
            bounds.overflow_height = height;
            crate::automation::set_bounds(window, id, bounds);
        };
        // Window-sized and holding a page of 54 000: the spine, as the body of a document is.
        past(2, 54000.0);
        assert_eq!(scroller(true).fits(2), Some(false));
        // A few pixels of text past a fixed box is no reason: still a root.
        past(3, 6.0);
        assert_eq!(scroller(true).fits(3), Some(true));
        // The rows of a list are not judged by what they hold past them.
        assert_eq!(scroller(false).fits(2), Some(true));
        // A box that has not painted has no figure: neither.
        assert_eq!(scroller(true).fits(4), None);
    }

    #[test]
    fn the_content_under_a_scroller_first_found_in_a_painted_frame_is_still_recorded_to_be_moved() {
        let window = gpui::WindowId::from(2);
        let list = Scroller { window, viewport: gpui::size(gpui::px(900.0), gpui::px(780.0)), overscan: gpui::px(390.0), div: false, key: 0 };
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        let mut page = Units::new();
        assert!(page_in(&mut page, false, Some(list)).is_none());
        // 2 is built in the frame that finds the handle of the scroller, at its origin, and recorded: a handle
        // that is new is not a scroll, so what is under it is not moved.
        page.scrolls.insert(1, gpui::ScrollHandle::new());
        page.edit(1);
        page.edit(2);
        assert!(page_in(&mut page, false, Some(list)).is_none(), "2 was edited");
        assert!(!page.retain.deltas.scrolled.contains(&1));
        page.edit(1);
        let skip = page_in(&mut page, false, Some(list)).expect("the frame after skips the record the frame that found the handle made");
        assert_eq!(skip.overscan, Some(gpui::px(390.0)), "recorded to be moved by the scroller");
        // The first scroll puts it elsewhere instead of building it.
        page.scrolls[&1].set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        page.edit(1);
        assert!(page_in(&mut page, false, Some(list)).is_some(), "relocated, not built");
        assert!(page.retain.deltas.scrolled.contains(&1));
    }

    #[test]
    fn a_record_made_to_be_moved_is_built_again_where_its_scroller_moves_nothing_now() {
        let window = gpui::WindowId::from(3);
        let list = Scroller { window, viewport: gpui::size(gpui::px(900.0), gpui::px(780.0)), overscan: gpui::px(390.0), div: false, key: 0 };
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        let mut page = Units::new();
        assert!(page_in(&mut page, false, Some(list)).is_none());
        page.edit(1);
        let skip = page_in(&mut page, false, Some(list)).expect("skipped while the scroller can move it");
        assert_eq!(skip.overscan, Some(gpui::px(390.0)));
        // The scroller laid out with nothing to scroll (`Scroller::of`): gpui keeps the overscan and the handles of
        // what it recorded to be moved, which a build that is not asked to move it leaves out.
        page.edit(1);
        assert!(page_in(&mut page, false, None).is_none(), "built, to be recorded as it is now");
        page.edit(1);
        let skip = page_in(&mut page, false, None).expect("the build recorded it where it stays");
        assert_eq!(skip.overscan, None);
    }

    #[test]
    fn a_patch_root_of_a_div_scroller_that_does_not_fit_is_recorded_and_skipped_where_it_stays_and_a_plain_box_is_the_spine() {
        let window = gpui::WindowId::from(7);
        let scroller = Scroller { window, viewport: gpui::size(gpui::px(800.0), gpui::px(600.0)), overscan: gpui::px(1800.0), div: true, key: 0 };
        let mut bounds = crate::automation::ElementBounds::plain(0.0, 0.0, 800.0, 600.0);
        bounds.overflow_height = 54000.0;
        crate::automation::set_bounds(window, 2, bounds);
        let mut plain = Units::new();
        assert!(page_in(&mut plain, false, Some(scroller)).is_none());
        plain.edit(1);
        assert!(page_in(&mut plain, false, Some(scroller)).is_none(), "a plain box that big is the spine of the roots below it: built");
        let mut page = Units::new();
        page.patch_roots.insert(2);
        assert!(page_in(&mut page, false, Some(scroller)).is_none());
        page.edit(1);
        let skip = page_in(&mut page, false, Some(scroller)).expect("a patch root too big to be moved is a root that stays: the frame that moves nothing skips it");
        assert_eq!(skip.overscan, None, "and it is not recorded to be moved");
        // A frame that moves its scroller builds it: what gpui would put elsewhere is a recording of the root that fits.
        page.scrolls.insert(1, gpui::ScrollHandle::new());
        page.edit(1);
        page.edit(2);
        assert!(page_in(&mut page, false, Some(scroller)).is_none(), "2 was edited");
        page.edit(1);
        assert!(page_in(&mut page, false, Some(scroller)).is_some());
        page.scrolls[&1].set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        page.edit(1);
        assert!(page_in(&mut page, false, Some(scroller)).is_none(), "built where the scroller moved it");
    }

    /// The skip a few frames of `1 > 2 > (3, 4)` leave of 2, in `scroller`, when 3 is a patch root that a hover makes and 2 is built as
    /// `layer` says: whether 2 clips, forms a stacking context or lifts itself, or paints no layer of its own.
    fn skip_of_box_over_hover_root(layer: &str, scroller: Option<Scroller>) -> Option<Skip> {
        let mut page = Units::new();
        page.patch_roots.insert(3);
        let mut skip = None;
        for _ in 0..3 {
            page.edit(1);
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    skip = page.enter_in(2, scroller);
                    if skip.is_none() {
                        match layer {
                            "clip" => {
                                page.retain.stacking(|| (None, false));
                                page.retain.clips(true);
                            }
                            "context" => page.retain.stacking(|| (None, true)),
                            "lift" => page.retain.stacking(|| (Some(0), false)),
                            _ => page.retain.stacking(|| (None, false)),
                        }
                        page.patch_root(3, |_| {});
                        page.leaf(4);
                        page.retain.exit();
                    }
                });
            });
        }
        skip
    }

    #[test]
    fn a_box_of_a_scroller_that_holds_a_hover_patch_root_is_its_spine_unless_it_paints_a_layer_of_its_own() {
        let window = gpui::WindowId::from(9);
        let scroller = Scroller { window, viewport: gpui::size(gpui::px(800.0), gpui::px(600.0)), overscan: gpui::px(1800.0), div: true, key: 0 };
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        // gpui records no root in a recording that a scroller moves, so a plain box around the patch root is built, and the root is the one that moves.
        assert!(skip_of_box_over_hover_root("none", Some(scroller)).is_none(), "the spine of the patch root is built");
        for layer in ["clip", "context", "lift"] {
            assert!(skip_of_box_over_hover_root(layer, Some(scroller)).is_some(), "a box that paints a {layer} stays the root it is");
        }
        // Where no scroller moves it, a root can hold roots.
        assert!(skip_of_box_over_hover_root("none", None).is_some());
        // Too big to be moved it is the spine as any plain box is, and where it is a root that moves it is not built.
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 5000.0));
        assert!(skip_of_box_over_hover_root("none", Some(scroller)).is_none());
    }

    /// A frame of the page in which 3, inside the root 2 of the scroller, runs a loop that paints, and `culled` says whether
    /// the frame finds it dormant. Gives the skip of 2.
    fn animated_page(page: &mut Units, scroller: Scroller, culled: bool, runs: bool) -> Option<Skip> {
        let ask = move |id: u64| id == 3 && culled;
        let mut sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
        sources.dormant = &ask;
        page.retain.begin_frame(sources);
        let mut skip = None;
        page.element(1, None, |page| {
            skip = page.enter_in(2, Some(scroller));
            if skip.is_none() {
                page.retain.stacking(|| (None, true));
                page.element(3, runs.then_some(true), |_| {});
                page.leaf(4);
                page.retain.exit();
            }
        });
        page.retain.finish_frame();
        skip
    }

    #[test]
    fn a_root_that_holds_a_loop_is_recorded_to_be_culled_at_the_clip_of_its_scroller_and_not_past_it() {
        let window = gpui::WindowId::from(8);
        let scroller = Scroller { window, viewport: gpui::size(gpui::px(800.0), gpui::px(600.0)), overscan: gpui::px(1800.0), div: true, key: 0 };
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        for (runs, overscan) in [(false, Some(gpui::px(1800.0))), (true, None)] {
            let mut page = Units::new();
            assert!(animated_page(&mut page, scroller, false, runs).is_none());
            // The loop is found dormant (culled, and it only paints): the root around it is skipped. A band of overscan around the clip
            // keeps what is in it from being culled, so a loop in it would never be dormant and the root would be built by every frame.
            let skip = (0..3)
                .find_map(|_| {
                    page.edit(1);
                    animated_page(&mut page, scroller, runs, runs)
                }).expect("skipped");
            assert_eq!(skip.overscan, overscan, "a loop runs: {runs}");
        }
    }

    /// A frame of the page in which 2 holds the content a read forces (`forced`) or skips, edited so that it is
    /// built. Says whether 3 and 4 were skipped with their records.
    fn host_frame(page: &mut Units, hovered: &[u64], layout_only: bool, forced: bool) -> [bool; 2] {
        let mut skipped = [false; 2];
        page.edit(1);
        page.edit(2);
        page.frame(hovered, layout_only, |page| {
            page.element(1, None, |page| {
                page.element(2, None, |page| {
                    if forced {
                        page.retain.forced_host();
                        page.retain.show_content(2);
                        for (child, skipped) in [3, 4].into_iter().zip(&mut skipped) {
                            *skipped = page.enter(child);
                            if !*skipped {
                                page.retain.exit();
                            }
                        }
                    } else {
                        page.retain.skip_content(&page.tree, 2);
                    }
                });
            });
        });
        skipped
    }

    #[test]
    fn a_frame_that_skips_content_keeps_the_records_of_what_a_read_forced() {
        let mut page = Units::new();
        assert_eq!(host_frame(&mut page, &[], true, true), [false, false], "built whole");
        assert_eq!(host_frame(&mut page, &[], false, false), [false, false]);
        assert!(page.retain.records.contains_key(&3) && page.retain.records.contains_key(&4));
        assert_eq!(host_frame(&mut page, &[], true, true), [true, true], "the pass that forces it skips both");
        assert_eq!(host_frame(&mut page, &[], false, false), [false, false]);
        assert_eq!(host_frame(&mut page, &[], true, true), [true, true], "however many draws come first");

        // A record of a build that was not forced goes when the content begins to skip.
        let mut page = Units::new();
        page.page(&[], None, None);
        host_frame(&mut page, &[], false, false);
        assert!(!page.retain.records.contains_key(&3) && !page.retain.records.contains_key(&4));
        assert_eq!(host_frame(&mut page, &[], true, true), [false, false]);
    }

    #[test]
    fn what_changes_under_content_a_frame_skips_is_not_replayed_when_a_read_forces_it() {
        let mut page = Units::new();
        host_frame(&mut page, &[], true, true);
        // The pointer moves onto 3 in the frame that begins to skip the content.
        host_frame(&mut page, &[3], false, false);
        assert!(!page.retain.records.contains_key(&3), "it changed");
        assert!(page.retain.records.contains_key(&4), "and 4 did not");
        assert_eq!(host_frame(&mut page, &[3], true, true), [false, true]);

        // It moves onto 4 in a frame after that skipped the content.
        host_frame(&mut page, &[3], false, false);
        assert!(page.retain.records.contains_key(&3) && page.retain.records.contains_key(&4));
        host_frame(&mut page, &[4], false, false);
        assert!(!page.retain.records.contains_key(&3) && !page.retain.records.contains_key(&4), "3 is no longer hovered, and 4 is");
        assert!(page.retain.records.contains_key(&2), "the host is built by every frame");
        assert_eq!(host_frame(&mut page, &[4], true, true), [false, false]);
    }

    #[test]
    fn a_custom_element_the_build_made_is_not_a_change_in_the_frame_after() {
        let mut page = Units::new();
        page.page(&[], None, None);
        // The registry did not hold 3 when that frame began, and the build made it.
        page.frame(&[], false, |page| page.retain.custom_built(3, Some(9)));
        page.customs = vec![(3, Some(9))];
        page.page(&[], None, None);
        assert!(!page.retain.deltas.spine.contains(&3), "{:?}", page.retain.deltas.spine);
        // One that paints on to another state is.
        page.customs = vec![(3, Some(10))];
        page.page(&[], None, None);
        assert!(page.retain.deltas.spine.contains(&3));
    }

    #[test]
    fn a_scroller_first_found_at_its_origin_is_not_scrolled() {
        let mut page = Units::new();
        page.pass(&[], true, None, None);
        page.scrolls.insert(2, gpui::ScrollHandle::new());
        page.pass(&[], true, None, None);
        assert!(!page.retain.deltas.scrolled.contains(&2));
        assert!(!page.retain.deltas.spine.contains(&2), "{:?}", page.retain.deltas.spine);
        assert!(page.retain.seen.scrolls.contains_key(&2), "the frame after compares with it");
        // It moves, and is scrolled.
        page.scrolls[&2].set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        page.pass(&[], true, None, None);
        assert!(page.retain.deltas.scrolled.contains(&2));
        // One that is first found away from its origin is scrolled.
        let moved = gpui::ScrollHandle::new();
        moved.set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        page.scrolls.insert(5, moved);
        page.pass(&[], true, None, None);
        assert!(page.retain.deltas.scrolled.contains(&5));

        // A frame that paints finds them the same: at the origin is not a change, away from it is.
        page.scrolls.insert(3, gpui::ScrollHandle::new());
        let moved = gpui::ScrollHandle::new();
        moved.set_offset(gpui::point(gpui::px(-8.0), gpui::px(0.0)));
        page.scrolls.insert(6, moved);
        page.page(&[], None, None);
        assert!(!page.retain.deltas.scrolled.contains(&3));
        assert!(!page.retain.deltas.spine.contains(&3), "{:?}", page.retain.deltas.spine);
        assert!(page.retain.deltas.scrolled.contains(&6));
        page.scrolls[&3].set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        page.page(&[], None, None);
        assert!(page.retain.deltas.scrolled.contains(&3), "its first scroll is the change");
    }

    #[test]
    fn a_scroller_whose_content_a_frame_moved_in_place_is_where_the_next_frame_finds_it() {
        let mut page = Units::new();
        page.scrolls.insert(2, gpui::ScrollHandle::new());
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        // A wheel moves the content and a frame that builds nothing shows it.
        page.scrolls[&2].set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Sourced), "the frame shown has the scroller where it was");
        let key = page.scrolls[&2].scroll_key();
        page.retain.note_scrolls_translated(&page.scrolls, key);
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the scroll is the frame shown's now");
        // The offset that moves again is a change again.
        page.scrolls[&2].set_offset(gpui::point(gpui::px(0.0), gpui::px(-80.0)));
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Sourced));
    }

    #[test]
    fn a_translate_notes_the_scroller_it_moved_and_not_another_so_the_next_frame_finds_the_other_moved() {
        let mut page = Units::new();
        page.scrolls.insert(2, gpui::ScrollHandle::new());
        page.scrolls.insert(3, gpui::ScrollHandle::new());
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        // A wheel moves the scroller 2, and a script the scroller 3, inside a root gpui records and knows nothing of.
        page.scrolls[&2].set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        page.scrolls[&3].set_offset(gpui::point(gpui::px(0.0), gpui::px(-12.0)));
        let key = page.scrolls[&2].scroll_key();
        assert!(page.retain.sources_changed(&page.sources(), Some(key)), "the scroll of the other is an edit");
        page.retain.note_scrolls_translated(&page.scrolls, key);
        assert_eq!(page.retain.seen.scrolls[&2], offset_bits(&page.scrolls[&2]), "the scroller the translate moved is the frame shown's now");
        assert_ne!(page.retain.seen.scrolls[&3], offset_bits(&page.scrolls[&3]), "the other keeps the offset the frame shown had");
        assert!(page.retain.sources_changed(&page.sources(), Some(key)), "a translate does not show it");
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Sourced), "and the next frame finds it moved");
    }

    #[test]
    fn a_tick_that_only_runs_the_animation_of_a_unit_previews_that_unit() {
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        assert_eq!(page.ids(), Vec::<u64>::new(), "an element is a unit once a build found it running");
        page.page(&[], Some(true), None);
        assert_eq!(page.ids(), vec![2]);
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        let (unbuilt, seen) = (sorted(&page.retain.unbuilt), page.retain.seen.hovered.clone());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "a preview takes nothing from the next one");
        assert_eq!((sorted(&page.retain.unbuilt), page.retain.seen.hovered.clone()), (unbuilt, seen));
        // The frame that follows finds what the preview found.
        page.page(&[], Some(true), None);
        assert_eq!(page.ids(), vec![2]);
    }

    #[test]
    fn a_unit_whose_animation_ended_in_the_last_frame_is_not_patched() {
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        // The frame that finds the animation over is still built as the unit the frame before
        // found, and a source goes on saying that the element runs something (an SVG shape with
        // an animation that holds its end value does): the next frame builds it as no unit.
        page.page(&[], None, None);
        assert_eq!(page.ids(), vec![2]);
        let mut sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
        sources.motion = vec![2];
        assert_eq!(page.retain.preview(&sources, false, false), Err(Unpatchable::Ended(2)));
        page.page(&[], None, None);
        assert_eq!(page.ids(), Vec::<u64>::new());
    }

    #[test]
    fn a_unit_is_the_outermost_element_that_runs_something_that_only_paints() {
        let mut page = Units::new();
        page.page(&[], Some(true), Some(true));
        page.page(&[], Some(true), Some(true));
        assert_eq!(page.ids(), vec![2], "the element inside it is part of it");
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
    }

    #[test]
    fn an_element_whose_animation_moves_what_it_lays_out_is_not_a_unit() {
        let mut page = Units::new();
        page.page(&[], Some(false), None);
        page.page(&[], Some(false), None);
        assert_eq!(page.ids(), Vec::<u64>::new());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::LayoutAnimation)));
        // One inside the one that lays out is the unit.
        page.edit(4);
        page.page(&[], Some(false), Some(true));
        page.page(&[], Some(false), Some(true));
        assert_eq!(page.ids(), vec![4]);
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::LayoutAnimation)));
    }

    #[test]
    fn an_element_with_more_elements_than_a_unit_may_hold_is_not_one() {
        let mut page = Units::new();
        let big = |page: &mut Units| {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |page| {
                        for id in 100..100 + UNIT_MAX_ELEMENTS as u64 {
                            page.leaf(id);
                        }
                    });
                });
            });
        };
        crate::perf_counters::reset();
        big(&mut page);
        big(&mut page);
        assert_eq!(page.ids(), Vec::<u64>::new());
        assert_eq!(crate::perf_counters::snapshot().units_oversized, 1);
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::TooLarge)));
    }

    #[test]
    fn what_a_patch_could_not_repeat_makes_what_holds_it_no_unit() {
        let holds: [(&str, fn(&mut Retain), Refusal); 4] = [
            ("an exclusion", |retain| retain.exclude(Exclusion::Scroller), Refusal::ExcludedBelow(Exclusion::Scroller)),
            ("a scroll", |retain| retain.scroll(gpui::point(gpui::px(0.0), gpui::px(-4.0))), Refusal::Scrolls),
            ("a lifted element", |retain| retain.stacking(|| (Some(1), false)), Refusal::Lifts),
            ("an absolute box against a parent outside", |retain| retain.containing_block(false, true), Refusal::Escapes),
        ];
        for (what, note, refusal) in holds {
            let mut page = Units::new();
            page.page(&[], Some(true), None);
            let mut unit = None;
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    unit = page.element(2, Some(true), |page| {
                        // Nothing it holds is handed to a stacking context of its own.
                        page.retain.stacking(|| (None, false));
                        page.leaf(3);
                        page.element(4, None, |page| note(&mut page.retain));
                    });
                    page.leaf(5);
                });
            });
            assert_eq!(unit, Some(false), "{what}: begun as a unit, and not one when it was built");
            assert_eq!(page.ids(), Vec::<u64>::new(), "{what}");
            assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(refusal)), "{what}: the tick says why");
        }
        // A lifted element with the relevance watch below it, and nothing lifted out of it, is no `Lifts` refusal.
        let mut page = Units::new();
        for _ in 0..2 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |page| {
                        page.retain.stacking(|| (Some(1), false));
                        page.leaf(3);
                        page.element(4, None, |page| page.retain.watches_relevance());
                    });
                });
            });
        }
        assert_ne!(page.retain.records[&2].refusal, Some(Refusal::Lifts), "a watch below a lifted element is not a lift out of it");
        // The same page without any of them has its unit.
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        assert_eq!(page.ids(), vec![2]);
    }

    #[test]
    fn an_excluded_element_is_no_unit_and_a_tick_says_why() {
        let mut page = Units::new();
        for _ in 0..2 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |page| page.retain.exclude(Exclusion::Sticky));
                });
            });
        }
        assert_eq!(page.ids(), Vec::<u64>::new());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::Excluded(Exclusion::Sticky))));
    }

    #[test]
    fn an_absolute_element_is_a_unit_and_so_is_one_that_holds_the_box_it_is_a_containing_block_of() {
        // Absolute against a block outside it, with an absolute box of its own inside.
        let mut page = Units::new();
        for _ in 0..2 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |page| {
                        page.retain.containing_block(true, true);
                        page.element(3, None, |page| page.retain.containing_block(false, true));
                    });
                });
            });
        }
        assert_eq!(page.ids(), vec![2]);
        assert!(page.preview(&[], false).is_ok());
        // The page does not skip it: gpui builds an absolute box whole in every frame, as it
        // keeps no recording of what a box outside places.
        assert!(!page.retain.records.get(&2).unwrap().eligible);
        assert!(page.retain.records.get(&2).unwrap().unit_eligible);
    }

    #[test]
    fn a_sibling_inserted_before_a_root_leaves_it_skipped_and_a_parent_that_changed_does_not() {
        // The parent is edited in each frame, as a child added to it edits it, so that the frame enters 2.
        let skipped = |page: &mut Units, before: Option<u64>| {
            let mut skipped = false;
            page.edit(1);
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    if let Some(id) = before {
                        page.leaf(id);
                    }
                    skipped = page.enter(2);
                    if !skipped {
                        page.leaf(3);
                        page.retain.exit();
                    }
                });
            });
            skipped
        };
        let mut page = Units::new();
        assert!(!skipped(&mut page, None), "the first build");
        assert!(skipped(&mut page, None), "nothing changed");
        assert!(skipped(&mut page, Some(5)), "a sibling in front of 2 moves its place among its siblings, which its key does not say");
        assert!(skipped(&mut page, None), "and the sibling gone again");
        page.placed.insert(1);
        assert!(!skipped(&mut page, Some(5)), "a parent whose shape changed hands another shape down");
    }

    #[test]
    fn an_element_is_built_again_when_its_parent_stops_placing_it() {
        let skipped = |page: &mut Units| {
            let mut skipped = false;
            // The page is built whole, so that 2 is entered.
            page.edit(1);
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    skipped = page.enter(2);
                    if !skipped {
                        page.leaf(3);
                        page.retain.exit();
                    }
                });
            });
            skipped
        };
        // The same element at the same revision, with nothing else changed.
        let mut page = Units::new();
        page.retain.set_min_root(1);
        page.placed.insert(2);
        let settled = (0..4).any(|_| skipped(&mut page));
        assert!(settled, "a frame that finds nothing changed skips it");
        page.placed.clear();
        assert!(!skipped(&mut page), "its parent is no longer what places it: the position it was recorded with is not its own");
        assert!((0..4).any(|_| skipped(&mut page)));
        page.placed.insert(2);
        assert!(!skipped(&mut page));
    }

    #[test]
    fn an_absolute_element_its_parent_places_is_a_root_to_skip() {
        // `Retain::containing_block(true, false)` is what the build says of it: positioned, and not placed by a box outside.
        let mut page = Units::new();
        for _ in 0..2 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |page| {
                        page.retain.containing_block(true, false);
                        page.element(3, None, |page| page.retain.containing_block(false, false));
                    });
                });
            });
        }
        assert!(page.retain.records.get(&2).unwrap().eligible);
    }

    #[test]
    fn an_element_that_is_not_positioned_is_no_unit_when_an_absolute_box_in_it_is_against_a_block_outside() {
        let mut page = Units::new();
        for _ in 0..2 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |page| {
                        page.retain.containing_block(false, false);
                        page.element(3, None, |page| page.retain.containing_block(false, true));
                    });
                });
            });
        }
        assert_eq!(page.ids(), Vec::<u64>::new());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::Escapes)));
    }

    #[test]
    fn an_absolute_element_whose_animation_moves_a_box_is_refused_as_a_layout_animation() {
        let mut page = Units::new();
        for _ in 0..2 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(false), |page| page.retain.containing_block(false, true));
                });
            });
        }
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::LayoutAnimation)));
    }

    #[test]
    fn a_refusal_is_counted_under_a_key_that_names_it() {
        let keys: Vec<String> = [
            Refusal::Excluded(Exclusion::Sticky),
            Refusal::ExcludedBelow(Exclusion::Svg),
            Refusal::Escapes,
            Refusal::Lifts,
            Refusal::Scrolls,
            Refusal::LayoutAnimation,
            Refusal::TooLarge,
        ]
        .map(Refusal::key)
        .to_vec();
        assert_eq!(
            keys,
            ["Excluded:sticky", "ExcludedBelow:svg", "Escapes", "Lifts", "Scrolls", "LayoutAnimation", "TooLarge"]
        );
    }

    impl Units {
        /// The frame of a page in which 2 is a virtual list (beside 5, or inside it when `nested`), and
        /// the shape its rows are keyed with.
        fn list_frame(&mut self, nested: bool) -> u64 {
            let mut shape = 0;
            self.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    let mut list = |page: &mut Units| {
                        page.element(2, None, |page| {
                            page.retain.exclude(Exclusion::VirtualList);
                            shape = page.retain.current_shape();
                        });
                    };
                    if nested {
                        page.element(5, None, list);
                    } else {
                        list(page);
                        page.leaf(5);
                    }
                });
            });
            shape
        }

        /// Builds the row `id` of the list the way `GpuixView::build_virtual_child` does, after the page's
        /// session closed: in one of its own. Nothing if the row was skipped, otherwise whether gpui is
        /// to record what was built.
        fn row(&mut self, list_shape: u64, id: u64, inside: impl FnOnce(&mut Self)) -> Option<bool> {
            self.retain.begin_row(list_shape, id);
            let recorded = if self.enter(id) {
                None
            } else {
                inside(self);
                Some(self.retain.exit().is_some())
            };
            self.retain.finish_row();
            recorded
        }
    }

    #[test]
    fn a_row_built_again_where_it_is_between_two_frames_is_keyed_otherwise_each_time() {
        // A frame that moves the rows builds one again as it would a row that came in (the page's records of it are dropped), and no
        // frame passes between two such builds: gpui replays the recording of a build that has the key of the one it is asked for.
        let mut page = Units::new();
        let shape = page.list_frame(false);
        let mut build = |page: &mut Units| {
            page.retain.begin_row(shape, 3);
            assert!(!page.enter(3), "a row with no record is built");
            let recording = page.retain.exit().expect("a row that is built is recorded");
            page.retain.finish_row();
            recording.token
        };
        let first = build(&mut page);
        let mut tokens = vec![first];
        for _ in 0..3 {
            page.retain.forget_left_rows(&[3], &page.tree);
            tokens.push(build(&mut page));
        }
        let distinct: FxHashSet<u64> = tokens.iter().copied().collect();
        assert_eq!(distinct.len(), tokens.len(), "{tokens:?}");
    }

    #[test]
    fn a_row_whose_revision_did_not_change_is_skipped_by_its_own_session() {
        let mut page = Units::new();
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 3, |_| {}), Some(true), "the first build of a row is recorded");
        assert_eq!(page.row(shape, 4, |_| {}), Some(true));
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 3, |_| {}), None);
        assert_eq!(page.row(shape, 4, |_| {}), None);
        assert!(page.retain.nodes[0].skipped.is_some());
    }

    #[test]
    fn a_changed_row_is_built_and_recorded_while_its_siblings_are_skipped() {
        let mut page = Units::new();
        let shape = page.list_frame(false);
        page.row(shape, 3, |_| {});
        page.row(shape, 4, |_| {});
        page.edit(3);
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 3, |_| {}), Some(true), "built, and recorded for the frame after");
        assert_eq!(page.row(shape, 4, |_| {}), None);
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 3, |_| {}), None, "the record the row left is the one the next frame takes");
        assert_eq!(page.row(shape, 4, |_| {}), None);
    }

    #[test]
    fn a_row_key_changes_with_the_shape_of_the_list() {
        let mut page = Units::new();
        let beside = page.list_frame(false);
        page.row(beside, 3, |_| {});
        let inside = page.list_frame(true);
        assert_ne!(beside, inside);
        assert_eq!(page.row(inside, 3, |_| {}), Some(true), "the list moved in the document, and so did its row");
        let inside = page.list_frame(true);
        assert_eq!(page.row(inside, 3, |_| {}), None);
    }

    #[test]
    fn the_frame_shown_is_published_to_the_scroll_gate_while_it_is_a_whole_recorded_one() {
        let mut page = Units::new();
        fn page_shown(page: &Units) -> Option<u64> {
            page.retain.shown.get()
        }
        assert_eq!(page_shown(&page), None, "nothing is shown before a frame");
        page.frame(&[], false, |page| {
            page.element(1, None, |_| {});
        });
        assert_eq!(page_shown(&page), Some(page.retain.plan.revision), "a recorded frame is the one a scroll is classified against");
        page.frame(&[], true, |_| {});
        assert_eq!(page_shown(&page), None, "a pass that only lays out takes the changes the frame shown has not seen");
        page.frame(&[], false, |page| {
            page.element(1, None, |_| {});
        });
        assert!(page_shown(&page).is_some());
        page.retain.set_planning(false);
        assert_eq!(page_shown(&page), None, "a retention that does not plan records no frame");
    }

    #[test]
    fn a_patch_lands_the_transitions_it_started_and_ended_and_no_other_kind() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut retain = Retain::new();
        retain.dynamic.insert(1, TRANSITION | Dynamic::Animation as u8);
        retain.dynamic.insert(2, TRANSITION);
        retain.dynamic.insert(3, Dynamic::InlineMotion as u8);
        let recording = retain.suspend();
        retain.dynamic_bits(1, 0);
        retain.dynamic_bits(2, 0);
        retain.dynamic_bits(3, TRANSITION);
        retain.dynamic_bits(4, TRANSITION);
        retain.dynamic_bits(5, 0);
        retain.resume(recording);
        let built = retain.take_unrecorded_dynamic();
        assert_eq!(built.len(), 4, "an element says what runs on it, or that nothing does where something did");
        assert!(retain.dynamic.get(&4).is_none(), "nothing is noted until the patch is drawn");
        retain.land_patch(&built, &[]);
        assert_eq!(retain.dynamic.get(&1), Some(&(Dynamic::Animation as u8)), "a transition that ended leaves the kinds that are not its own");
        assert_eq!(retain.dynamic.get(&2), None, "a transition that ended and nothing else is gone");
        assert_eq!(retain.hover_patched, vec![1, 2], "the frame after builds what a run that ended in a patch left a record of");
        assert_eq!(retain.dynamic.get(&3), Some(&(Dynamic::InlineMotion as u8 | TRANSITION)));
        assert_eq!(retain.dynamic.get(&4), Some(&TRANSITION), "a transition that started");
        assert_eq!(retain.dynamic.get(&5), None);
    }

    #[test]
    fn a_unit_that_is_not_a_patch_root_only_gains_the_transitions_it_started() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        const SPLICED: u8 = Dynamic::Spliced as u8;
        let mut retain = Retain::new();
        retain.dynamic.insert(1, TRANSITION | Dynamic::Blink as u8);
        retain.dynamic.insert(2, Dynamic::Animation as u8);
        retain.land_patch(&[], &[(1, 0), (2, TRANSITION | Dynamic::Blink as u8), (3, TRANSITION | SPLICED), (4, 0)]);
        assert_eq!(retain.dynamic.get(&1), Some(&(TRANSITION | Dynamic::Blink as u8)), "a transition that ended in a unit is left to the frame that follows its end");
        assert_eq!(retain.dynamic.get(&2), Some(&(Dynamic::Animation as u8 | TRANSITION)), "a transition that started, and no other kind of what was built");
        assert_eq!(retain.dynamic.get(&3), Some(&(TRANSITION | SPLICED)));
        assert_eq!(retain.dynamic.get(&4), None);
    }

    #[test]
    fn a_transition_a_patch_started_in_a_unit_is_cleared_by_the_patch_that_sees_it_end() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut retain = Retain::new();
        retain.dynamic.insert(1, TRANSITION | Dynamic::Blink as u8);
        retain.land_patch(&[], &[(1, TRANSITION), (2, TRANSITION)]);
        assert!(retain.runs_a_transition(2) && !retain.patch_started.contains(&1) && retain.patch_started.contains(&2));
        retain.land_patch(&[], &[(1, 0), (2, TRANSITION)]);
        assert!(retain.runs_a_transition(2), "a run that goes on is kept");
        retain.land_patch(&[], &[(1, 0), (2, 0)]);
        assert!(!retain.runs_a_transition(2), "a run the patch started and that ended is not left for the frame that follows");
        assert!(!retain.patch_started.contains(&2));
        assert_eq!(retain.dynamic.get(&1), Some(&(TRANSITION | Dynamic::Blink as u8)), "a run a frame found is cleared by a frame");
        retain.land_patch(&[], &[(3, TRANSITION)]);
        retain.forget();
        assert!(retain.patch_started.is_empty() && retain.dynamic.is_empty());
    }

    #[test]
    fn a_transition_asleep_in_the_dormant_set_is_a_run_that_goes_on() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut retain = Retain::new();
        retain.dormant.insert(1, TRANSITION);
        retain.dormant.insert(2, Dynamic::Blink as u8);
        assert!(retain.runs_a_transition(1), "asleep with a run");
        assert!(!retain.runs_a_transition(2) && !retain.runs_a_transition(3));
    }

    #[test]
    fn a_patch_leaves_an_element_asleep_with_its_dormancy() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut retain = Retain::new();
        retain.dormant.insert(1, TRANSITION);
        retain.land_patch(&[], &[(1, TRANSITION)]);
        assert!(!retain.patch_started.contains(&1) && !retain.dynamic.contains_key(&1), "a box root's build of a row asleep");
        assert_eq!(retain.dormant.get(&1), Some(&TRANSITION), "the bits stay with the dormancy, which clears them when the element wakes");
        retain.land_patch(&[(1, TRANSITION)], &[]);
        assert!(!retain.patch_started.contains(&1) && !retain.dynamic.contains_key(&1), "a patch root's build of one asleep");
        retain.land_patch(&[(1, 0)], &[]);
        assert!(retain.dynamic.is_empty());
        assert_eq!(retain.dormant.get(&1), Some(&TRANSITION), "a run that ended in the build of one asleep is not cleared by a patch");
    }

    #[test]
    fn roots_outside_the_rows_of_a_list_are_emitted_before_the_ones_inside_a_row_each_in_document_order() {
        // 1 > [2 (virtual-list) > [3 (a row) > 5, 4 (a row)], 6 beside the list, 7 > 8]
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "virtual-list", None),
            (3, Some(2), "div", None),
            (5, Some(3), "div", None),
            (4, Some(2), "div", None),
            (6, Some(1), "div", None),
            (7, Some(1), "div", None),
            (8, Some(7), "div", None),
        ]);
        let mut ids = vec![5, 4, 8, 3, 7, 6];
        ids.sort_by_cached_key(|id| emission_order(&tree, *id));
        assert_eq!(ids, vec![6, 7, 8, 3, 5, 4], "the document has the list first, and a frame built whole builds its rows after the page");
    }

    #[test]
    fn the_rows_that_hold_what_runs_are_those_a_translate_builds_again_and_anything_else_that_runs_is_none() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        // 1 > 2 (virtual-list) > 3 (a row) > 4, and 5 beside the list.
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "virtual-list", None),
            (3, Some(2), "div", None),
            (4, Some(3), "div", None),
            (5, Some(1), "div", None),
        ]);
        let mut retain = Retain::new();
        assert_eq!(retain.running_rows(&tree), Some(vec![]), "nothing runs");
        retain.dynamic.insert(4, TRANSITION);
        assert_eq!(retain.running_rows(&tree), None, "the row is no patch root: its recording is not of what a patch can repaint");
        retain.plan.patch_root_ids.insert(3);
        assert_eq!(retain.running_rows(&tree), Some(vec![3]));
        retain.dynamic.insert(3, TRANSITION | Dynamic::Spliced as u8);
        assert_eq!(retain.running_rows(&tree), Some(vec![3]), "two runs in a row are the row once");
        retain.dynamic.insert(5, TRANSITION);
        assert_eq!(retain.running_rows(&tree), None, "a transition in a root that is no row of a list");
        retain.dormant.insert(5, TRANSITION);
        assert_eq!(retain.running_rows(&tree), Some(vec![3]), "one asleep is not running");
        retain.woken.insert(5);
        assert_eq!(retain.running_rows(&tree), None, "one a build woke is no longer asleep, and runs where it is no row");
        retain.woken.remove(&5);
        retain.dynamic.remove(&5);
        retain.dynamic.insert(4, TRANSITION | Dynamic::Animation as u8);
        assert_eq!(retain.running_rows(&tree), None, "an animation in the row");
    }

    #[test]
    fn a_hover_may_start_a_run_in_a_root_only_where_an_element_declares_a_transition() {
        // 1 > [2 (a root) > 3 > 4, 5 (a root beside) > 6]
        let mut tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", None),
            (4, Some(3), "div", None),
            (5, Some(1), "div", None),
            (6, Some(5), "div", None),
        ]);
        let retain = Retain::new();
        assert!(!retain.root_may_start_run(&tree, 2), "no transition declared");
        let declared = |transition: &str| {
            Arc::new(crate::style::StyleDesc { transition: Some(transition.to_owned()), ..Default::default() })
        };
        tree.set_style_arc(4, declared("none"));
        assert!(!retain.root_may_start_run(&tree, 2), "`none` starts nothing");
        tree.set_style_arc(4, declared("background-color 150ms"));
        assert!(retain.root_may_start_run(&tree, 2), "an element below the root declares one");
        assert!(!retain.root_may_start_run(&tree, 5), "the root beside declares none");
    }

    #[test]
    fn a_root_outside_its_clip_is_asked_about_when_it_runs_or_a_hover_may_start_a_run_in_it() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        // 1 > [2 (a root) > 3, 4 (a root) > 5]
        let mut tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", None),
            (4, Some(1), "div", None),
            (5, Some(4), "div", None),
        ]);
        let mut retain = Retain::new();
        retain.plan.patch_root_ids.extend([2, 4]);
        let (hover, commit) = (false, true);
        assert!(!retain.asks_outside_clip(&tree, 2, hover), "an idle root with no transition: the hover that leaves it is a patch");
        assert!(!retain.asks_outside_clip(&tree, 2, commit));
        tree.set_style_arc(3, Arc::new(crate::style::StyleDesc { transition: Some("color 150ms".to_owned()), ..Default::default() }));
        assert!(retain.asks_outside_clip(&tree, 2, hover), "an idle root where a hover starts a run");
        assert!(!retain.asks_outside_clip(&tree, 2, commit), "a commit to an idle root is a patch, whatever it declares");
        assert!(!retain.asks_outside_clip(&tree, 4, hover), "the root beside declares none");
        retain.dynamic.insert(5, TRANSITION);
        assert!(retain.asks_outside_clip(&tree, 4, hover) && retain.asks_outside_clip(&tree, 4, commit), "a root that runs, whoever changes it");
        retain.dormant.insert(5, TRANSITION);
        assert!(!retain.asks_outside_clip(&tree, 4, commit), "a run asleep is no run that a patch paints");
    }

    #[test]
    fn a_run_in_a_root_that_is_no_row_holds_what_a_translate_would_move_though_no_frame_asks_for_it() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        // 1 > [2 (a div scroller) > 3 (a root of it) > 4, 5 (virtual-list) > 6 (a row) > 7]
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", None),
            (4, Some(3), "div", None),
            (5, Some(1), "virtual-list", None),
            (6, Some(5), "div", None),
            (7, Some(6), "div", None),
        ]);
        let mut retain = Retain::new();
        retain.plan.patch_root_ids.extend([3, 6]);
        assert!(!retain.runs_outside_rows(&tree, |_| true), "nothing runs");
        retain.dormant.insert(7, TRANSITION);
        assert!(!retain.runs_outside_rows(&tree, |_| true), "a row of a list is built again by the translate");
        retain.dormant.insert(4, Dynamic::Blink as u8);
        assert!(!retain.runs_outside_rows(&tree, |_| true), "only a transition");
        retain.dormant.insert(4, TRANSITION);
        assert!(retain.runs_outside_rows(&tree, |_| true), "a root of a div scroller is moved from its recording");
        retain.woken.insert(4);
        assert!(!retain.runs_outside_rows(&tree, |_| true), "the bits of one asleep that a build woke are the bits of `dynamic` now");
        retain.dynamic.insert(4, TRANSITION);
        assert!(retain.runs_outside_rows(&tree, |_| true), "a run the last build found, in a root that no frame asked another for");
        assert!(!retain.runs_outside_rows(&tree, |id| id != 4), "bits that no transition running is behind are what a run left when it ended");
        retain.dynamic.remove(&4);
        retain.dynamic.insert(7, TRANSITION);
        assert!(!retain.runs_outside_rows(&tree, |_| true), "a run in a row of a list");
    }

    #[test]
    fn a_shape_run_in_an_svg_of_a_root_that_is_no_row_holds_what_a_translate_would_move() {
        // 1 > 2 (a div scroller) > 3 (a root of it) > 4 (svg) > 5 (circle)
        let tree = tree_of(&[(1, None, "div", None), (2, Some(1), "div", None), (3, Some(2), "div", None), (4, Some(3), "svg", None), (5, Some(4), "circle", None)]);
        let mut retain = Retain::new();
        retain.plan.patch_root_ids.insert(3);
        retain.dynamic.insert(4, Dynamic::Transition as u8);
        assert!(retain.runs_outside_rows(&tree, |id| id == 5), "the state is under the shape, the bit on the svg");
        assert!(!retain.runs_outside_rows(&tree, |id| id == 3), "a time that moves elsewhere is no run of the svg");
    }

    #[test]
    fn a_run_a_patch_starts_in_a_root_that_is_one_only_while_quiet_is_found() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut retain = Retain::new();
        retain.dynamic.insert(5, TRANSITION);
        assert!(!retain.starts_a_run_in_a_quiet_root(3, &[(4, TRANSITION)]), "a root a hover or a row makes keeps its recording under a run");
        retain.quiet_only_roots.insert(3);
        assert!(retain.starts_a_run_in_a_quiet_root(3, &[(4, TRANSITION)]));
        assert!(retain.starts_a_run_in_a_quiet_root(3, &[(4, Dynamic::Animation as u8)]));
        assert!(!retain.starts_a_run_in_a_quiet_root(3, &[(4, 0)]), "nothing runs in it");
        assert!(!retain.starts_a_run_in_a_quiet_root(3, &[(5, TRANSITION)]), "a run that went on is no start");
    }

    #[test]
    fn a_run_in_a_patch_root_of_a_div_scroller_is_no_row_of_a_list_and_is_not_built_again_by_a_translate() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        // 1 > [2 (a div scroller) > 3 (a root of it) > 4, 5 (virtual-list) > 6 (a row) > 7]
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", None),
            (4, Some(3), "div", None),
            (5, Some(1), "virtual-list", None),
            (6, Some(5), "div", None),
            (7, Some(6), "div", None),
        ]);
        let mut retain = Retain::new();
        retain.plan.patch_root_ids.extend([3, 6]);
        retain.dynamic.insert(4, TRANSITION);
        assert_eq!(retain.running_rows(&tree), None, "a patch root of a div scroller that runs holds every translate (`Clock`), as a root outside any scroller does");
        retain.dynamic.insert(7, TRANSITION);
        assert_eq!(retain.running_rows(&tree), None, "the run in the row does not make the run in the div root a row's");
        retain.dynamic.remove(&4);
        assert_eq!(retain.running_rows(&tree), Some(vec![6]), "the row alone is built again by a translate of its list");
    }

    #[test]
    fn a_patch_notes_the_run_it_starts_on_an_element_a_build_woke_that_no_frame_has_settled() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut retain = Retain::new();
        retain.dormant.insert(1, 0);
        retain.woken.insert(1);
        retain.land_patch(&[], &[(1, TRANSITION)]);
        assert_eq!(retain.dynamic.get(&1), Some(&TRANSITION), "a hover that starts a run on a row on screen: its ticks find it through dynamic");
        assert!(retain.patch_started.contains(&1));
        retain.land_patch(&[(1, 0)], &[]);
        assert!(retain.dynamic.is_empty() && !retain.patch_started.contains(&1), "the patch root that sees it end clears it");
        retain.dormant.insert(2, 0);
        retain.woken.insert(2);
        retain.land_patch(&[(2, TRANSITION)], &[]);
        assert_eq!(retain.dynamic.get(&2), Some(&TRANSITION));
    }

    #[test]
    fn a_patch_that_builds_an_element_asleep_leaves_the_next_tick_nothing_to_settle() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut page = Units::new();
        let culled = |_: u64| true;
        dormancy_frame(&mut page, &culled, 0);
        dormancy_frame(&mut page, &culled, 0);
        dormancy_frame(&mut page, &culled, 0);
        assert!(page.retain.is_dormant(3) && page.retain.is_dormant(4));
        let preview = |page: &Units| {
            let mut sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
            sources.dormant = &culled;
            sources.motion = vec![3, 4];
            page.retain.preview(&sources, false, false)
        };
        assert_eq!(preview(&page), Ok(vec![]));
        page.retain.land_patch(&[], &[(3, TRANSITION)]);
        assert_eq!(preview(&page), Ok(vec![]), "a patch that builds 3 asleep does not make it enter the dormant set again");
    }

    #[test]
    fn a_run_that_a_patch_root_started_is_cleared_by_a_patch_of_the_root_around_it() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        let mut retain = Retain::new();
        retain.land_patch(&[(1, TRANSITION)], &[]);
        assert!(retain.runs_a_transition(1) && retain.patch_started.contains(&1));
        retain.land_patch(&[], &[(1, TRANSITION)]);
        assert!(retain.runs_a_transition(1), "a run that goes on is kept");
        retain.land_patch(&[], &[(1, 0)]);
        assert!(!retain.runs_a_transition(1) && retain.dynamic.is_empty(), "the run ended in a patch of the anchor");
        assert!(retain.patch_started.is_empty());
    }

    #[test]
    fn a_patch_root_that_a_rebuild_splices_into_follows_the_contents_bits() {
        const TRANSITION: u8 = Dynamic::Transition as u8;
        const SPLICED: u8 = Dynamic::Spliced as u8;
        let mut retain = Retain::new();
        retain.dynamic.insert(1, SPLICED);
        retain.dynamic.insert(2, TRANSITION);
        retain.land_patch(&[(1, TRANSITION | SPLICED), (2, SPLICED | TRANSITION)], &[]);
        assert_eq!(retain.dynamic.get(&1), Some(&(TRANSITION | SPLICED)));
        retain.land_patch(&[(1, 0), (2, 0)], &[]);
        assert_eq!(retain.dynamic.get(&1), None, "a lone Spliced is not kept when the contents no longer run");
        assert_eq!(retain.dynamic.get(&2), None);
    }

    #[test]
    fn row_sessions_do_not_touch_summary_plan_or_the_dynamic_entries_of_other_elements() {
        let mut page = Units::new();
        let mut shape = 0;
        page.frame(&[], false, |page| {
            page.element(1, None, |page| {
                page.element(2, None, |page| {
                    page.retain.exclude(Exclusion::VirtualList);
                    shape = page.retain.current_shape();
                });
                page.element(5, Some(true), |_| {});
            });
        });
        let summary = page.retain.summary.clone();
        assert_eq!(page.retain.dynamic.get(&5), Some(&(Dynamic::Animation as u8)));
        assert!(!page.retain.plan.unsteady);
        // Only a page's session says a frame was recorded.
        page.retain.plan.recorded = false;

        let animating = |page: &mut Units| page.retain.dynamic(Dynamic::Animation);
        let svg = |page: &mut Units| page.retain.exclude(Exclusion::Svg);
        assert_eq!(page.row(shape, 3, animating), Some(false), "a row with something running is not recorded");
        assert_eq!(page.row(shape, 4, svg), Some(false), "an excluded row is not recorded either");
        assert_eq!(page.retain.summary, summary);
        assert!(!page.retain.plan.recorded);
        assert!(!page.retain.plan.unsteady, "a row that varies with time does not make the frame unsteady");
        assert_eq!(page.retain.dynamic.get(&5), Some(&(Dynamic::Animation as u8)), "the page's entry survives the rows");
        assert_eq!(page.retain.dynamic.get(&3), Some(&(Dynamic::Animation as u8)), "and the row's is kept for the frames that follow");
    }

    #[test]
    fn a_row_the_list_stopped_asking_for_takes_the_records_of_its_whole_subtree_with_it() {
        let mut page = Units::new();
        // The rows 3 and 4, and under 3 a root (6, with 7 in it) that a build of the row can skip.
        page.tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", None),
            (4, Some(2), "div", None),
            (6, Some(3), "div", None),
            (7, Some(6), "div", None),
            (8, Some(7), "div", None),
        ]);
        let nested = |page: &mut Units| {
            page.element(6, None, |page| page.leaf(7));
        };
        let shape = page.list_frame(false);
        page.row(shape, 3, nested);
        page.row(shape, 4, |_| {});
        // 8 is built late by gpui, after the row's session: no build of the row lists it.
        page.retain.begin_deferred(false, false);
        page.leaf(8);
        page.retain.finish_deferred();
        for frame in 0..3 {
            // The row is restyled, so it is built and 6 is skipped: a list of what the build made leaves 6 out.
            page.edit(3);
            let shape = page.list_frame(false);
            page.row(shape, 3, |page| {
                if frame == 0 {
                    nested(page);
                } else {
                    assert!(page.element(6, None, |_| {}).is_none(), "6 is skipped");
                }
            });
            page.row(shape, 4, |_| {});
        }
        assert!(page.retain.records.contains_key(&3) && page.retain.records.contains_key(&6));
        assert!(page.retain.records.contains_key(&7) && page.retain.records.contains_key(&8));

        // The list scrolls: the first frame asks for 4 and not for 3, and the sweep of the frame after
        // (it compares the rows the frame before last asked for, 3 and 4, with those the last one did, 4) drops 3.
        let shape = page.list_frame(false);
        page.row(shape, 4, |_| {});
        let shape = page.list_frame(false);
        page.row(shape, 4, |_| {});
        for id in [3, 6, 7, 8] {
            assert!(!page.retain.records.contains_key(&id), "{id} belongs to a row nobody asks for");
        }
        assert!(page.retain.records.contains_key(&4));

        // The dynamic entries are the page session's to drop in a frame that records, so the sweep is
        // called by itself, as a rest frame (no page session) leaves it: 7 has an entry from the row's build.
        page.retain.dynamic.insert(7, Dynamic::Animation as u8);
        page.retain.dynamic.insert(4, Dynamic::Animation as u8);
        page.retain.rows_before = [3, 4].into_iter().collect();
        page.retain.rows_seen = [4].into_iter().collect();
        page.retain.forget_unseen_rows(&page.tree);
        assert!(!page.retain.dynamic.contains_key(&7), "an element of the unseen row's subtree");
        assert!(page.retain.dynamic.contains_key(&4), "a row the list still asks for");
    }

    #[test]
    fn a_row_a_frame_that_moved_the_rows_took_out_leaves_no_record_and_no_patch_root_and_the_others_keep_theirs() {
        let mut page = Units::new();
        page.tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "div", None),
            (3, Some(2), "div", None),
            (4, Some(2), "div", None),
            (6, Some(3), "div", None),
            (7, Some(4), "div", None),
        ]);
        let shape = page.list_frame(false);
        page.row(shape, 3, |page| page.leaf(6));
        page.row(shape, 4, |page| page.leaf(7));
        for id in [3, 4] {
            let env = crate::renderer::FrameEnv::for_test(page.inherited.clone(), EnterKey(Key::default()), web_time::Instant::now());
            page.retain.add_patch_root(Unit { id, env });
        }
        page.retain.dynamic.insert(6, Dynamic::Animation as u8);
        assert!(page.retain.rows_seen.contains(&3));

        page.retain.forget_left_rows(&[3], &page.tree);
        for id in [3, 6] {
            assert!(!page.retain.records.contains_key(&id), "{id} is of the row that left");
        }
        assert!(!page.retain.dynamic.contains_key(&6));
        assert!(!page.retain.rows_seen.contains(&3));
        assert!(!page.retain.is_patch_root(3) && page.retain.unit(3).is_none());
        assert!(page.retain.records.contains_key(&4) && page.retain.records.contains_key(&7));
        assert!(page.retain.is_patch_root(4) && page.retain.unit(4).is_some());
    }

    #[test]
    fn the_sweep_of_unseen_rows_stops_at_a_nested_list_and_still_takes_the_inner_rows_it_asked_for() {
        // 3 is an outer row holding the list 6; 7 is a row of 6 with 8 in it, 9 a row the list never asked for.
        let tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "virtual-list", None),
            (3, Some(2), "div", None),
            (4, Some(2), "div", None),
            (5, Some(3), "div", None),
            (6, Some(3), "virtual-list", None),
            (7, Some(6), "div", None),
            (8, Some(7), "div", None),
            (9, Some(6), "div", None),
        ]);
        let set = |ids: &[u64]| ids.iter().copied().collect::<FxHashSet<u64>>();
        let mut visited = Vec::new();
        for_each_unseen_element(&set(&[3, 4]), &set(&[4]), &tree, |id| visited.push(id));
        visited.sort_unstable();
        assert_eq!(visited, [3, 5, 6], "the inner list is visited, its rows are not");

        visited.clear();
        for_each_unseen_element(&set(&[3, 7]), &set(&[4]), &tree, |id| visited.push(id));
        visited.sort_unstable();
        assert_eq!(visited, [3, 5, 6, 7, 8], "an inner row the list asked for is swept as a row, with its subtree");
    }

    #[test]
    fn the_page_session_of_the_next_frame_drops_what_a_row_had_running() {
        let mut page = Units::new();
        let shape = page.list_frame(false);
        page.row(shape, 3, |page| {
            page.retain.dynamic(Dynamic::Animation);
            page.leaf(5);
        });
        assert_eq!(page.retain.dynamic.get(&3), Some(&(Dynamic::Animation as u8)), "there for the deltas of the next frame");
        // The page's session closes before any row of the frame is built and has not built the row's
        // elements, so it forgets them (`forget_unbuilt_dynamic`): the row is built again by the frame
        // that asks for it, whether or not the list does.
        page.list_frame(false);
        assert!(!page.retain.dynamic.contains_key(&3));
        assert!(!page.retain.records.contains_key(&3));
    }

    #[test]
    fn a_row_the_list_stopped_asking_for_is_built_when_it_comes_back() {
        // Its box is gone while the list does not lay it out, and a record kept would have it skipped
        // as a root that cannot be put elsewhere: gpui builds that late and records it without the
        // handles a relocatable root has, and a replay of that is not what a build of the frame makes.
        let mut page = Units::new();
        let shape = page.list_frame(false);
        page.row(shape, 3, |_| {});
        page.row(shape, 4, |_| {});
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 3, |_| {}), None);
        assert_eq!(page.row(shape, 4, |_| {}), None);
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 4, |_| {}), None);
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 3, |_| {}), Some(true), "built, and recorded for the frame after");
        assert_eq!(page.row(shape, 4, |_| {}), None);
        let shape = page.list_frame(false);
        assert_eq!(page.row(shape, 3, |_| {}), None);
    }

    /// The row 3 of a list, built in a session of its own inside `scroller` with the `lift_z` the renderer
    /// decided for its root (a child of the row lifts one more, `child_lifted`), and what the frame after
    /// skips it with.
    fn row_skip(page: &mut Units, scroller: Scroller, lift_z: Option<i32>, child_lifted: bool) -> Skip {
        for _ in 0..2 {
            let shape = page.list_frame(false);
            page.retain.begin_row(shape, 3);
            let skip = page.enter_in(3, Some(scroller));
            if skip.is_none() {
                page.retain.stacking(|| (lift_z, true));
                page.leaf(4);
                if child_lifted {
                    assert!(!page.enter(5));
                    page.retain.stacking(|| (Some(1), false));
                    page.retain.exit();
                }
                page.retain.exit();
            }
            page.retain.finish_row();
            if let Some(skip) = skip {
                return skip;
            }
        }
        unreachable!("the second frame found the row unchanged")
    }

    #[test]
    fn a_row_root_is_relocatable_whatever_is_lifted_inside_its_context_and_whether_it_lifts_itself() {
        let window = gpui::WindowId::from(4);
        let list = Scroller { window, viewport: gpui::size(gpui::px(900.0), gpui::px(780.0)), overscan: gpui::px(390.0), div: false, key: 0 };
        crate::automation::set_bounds(window, 3, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        // `None` is what the renderer decides for the root of a row: the list's lift barrier takes its own
        // position. A row is a stacking context, so the absolute children of a mailbox row stay in it.
        let skip = row_skip(&mut Units::new(), list, None, true);
        assert_eq!(skip.lift_z, None);
        assert_eq!(skip.overscan, Some(gpui::px(390.0)));
        // A root that lifts and forms a context keeps what is lifted in it, so it is relocatable too.
        let skip = row_skip(&mut Units::new(), list, Some(0), true);
        assert_eq!(skip.lift_z, Some(0));
        assert_eq!(skip.overscan, Some(gpui::px(390.0)));
    }

    #[test]
    fn a_root_is_relocatable_unless_it_is_watched_and_lifts_itself() {
        let window = gpui::WindowId::from(5);
        let scroller = Scroller { window, viewport: gpui::size(gpui::px(900.0), gpui::px(780.0)), overscan: gpui::px(390.0), div: false, key: 0 };
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        // `watched`: 0 nothing, 1 the root carries the relevance watch, 2 an element two levels below it does.
        let root_skip = |lift_z: Option<i32>, forms_context: bool, child_lifted: bool, watched: u8| {
            let mut page = Units::new();
            // A test takes every element for a root of its own unless it says it does not: here the root is one and
            // what it hands out (a lifted child of one element) is a plain box.
            page.retain.set_verify(false);
            page.retain.set_min_root(2);
            for _ in 0..2 {
                let mut skip = None;
                page.edit(1);
                page.frame(&[], false, |page| {
                    page.element(1, None, |page| {
                        skip = page.enter_in(2, Some(scroller));
                        if skip.is_none() {
                            page.retain.stacking(|| (lift_z, forms_context));
                            if watched == 1 {
                                page.retain.watches_relevance();
                            }
                            if watched == 2 {
                                assert!(!page.enter(5));
                                assert!(!page.enter(6));
                                page.retain.watches_relevance();
                                page.retain.exit();
                                page.retain.exit();
                            }
                            page.leaf(3);
                            if child_lifted {
                                assert!(!page.enter(4));
                                page.retain.stacking(|| (Some(1), false));
                                page.retain.exit();
                            }
                            page.retain.exit();
                        }
                    });
                });
                if let Some(skip) = skip {
                    return skip;
                }
            }
            unreachable!("the second frame found the root unchanged")
        };
        let overscan = Some(gpui::px(390.0));
        // The lift of the root is kept, and is not what keeps gpui from moving it: the stacking
        // context takes it where it is and the recording around it holds no hole for it.
        let lifted = root_skip(Some(0), false, false, 0);
        assert_eq!(lifted.lift_z, Some(0));
        assert_eq!(lifted.overscan, overscan);
        let forming = root_skip(Some(0), true, true, 0);
        assert_eq!(forming.lift_z, Some(0));
        assert_eq!(forming.overscan, overscan, "what is lifted in its own context stays in the recording");
        assert_eq!(root_skip(None, false, false, 0).overscan, overscan);
        // What lifts out of a root that forms no context goes to the context around it, which gpui records a
        // box of in the region of the root and moves with it: the root is moved, lifted or not.
        let leaking = root_skip(Some(0), false, true, 0);
        assert_eq!(leaking.lift_z, Some(0));
        assert_eq!(leaking.overscan, overscan);
        assert_eq!(root_skip(None, false, true, 0).overscan, overscan);
        // A root with the relevance watch is not moved by its own lift either: the replay would skip the
        // listener that answers whether it is near, and its move is when that changes.
        let watched = root_skip(Some(0), true, false, 1);
        assert_eq!(watched.lift_z, Some(0));
        assert_eq!(watched.overscan, None);
        assert_eq!(root_skip(None, true, false, 1).overscan, overscan, "a watched root that does not lift is moved");
        // An element below it with the watch is moved with it, and a replay that moves it skips its listener as well: a root
        // that lifts itself is not moved then, as it was not before its own lift stopped counting, and one that does not lift is.
        let watching = root_skip(Some(0), true, false, 2);
        assert_eq!(watching.lift_z, Some(0));
        assert_eq!(watching.overscan, None);
        assert_eq!(root_skip(None, true, false, 2).overscan, overscan);
    }

    /// The root 2 of a list in a page, with what it hands to the context around it as `below` builds it inside: the second
    /// frame edits the root, so the elements in it that are skipped are the ones `below` marks, and the third skips the root.
    fn handing_root_skip(scroller: Scroller, below: impl Fn(&mut Units)) -> Skip {
        let mut page = Units::new();
        page.retain.set_verify(false);
        page.retain.set_min_root(2);
        for frame in 0..3 {
            if frame == 1 {
                page.edit(2);
            }
            page.edit(1);
            let mut skip = None;
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    skip = page.enter_in(2, Some(scroller));
                    if skip.is_none() {
                        page.retain.stacking(|| (None, false));
                        below(page);
                        page.retain.exit();
                    }
                });
            });
            if let Some(skip) = skip {
                return skip;
            }
        }
        unreachable!("the third frame found the root unchanged")
    }

    #[test]
    fn a_root_that_hands_a_retained_root_of_its_own_to_the_context_is_not_moved_unless_a_context_is_between() {
        let window = gpui::WindowId::from(6);
        let scroller = Scroller { window, viewport: gpui::size(gpui::px(900.0), gpui::px(780.0)), overscan: gpui::px(390.0), div: false, key: 0 };
        crate::automation::set_bounds(window, 2, crate::automation::ElementBounds::plain(0.0, 0.0, 100.0, 100.0));
        let overscan = Some(gpui::px(390.0));
        // A lifted element that is a root of its own is a hole in the recording of the root, and one that is
        // not (too small to be worth one) is a plain box in it, which is moved along.
        let lifted = |page: &mut Units, id: u64| {
            if !page.enter(id) {
                page.retain.stacking(|| (Some(1), false));
                page.retain.exit();
            }
        };
        // Below, directly: a lifted root keeps overscan None, a box that is no root does not.
        assert_eq!(handing_root_skip(scroller, |page| lifted(page, 4)).overscan, overscan, "one that is no root of its own");
        let held = |page: &mut Units| {
            page.element(4, None, |page| {
                page.retain.stacking(|| (Some(1), false));
                page.leaf(104);
            });
        };
        assert_eq!(handing_root_skip(scroller, held).overscan, None, "a lifted root is handed over as a hole");
        // A skipped element in the root is where the flag is read from `Record::lifted_roots`, since its children are
        // not entered.
        let skipped = |page: &mut Units| {
            page.element(5, None, |page| {
                page.retain.stacking(|| (None, false));
                held(page);
            });
        };
        assert_eq!(handing_root_skip(scroller, skipped).overscan, None, "through an element that is skipped");
        // An element that forms a context keeps what is lifted in it.
        let forming = |page: &mut Units| {
            page.element(5, None, |page| {
                page.retain.stacking(|| (None, true));
                held(page);
            });
        };
        assert_eq!(handing_root_skip(scroller, forming).overscan, overscan, "a context is between");
    }

    #[test]
    fn begin_unit_is_refused_in_a_row() {
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        page.frame(&[], false, |page| {
            page.element(1, None, |page| {
                assert!(page.element(2, Some(true), |_| {}).is_some(), "an element of the page is begun as a unit");
            });
        });
        page.retain.begin_row(0, 2);
        assert!(!page.enter(2));
        assert!(page.retain.begin_unit(true).is_none(), "a tick builds a unit, and no tick builds a row");
        page.retain.exit();
        page.retain.finish_row();
    }

    impl Units {
        /// The page `1 > (2 > (3, 4), 5)` with 2 a table with collapsed borders, which 3 (a row) and 4 are the parts of. `row` is
        /// what runs on the row: `Some(true)` a border colour (which only paints, and the table paints: the build of a part notes
        /// `borders_run`), `Some(false)` something that moves a box. `cell` is what 4 notes (an exclusion, for instance).
        fn table(&mut self, row: Option<bool>, cell: impl Fn(&mut Retain)) {
            self.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, None, |page| {
                        page.retain.collapsed_table();
                        page.inherited.table.collapse = true;
                        page.element(3, row, |page| {
                            if row == Some(true) {
                                page.retain.paints_only(false);
                                page.retain.borders_run();
                            }
                        });
                        page.element(4, None, |page| cell(&mut page.retain));
                        page.inherited.table.collapse = false;
                    });
                    page.leaf(5);
                });
            });
        }
    }

    #[test]
    fn a_table_with_collapsed_borders_is_the_unit_of_the_border_colour_run_of_its_parts() {
        let mut page = Units::new();
        page.table(Some(true), |_| {});
        assert_eq!(page.ids(), Vec::<u64>::new(), "a unit is made once a build found something running");
        page.table(Some(true), |_| {});
        assert_eq!(page.ids(), vec![2], "the table, not the row that runs it");
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        page.table(Some(true), |_| {});
        assert_eq!(page.ids(), vec![2]);

        // The frame that finds it over is still built as the unit, and the one after as none.
        page.table(None, |_| {});
        assert_eq!(page.ids(), vec![2]);
        page.table(None, |_| {});
        assert_eq!(page.ids(), Vec::<u64>::new(), "nothing runs in the table any more");
    }

    impl Units {
        /// The table of `table`, with the text colour of the row 3 running, which no border followed as of the records of its
        /// parts: the build of the cell 4 finds its borders follow the colour now when `flips`.
        fn table_with_a_text_colour_run(&mut self, flips: bool) {
            self.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, None, |page| {
                        page.retain.collapsed_table();
                        page.inherited.table.collapse = true;
                        page.element(3, Some(true), |page| {
                            page.retain.watch_borders_follow_colour_run();
                            page.element(4, None, |page| {
                                if flips {
                                    page.retain.borders_follow_colour_run();
                                }
                            });
                        });
                        page.inherited.table.collapse = false;
                    });
                    page.leaf(5);
                });
            });
        }
    }

    #[test]
    fn a_part_whose_borders_come_to_follow_the_colour_that_runs_on_the_row_above_it_makes_the_table_the_unit() {
        let mut page = Units::new();
        page.table_with_a_text_colour_run(true);
        page.table_with_a_text_colour_run(true);
        assert_eq!(page.ids(), vec![2], "the table, not the row whose colour runs");

        let mut page = Units::new();
        page.table_with_a_text_colour_run(false);
        page.table_with_a_text_colour_run(false);
        assert_eq!(page.ids(), vec![3], "no border follows it: the row is the unit");
    }

    #[test]
    fn a_table_with_collapsed_borders_is_no_unit_when_a_part_moves_what_it_lays_out() {
        let mut page = Units::new();
        page.table(Some(false), |_| {});
        page.table(Some(false), |_| {});
        assert_eq!(page.ids(), Vec::<u64>::new());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::LayoutAnimation)));
    }

    #[test]
    fn a_table_with_collapsed_borders_is_no_unit_when_a_part_is_excluded() {
        for (what, exclude) in [("a scroller", Exclusion::Scroller), ("a code block", Exclusion::CustomElement)] {
            let mut page = Units::new();
            page.table(Some(true), |retain| retain.exclude(exclude));
            page.table(Some(true), |retain| retain.exclude(exclude));
            assert_eq!(page.ids(), Vec::<u64>::new(), "{what} in a part");
        }
    }

    #[test]
    fn the_table_is_no_reason_to_build_what_is_around_it() {
        let mut page = Units::new();
        page.table(None, |_| {});
        for id in [1, 2, 3, 4, 5] {
            assert_eq!(page.retain.records.get(&id).map(|record| record.eligible), Some(true), "{id}: the table and its parts are retained");
        }
        // What is excluded in a part is what keeps the table and the elements above it from being skipped, and nothing else.
        let mut page = Units::new();
        page.table(None, |retain| retain.exclude(Exclusion::CustomElement));
        for (id, eligible) in [(1, false), (2, false), (3, true), (4, false), (5, true)] {
            assert_eq!(page.retain.records.get(&id).map(|record| record.eligible), Some(eligible), "{id}");
        }
    }

    /// `1 > 2 > (3, 4)` with the styles `styles` gives, as a patch root scan sees it from the root 2.
    fn scan_of(styles: [(u64, crate::style::StyleDesc); 3]) -> PatchRootScan {
        scan_from(2, styles)
    }

    /// The scan of `root` in the page `1 > (2 > (3, 4), 5)` with the styles `styles` gives.
    fn scan_from<const N: usize>(root: u64, styles: [(u64, crate::style::StyleDesc); N]) -> PatchRootScan {
        let mut page = Units::new();
        for (id, style) in styles {
            page.tree.set_style_arc(id, Arc::new(style));
        }
        page.retain.scan_patch_root(&page.tree, root, &page.inherited.colors, &page.inherited.lengths, &Default::default())
    }

    fn style_of(json: &str) -> crate::style::StyleDesc {
        serde_json::from_str(json).expect("a style")
    }

    #[test]
    fn a_patch_root_scan_holds_what_the_build_excludes_from_every_record() {
        let excludes = |styles: &[(u64, &str)]| {
            let styles = styles.iter().map(|(id, json)| (*id, style_of(json))).collect::<Vec<_>>();
            let mut page = Units::new();
            for (id, style) in styles {
                page.tree.set_style_arc(id, Arc::new(style));
            }
            page.retain.scan_patch_root(&page.tree, 2, &page.inherited.colors, &page.inherited.lengths, &Default::default()).excludes
        };
        for (what, json) in [
            ("a scroller", r#"{"overflow":"auto"}"#),
            ("an `overflow-y: scroll` one", r#"{"overflowY":"scroll"}"#),
            ("a sticky box", r#"{"position":"sticky"}"#),
            ("a fixed box", r#"{"position":"fixed"}"#),
            ("a `display: contents` box", r#"{"display":"contents"}"#),
            ("an intrinsic width", r#"{"width":"max-content"}"#),
        ] {
            assert!(excludes(&[(3, json)]), "{what} below");
            assert!(excludes(&[(2, json)]), "{what} as the root itself");
        }
        for border_collapse in ["collapse", "separate"] {
            assert!(!excludes(&[(2, &format!(r#"{{"borderCollapse":"{border_collapse}"}}"#))]), "{border_collapse}");
        }
        for (what, json) in [
            ("a clipped box that is not scrolled", r#"{"overflow":"hidden"}"#),
            ("a relative box", r#"{"position":"relative"}"#),
            ("a box with a width", r#"{"width":"200px"}"#),
            ("no style", "{}"),
        ] {
            assert!(!excludes(&[(3, json)]), "{what}");
        }
    }

    #[test]
    fn a_patch_root_scan_holds_nothing_the_build_excludes_inside_a_display_none_element() {
        let scan = |kind: &str, hidden: &str, below: &str| {
            let mut page = Units::new();
            page.tree = tree_of(&[(1, None, "div", None), (2, Some(1), "div", None), (3, Some(2), kind, None), (4, Some(3), "div", None), (5, Some(1), "div", None)]);
            page.tree.set_style_arc(3, Arc::new(style_of(hidden)));
            page.tree.set_style_arc(4, Arc::new(style_of(below)));
            page.retain.scan_patch_root(&page.tree, 2, &page.inherited.colors, &page.inherited.lengths, &Default::default()).excludes
        };
        let shown = r#"{"display":"block"}"#;
        for (what, json) in [
            ("a fixed box", r#"{"position":"fixed"}"#),
            ("a scroller", r#"{"overflowX":"auto"}"#),
            ("a max-content width", r#"{"width":"max-content"}"#),
            ("a `display: contents` box", r#"{"display":"contents"}"#),
        ] {
            assert!(scan("div", shown, json), "{what} below a box that is shown");
            assert!(!scan("div", r#"{"display":"none"}"#, json), "{what} below a `display: none` box");
        }
        assert!(scan("div", shown, r#"{"position":"fixed"}"#));
        assert!(!scan("div", r#"{"display":"none","position":"fixed"}"#, "{}"), "a hidden box is no fixed one");
        assert!(!scan("virtual-list", r#"{"display":"none"}"#, "{}"), "nor a hidden virtual list");
        assert!(scan("virtual-list", shown, "{}"));
    }

    #[test]
    fn the_declared_check_counts_an_exclusion_the_tree_does_not_declare_and_one_it_declares_and_the_build_did_not_make() {
        let mismatches = |style: &str, built: &[Exclusion]| {
            let mut page = Units::new();
            let style = Arc::new(style_of(style));
            page.tree.set_style_arc(3, style.clone());
            crate::perf_counters::reset();
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(3, None, |page| {
                        for reason in built {
                            page.retain.exclude(*reason);
                        }
                        page.retain.check_declared(&page.tree, &page.tree.elements[&3], Some(&style));
                    });
                });
            });
            crate::perf_counters::snapshot().declared_mismatches
        };
        assert_eq!(mismatches(r#"{"overflow":"auto"}"#, &[Exclusion::Scroller]), 0);
        assert_eq!(mismatches(r#"{"position":"sticky"}"#, &[Exclusion::Sticky]), 0);
        assert_eq!(mismatches("{}", &[]), 0);
        assert_eq!(mismatches("{}", &[Exclusion::Scroller]), 1, "built and not declared");
        assert_eq!(mismatches(r#"{"overflow":"auto"}"#, &[]), 1, "declared and not built");
        assert_eq!(mismatches(r#"{"position":"fixed"}"#, &[Exclusion::Sticky]), 1, "another reason");
        // What no declared fact says is not compared.
        assert_eq!(mismatches("{}", &[Exclusion::CustomElement, Exclusion::Svg]), 0);
    }

    #[test]
    fn a_patch_root_scan_holds_a_scroller_and_a_display_contents_box_only_where_the_build_makes_one() {
        let excludes = |kind: &str, json: &str, scroll_listener: bool| {
            let mut page = Units::new();
            page.tree = tree_of(&[(1, None, "div", None), (2, Some(1), "div", None), (3, Some(2), kind, None), (5, Some(1), "div", None)]);
            page.tree.set_style_arc(3, Arc::new(style_of(json)));
            if scroll_listener {
                page.tree.set_event_listener(3, "scroll".to_owned(), true);
            }
            page.retain.scan_patch_root(&page.tree, 2, &page.inherited.colors, &page.inherited.lengths, &Default::default()).excludes
        };
        // Only a host element has a scroll handle, and a `display: contents` one is built apart from it.
        for kind in ["div", "section", "ul"] {
            assert!(excludes(kind, r#"{"overflow":"auto"}"#, false), "{kind}");
            assert!(excludes(kind, r#"{"display":"contents"}"#, false), "{kind}");
            assert!(excludes(kind, r#"{"overflow":"hidden"}"#, true), "{kind} reports its scroll");
        }
        for kind in ["svg", "markdown", "code-block"] {
            assert!(!excludes(kind, r#"{"overflow":"auto"}"#, false), "{kind} has no scroll handle");
            assert!(!excludes(kind, r#"{"display":"contents"}"#, false), "{kind} is no `display: contents` host");
            assert!(!excludes(kind, r#"{"overflow":"hidden"}"#, true), "{kind} has nothing to report");
        }
        assert!(excludes("svg", r#"{"position":"sticky"}"#, false), "a position is read of every kind");
    }

    #[test]
    fn a_patch_root_scan_holds_the_props_listeners_and_kinds_the_build_excludes() {
        let scan = |page: &mut Units| page.retain.scan_patch_root(&page.tree, 2, &page.inherited.colors, &page.inherited.lengths, &Default::default()).excludes;
        for key in ["highlight", "layout"] {
            let mut page = Units::new();
            assert!(!scan(&mut page));
            page.tree.set_custom_prop(3, key.to_owned(), serde_json::json!("x"));
            assert!(scan(&mut page), "a {key} below");
        }
        for kind in ["virtual-list", "anchored"] {
            let mut page = Units::new();
            page.tree = tree_of(&[(1, None, "div", None), (2, Some(1), "div", None), (3, Some(2), kind, None), (4, Some(2), "div", None), (5, Some(1), "div", None)]);
            assert!(scan(&mut page), "{kind} below");
        }
        // `onScroll` is a paint reporter only on an element that has an offset: a clipped one does, a visible one has no handle.
        for (style, reports) in [(r#"{"overflow":"hidden"}"#, true), ("{}", false)] {
            let mut page = Units::new();
            page.tree.set_style_arc(3, Arc::new(style_of(style)));
            page.tree.set_event_listener(3, "scroll".to_owned(), true);
            assert_eq!(scan(&mut page), reports, "{style}");
        }
    }

    #[test]
    fn a_patch_root_scan_takes_its_own_lift_but_not_one_out_of_it_unless_it_forms_a_context() {
        let plain = || style_of("{}");
        let row = || style_of(r#"{"position":"absolute","transform":"translateY(10px)"}"#);
        let dot = || style_of(r#"{"position":"absolute"}"#);
        let relative = || style_of(r#"{"position":"relative"}"#);
        // A row that lifts itself and forms a context holds a lifted child: it is a root, and the parent sees a lift.
        let scan = scan_of([(2, row()), (3, dot()), (4, plain())]);
        assert!(!scan.lifts_out && scan.lifts);
        // The same row without a context is a root only while nothing is lifted in it ...
        let scan = scan_of([(2, relative()), (3, plain()), (4, plain())]);
        assert!(!scan.lifts_out && scan.lifts);
        let scan = scan_of([(2, relative()), (3, dot()), (4, plain())]);
        assert!(scan.lifts_out, "the dot is handed to the context around the row");
        // ... and an element that lifts nothing itself is no root while a row below it lifts.
        let scan = scan_of([(2, plain()), (3, row()), (4, plain())]);
        assert!(scan.lifts_out && scan.lifts);
        // Unless it forms a context: a lifted row is in it.
        let scan = scan_of([(2, style_of(r#"{"opacity":0.5}"#)), (3, row()), (4, plain())]);
        assert!(!scan.lifts_out && scan.lifts);
        let scan = scan_of([(2, plain()), (3, plain()), (4, plain())]);
        assert!(!scan.lifts_out && !scan.lifts);
    }

    #[test]
    fn a_patch_root_scan_forms_a_context_only_where_every_state_of_the_element_does() {
        let plain = || style_of("{}");
        let dot = || style_of(r#"{"position":"absolute"}"#);
        let refused = |scan: PatchRootScan| scan.lifts_out;
        // The context a declared opacity forms is certain only if nothing but a hover restyles the element.
        let faded = r#""opacity":0.5"#;
        assert!(!refused(scan_of([(2, style_of(&format!("{{{faded}}}"))), (3, dot()), (4, plain())])));
        assert!(!refused(scan_of([(2, style_of(&format!(r##"{{{faded},"hover":{{"backgroundColor":"#eee"}}}}"##))), (3, dot()), (4, plain())])));
        for restyled in [
            r#""animation":"fade-in 1s forwards""#,
            r#""active":{"opacity":1}"#,
            r#""focus":{"opacity":1}"#,
            r#""focusWithin":{"opacity":1}"#,
            r#""focusVisible":{"opacity":1}"#,
            r#""groupHover":{"opacity":1}"#,
        ] {
            let scan = scan_of([(2, style_of(&format!("{{{faded},{restyled}}}"))), (3, dot()), (4, plain())]);
            assert!(refused(scan), "{restyled}: the opacity may not be the one the element is built with");
        }
        // A transition list is no state: it lifts nothing until a run is current (`Retain::runs_a_lift_in`), so the opacity that is
        // declared is the one the element is built with, and the scan says that the list could run one.
        let scan = scan_of([(2, style_of(&format!(r#"{{{faded},"transition":"opacity 1s"}}"#))), (3, dot()), (4, plain())]);
        assert!(!refused(scan) && scan.can_run_a_lift);
        let scan = scan_of([(2, plain()), (3, style_of(r#"{"transition":"opacity 1s"}"#)), (4, plain())]);
        assert!(!scan.lifts && !scan.lifts_out && scan.can_run_a_lift);
        let scan = scan_of([(2, plain()), (3, style_of(r#"{"transition":"color 1s"}"#)), (4, plain())]);
        assert!(!scan.can_run_a_lift);
        // A lifted child below an element with a state that is not a hover: it may form no context.
        let scan = scan_of([(2, style_of(r#"{"opacity":0.5,"active":{"opacity":1}}"#)), (3, dot()), (4, plain())]);
        assert!(scan.lifts_out);
    }

    #[test]
    fn a_patch_root_scan_ignores_a_hover_only_where_it_paints_only() {
        let plain = || style_of("{}");
        let dot = || style_of(r#"{"position":"absolute"}"#);
        // The row 2 forms a context at 0.5 and takes the dot, unless its hover builds it at opacity 1.
        let scan = scan_of([(2, style_of(r##"{"opacity":0.5,"hover":{"backgroundColor":"#eee"}}"##)), (3, dot()), (4, plain())]);
        assert!(!scan.lifts_out, "a hover that paints only leaves the context");
        // A colour that a `var()` gives is paint too: what it resolves to is checked when the hover happens.
        let row = crate::css::var_substitution::parse(br##"{"opacity":0.5,"hover":{"backgroundColor":"var(--on)"}}"##).expect("a style");
        let scan = scan_of([(2, row), (3, dot()), (4, plain())]);
        assert!(!scan.lifts_out, "a hover that paints only through a var() leaves the context");
        for row in [
            r##"{"opacity":0.5,"hover":{"backgroundColor":"#eee","opacity":1}}"##,
            r##"{"opacity":0.5,"hasHover":{"opacity":1}}"##,
            r##"{"opacity":0.5,"hover":{"opacity":"var(--on)"}}"##,
        ] {
            // As the retained tree parses it: a `var()` in a state is held by the state, not read as a number.
            let row = crate::css::var_substitution::parse(row.as_bytes()).expect("a style");
            let scan = scan_of([(2, row), (3, dot()), (4, plain())]);
            assert!(scan.lifts_out, "the row may form no context while hovered");
        }
        // A child that lifts as soon as it is hovered is lifted out of a row that forms no context.
        for child in [r#"{"hover":{"transform":"scale(1.1)"}}"#, r#"{"hasHover":{"position":"relative"}}"#] {
            let scan = scan_of([(2, plain()), (3, style_of(child)), (4, plain())]);
            assert!(scan.lifts && scan.lifts_out, "{child}: the child lifts out of the row while hovered");
        }
        let scan = scan_of([(2, plain()), (3, style_of(r##"{"hover":{"backgroundColor":"#eee"}}"##)), (4, plain())]);
        assert!(!scan.lifts && !scan.lifts_out);
    }

    #[test]
    fn a_patch_root_scan_sees_a_child_lift_that_may_lift_misses() {
        let plain = || style_of("{}");
        let dot = || style_of(r#"{"position":"absolute"}"#);
        // `1 > 2 > 3`: the card 2 forms a context at z 0 (or might lift) and holds the dot 3. The card lifts out of 1,
        // which forms none, whether or not it takes the dot.
        for card in [
            r#"{"transformStyle":"preserve-3d"}"#,
            r#"{"transformStyle":"preserve-3d","active":{"opacity":0.5}}"#,
            r#"{"animation":"spin 1s infinite"}"#,
            r#"{"active":{"transform":"scale(1.1)"}}"#,
        ] {
            let scan = scan_from(1, [(1, plain()), (2, style_of(card)), (3, dot()), (4, plain()), (5, plain())]);
            assert!(scan.lifts_out, "{card}: the card is lifted out of 1");
        }
        // As a root the card takes the dot only when it forms its context in every state.
        let scan = scan_from(2, [(2, style_of(r#"{"transformStyle":"preserve-3d"}"#)), (3, dot()), (4, plain())]);
        assert!(!scan.lifts_out);
        let scan = scan_from(2, [(2, style_of(r#"{"transformStyle":"preserve-3d","active":{"opacity":0.5}}"#)), (3, dot()), (4, plain())]);
        assert!(scan.lifts_out);
        let scan = scan_from(1, [(1, plain()), (2, plain()), (3, plain()), (4, plain()), (5, plain())]);
        assert!(!scan.lifts_out && !scan.lifts);
    }

    /// The card `2` of `1 > 2 > (3, 4), 5`: a `relative` box that a hover repaints.
    const POSITIONED_CARD: &str = r##"{"position":"relative","hover":{"backgroundColor":"#eee"}}"##;

    fn vars_of(json: &str) -> crate::style::StyleDesc {
        crate::css::var_substitution::parse(json.as_bytes()).expect("a style")
    }

    #[test]
    fn a_relative_card_holds_what_is_lifted_in_it_while_nothing_in_it_can_have_a_z_index() {
        let plain = || style_of("{}");
        let card = || style_of(POSITIONED_CARD);
        let held = |child: crate::style::StyleDesc| {
            let scan = scan_of([(2, card()), (3, child), (4, plain())]);
            assert!(scan.lifts, "the card lifts itself");
            (scan.pseudo_context, scan.lifts_out)
        };
        // The badge is at `auto` or 0 in every state: it paints as it would in the card were it a context at 0.
        for badge in [
            r#"{"position":"absolute"}"#,
            r#"{"position":"absolute","zIndex":0}"#,
            r#"{"position":"absolute","zIndex":"auto"}"#,
            r#"{"position":"relative","transition":"color 1s"}"#,
            r#"{"position":"absolute","transition":"opacity 1s, transform 1s"}"#,
            r#"{"position":"absolute","opacity":0.5}"#,
            r#"{"position":"absolute","transform":"scale(1.1)"}"#,
            r##"{"position":"absolute","hover":{"backgroundColor":"#eee"}}"##,
        ] {
            assert_eq!(held(style_of(badge)), (true, false), "{badge}");
        }
        // Another z-index is placed in the context around the card, below or above it.
        for badge in [
            r#"{"position":"absolute","zIndex":1}"#,
            r#"{"position":"absolute","zIndex":-1}"#,
            r#"{"position":"absolute","zIndex":0.6}"#,
            // In a state, a variant or a container rule.
            r##"{"position":"absolute","hover":{"zIndex":5}}"##,
            r##"{"position":"absolute","focus":{"zIndex":5}}"##,
            r##"{"position":"absolute","focusWithin":{"zIndex":5}}"##,
            r##"{"position":"absolute","hover":{"backgroundColor":"#eee","hover":{"zIndex":5}}}"##,
            r##"{"position":"absolute","groupHover":{"zIndex":5}}"##,
            // Which a run gives it: an animation (its keyframes are not known), or a transition from one it left.
            r#"{"position":"absolute","animation":"rise 1s"}"#,
            r#"{"position":"absolute","active":{"animation":"rise 1s"}}"#,
            r#"{"position":"absolute","transition":"all 1s"}"#,
            r#"{"position":"absolute","transition":"z-index 1s"}"#,
            r#"{"position":"absolute","zIndex":0,"transition":"all 1s"}"#,
            r#"{"position":"absolute","transitionDuration":"1s"}"#,
        ] {
            assert_eq!(held(style_of(badge)), (false, true), "{badge}");
        }
        // A `var()` that may be a z-index, in the base style or in a state, and a transition list that is not known yet.
        for badge in [
            r#"{"position":"absolute","zIndex":"var(--z)"}"#,
            r##"{"position":"absolute","hover":{"zIndex":"var(--z)"}}"##,
            r#"{"position":"absolute","transition":"var(--list)"}"#,
        ] {
            assert_eq!(held(vars_of(badge)), (false, true), "{badge}");
        }
        // Motion can move any property of it.
        let mut page = Units::new();
        page.tree.set_style_arc(2, Arc::new(card()));
        page.tree.set_style_arc(3, Arc::new(style_of(r#"{"position":"absolute"}"#)));
        page.tree.set_style_arc(4, Arc::new(plain()));
        let colors = page.inherited.colors.clone();
        let lengths = page.inherited.lengths.clone();
        assert!(page.retain.scan_patch_root(&page.tree, 2, &colors, &lengths, &Default::default()).pseudo_context);
        page.tree.set_custom_prop(3, "motion".to_string(), serde_json::json!({"animate": {"x": 1}}));
        let scan = page.retain.scan_patch_root(&page.tree, 2, &colors, &lengths, &Default::default());
        assert!(!scan.pseudo_context && scan.lifts_out, "motion on the badge");
    }

    #[test]
    fn a_relative_card_is_no_context_where_its_own_style_can_give_it_a_z_index_or_hide_what_it_holds() {
        let plain = || style_of("{}");
        let badge = || style_of(r#"{"position":"absolute"}"#);
        let hover = r##""hover":{"backgroundColor":"#eee"}"##;
        let held = |card: &str| scan_of([(2, style_of(card)), (3, badge()), (4, plain())]).pseudo_context;
        for card in [r#"{"position":"relative","#, r#"{"position":"absolute","#] {
            assert!(held(&format!("{card}{hover}}}")), "{card}");
        }
        for card in [
            // Not positioned, or a context already.
            format!("{{{hover}}}"),
            format!(r#"{{"position":"static",{hover}}}"#),
            format!(r#"{{"position":"fixed",{hover}}}"#),
            format!(r#"{{"position":"relative","zIndex":2,{hover}}}"#),
            format!(r#"{{"position":"relative","zIndex":0,{hover}}}"#),
            format!(r#"{{"position":"relative","opacity":0.5,{hover}}}"#),
            // A z-index or a visibility that a state, a run or a var() gives it.
            format!(r#"{{"position":"relative","focus":{{"zIndex":2}},{hover}}}"#),
            format!(r#"{{"position":"relative","active":{{"visibility":"hidden"}},{hover}}}"#),
            format!(r#"{{"position":"relative","visibility":"visible",{hover}}}"#),
            format!(r#"{{"position":"relative","animation":"rise 1s",{hover}}}"#),
        ] {
            assert!(!held(&card), "{card}");
        }
        let scan = scan_of([(2, vars_of(r##"{"position":"relative","zIndex":"var(--z)","hover":{"backgroundColor":"#eee"}}"##)), (3, badge()), (4, plain())]);
        assert!(!scan.pseudo_context);
        // The element that declares the hover is the one that benefits: a container of hover rows (a virtual list's `relative`
        // box of absolute rows) is recorded as before, and its rows are its roots.
        let scan = scan_of([(2, style_of(r#"{"position":"relative"}"#)), (3, badge()), (4, plain())]);
        assert!(!scan.pseudo_context && scan.lifts_out);
        let rows = style_of(r##"{"position":"relative","width":10}"##);
        let hover_row = style_of(r##"{"position":"absolute","hover":{"backgroundColor":"#eee"}}"##);
        let scan = scan_of([(2, rows), (3, hover_row), (4, plain())]);
        assert!(scan.hovers && !scan.pseudo_context && scan.lifts_out);
        // Nothing lifted in it, nothing to hold.
        let scan = scan_of([(2, style_of(POSITIONED_CARD)), (3, plain()), (4, plain())]);
        assert!(!scan.pseudo_context && !scan.lifts_out);
    }

    #[test]
    fn a_z_index_that_is_in_a_context_below_the_card_is_not_one_in_the_card() {
        let plain = || style_of("{}");
        let badge = |z: i32| style_of(&format!(r#"{{"position":"absolute","zIndex":{z}}}"#));
        let held = |inner: &str, z: i32| {
            // `1 > 2 > (3 > 6, 4), 5`: the card is 2, holding 3, which holds the badge 6.
            let mut page = Units::new();
            page.tree.create_element(6, "div".into());
            page.tree.append_child(3, 6);
            for (id, style) in [(2, style_of(POSITIONED_CARD)), (3, style_of(inner)), (4, plain()), (6, badge(z))] {
                page.tree.set_style_arc(id, Arc::new(style));
            }
            page.retain.scan_patch_root(&page.tree, 2, &page.inherited.colors, &page.inherited.lengths, &Default::default()).pseudo_context
        };
        // The badge sorts in the context that 3 forms, in every state it is built in.
        assert!(held(r#"{"opacity":0.5}"#, 5));
        assert!(held(r#"{"position":"relative","zIndex":0}"#, 5));
        assert!(held(r#"{"transform":"scale(1.1)"}"#, -3));
        assert!(held(r##"{"opacity":0.5,"hover":{"backgroundColor":"#eee"}}"##, 5));
        // The badge is in the card's context when 3 forms none, or only in some states.
        assert!(!held(r#"{}"#, 5));
        assert!(!held(r#"{"position":"relative"}"#, 5));
        assert!(!held(r#"{"opacity":0.5,"active":{"opacity":1}}"#, 5));
        assert!(!held(r#"{"opacity":0.5,"animation":"fade 1s"}"#, 5));
        // 3 is a context at 0, but is lifted into the card at its own z-index, which it may not have.
        assert!(!held(r#"{"position":"relative","zIndex":5}"#, 0));
        assert!(!held(r#"{"opacity":0.5,"position":"relative","zIndex":5}"#, 0));
        assert!(held(r#"{"opacity":0.5,"position":"relative","zIndex":0}"#, 5));
        // The badge at 0 is held either way.
        assert!(held(r#"{}"#, 0));
    }

    /// Whether the build of the card 2 of `1 > 2 > 3, 4` makes it the context of what it lifts, as the page `page` is in.
    fn forms_pseudo_context(page: &mut Units, hides_above: bool) -> bool {
        let style = style_of(POSITIONED_CARD);
        let resolved = crate::resolved_style::Resolved::of_style(&style, &page.inherited.colors, &page.inherited.lengths);
        let mut inherited = page.inherited.clone();
        inherited.visibility_set = hides_above;
        page.retain.forms_pseudo_context(&page.tree, 2, &resolved, false, Some(&style), false, &inherited, &Default::default())
    }

    #[test]
    fn a_transition_that_gives_a_z_index_only_to_an_item_is_the_container_s_to_count() {
        let mut page = Units::new();
        let colors = page.inherited.colors.clone();
        let lengths = page.inherited.lengths.clone();
        let card = |display: &str| style_of(&format!(r##"{{"position":"relative","display":"{display}","hover":{{"backgroundColor":"#eee"}}}}"##));
        // 3 is in flow with a list that names `z-index`, and 4 is the badge the card lifts.
        page.tree.set_style_arc(3, Arc::new(style_of(r#"{"transition":"all 1s"}"#)));
        page.tree.set_style_arc(4, Arc::new(style_of(r#"{"position":"absolute"}"#)));
        page.tree.set_style_arc(2, Arc::new(card("block")));
        assert!(page.retain.scan_patch_root(&page.tree, 2, &colors, &lengths, &Default::default()).pseudo_context, "in flow, a z-index does not apply to it");
        let child = page.retain.scan_patch_root(&page.tree, 3, &colors, &lengths, &Default::default());
        assert!(!child.z_escapes && child.z_escapes_as_item, "what the subtree of 3 says does not depend on what it is in");
        // The container's style changes and the child's subtree does not: what the child said is read again by the container.
        for display in ["flex", "grid"] {
            page.tree.set_style_arc(2, Arc::new(card(display)));
            assert!(!page.retain.scan_patch_root(&page.tree, 2, &colors, &lengths, &Default::default()).pseudo_context, "an item of a {display} container");
        }
        page.tree.set_style_arc(2, Arc::new(card("block")));
        assert!(page.retain.scan_patch_root(&page.tree, 2, &colors, &lengths, &Default::default()).pseudo_context);
    }

    #[test]
    fn an_element_that_hides_what_is_above_it_hands_its_lifts_to_the_context_around_it() {
        let mut page = Units::new();
        page.tree.set_style_arc(2, Arc::new(style_of(POSITIONED_CARD)));
        page.tree.set_style_arc(3, Arc::new(style_of(r#"{"position":"absolute"}"#)));
        let colors = page.inherited.colors.clone();
        let lengths = page.inherited.lengths.clone();
        assert!(forms_pseudo_context(&mut page, false));
        // A lift barrier above it holds `visible` elements too, so what is lifted in the card is not lifted anywhere.
        assert!(!forms_pseudo_context(&mut page, true));
        page.frame(&[], false, |page| {
            assert!(page.retain.can_be_patch_root(&page.tree, 2, &colors, &lengths, false, &Default::default()));
            assert!(!page.retain.can_be_patch_root(&page.tree, 2, &colors, &lengths, true, &Default::default()));
        });
    }

    #[test]
    fn a_run_on_a_z_index_or_a_visibility_that_no_style_says_refuses_the_card() {
        let colors = Units::new().inherited.colors.clone();
        let lengths = Units::new().inherited.lengths.clone();
        // `1 > 2 > (3, 4), 5`, with a `var()`-free badge: the style of the subtree says it holds.
        let run_on = |element: u64, runs: u8| {
            let mut page = Units::new();
            page.tree.set_style_arc(2, Arc::new(style_of(POSITIONED_CARD)));
            page.tree.set_style_arc(3, Arc::new(style_of(r#"{"position":"absolute"}"#)));
            page.stacking_runs = vec![(element, runs)];
            let patch_root = {
                let mut answer = false;
                page.frame(&[], false, |page| answer = page.retain.can_be_patch_root(&page.tree, 2, &colors, &lengths, false, &Default::default()));
                answer
            };
            (forms_pseudo_context(&mut page, false), patch_root)
        };
        assert_eq!(run_on(5, crate::motion::Z_INDEX_RUN), (true, true), "a run outside the card");
        for (element, runs, what) in [
            (3, crate::motion::Z_INDEX_RUN, "a z-index run on the badge"),
            (2, crate::motion::Z_INDEX_RUN, "a z-index run on the card"),
            (3, crate::motion::VISIBILITY_RUN, "a visibility run on the badge"),
            (2, crate::motion::VISIBILITY_RUN, "a visibility run on the card"),
            (1, crate::motion::VISIBILITY_RUN, "a visibility run above the card"),
        ] {
            assert_eq!(run_on(element, runs), (false, false), "{what}");
        }
        // A z-index run above the card is the card's own `z-index`, which the context around it sorts: not a reason.
        assert_eq!(run_on(1, crate::motion::Z_INDEX_RUN), (true, true), "a z-index run above the card");
    }

    #[test]
    fn a_root_is_no_patch_root_while_a_run_that_lifts_is_current_in_it() {
        #[derive(Clone, Copy)]
        enum Run {
            None,
            Lifts,
            Colour,
        }
        let mut page = Units::new();
        page.tree.set_style_arc(2, Arc::new(style_of(r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"#eee"}}"##)));
        // The list names an opacity, which lifts nothing until a run of it is current.
        page.tree.set_style_arc(3, Arc::new(style_of(r#"{"transition":"all 1s"}"#)));
        let (colors, lengths) = (page.inherited.colors.clone(), page.inherited.lengths.clone());
        let mut answers = Vec::new();
        for run in [Run::None, Run::None, Run::Lifts, Run::Lifts, Run::Lifts, Run::Colour, Run::None] {
            // Built whole, as the frame of a run's start or end is.
            [1, 2, 3].into_iter().for_each(|id| page.edit(id));
            page.frame(&[], false, |page| {
                answers.push(page.retain.can_be_patch_root(&page.tree, 2, &colors, &lengths, false, &Default::default()));
                page.element(1, None, |page| {
                    assert!(!page.enter(2));
                    assert!(!page.enter(3));
                    match run {
                        Run::None => {}
                        Run::Lifts => {
                            page.retain.dynamic(Dynamic::Transition);
                            page.retain.lift_run(true);
                            page.retain.stacking(|| (Some(0), false));
                        }
                        Run::Colour => page.retain.dynamic(Dynamic::Transition),
                    }
                    page.retain.exit();
                    page.retain.exit();
                });
            });
        }
        // A run is known from the frame that built it: the frame that starts one is built whole, and the root is judged again after it.
        assert_eq!(answers, [true, true, true, false, false, false, true]);
    }

    #[test]
    fn a_patch_root_records_unless_something_is_handed_to_the_context_around_it() {
        // (the root lifts itself, forms a context, a child is lifted, whether it is a patch root)
        let cases = [
            (false, false, false, true),
            (true, true, false, true),
            (true, true, true, true),
            (true, false, false, true),
            (true, false, true, false),
            (false, false, true, false),
            (false, true, true, true),
        ];
        for (lifts, forms_context, child_lifted, is_root) in cases {
            let mut page = Units::new();
            page.patch_roots = [2].into_iter().collect();
            let mut root = None;
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    root = page.patch_root_with(2, (lifts.then_some(0), forms_context), |page| {
                        page.leaf(3);
                        if child_lifted {
                            assert!(!page.enter(4));
                            page.retain.stacking(|| (Some(1), false));
                            page.retain.exit();
                        }
                    });
                });
            });
            assert_eq!(root, Some(is_root), "lifts {lifts}, context {forms_context}, lifted child {child_lifted}");
        }
    }

    #[test]
    fn a_lifted_element_is_a_unit_unless_it_lifts_what_is_in_it_out_with_it() {
        // (the element forms a stacking context, something in it is lifted, whether it is a unit)
        let cases = [
            (true, false, true),
            (false, false, true),
            (true, true, true),
            (false, true, false),
        ];
        for (forms_context, child_lifted, is_unit) in cases {
            let mut page = Units::new();
            let mut unit = None;
            for _ in 0..3 {
                page.frame(&[], false, |page| {
                    page.element(1, None, |page| {
                        unit = page.element(2, Some(true), |page| {
                            page.retain.stacking(|| (Some(0), forms_context));
                            page.element(4, None, |page| {
                                if child_lifted {
                                    page.retain.stacking(|| (Some(1), false));
                                }
                            });
                        });
                    });
                });
            }
            let expected = is_unit.then_some(2);
            assert_eq!(page.ids().first().copied(), expected, "context {forms_context}, lifted child {child_lifted}");
            assert_eq!(unit, Some(is_unit), "context {forms_context}, lifted child {child_lifted}");
        }
    }

    #[test]
    fn nothing_inside_a_unit_is_skipped() {
        let mut page = Units::new();
        // Frame by frame: the first records, the second sees 3 and 4 unchanged and 2 running.
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        page.frame(&[], false, |page| {
            page.element(1, None, |page| {
                assert!(!page.enter(2));
                assert!(page.retain.begin_unit(true).is_some());
                page.retain.dynamic(Dynamic::Animation);
                page.retain.paints_only(true);
                assert!(!page.enter(3), "3 is unchanged and would be skipped outside a unit");
                page.retain.exit();
                assert!(page.retain.end_unit().is_some());
                page.retain.exit();
            });
        });
        page.frame(&[], false, |page| {
            page.element(1, None, |page| {
                assert!(!page.enter(2));
                page.retain.dynamic(Dynamic::Animation);
                page.retain.paints_only(true);
                assert!(page.enter(3), "the same 3 is skipped when 2 is not a unit");
                page.retain.exit();
            });
        });
    }

    #[test]
    fn a_tick_that_changes_more_than_time_is_not_previewed() {
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        assert_eq!(page.preview(&[], true), Err(Unpatchable::ScrollAnimation));
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Edited));
    }

    #[test]
    fn a_restyle_in_a_row_the_frame_does_not_hold_needs_no_unit_and_one_in_a_row_it_holds_with_no_root_is_a_commit() {
        let mut page = Units::new();
        page.tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "virtual-list", None),
            (3, Some(2), "div", None),
            (4, Some(2), "div", None),
            (6, Some(3), "div", None),
            (7, Some(4), "div", None),
        ]);
        page.tree.set_commit_patching(true);
        for id in [6, 7] {
            page.tree.set_style_arc(id, restyled(r##"{"backgroundColor":"#111111"}"##));
        }
        let shape = page.list_frame(false);
        // The list builds the row 3 and not the row 4.
        page.row(shape, 3, |page| page.leaf(6));
        page.tree.take_dirty();
        page.tree.take_restyles();

        page.tree.set_style_arc(7, restyled(r##"{"backgroundColor":"#222222"}"##));
        assert_eq!(page.tree.pending_restyles(), [7]);
        assert_eq!(page.preview(&[], false), Ok(vec![]), "a row that is not built has nothing to repaint, and is built with the new style when it comes in");

        page.tree.set_style_arc(6, restyled(r##"{"backgroundColor":"#222222"}"##));
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Commit(6)), "a row that is built and no root holds is a frame built whole");

        let env = crate::renderer::FrameEnv::for_test(page.inherited.clone(), EnterKey(Key::default()), web_time::Instant::now());
        page.retain.add_patch_root(Unit { id: 3, env });
        assert_eq!(page.preview(&[], false), Ok(vec![3]), "the root of the row that is built is repainted, the one that is not needs no unit");

        page.retain.forget_left_rows(&[3], &page.tree);
        assert_eq!(page.preview(&[], false), Ok(vec![]), "a row that left the frame is not one that is built");
    }

    #[test]
    fn a_hover_that_leaves_a_row_the_frame_does_not_hold_needs_no_unit_and_one_in_a_row_it_holds_with_no_root_is_a_frame_built_whole() {
        let mut page = Units::new();
        page.tree = tree_of(&[
            (1, None, "div", None),
            (2, Some(1), "virtual-list", None),
            (3, Some(2), "div", None),
            (4, Some(2), "div", None),
            (6, Some(3), "div", None),
            (7, Some(4), "div", None),
        ]);
        let shape = page.list_frame(false);
        // The list builds the row 3 and not the row 4: a scroll took it out, and the hover that follows it leaves it late.
        page.row(shape, 3, |page| page.leaf(6));
        let env = crate::renderer::FrameEnv::for_test(page.inherited.clone(), EnterKey(Key::default()), web_time::Instant::now());
        page.retain.add_patch_root(Unit { id: 3, env });

        page.hover_paint = vec![7, 6];
        assert_eq!(page.preview(&[], false), Ok(vec![3]), "the row that is not built has nothing to repaint; the one built is repainted");

        page.retain.plan.patch_root_ids.clear();
        page.retain.plan.patch_roots = Default::default();
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Hover(6)), "a row that is built and no root holds is a frame built whole");
    }

    fn restyled(json: &str) -> Arc<crate::style::StyleDesc> {
        Arc::new(serde_json::from_str(json).unwrap())
    }

    #[test]
    fn a_restyle_by_paint_is_no_edit_but_any_other_change_is_one_a_frame_built_whole_ends() {
        let mut page = Units::new();
        page.patch_roots = [2, 3].into_iter().collect();
        page.tree.set_commit_patching(true);
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#111111"}"##));
        page.tree.set_style_arc(5, restyled(r##"{"backgroundColor":"#111111"}"##));
        assert_eq!(hover_page(&mut page, &[]), [Some(false), Some(true), Some(false)]);
        page.tree.take_dirty();
        assert_eq!(page.preview(&[], false), Ok(vec![]), "nothing changed");

        // A colour that stays visible: the revision moved, the barrier did not.
        let frame_revision = page.retain.plan.revision;
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#222222"}"##));
        assert_eq!(page.tree.take_dirty(), Dirty::PaintPatchable);
        assert!(page.tree.revision() > frame_revision);
        assert!(page.tree.patch_barrier() <= frame_revision);
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the root that holds 3 is repainted");

        // An element no root holds is a frame built whole, which visits the roots.
        page.tree.set_style_arc(5, restyled(r##"{"backgroundColor":"#333333"}"##));
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Commit(5)));
        page.tree.take_restyles();
        assert_eq!(page.preview(&[], false), Ok(vec![]), "once a frame took what was restyled");

        // An opacity that crosses 1 changes what is painted in kind: no restyle a root repaints, though it only paints. It is
        // a change of the element that no anchor holds (this page has none), which a frame built whole draws.
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#222222","opacity":0.5}"##));
        assert_eq!(page.tree.take_dirty(), Dirty::Paint);
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(3)));
        // And it stays one for the restyles after it, until a frame is built whole.
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#444444","opacity":0.5}"##));
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(3)));
        hover_page(&mut page, &[]);
        assert_eq!(page.preview(&[], false), Ok(vec![]), "the frame built whole took what changed");

        // A text, a node or a prop is one too.
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(3)));
        // What no element is named for is a barrier: the tree is not the one the frame was built from.
        page.tree.set_universal_style(Some(restyled(r##"{"color":"#123456"}"##)));
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Edited));
    }

    #[test]
    fn a_white_space_change_below_a_root_is_followed_and_leaves_no_barrier_past_the_root() {
        let nowrap = || restyled(r##"{"whiteSpace":"nowrap"}"##);

        // Followed: the root takes the revision of the change, the root that holds the element lays out all of it again.
        let mut page = anchored_page();
        page.tree.set_style_arc(3, nowrap());
        assert!(page.tree.patch_barrier() <= page.tree.root_revision());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the box root that holds 3 builds 3 and what is below it");
        page.edit(1);
        page.edit(2);
        page.edit(3);
        anchor_frame(&mut page);
        assert!(page.tree.patch_barrier() <= page.tree.root_revision());
        assert_eq!(page.retain.plan.revision, page.tree.root_revision());
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the patches after the frame built whole are not declined as edited");

        // Not followed (patch frames are off): the barrier is the revision the root carries, so the frame built whole is past it.
        let mut page = Units::new();
        page.patch_roots = [1, 2, 3].into_iter().collect();
        hover_page(&mut page, &[]);
        page.tree.set_style_arc(3, nowrap());
        assert_eq!(page.tree.patch_barrier(), page.tree.root_revision());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Edited));
        hover_page(&mut page, &[]);
        assert_eq!(page.preview(&[], false), Ok(vec![]), "the frame built whole is current with the barrier");
    }

    /// A page of `1 > (2 > (3, 4), 5)` whose frame `build`s the box root 2 (if it is a candidate) in 1.
    fn box_frame(page: &mut Units, inside: impl Fn(&mut Units)) {
        page.frame(&[], false, |page| {
            page.element(1, None, |page| {
                page.box_root(2, |page| inside(page));
                page.leaf(5);
            });
        });
    }

    fn two_leaves(page: &mut Units) {
        page.leaf(3);
        page.leaf(4);
    }

    /// The box root 2, recorded by a frame and made one by the frame that builds it again with that record to judge it by.
    fn boxed_page() -> Units {
        let mut page = Units::new();
        page.box_roots = [2].into_iter().collect();
        page.tree.set_commit_patching(true);
        box_frame(&mut page, two_leaves);
        assert!(!page.retain.is_box_root(2), "the first build has no record to judge the box by");
        page.edit(1);
        page.edit(2);
        box_frame(&mut page, two_leaves);
        page
    }

    #[test]
    fn a_layout_edit_in_a_box_root_previews_to_it_and_one_outside_every_root_is_structure() {
        let mut page = boxed_page();
        assert!(page.retain.is_box_root(2));
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        assert!(page.retain.is_relaid(&page.tree, 2));
        page.tree.set_text(5, "words".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(5)));
    }

    #[test]
    fn a_box_root_is_replayed_by_the_frame_after_and_is_still_one() {
        let mut page = boxed_page();
        page.edit(1);
        box_frame(&mut page, two_leaves);
        assert!(page.retain.nodes[1].skipped.is_some(), "a box root is a root like any other, replayed when nothing changed");
        assert!(page.retain.is_box_root(2));
        page.tree.set_text(4, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
    }

    #[test]
    fn an_element_whose_style_is_no_candidate_is_no_box_root() {
        let mut page = Units::new();
        page.tree.set_commit_patching(true);
        box_frame(&mut page, two_leaves);
        page.edit(1);
        page.edit(2);
        box_frame(&mut page, two_leaves);
        assert!(!page.retain.is_box_root(2));
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(3)));
    }

    #[test]
    fn a_box_with_more_elements_than_a_unit_holds_is_no_box_root() {
        let mut page = Units::new();
        page.box_roots = [2].into_iter().collect();
        page.tree.set_commit_patching(true);
        let big = |page: &mut Units| {
            two_leaves(page);
            for id in 100..100 + u64::from(UNIT_MAX_ELEMENTS) {
                page.leaf(id);
            }
        };
        box_frame(&mut page, big);
        page.edit(1);
        page.edit(2);
        box_frame(&mut page, big);
        assert!(!page.retain.is_box_root(2));
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(3)));
    }

    #[test]
    fn a_box_with_something_excluded_or_lifted_in_it_is_no_box_root() {
        for lifted in [false, true] {
            let mut page = Units::new();
            page.box_roots = [2].into_iter().collect();
            page.tree.set_commit_patching(true);
            let inside = |page: &mut Units| {
                page.leaf(3);
                page.element(4, None, |page| {
                    if lifted {
                        page.retain.stacking(|| (Some(1), false));
                    } else {
                        page.retain.exclude(Exclusion::CustomElement);
                    }
                });
            };
            box_frame(&mut page, inside);
            page.edit(1);
            page.edit(2);
            box_frame(&mut page, inside);
            assert!(!page.retain.is_box_root(2), "lifted: {lifted}");
        }
    }

    #[test]
    fn a_box_that_something_paints_in_every_frame_is_a_box_root_nothing_replays_and_a_layout_edit_beside_it_is_patched_at_it() {
        let mut page = Units::new();
        page.box_roots = [2].into_iter().collect();
        page.tree.set_commit_patching(true);
        let blinking = |page: &mut Units| {
            page.element(3, Some(true), |_| {});
            page.leaf(4);
        };
        for _ in 0..2 {
            box_frame(&mut page, blinking);
            page.edit(1);
            page.edit(2);
        }
        box_frame(&mut page, blinking);
        assert!(page.retain.is_box_root(2));
        assert!(page.ids().contains(&3), "the caret is a unit in it");
        page.tree.set_text(4, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the box holds the unit, which its patch builds");
        assert!(page.retain.is_relaid(&page.tree, 2));
    }

    #[test]
    fn a_box_that_runs_something_that_moves_a_box_is_no_box_root() {
        let mut page = Units::new();
        page.box_roots = [2].into_iter().collect();
        page.tree.set_commit_patching(true);
        let moving = |page: &mut Units| {
            page.element(3, Some(false), |_| {});
            page.leaf(4);
        };
        for _ in 0..3 {
            box_frame(&mut page, moving);
            page.edit(1);
            page.edit(2);
        }
        assert!(!page.retain.is_box_root(2));
    }

    #[test]
    fn a_box_in_a_row_of_a_virtual_list_is_no_box_root() {
        let mut page = Units::new();
        page.box_roots = [3].into_iter().collect();
        let shape = page.list_frame(false);
        page.row(shape, 3, |_| {});
        page.edit(3);
        let shape = page.list_frame(false);
        page.retain.begin_row(shape, 3);
        assert!(!page.enter(3));
        assert!(page.retain.begin_box_root().is_none(), "gpui lays a row out as a root of its own and declines a patch of it");
        assert!(page.retain.exit().is_some_and(|recording| !recording.box_root));
        page.retain.finish_row();
        assert!(!page.retain.is_box_root(3));
    }

    #[test]
    fn a_box_inside_a_box_root_is_none_and_the_outer_one_holds_the_edit() {
        let mut page = Units::new();
        page.box_roots = [1, 2].into_iter().collect();
        page.tree.set_commit_patching(true);
        let nested = |page: &mut Units| {
            page.box_root(1, |page| {
                page.box_root(2, |page| two_leaves(page));
                page.leaf(5);
            });
        };
        page.frame(&[], false, nested);
        for id in [1, 2] {
            page.edit(id);
        }
        page.frame(&[], false, nested);
        assert!(page.retain.is_box_root(1));
        assert!(!page.retain.is_box_root(2));
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![1]));
    }

    #[test]
    fn a_patch_root_that_is_a_box_root_is_one_root_a_hover_repaints_and_a_layout_edit_lays_out_again() {
        let mut page = Units::new();
        page.patch_roots = [2].into_iter().collect();
        page.box_roots = [2].into_iter().collect();
        page.tree.set_commit_patching(true);
        let build = |page: &mut Units| {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.patch_root(2, |page| two_leaves(page));
                    page.leaf(5);
                });
            });
        };
        build(&mut page);
        page.edit(1);
        page.edit(2);
        build(&mut page);
        assert!(page.retain.is_patch_root(2) && page.retain.is_box_root(2));
        assert!(page.retain.plan.box_roots.is_empty(), "kept once, in the list of the patch roots");
        page.hover_paint = vec![3];
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        assert!(!page.retain.is_relaid(&page.tree, 2), "a hover paints, and lays nothing out");
        page.hover_paint = Vec::new();
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        assert!(page.retain.is_relaid(&page.tree, 2));
    }

    #[test]
    fn a_box_root_that_a_patch_laid_out_is_patched_again_and_what_is_nested_in_it_waits_for_a_frame_built_whole() {
        let mut page = boxed_page();
        page.retain.anchor_repainted(&page.tree, 2, true);
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "gpui rewrote its recording");
        page.retain.anchor_repainted(&page.tree, 2, false);
        assert_eq!(page.preview(&[], false), Err(Unpatchable::AnchorStale(2)), "it lost it");
    }

    /// A page of `1 > (2 > (3, 4), 5)` whose frame `build`s the scroller 1 as an anchor holding the box root 2.
    fn anchor_frame(page: &mut Units) {
        page.frame(&[], false, |page| {
            let anchored = page.anchor(1, |page| {
                page.box_root(2, |page| two_leaves(page));
                page.leaf(5);
            });
            assert!(anchored.is_none_or(|anchored| anchored), "the scroller is an anchor");
        });
    }

    /// The anchor 1 holding the box root 2, once a frame has a record of the box to judge it by.
    fn anchored_page() -> Units {
        let mut page = Units::new();
        page.box_roots = [2].into_iter().collect();
        page.tree.set_commit_patching(true);
        anchor_frame(&mut page);
        page.edit(1);
        page.edit(2);
        anchor_frame(&mut page);
        assert!(page.retain.is_anchor(1) && page.retain.is_box_root(2));
        page
    }

    #[test]
    fn an_edit_in_a_box_root_in_an_anchor_previews_to_the_box_root_and_one_no_box_root_holds_to_the_anchor() {
        let mut page = anchored_page();
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the innermost root holds the edit");
        assert!(page.retain.is_relaid(&page.tree, 2) && !page.retain.is_relaid(&page.tree, 1));
        page.tree.take_structure();

        page.tree.set_text(5, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "a child of the scroller that is no box root");
        page.tree.take_structure();

        page.tree.create_element(6, "div".to_owned());
        page.tree.append_child(1, 6);
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "a child appended to the scroller");
        page.tree.take_structure();

        page.tree.set_text(3, "again".to_owned());
        page.tree.set_text(5, "again".to_owned());
        let mut both = page.preview(&[], false).expect("each is held by a root");
        both.sort();
        assert_eq!(both, vec![1], "the anchor builds the box root in it too, which a patch of both would decline");
    }

    #[test]
    fn a_change_of_an_element_that_left_the_document_after_it_is_no_structure_a_patch_has_to_hold() {
        let mut page = anchored_page();
        // Noted while it was in the document, then taken out in the same batch: the parent's note covers the removal.
        page.tree.set_text(5, "words".to_owned());
        page.tree.detach_child(5);
        assert!(page.tree.pending_structure().contains(&5), "what was noted stays noted: nothing prunes it");
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "the anchor that held it patches the removal");
        assert!(page.retain.is_relaid(&page.tree, 1));

        // Kept, with what was noted of it, it is out of the next patches too, until something puts it back.
        page.tree.set_text(3, "again".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "the next patch finds what is in the document");
        page.tree.append_child(1, 5);
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "put back, it is in the anchor again");
    }

    #[test]
    fn a_change_of_an_element_below_one_that_left_the_document_is_out_of_it_too() {
        let mut page = anchored_page();
        page.tree.set_text(3, "words".to_owned());
        page.tree.set_text(4, "words".to_owned());
        page.tree.detach_child(2);
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "the box root left the anchor with what it held");
    }

    #[test]
    fn a_restyle_by_paint_of_an_element_that_left_the_document_is_no_commit_a_patch_has_to_hold() {
        let mut page = anchored_page();
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#111111"}"##));
        page.tree.take_dirty();
        page.tree.take_structure();
        page.tree.take_restyles();
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#222222"}"##));
        assert_eq!(page.tree.pending_restyles(), [3]);
        page.tree.detach_child(3);
        assert_eq!(page.tree.pending_restyles(), [3], "what was noted stays noted: nothing prunes it");
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the box root that held it patches the removal");
    }

    #[test]
    fn edits_in_an_anchor_and_in_a_box_root_nested_in_it_preview_to_the_anchor_alone() {
        let mut page = anchored_page();
        page.tree.set_text(5, "words".to_owned());
        page.tree.set_text(4, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "the patch of the anchor builds the box root in it, which gpui would decline to patch too");
        page.tree.take_structure();
        page.tree.set_text(4, "again".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the box root alone is still patched on its own");
    }

    #[test]
    fn only_a_box_built_where_a_box_root_is_made_is_a_candidate() {
        let mut page = Units::new();
        page.box_roots = [2, 3].into_iter().collect();
        page.tree.set_commit_patching(true);
        let build = |page: &mut Units| {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.box_root(2, |page| {
                        page.box_root(3, |page| page.leaf(4));
                    });
                    page.leaf(5);
                });
            });
        };
        build(&mut page);
        assert!(page.retain.box_candidates.contains(&3), "nothing is a root yet to hold it");
        for id in [1, 2, 3] {
            page.edit(id);
        }
        build(&mut page);
        assert!(page.retain.is_box_root(2) && page.retain.box_candidates.contains(&2), "the outermost box is one");
        assert!(!page.retain.box_candidates.contains(&3), "the box root that holds it holds the edits of it");
    }

    #[test]
    fn an_edit_in_a_box_that_is_a_candidate_and_no_root_yet_is_not_held_by_the_anchor() {
        let mut page = Units::new();
        page.box_roots = [2].into_iter().collect();
        page.tree.set_commit_patching(true);
        anchor_frame(&mut page);
        assert!(page.retain.is_anchor(1) && !page.retain.is_box_root(2), "the first build has no record to judge the box by");
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(3)), "a frame built whole makes the root; an anchor patch would not");
        page.tree.take_structure();
        page.tree.set_text(5, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "what no box holds is the anchor's");
    }

    #[test]
    fn a_box_root_patch_in_an_anchor_leaves_its_siblings_patchable_and_the_anchor_around_it_waits_for_a_frame_built_whole() {
        let mut page = anchored_page();
        page.tree.set_text(3, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        page.retain.anchor_repainted(&page.tree, 2, true);
        page.tree.take_structure();
        page.tree.set_text(4, "words".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "the box root is patched again");
        page.tree.take_structure();
        page.tree.set_text(5, "words".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::AnchorStale(1)), "gpui forgot the recording of the anchor around the patched root");
        page.tree.take_structure();
        page.edit(1);
        page.edit(2);
        anchor_frame(&mut page);
        page.tree.set_text(5, "again".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "the frame built whole recorded the anchor again");
    }

    #[test]
    fn an_anchor_patch_makes_the_box_roots_in_it_wait_for_a_frame_built_whole_and_a_second_to_judge_them_by_its_records() {
        let mut page = anchored_page();
        page.retain.anchor_repainted(&page.tree, 1, true);
        page.tree.set_text(3, "again".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::AnchorStale(2)), "a box root nested in a patched anchor");
        page.tree.take_structure();
        page.tree.set_text(5, "again".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![1]), "the anchor whose recording gpui rewrote");
        page.retain.anchor_repainted(&page.tree, 1, false);
        assert_eq!(page.preview(&[], false), Err(Unpatchable::AnchorStale(1)), "the one it dropped");
        page.tree.take_structure();

        anchor_frame(&mut page);
        assert!(page.retain.is_anchor(1) && !page.retain.is_box_root(2), "no record of the box after the anchor patch");
        page.tree.set_text(3, "last".to_owned());
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Structure(3)), "the box is a candidate: a frame built whole makes it a root, an anchor patch would not");
        page.tree.take_structure();
        page.edit(1);
        page.edit(2);
        anchor_frame(&mut page);
        assert!(page.retain.is_box_root(2));
        page.tree.set_text(3, "the end".to_owned());
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
    }

    #[test]
    fn a_box_root_whose_recording_gpui_rewrote_is_one_again_in_the_frame_built_whole_after_the_patch() {
        for (rewritten, again) in [(true, true), (false, false)] {
            let mut page = boxed_page();
            page.retain.anchor_repainted(&page.tree, 2, rewritten);
            page.edit(1);
            page.edit(2);
            box_frame(&mut page, two_leaves);
            assert_eq!(page.retain.is_box_root(2), again, "rewritten {rewritten}");
        }
    }

    #[test]
    fn a_restyle_is_not_classified_while_patching_is_off() {
        let mut page = Units::new();
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#111111"}"##));
        page.tree.take_dirty();
        page.tree.set_style_arc(3, restyled(r##"{"backgroundColor":"#222222"}"##));
        assert_eq!(page.tree.take_dirty(), Dirty::Paint);
        assert!(page.tree.pending_restyles().is_empty());
        assert_eq!(page.tree.patch_barrier(), page.tree.revision() - 1);
    }

    #[test]
    fn a_frame_that_only_moves_the_rows_of_a_list_asks_for_the_sources_a_tick_asks_for() {
        let mut page = Units::new();
        page.page(&[], None, None);
        page.page(&[], None, None);
        assert!(!page.retain.sources_changed(&page.sources(), None), "nothing but time and the scroll of a scroller differs");

        // The pointer is the classifier's: a hover chain that moved is no source here.
        let moved = [3, 2, 1];
        let mut sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &moved, false);
        assert!(!page.retain.sources_changed(&sources, None));
        // What a tick treats as a source is one: a press, the focus, a selection, a measurement, a link, a command, a
        // relevance, a hover restyled by paint that no frame drew, a custom element, the scroll of a scroller.
        let pressed = [3];
        sources = page.sources();
        sources.active = &pressed;
        assert!(page.retain.sources_changed(&sources, None), "the active chain");
        sources = page.sources();
        sources.selection = 7;
        assert!(page.retain.sources_changed(&sources, None), "the selection");
        for (what, edit) in [
            ("a measurement", (|sources: &mut Sources| sources.measured = vec![3]) as fn(&mut Sources)),
            ("a link", |sources| sources.links = vec![3]),
            ("a command", |sources| sources.commanded = vec![3]),
            ("a relevance", |sources| sources.relevance = vec![3]),
            ("a hover restyled by paint", |sources| sources.hover_paint = vec![3]),
            ("a custom element", |sources| sources.customs = vec![(5, Some(1))]),
        ] {
            sources = page.sources();
            edit(&mut sources);
            assert!(page.retain.sources_changed(&sources, None), "{what}");
        }
        page.focus.within = Arc::from([5]);
        assert!(page.retain.sources_changed(&page.sources(), None), "the focus");
        page.focus.within = Arc::from([]);
        assert!(!page.retain.sources_changed(&page.sources(), None));
        page.scrolls.insert(2, gpui::ScrollHandle::new());
        page.scrolls[&2].set_offset(gpui::point(gpui::px(0.0), gpui::px(-40.0)));
        let key = page.scrolls[&2].scroll_key();
        assert!(!page.retain.sources_changed(&page.sources(), Some(key)), "the scroll of the scroller gpui moves is the classifier's");
        assert!(page.retain.sources_changed(&page.sources(), None), "gpui moves no scroller's content");
        assert!(page.retain.sources_changed(&page.sources(), Some(gpui::ScrollHandle::new().scroll_key())), "another scroller moved: gpui knows none inside a recorded root");
    }

    #[test]
    fn the_sources_of_a_frame_that_was_never_built_are_a_change() {
        let page = Units::new();
        let sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
        assert!(page.retain.sources_changed(&sources, None));
    }

    /// The page with 1, 2 and 3 holding a hover that paints (3 declares it), whose roots a frame records.
    fn hover_page(page: &mut Units, hovered: &[u64]) -> [Option<bool>; 3] {
        let mut roots = [None; 3];
        page.frame(hovered, false, |page| {
            roots[0] = page.patch_root(1, |page| {
                roots[1] = page.patch_root(2, |page| {
                    roots[2] = page.patch_root(3, |_| {});
                    page.leaf(4);
                });
                page.leaf(5);
            });
        });
        roots
    }

    #[test]
    fn a_hover_that_only_paints_is_not_a_source_of_a_tick() {
        let mut page = Units::new();
        page.patch_roots = [1, 2, 3].into_iter().collect();
        hover_page(&mut page, &[]);
        hover_page(&mut page, &[]);
        assert_eq!(page.preview(&[3, 2, 1], false), Ok(vec![]), "the chain moved and nothing was restyled");
        assert_eq!(page.preview(&[], false), Ok(vec![]));
        page.focus.within = Arc::from([5]);
        assert_eq!(page.preview(&[3, 2, 1], false), Err(Unpatchable::Sourced), "the focus is a source");
    }

    #[test]
    fn the_outermost_root_that_holds_a_hover_is_the_hover_root_and_holds_what_is_in_it() {
        let mut page = Units::new();
        page.patch_roots = [1, 2, 3].into_iter().collect();
        let first = hover_page(&mut page, &[]);
        assert_eq!(first, [Some(true), Some(false), Some(false)], "what is below the root is built in it, recorded by nothing");
        assert_eq!(page.retain.plan.patch_root_ids, [1].into_iter().collect());
        for restyled in [vec![3], vec![3, 4], vec![5], vec![1]] {
            page.hover_paint = restyled;
            assert_eq!(page.preview(&[], false), Ok(vec![1]));
        }
    }

    #[test]
    fn a_tick_repaints_the_roots_that_hold_what_a_hover_restyled() {
        let mut page = Units::new();
        // 1 is too big to be a root (it is not asked for a hover), 2 and 5 hold a hover.
        page.patch_roots = [2, 3, 5].into_iter().collect();
        let first = hover_page(&mut page, &[]);
        assert_eq!(first, [Some(false), Some(true), Some(false)]);
        page.hover_paint = vec![3];
        assert_eq!(page.preview(&[3, 2, 1], false), Ok(vec![2]));
        page.hover_paint = vec![3, 4];
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
        // A frame that skips a root registers it if it holds a hover, and the roots in it are not visited:
        // here the page above 2 is skipped, and a hover in it is a frame built whole, which visits them.
        page.hover_paint.clear();
        let again = hover_page(&mut page, &[]);
        assert_eq!(again, [None, None, None], "the page is skipped");
        assert!(page.retain.plan.patch_root_ids.is_empty());
        page.hover_paint = vec![3];
        assert_eq!(page.preview(&[3, 2, 1], false), Err(Unpatchable::Hover(3)));
    }

    #[test]
    fn a_skipped_root_that_holds_a_hover_is_kept_as_one() {
        let mut page = Units::new();
        page.patch_roots = [1, 2, 3].into_iter().collect();
        hover_page(&mut page, &[]);
        page.hover_paint.clear();
        let again = hover_page(&mut page, &[]);
        assert_eq!(again, [None, None, None], "the page is skipped");
        assert_eq!(page.retain.plan.patch_root_ids, [1].into_iter().collect());
        page.hover_paint = vec![3];
        assert_eq!(page.preview(&[3, 2, 1], false), Ok(vec![1]));
    }

    #[test]
    fn an_element_no_root_holds_is_a_frame_built_whole() {
        let mut page = Units::new();
        page.patch_roots = [2, 3].into_iter().collect();
        hover_page(&mut page, &[]);
        page.hover_paint = vec![5];
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Hover(5)));
        page.hover_paint = vec![1];
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Hover(1)), "nor is the page");
        page.hover_paint = vec![3];
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
    }

    #[test]
    fn a_root_found_unfit_is_no_hover_root_and_blocks_the_roots_in_it_all_the_same() {
        let mut page = Units::new();
        page.patch_roots = [1, 2, 3].into_iter().collect();
        // Something runs in 3, so the root above it is built every frame and is no patch root.
        let mut inner = None;
        page.frame(&[], false, |page| {
            let outer = page.patch_root(1, |page| {
                inner = page.element(3, Some(true), |_| {});
                page.leaf(4);
            });
            assert_eq!(outer, Some(false));
        });
        assert_eq!(inner, None, "the element with the animation is no unit inside the root");
        assert!(page.retain.plan.patch_root_ids.is_empty());
        assert!(page.retain.records.get(&1).is_some_and(|record| !record.patch_root), "recorded as no patch root");
    }

    #[test]
    fn a_frame_built_whole_after_a_patch_builds_the_roots_the_patch_repainted() {
        let mut page = Units::new();
        page.patch_roots = [1, 2, 3].into_iter().collect();
        hover_page(&mut page, &[]);
        hover_page(&mut page, &[]);
        // A frame that finds nothing changed skips the roots: here 1.
        page.frame(&[], false, |page| assert!(page.enter(1), "the page is skipped"));
        // The pointer entered 3, and a patch drew it.
        page.hover_paint = vec![3];
        page.retain.hover_repainted(std::mem::take(&mut page.hover_paint));
        page.frame(&[3, 2, 1], false, |page| {
            assert!(!page.enter(1), "the root above an element a patch repainted is built");
            assert!(!page.enter(2));
            assert!(!page.enter(3));
            for id in [3, 2, 1] {
                page.retain.exit();
                let _ = id;
            }
        });
        page.frame(&[3, 2, 1], false, |page| assert!(page.enter(1), "and skipped again once built"));
    }

    #[test]
    fn a_frame_takes_what_the_hover_restyled_by_paint_before_it() {
        let mut page = Units::new();
        page.patch_roots = [1, 2, 3].into_iter().collect();
        hover_page(&mut page, &[]);
        hover_page(&mut page, &[]);
        page.hover_paint = vec![3];
        page.frame(&[3, 2, 1], false, |page| {
            assert!(!page.enter(1), "a hover that the frame has to draw is on its spine");
            assert!(!page.enter(2));
            assert!(!page.enter(3));
            for _ in 0..3 {
                page.retain.exit();
            }
        });
    }

    #[test]
    fn a_tick_after_a_pass_that_only_lays_out_is_not_previewed() {
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        page.pass(&[], true, Some(true), None);
        assert_eq!(page.preview(&[], false), Err(Unpatchable::LayoutPass));
        page.page(&[], Some(true), None);
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "a frame built whole gives a new start");
    }

    #[test]
    fn an_element_that_blinks_is_a_unit_unless_something_that_lays_out_runs_on_it_too() {
        for (runs, is_unit) in [(None, true), (Some(true), true), (Some(false), false)] {
            let mut page = Units::new();
            for _ in 0..3 {
                page.frame(&[], false, |page| {
                    page.element(1, None, |page| {
                        page.element(2, runs, |page| page.retain.blinks());
                        page.leaf(3);
                    });
                });
            }
            assert_eq!(page.ids(), if is_unit { vec![2] } else { Vec::new() }, "{runs:?}");
            let due = Sources { clock_due: &|_| true, ..sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false) };
            assert_eq!(
                page.retain.preview(&due, false, false),
                if is_unit { Ok(vec![2]) } else { Err(Unpatchable::Refused(Refusal::LayoutAnimation)) },
                "{runs:?}"
            );
        }
    }

    #[test]
    fn a_caret_is_touched_by_the_tick_of_its_phase_and_by_no_other() {
        let mut page = Units::new();
        for _ in 0..3 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, None, |page| page.retain.blinks());
                    page.element(4, Some(true), |_| {});
                });
            });
        }
        assert_eq!(page.ids(), vec![2, 4]);
        assert_eq!(page.preview(&[], false), Ok(vec![4]), "a tick of the animation leaves the caret as painted");
        let due = Sources { clock_due: &|id| id == 2, ..sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false) };
        assert_eq!(page.retain.preview(&due, false, false), Ok(vec![2, 4]), "the tick of the phase paints it too");
    }

    #[test]
    fn an_element_bound_to_a_value_is_touched_when_the_value_can_have_changed_and_not_otherwise() {
        let mut page = Units::new();
        for _ in 0..3 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, None, |page| {
                        page.retain.dynamic(Dynamic::MotionValues);
                        page.retain.paints_only(true);
                    });
                    page.element(4, Some(true), |_| {});
                });
            });
        }
        assert_eq!(page.ids(), vec![2, 4]);
        assert_eq!(page.preview(&[], false), Ok(vec![4]), "a value that rests leaves the element as it was painted");
        let due = Sources { clock_due: &|id| id == 2, ..sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false) };
        assert_eq!(page.retain.preview(&due, false, false), Ok(vec![2, 4]), "a value that moved or was written paints it again");
    }

    #[test]
    fn a_layout_bound_to_a_value_that_rests_is_no_reason_to_draw_the_tick_whole() {
        let mut page = Units::new();
        for _ in 0..3 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, None, |page| {
                        page.retain.dynamic(Dynamic::MotionValues);
                        page.retain.paints_only(false);
                    });
                    page.element(4, Some(true), |_| {});
                });
            });
        }
        assert_eq!(page.ids(), vec![4]);
        assert_eq!(page.preview(&[], false), Ok(vec![4]), "a width that rests moves no box");
        let due = Sources { clock_due: &|id| id == 2, ..sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false) };
        assert_eq!(page.retain.preview(&due, false, false), Err(Unpatchable::Refused(Refusal::LayoutAnimation)), "a value that moves lays out");
    }

    #[test]
    fn a_caret_that_runs_beside_another_clock_is_touched_by_every_tick() {
        let mut page = Units::new();
        for _ in 0..3 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |page| page.retain.blinks());
                });
            });
        }
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
    }

    #[test]
    fn a_frame_that_built_what_follows_the_clock_outside_the_units_is_not_previewed() {
        let mut page = Units::new();
        let build = |page: &mut Units, varies: Exclusion| {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |_| {});
                    page.element(5, None, |page| page.retain.exclude(varies));
                });
            });
        };
        build(&mut page, Exclusion::Sticky);
        build(&mut page, Exclusion::Sticky);
        assert_eq!(page.ids(), vec![2]);
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "a sticky box follows the scroll, not the clock");
        build(&mut page, Exclusion::CustomElement);
        build(&mut page, Exclusion::CustomElement);
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "a code block is rebuilt by its frame, and paints the same in a tick");
        build(&mut page, Exclusion::VirtualList);
        build(&mut page, Exclusion::VirtualList);
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "a list is painted as its frame made it, a tick leaves it alone");
        for varies in [Exclusion::Highlight, Exclusion::Svg] {
            build(&mut page, varies);
            assert_eq!(page.preview(&[], false), Err(Unpatchable::Unsteady), "{varies:?}");
        }
        build(&mut page, Exclusion::LayoutAnimation);
        build(&mut page, Exclusion::LayoutAnimation);
        assert_eq!(page.ids(), vec![2]);
        assert_eq!(page.preview(&[], false), Ok(vec![2]), "a layout box with no glide running leaves a tick alone");
        let sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
        assert_eq!(page.retain.preview(&sources, false, true), Err(Unpatchable::Gliding), "a glide in flight is stepped by a frame");
    }

    #[test]
    fn a_page_with_a_loop_and_nothing_to_skip_is_recorded_at_every_frame() {
        let mut page = Units::new();
        for _ in 0..6 {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |_| {});
                    page.element(5, None, |page| page.retain.exclude(Exclusion::LayoutAnimation));
                });
            });
        }
        assert_eq!(page.retain.take_frame_log(), vec![true; 6], "a back-off forgets the records the next unit is chosen from");
        assert_eq!(page.ids(), vec![2]);
        assert_eq!(page.preview(&[], false), Ok(vec![2]));
    }

    #[test]
    fn an_element_that_runs_outside_the_units_blocks_the_tick_unless_nobody_sees_it() {
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        // 5 runs something that lays out.
        let both = |page: &mut Units| {
            page.frame(&[], false, |page| {
                page.element(1, None, |page| {
                    page.element(2, Some(true), |_| {});
                    page.element(5, Some(false), |_| {});
                });
            });
        };
        page.edit(5);
        both(&mut page);
        both(&mut page);
        assert_eq!(page.preview(&[], false), Err(Unpatchable::Refused(Refusal::LayoutAnimation)));
        let sources = Sources { dormant: &|id| id == 5, ..sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false) };
        assert_eq!(page.retain.preview(&sources, false, false), Ok(vec![2]), "dormant: the tick carries its clock without building it");
    }

    #[test]
    fn motion_on_an_element_that_has_no_box_does_not_block_a_tick() {
        let mut page = Units::new();
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        let motion_on_5 = |page: &Units| {
            let mut sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
            sources.motion = vec![5];
            page.retain.preview(&sources, false, false)
        };
        assert_eq!(motion_on_5(&page), Err(Unpatchable::Outside(5)), "a box that is drawn and runs something outside the unit");
        let none = serde_json::json!({"display": "none"});
        page.tree.set_style_desc(5, serde_json::from_value(none).expect("a style"));
        page.page(&[], Some(true), None);
        page.page(&[], Some(true), None);
        assert_eq!(motion_on_5(&page), Ok(vec![2]), "no frame builds or paints it");
    }

    /// A frame of the page in which 3 and 4 run something that paints, and `culled` says which
    /// of them the frame finds dormant. Gives the ids it was asked about and what moved.
    fn dormancy_frame(page: &mut Units, culled: &dyn Fn(u64) -> bool, verdicts: u64) -> (Vec<u64>, DormantMoves) {
        let asked = std::cell::RefCell::new(Vec::new());
        let ask = |id: u64| {
            asked.borrow_mut().push(id);
            culled(id)
        };
        let mut sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
        sources.dormant = &ask;
        sources.verdicts = verdicts;
        page.retain.begin_frame(sources);
        let moves = page.retain.take_dormant_moves();
        page.element(1, None, |page| {
            page.element(2, None, |page| {
                page.element(3, Some(true), |_| {});
                page.element(4, Some(true), |_| {});
            });
            page.leaf(5);
        });
        page.retain.finish_frame();
        let mut asked = asked.into_inner();
        asked.sort_unstable();
        (asked, moves)
    }

    #[test]
    fn a_dormant_element_is_asked_about_once_and_again_only_when_something_can_have_changed_the_answer() {
        let mut page = Units::new();
        let culled = |_: u64| true;
        // The first frame builds everything, and the elements that run something are asked about.
        dormancy_frame(&mut page, &culled, 0);
        let (asked, moves) = dormancy_frame(&mut page, &culled, 0);
        assert_eq!(asked, vec![3, 4]);
        assert_eq!((in_order(moves.entered), moves.left), (vec![3, 4], vec![]));
        assert!(page.retain.is_dormant(3) && page.retain.is_dormant(4));
        for _ in 0..3 {
            let (asked, moves) = dormancy_frame(&mut page, &culled, 0);
            assert_eq!(asked, Vec::<u64>::new(), "a frame in which nothing changed asks about no one");
            assert!(moves.entered.is_empty() && moves.left.is_empty());
        }

        // A build that reaches 4 (with the elements above it, as an edit does) wakes it for the frame after.
        for id in [1, 2, 4] {
            page.edit(id);
        }
        let (asked, _) = dormancy_frame(&mut page, &culled, 0);
        assert_eq!(asked, Vec::<u64>::new(), "the frame that builds it still sees what the frame before found");
        assert!(page.retain.is_dormant(4));
        let shown = |id: u64| id != 4;
        let (asked, moves) = dormancy_frame(&mut page, &shown, 0);
        assert_eq!(asked, vec![4], "only the element that was built is asked about");
        assert_eq!((moves.entered, moves.left), (vec![], vec![4]));
        assert!(page.retain.is_dormant(3) && !page.retain.is_dormant(4));

        // What the answers are read from moves with no build of an element: all that sleep are asked.
        let (asked, moves) = dormancy_frame(&mut page, &shown, 1);
        assert_eq!(asked, vec![3, 4], "4 runs something and is asked about in every frame, 3 is asked again");
        assert!(moves.entered.is_empty() && moves.left.is_empty());
        let none = |_: u64| false;
        let (asked, moves) = dormancy_frame(&mut page, &none, 2);
        assert_eq!(asked, vec![3, 4]);
        assert_eq!(moves.left, vec![3]);
        assert!(!page.retain.is_dormant(3));
        let (asked, _) = dormancy_frame(&mut page, &none, 2);
        assert_eq!(asked, vec![3, 4], "what runs on an element that is not dormant is asked about in every frame");
    }

    #[test]
    fn a_tick_with_nothing_to_repaint_is_drawn_whole_until_the_elements_are_dormant_and_is_empty_after() {
        let mut page = Units::new();
        let none = |_: u64| false;
        let culled = |_: u64| true;
        dormancy_frame(&mut page, &none, 0);
        dormancy_frame(&mut page, &none, 0);
        let preview = |page: &Units, dormant: &dyn Fn(u64) -> bool, verdicts: u64| {
            let mut sources = sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false);
            sources.dormant = dormant;
            sources.verdicts = verdicts;
            sources.motion = vec![3, 4];
            page.retain.preview(&sources, false, false)
        };
        assert_eq!(preview(&page, &culled, 0), Err(Unpatchable::Dormancy), "3 and 4 are to enter the dormant set, which a frame does");
        dormancy_frame(&mut page, &culled, 0);
        assert!(page.retain.is_dormant(3) && page.retain.is_dormant(4));
        assert_eq!(preview(&page, &culled, 0), Ok(vec![]), "they sleep: nothing to repaint, and nothing to settle");
        assert_eq!(preview(&page, &culled, 1), Err(Unpatchable::Dormancy), "the answers they sleep on moved");
    }

    fn in_order(mut ids: Vec<u64>) -> Vec<u64> {
        ids.sort_unstable();
        ids
    }

    #[test]
    fn dormant_elements_wake_when_retention_stops_and_when_they_are_destroyed() {
        let mut page = Units::new();
        let culled = |_: u64| true;
        dormancy_frame(&mut page, &culled, 0);
        dormancy_frame(&mut page, &culled, 0);
        assert!(page.retain.is_dormant(3) && page.retain.is_dormant(4));
        page.tree.destroy_element(4);
        page.retain.begin_frame(sources_of(&page.tree, &page.focus, &page.handles, &page.scrolls, &[], false));
        let moves = page.retain.take_dormant_moves();
        assert_eq!(moves.left, vec![4], "the clock of a destroyed element is let go");
        assert!(page.retain.is_dormant(3) && !page.retain.is_dormant(4));
        page.retain.finish_frame();
        page.retain.set_planning(false);
        assert!(!page.retain.is_dormant(3));
        assert_eq!(page.retain.take_dormant_moves().left, vec![3]);
    }

    const TINTED: &str = r#"{"height": 60, "animation": "tint 600ms linear infinite"}"#;

    /// A page whose second card runs a colour animation, drawn until its card is a unit.
    fn tinted(cx: &mut gpui::TestAppContext, verify: bool) -> Scene {
        let scene = Scene::new(cx, page([CARD, TINTED, CARD]));
        scene
            .window
            .update(cx, |view, _, _| {
                view.retain.set_planning(true);
                view.retain.set_verify(verify);
                view.keyframes
                    .define("tint", r##"{"from": {"color": "#ff0000"}, "to": {"color": "#0000ff"}}"##)
                    .unwrap();
            })
            .unwrap();
        for _ in 0..6 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.notified_draw(cx);
        }
        scene
    }

    fn units_of(scene: &Scene, cx: &mut gpui::TestAppContext) -> Vec<u64> {
        scene
            .window
            .update(cx, |view, _, _| view.retain.units().iter().map(|unit| unit.id).collect())
            .unwrap()
    }

    #[gpui::test]
    fn a_card_that_runs_a_colour_is_a_unit_and_the_other_cards_are_not(cx: &mut gpui::TestAppContext) {
        crate::perf_counters::reset();
        let scene = tinted(cx, false);
        assert_eq!(units_of(&scene, cx), vec![20]);
        assert!(crate::perf_counters::snapshot().units_built >= 1);
        // What a frame could reuse is judged as it was without the unit: the lines of the card
        // are roots beside the cards that are still, though the unit builds them.
        assert_eq!(scene.roots(cx), vec![10, 21, 22, 23, 30]);
    }

    #[gpui::test]
    fn a_frame_built_whole_around_units_is_the_frame_it_was_without_them(cx: &mut gpui::TestAppContext) {
        // Every frame that replayed something is built again whole and compared with it.
        let scene = tinted(cx, true);
        assert_eq!(units_of(&scene, cx), vec![20]);
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
        scene.notified_draw(cx);
        scene.assert_sound(cx);
    }

    #[gpui::test]
    fn a_tick_of_a_colour_is_previewed_and_its_unit_built_alone(cx: &mut gpui::TestAppContext) {
        let scene = tinted(cx, false);
        let tapes = scene.window.update(cx, |view, _, _| view.tapes.clone()).unwrap();
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
        let (preview, built) = scene
            .window
            .update(cx, |view, window, cx| {
                let now = view.clock.now();
                let records = view.retain.record_counts();
                let preview = view.preview_tick(window, now);
                let built = view.build_unit(20, now, window, cx);
                assert!(view.build_unit(10, now, window, cx).is_none(), "10 is not a unit");
                assert_eq!(view.retain.record_counts(), records, "nothing of the frames is touched");
                assert_eq!(view.frame_instant, Some(now));
                (preview, built)
            })
            .unwrap();
        assert_eq!(preview, Ok(vec![20]));
        let built = built.expect("20 is a unit");
        assert_eq!(built.id, crate::renderer::retained_id(20));
        // It was not painted: it wrote nothing, while the frame wrote the boxes of the card.
        assert!(!tapes.same_as_recorded(20, &built.tape, gpui::Point::default()));
        // And the tick is still the same tick: nothing was taken by the preview or the build.
        assert_eq!(
            scene.window.update(cx, |view, window, _| view.preview_tick(window, view.clock.now())).unwrap(),
            Ok(vec![20])
        );
    }

    impl Scene {
        /// A frame that is a tick: the window is not told, the clock moved.
        fn tick(&self, cx: &mut gpui::TestAppContext) {
            cx.update_window(self.window.into(), |_, window, app| {
                window.request_tick();
                window.draw(app).clear(app);
            })
            .unwrap();
            self.assert_sound(cx);
        }

        fn patches(&self, cx: &mut gpui::TestAppContext) -> gpui::PatchCounters {
            cx.update_window(self.window.into(), |_, window, _| window.patch_counters()).unwrap()
        }
    }

    #[gpui::test]
    fn a_tick_of_a_colour_is_drawn_by_patching_the_frame_before(cx: &mut gpui::TestAppContext) {
        let scene = tinted(cx, true);
        let before = scene.patches(cx);
        for _ in 0..4 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.tick(cx);
        }
        let after = scene.patches(cx);
        assert_eq!(after.patched_frames - before.patched_frames, 4);
        assert_eq!(after.patched_units - before.patched_units, 4);
        assert_eq!(after.total_declines(), before.total_declines());
        // The frame a pointer or a commit asks for (the test app draws it as the notification flushes)
        // is built whole, and the ticks go on after it.
        scene.window.update(cx, |view, _, cx| {
            view.clock.fast_forward_ms(16.0);
            cx.notify();
        })
        .unwrap();
        assert_eq!(scene.patches(cx).patched_frames, after.patched_frames);
        for _ in 0..2 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.tick(cx);
        }
        assert_eq!(scene.patches(cx).patched_frames, after.patched_frames + 2);
    }

    /// A page whose `<svg>` (a unit once drawn) runs a shape animation, with `size` its box.
    fn spinning(cx: &mut gpui::TestAppContext, size: &'static str) -> Scene {
        spinning_as(cx, size, r#"{"animation": "grow 600ms linear infinite"}"#)
    }

    /// `spinning` with the style of the shape.
    fn spinning_as(cx: &mut gpui::TestAppContext, size: &'static str, style: &'static str) -> Scene {
        let mut elements = icon(size, None);
        elements.iter_mut().find(|element| element.id == 41).unwrap().style = style;
        let scene = Scene::new(cx, elements);
        scene
            .window
            .update(cx, |view, _, _| {
                view.retain.set_planning(true);
                view.retain.set_verify(true);
                view.keyframes.define("grow", r#"{"from": {"r": 2}, "to": {"r": 10}}"#).unwrap();
            })
            .unwrap();
        for _ in 0..6 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.notified_draw(cx);
            cx.run_until_parked();
        }
        scene
    }

    #[gpui::test]
    fn an_svg_whose_shape_runs_an_animation_is_a_unit_and_its_ticks_are_patched(cx: &mut gpui::TestAppContext) {
        let scene = spinning(cx, SMALL_ICON);
        assert_eq!(units_of(&scene, cx), vec![40]);
        let before = scene.patches(cx);
        for _ in 0..4 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.tick(cx);
        }
        let after = scene.patches(cx);
        assert_eq!(after.patched_frames - before.patched_frames, 4);
        assert_eq!(after.total_declines(), before.total_declines());
    }

    #[gpui::test]
    fn the_tick_after_the_frame_that_found_a_shape_animation_over_is_built_whole(cx: &mut gpui::TestAppContext) {
        let scene = spinning_as(cx, SMALL_ICON, r#"{"animation": "grow 600ms linear forwards"}"#);
        assert_eq!(units_of(&scene, cx), vec![40]);
        // The frame that finds the animation over is still built as the unit the frame before found.
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(1000.0)).unwrap();
        cx.update_window(scene.window.into(), |_, window, app| {
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
        assert_eq!(units_of(&scene, cx), vec![40]);
        // The shape holds its end value and is listed as animated, but the next frame built whole makes
        // no unit of the svg: a patch would repaint a root that frame does not have.
        let before = scene.patches(cx);
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
        scene.tick(cx);
        let after = scene.patches(cx);
        assert_eq!(after.patched_frames, before.patched_frames);
        assert_eq!(units_of(&scene, cx), Vec::<u64>::new());
    }

    #[gpui::test]
    fn an_svg_too_big_to_raster_at_rest_is_rasterised_in_paint_while_its_shape_runs_and_is_a_unit(cx: &mut gpui::TestAppContext) {
        let scene = spinning(cx, r#"{"width": 300, "height": 200}"#);
        assert_eq!(units_of(&scene, cx), vec![40]);
        let before = scene.patches(cx);
        for _ in 0..4 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.tick(cx);
            cx.run_until_parked();
        }
        let after = scene.patches(cx);
        assert_eq!(after.patched_frames - before.patched_frames, 4);
        assert_eq!(after.total_declines(), before.total_declines());
    }

    #[gpui::test]
    fn a_tick_declined_after_its_clocks_stepped_emits_each_event_once(cx: &mut gpui::TestAppContext) {
        let scene = tinted(cx, false);
        let seen = Arc::new(Mutex::new(Vec::new()));
        scene
            .window
            .update(cx, |view, _, _| {
                let seen = seen.clone();
                view.event_callback = Some(Arc::new(move |payload| seen.lock().unwrap().push(payload.event_type)));
            })
            .unwrap();
        scene.tree.lock().unwrap().set_event_listener(20, "animationiteration".to_owned(), true);
        let iterations = || seen.lock().unwrap().iter().filter(|event| *event == "animationiteration").count();
        // 600 ms loops, 96 ms in: a tick on each side of the end of the first iteration.
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(480.0)).unwrap();
        scene.notified_draw(cx);
        assert_eq!(iterations(), 0);
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(48.0)).unwrap();
        let built = scene
            .window
            .update(cx, |view, window, cx| view.build_patch(window, cx).map(|built| built.units.len()))
            .unwrap();
        assert_eq!(built, Some(1), "the tick was stepped and its unit built; gpui declines the patch");
        assert_eq!(iterations(), 1);
        scene.notified_draw(cx);
        assert_eq!(iterations(), 1, "the frame built whole in its place finds the iteration reported");
        scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
        scene.tick(cx);
        assert_eq!(iterations(), 1);
    }

    #[gpui::test]
    fn a_card_with_more_elements_than_a_unit_may_hold_is_built_as_before(cx: &mut gpui::TestAppContext) {
        let mut elements = page([CARD, TINTED, CARD]);
        for index in 0..UNIT_MAX_ELEMENTS as u64 {
            elements.push(div(1000 + index, Some(20), r#"{"height": 1}"#));
        }
        crate::perf_counters::reset();
        let scene = Scene::new(cx, elements);
        scene
            .window
            .update(cx, |view, _, _| {
                view.retain.set_planning(true);
                view.keyframes
                    .define("tint", r##"{"from": {"color": "#ff0000"}, "to": {"color": "#0000ff"}}"##)
                    .unwrap();
            })
            .unwrap();
        for _ in 0..6 {
            scene.window.update(cx, |view, _, _| view.clock.fast_forward_ms(16.0)).unwrap();
            scene.notified_draw(cx);
        }
        assert_eq!(units_of(&scene, cx), Vec::<u64>::new());
        assert!(crate::perf_counters::snapshot().units_oversized >= 1);
    }
}
